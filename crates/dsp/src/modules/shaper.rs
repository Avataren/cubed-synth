//! Distortion inside a voice: soft and hard clipping, wave folding and an octave
//! rectifier, with a bias for even harmonics and a tone control behind it.
//!
//! A curve makes harmonics without end, and those above half the sample rate
//! come back as tones that fit no key. Two things keep them out. The curve runs at
//! twice the rate, between linear-phase half-band filters ([`Halfband`]), and it is
//! not read at the samples but averaged over the straight line between each
//! two (first-order antiderivative antialiasing: Parker, Zavalishin and
//! Le Bivic, DAFx 2016). The textbook divides a difference of antiderivatives by
//! a difference of inputs, which is noise when both are small; for the curves
//! here the quotient has a closed form without that ([`soft`], [`hard`],
//! [`magnitude`], [`folded`]). Nothing in it feeds back, so it runs as vectors over
//! time.
//!
//! The level stays put: what comes out for a sound of the usual level (an RMS
//! of 0.3) has that level again, whatever the curve, the drive and the bias, so
//! drive is a tone control and not a volume. Quieter sounds are lifted, as any
//! clipper with its gain made up does.

use std::sync::OnceLock;

use super::kit::{self, Lane};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

// ---------------------------------------------------------------------------
// Curves, averaged between two inputs. Each is (F(b) - F(a)) / (b - a), F being
// the curve's antiderivative, rearranged so that nothing cancels.

/// The mean of `x / sqrt(1 + x^2)` from `a` to `b`: a smooth clipper, near a tanh.
#[inline(always)]
pub(super) fn soft(a: f32, b: f32) -> f32 {
    (a + b) / ((1.0 + a * a).sqrt() + (1.0 + b * b).sqrt())
}

/// The mean of `|x|` from `a` to `b`.
#[inline(always)]
pub(super) fn magnitude(a: f32, b: f32) -> f32 {
    let ab = a * b;
    (a * a + b * b + ab + ab.abs()) / (2.0 * (a.abs() + b.abs()) + 1e-20)
}

/// The mean of `x` clipped at +-1 from `a` to `b`.
#[inline(always)]
pub(super) fn hard(a: f32, b: f32) -> f32 {
    0.5 * (magnitude(a + 1.0, b + 1.0) - magnitude(a - 1.0, b - 1.0))
}

/// The mean of `sin(x)` from `a` to `b`: the sine at the middle, times a sinc
/// that fades out what would turn over faster than the samples can follow.
#[inline(always)]
pub(super) fn folded(a: f32, b: f32) -> f32 {
    const CYCLES: f32 = 1.0 / std::f32::consts::TAU;
    let h = 0.5 * (b - a);
    let h2 = h * h;
    let near = 1.0 - h2 * (1.0 / 6.0) + h2 * h2 * (1.0 / 120.0);
    let far = kit::sin_cycle(h * CYCLES) / if h2 < 0.04 { 1.0 } else { h };
    let sinc = if h2 < 0.04 { near } else { far };
    kit::sin_cycle(0.5 * (a + b) * CYCLES) * sinc
}

// ---------------------------------------------------------------------------
// Twice the rate

/// The most frames [`Halfband`] takes at once.
pub(super) const CHUNK: usize = 64;
/// The filter's taps come in pairs around its centre; every other one is zero.
const PAIRS: usize = 9;
const HISTORY: usize = 2 * PAIRS;

/// Doubles the sample rate and halves it again with a linear-phase FIR of 35
/// taps (a windowed sinc). Unlike [`kit::Oversample2`] it has no feedback, so it
/// runs as vectors over a chunk, and the sound comes back unbent but
/// [`DELAY`](Halfband::DELAY) frames late: a dry signal delayed as much adds up
/// with it.
#[derive(Clone)]
pub(super) struct Halfband {
    taps: [f32; PAIRS],
    dry: [f32; HISTORY],
    even: [f32; HISTORY],
    odd: [f32; HISTORY],
}

/// `x` behind its history: `HISTORY` old samples, then the chunk.
#[inline(always)]
fn joined(history: &mut [f32; HISTORY], x: &[f32]) -> [f32; HISTORY + CHUNK] {
    let mut all = [0.0; HISTORY + CHUNK];
    all[..HISTORY].copy_from_slice(history);
    all[HISTORY..HISTORY + x.len()].copy_from_slice(x);
    history.copy_from_slice(&all[x.len()..x.len() + HISTORY]);
    all
}

impl Halfband {
    /// Frames of delay, up and down together.
    pub const DELAY: usize = 2 * PAIRS - 1;

    pub fn new() -> Halfband {
        // The Kaiser window's shape: 60 dB of stop band from 0.62 of the rate on.
        const BETA: f64 = 6.2;
        let bessel = |x: f64| {
            let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
            while term > 1e-12 * sum {
                term *= (x / (2.0 * k)).powi(2);
                sum += term;
                k += 1.0;
            }
            sum
        };
        let centre = (2 * PAIRS - 1) as f64;
        let ideal: [f64; PAIRS] = std::array::from_fn(|k| {
            let n = 2.0 * k as f64 - centre;
            let x = std::f64::consts::FRAC_PI_2 * n;
            let window = bessel(BETA * (1.0 - (n / (centre + 1.0)).powi(2)).sqrt());
            x.sin() / x * window
        });
        let sum: f64 = 2.0 * ideal.iter().sum::<f64>();
        Halfband {
            taps: ideal.map(|t| (0.5 * t / sum) as f32),
            dry: [0.0; HISTORY],
            even: [0.0; HISTORY],
            odd: [0.0; HISTORY],
        }
    }

    /// The taps off the centre; `x` has `HISTORY` samples before the chunk's.
    #[inline(always)]
    fn sides(&self, x: &[f32; HISTORY + CHUNK], gain: f32, out: &mut [f32]) {
        let n = out.len();
        out.fill(0.0);
        for group in 0..PAIRS / 3 {
            let k = 3 * group;
            let tap = |j: usize| self.taps[k + j] * gain;
            let (h0, h1, h2) = (tap(0), tap(1), tap(2));
            let ahead = |j: usize| &x[HISTORY - k - j..][..n];
            let behind = |j: usize| &x[1 + k + j..][..n];
            let (a0, a1, a2) = (ahead(0), ahead(1), ahead(2));
            let (b0, b1, b2) = (behind(0), behind(1), behind(2));
            for i in 0..n {
                out[i] += h0 * (a0[i] + b0[i]) + h1 * (a1[i] + b1[i]) + h2 * (a2[i] + b2[i]);
            }
        }
    }

    /// Twice as many samples as `x` (at most [`CHUNK`]): `even[0]`, `odd[0]`,
    /// `even[1]`, ...
    #[inline]
    pub fn up(&mut self, x: &[f32], even: &mut [f32], odd: &mut [f32]) {
        let all = joined(&mut self.dry, x);
        self.sides(&all, 2.0, even);
        odd.copy_from_slice(&all[1 + PAIRS..][..x.len()]);
    }

    /// Back to one sample for two.
    #[inline]
    pub fn down(&mut self, even: &[f32], odd: &[f32], out: &mut [f32]) {
        let evens = joined(&mut self.even, even);
        let odds = joined(&mut self.odd, odd);
        self.sides(&evens, 1.0, out);
        let centre = &odds[PAIRS..][..out.len()];
        for (o, c) in out.iter_mut().zip(centre) {
            *o += 0.5 * c;
        }
    }

    pub fn reset(&mut self) {
        self.dry = [0.0; HISTORY];
        self.even = [0.0; HISTORY];
        self.odd = [0.0; HISTORY];
    }
}

/// The one value of a block that does not move: a setting nothing modulates, or
/// one whose envelope rests.
#[inline]
pub(super) fn steady(values: &[f32]) -> Option<f32> {
    let first = *values.first()?;
    let same = values.iter().fold(true, |same, v| same & (*v == first));
    same.then_some(first)
}

/// The two inputs as they are, for a processor that is off: the right output
/// repeats the left input if the right one is not connected.
pub(super) fn pass_stereo(inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
    let right = if kit::connected(inputs, PortId::AudioInput1) {
        PortId::AudioInput1
    } else {
        PortId::AudioInput0
    };
    let sides = [
        (PortId::AudioInput0, PortId::AudioOutput0),
        (right, PortId::AudioOutput1),
    ];
    for (from, to) in sides {
        if let Some(out) = outputs.get_mut(&to) {
            kit::mix_input(inputs, from, &mut out[..frames]);
        }
    }
}

// ---------------------------------------------------------------------------
// The module

const SHAPE: usize = 1;
const DRIVE: usize = 2;
const BIAS: usize = 3;
const TONE: usize = 4;
const MIX: usize = 5;
const GAIN: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Soft,
    Hard,
    Fold,
    Rectify,
}

const SHAPES: [Shape; 4] = [Shape::Soft, Shape::Hard, Shape::Fold, Shape::Rectify];

impl Shape {
    /// The gain into the curve at drive 0, and how many octaves the drive adds.
    /// It starts where the curve is still straight for a sound of the usual
    /// level and ends where more only makes noise.
    const fn range(self) -> (f32, f32) {
        match self {
            Shape::Soft => (0.25, 10.0),
            Shape::Hard => (0.8, 8.3),
            Shape::Fold => (0.5, 5.6),
            Shape::Rectify => (0.25, 8.6),
        }
    }

    #[inline(always)]
    fn gain(self, drive: f32) -> f32 {
        let (low, octaves) = self.range();
        low * kit::exp2(octaves * drive)
    }

    /// Where on the curve the sound sits, for a gain of `gain`. For the clippers
    /// it grows with the root of the gain: in step with the gain, a note's tail
    /// would vanish once it is quieter than the bias, and without it, bias
    /// would do nothing to a loud drive.
    #[inline(always)]
    fn offset(self, bias: f32, gain: f32) -> f32 {
        match self {
            Shape::Soft | Shape::Hard => bias * gain.sqrt(),
            // A quarter turn: from odd harmonics alone to even ones alone.
            Shape::Fold => bias * std::f32::consts::FRAC_PI_2,
            // Before the rectifier: from an octave up to the note itself.
            Shape::Rectify => bias * 0.5,
        }
    }

    /// The curve at a point, for the level table.
    fn at(self, x: f32) -> f32 {
        match self {
            Shape::Soft | Shape::Rectify => soft(x, x),
            Shape::Hard => hard(x, x),
            Shape::Fold => folded(x, x),
        }
    }
}

/// How the make-up gain is tabulated: over the drive and the bias (its sign does
/// not matter).
const DRIVES: usize = 65;
const BIASES: usize = 17;
/// How many frames apart the table is read while they move.
const KNOTS: usize = 8;
type Levels = [[[f32; DRIVES]; BIASES]; 4];

/// The make-up gain that gives a sine with an RMS of 0.3 its level back.
fn levels() -> &'static Levels {
    static LEVELS: OnceLock<Box<Levels>> = OnceLock::new();
    LEVELS.get_or_init(|| {
        const POINTS: usize = 128;
        let nominal = 0.3 * std::f32::consts::SQRT_2;
        let sine: [f32; POINTS] =
            std::array::from_fn(|i| nominal * kit::sin_cycle((i as f32 + 0.5) / POINTS as f32));
        let spread = |x: &[f32; POINTS]| {
            let mean = x.iter().sum::<f32>() / POINTS as f32;
            let power = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>();
            (mean, (power / POINTS as f32).sqrt())
        };
        let mut levels = Box::new([[[0.0; DRIVES]; BIASES]; 4]);
        for (table, shape) in levels.iter_mut().zip(SHAPES) {
            for (row, line) in table.iter_mut().enumerate() {
                let bias = row as f32 / (BIASES - 1) as f32;
                for (column, level) in line.iter_mut().enumerate() {
                    let gain = shape.gain(column as f32 / (DRIVES - 1) as f32);
                    let offset = shape.offset(bias, gain);
                    let out = if shape == Shape::Rectify {
                        let lifted = sine.map(|x| (x + offset).abs());
                        let (mean, _) = spread(&lifted);
                        lifted.map(|x| shape.at(gain * (x - mean)))
                    } else {
                        sine.map(|x| shape.at(gain * x + offset))
                    };
                    *level = 0.3 / spread(&out).1.max(1e-3);
                }
            }
        }
        levels
    })
}

fn level(shape: Shape, drive: f32, bias: f32) -> f32 {
    let table = &levels()[shape as usize];
    let at = |x: f32, n: usize| {
        let x = x.max(0.0).min(1.0) * (n - 1) as f32;
        let i = (x as usize).min(n - 2);
        (i, x - i as f32)
    };
    let ((row, v), (column, u)) = (at(bias.abs(), BIASES), at(drive, DRIVES));
    let along = |line: &[f32; DRIVES]| line[column] + u * (line[column + 1] - line[column]);
    let (a, b) = (along(&table[row]), along(&table[row + 1]));
    a + v * (b - a)
}

/// One curve at work. There are two of them: a change of the curve fades from the
/// old one to the new.
struct Curve {
    shape: Shape,
    /// Per frame: the gain into the curve, the offset on it, the make-up gain.
    gain: Vec<f32>,
    offset: Vec<f32>,
    makeup: Vec<f32>,
    /// The frames of the last block: the three start with its last values.
    frames: usize,
    /// The drive and bias that fill the three from end to end.
    held: Option<(f32, f32)>,
    /// Per side, the last input of the curve and the last of the rectifier.
    last: [f32; 2],
    last_in: [f32; 2],
    mean: [f32; 2],
}

/// The setting half a frame before frame `i` (the first is the block before's).
#[inline(always)]
fn between(values: &[f32], i: usize) -> f32 {
    0.5 * (values[i] + values[i + 1])
}

impl Curve {
    fn new(ctx: &Context) -> Curve {
        // One more: the frame before the block.
        let room = || vec![0.0; ctx.block_size + 1];
        Curve {
            shape: Shape::Soft,
            gain: room(),
            offset: room(),
            makeup: room(),
            frames: 0,
            held: None,
            last: [0.0; 2],
            last_in: [0.0; 2],
            mean: [0.0; 2],
        }
    }

    fn start(&mut self, shape: Shape) {
        self.shape = shape;
        self.held = None;
        self.last = [f32::NAN; 2];
        self.last_in = [f32::NAN; 2];
        self.mean = [0.0; 2];
    }

    fn settings(&mut self, drive: &[f32], bias: &[f32], held: Option<(f32, f32)>, first: bool) {
        if held.is_some() && held == self.held {
            return;
        }
        let shape = self.shape;
        let n = drive.len();
        for all in [&mut self.gain, &mut self.offset, &mut self.makeup] {
            all[0] = all[self.frames];
        }
        self.frames = n;
        if first {
            let gain = shape.gain(drive[0]);
            self.gain[0] = gain;
            self.offset[0] = shape.offset(bias[0], gain);
            self.makeup[0] = level(shape, drive[0], bias[0]);
        }
        if let Some((drive, bias)) = held {
            let gain = shape.gain(drive);
            self.gain[1..].fill(gain);
            self.offset[1..].fill(shape.offset(bias, gain));
            self.makeup[1..].fill(level(shape, drive, bias));
        } else {
            let gain = &mut self.gain[1..=n];
            for i in 0..n {
                gain[i] = shape.gain(drive[i]);
            }
            let offset = &mut self.offset[1..=n];
            for i in 0..n {
                offset[i] = shape.offset(bias[i], gain[i]);
            }
            // The table is smooth: read every few frames and joined by lines.
            let mut from = self.makeup[0];
            for (k, knot) in self.makeup[1..=n].chunks_mut(KNOTS).enumerate() {
                let last = k * KNOTS + knot.len() - 1;
                let to = level(shape, drive[last], bias[last]);
                let step = (to - from) / knot.len() as f32;
                for (i, makeup) in knot.iter_mut().enumerate() {
                    *makeup = from + step * (i + 1) as f32;
                }
                from = to;
            }
        }
        // Frame 0 of the next block is this one's last, so only a block whose
        // first frame agrees is held.
        let settled = held.is_some() && self.gain[0] == self.gain[1];
        self.held = if settled && self.offset[0] == self.offset[1] {
            held
        } else {
            None
        };
    }

    /// Adds the curve of the chunk `x` (two halves of each frame) to `out`, from
    /// frame `at` of the block, times `weight` that moves by `step` a frame.
    fn run(
        &mut self,
        side: usize,
        at: usize,
        x: [&[f32]; 2],
        out: [&mut [f32]; 2],
        (weight, step): (f32, f32),
        mean_coef: f32,
    ) {
        let n = x[0].len();
        let gain = &self.gain[at..=at + n];
        let offset = &self.offset[at..=at + n];
        let makeup = &self.makeup[at..=at + n];
        let ([x0, x1], [out0, out1]) = (x, out);
        let (x0, x1) = (&x0[..n], &x1[..n]);
        let (out0, out1) = (&mut out0[..n], &mut out1[..n]);
        // The curve's input in the first and second half of each frame; the second
        // half of the frame before stands in front.
        let (mut into0, mut into1) = ([0.0f32; CHUNK], [0.0f32; CHUNK + 1]);
        let (into0, into1) = (&mut into0[..n], &mut into1[..=n]);
        if self.shape == Shape::Rectify {
            let mut last = self.last_in[side];
            let mut mean = self.mean[side];
            if last.is_nan() {
                last = x0[0] + between(offset, 0);
                mean = last.abs() - between(offset, 0).abs();
            }
            for i in 0..n {
                // What the offset alone comes to is taken off at once, not left to
                // the mean: silence stays silent while the bias moves.
                let (at0, at1) = (between(offset, i), offset[i + 1]);
                let (a, b) = (x0[i] + at0, x1[i] + at1);
                let (up0, up1) = (magnitude(last, a) - at0.abs(), magnitude(a, b) - at1.abs());
                last = b;
                mean += mean_coef * (up0 - mean);
                into0[i] = between(gain, i) * (up0 - mean);
                mean += mean_coef * (up1 - mean);
                into1[i + 1] = gain[i + 1] * (up1 - mean);
            }
            self.last_in[side] = last;
            self.mean[side] = mean;
        } else {
            for i in 0..n {
                into0[i] = x0[i] * between(gain, i) + between(offset, i);
            }
            let after = &mut into1[1..=n];
            for i in 0..n {
                after[i] = x1[i] * gain[i + 1] + offset[i + 1];
            }
        }
        let last = self.last[side];
        into1[0] = if last.is_nan() { into0[0] } else { last };
        self.last[side] = into1[n];
        // A function per curve, so that each gets a loop without branches.
        #[inline(always)]
        fn each(
            into: [&[f32]; 2],
            offset: &[f32],
            makeup: &[f32],
            (weight, step): (f32, f32),
            out0: &mut [f32],
            out1: &mut [f32],
            curve: impl Fn(f32, f32) -> f32,
        ) {
            let n = out0.len();
            let (into0, into1, next1) = (&into[0][..n], &into[1][..n], &into[1][1..=n]);
            let makeup = &makeup[1..=n];
            let out1 = &mut out1[..n];
            let mut levels = [0.0f32; CHUNK];
            let levels = &mut levels[..n];
            for i in 0..n {
                levels[i] = (weight + step * i as f32) * makeup[i];
            }
            // Less what silence comes out as, or a bias that moves would be
            // heard as a push of the speaker.
            let mut rest = [0.0f32; CHUNK];
            let rest = &mut rest[..n];
            if !offset.is_empty() {
                let offset = &offset[1..=n];
                for i in 0..n {
                    rest[i] = curve(offset[i], offset[i]);
                }
            }
            for i in 0..n {
                out0[i] += levels[i] * (curve(into1[i], into0[i]) - rest[i]);
            }
            for i in 0..n {
                out1[i] += levels[i] * (curve(into0[i], next1[i]) - rest[i]);
            }
        }
        let (into, ramp) = ([&*into0, &*into1], (weight, step));
        // The rectifier's offset is gone with its mean.
        let biased = self.shape != Shape::Rectify && self.held.is_none_or(|(_, bias)| bias != 0.0);
        let offset = if biased { offset } else { &[] };
        match self.shape {
            Shape::Soft | Shape::Rectify => each(into, offset, makeup, ramp, out0, out1, soft),
            Shape::Hard => each(into, offset, makeup, ramp, out0, out1, hard),
            Shape::Fold => each(into, offset, makeup, ramp, out0, out1, folded),
        }
    }
}

/// How late the shaped sound is: the half-band filters, and the frame the
/// treble correction looks ahead.
const LATENCY: usize = Halfband::DELAY + 1;

/// One side of the sound.
struct Side {
    rate: Halfband,
    /// The last two frames before the treble correction.
    before: [f32; 2],
    /// A high-pass at 10 Hz: the curves' bias and the rectifier make an offset.
    dc: [f32; 2],
    tone: f32,
    dry: [f32; LATENCY],
}

pub struct Shaper {
    shape: Shape,
    drive: Lane,
    bias: Lane,
    tone: Lane,
    mix: Lane,
    gain: Lane,
    curves: [Curve; 2],
    /// Which of the two plays, and how much of the other is still there.
    playing: usize,
    fading: usize,
    fade_frames: usize,
    started: bool,
    sides: [Side; 2],
    tone_coef: Vec<f32>,
    tone_held: Option<f32>,
    mean_coef: f32,
    dc_keep: f32,
    sample_rate: f32,
    input: Vec<f32>,
}

/// The tone control's coefficient at `hz`: a one-pole low-pass that is fully
/// open at the top of its range.
#[inline(always)]
pub(super) fn tone_coef(hz: f32, sample_rate: f32) -> f32 {
    const NATS: f32 = std::f32::consts::TAU * std::f32::consts::LOG2_E;
    let t = hz * (1.0 / 20_000.0);
    let t4 = t * t * t * t;
    let open = hz / (1.000_1 - t4).max(1e-4);
    1.0 - kit::exp2(-NATS * open / sample_rate)
}

impl VoiceModule for Shaper {
    const SPEC: NodeSpec = NodeSpec::module(
        "shaper",
        "Shaper",
        Category::Filter,
        &[
            audio_in(PortId::AudioInput0, "In"),
            audio_in(PortId::AudioInput1, "Right in"),
            modulated(PortId::ParamMod1, "Drive"),
            modulated(PortId::ParamMod2, "Bias"),
            modulated(PortId::ParamMod3, "Tone"),
            modulated(PortId::ParamMod4, "Mix"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("shape", "Shape", &["Soft", "Hard", "Fold", "Rectify"], 0),
            ParamSpec::float("drive", "Drive", 0.0, 1.0, 0.4).modulated_by(PortId::ParamMod1),
            ParamSpec::float("bias", "Bias", -1.0, 1.0, 0.0).modulated_by(PortId::ParamMod2),
            ParamSpec::float("tone", "Tone", 200.0, 20_000.0, 20_000.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 1.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 1.0).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        levels();
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let side = || Side {
            rate: Halfband::new(),
            before: [0.0; 2],
            dc: [0.0; 2],
            tone: 0.0,
            dry: [0.0; LATENCY],
        };
        Shaper {
            shape: Shape::Soft,
            drive: lane(DRIVE),
            bias: lane(BIAS),
            tone: lane(TONE),
            mix: lane(MIX),
            gain: lane(GAIN),
            curves: [Curve::new(ctx), Curve::new(ctx)],
            playing: 0,
            fading: 0,
            fade_frames: (0.008 * ctx.sample_rate) as usize,
            started: false,
            sides: [side(), side()],
            tone_coef: vec![1.0; ctx.block_size],
            tone_held: None,
            mean_coef: kit::one_pole(20.0, 2.0 * ctx.sample_rate),
            dc_keep: 1.0 - kit::one_pole(10.0, ctx.sample_rate),
            sample_rate: ctx.sample_rate,
            input: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            SHAPE => self.shape = SHAPES[(value as usize).min(SHAPES.len() - 1)],
            DRIVE => self.drive.set(value),
            BIAS => self.bias.set(value),
            TONE => self.tone.set(value),
            MIX => self.mix.set(value),
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let (Some(left), Some(right)) = (left, right) else {
            return;
        };
        if frames == 0 {
            return;
        }
        let drive = self.drive.fill(inputs, frames);
        let bias = self.bias.fill(inputs, frames);
        let mix = self.mix.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let tone = self.tone.fill(inputs, frames);

        // A change of the curve waits for the one before it.
        let first = !self.started;
        if first {
            self.started = true;
            self.curves[self.playing].start(self.shape);
        } else if self.fading == 0 && self.curves[self.playing].shape != self.shape {
            self.playing ^= 1;
            self.curves[self.playing].start(self.shape);
            self.fading = self.fade_frames;
        }
        let new = self.fading == self.fade_frames;
        let held = steady(drive).zip(steady(bias));
        self.curves[self.playing].settings(drive, bias, held, first || new);
        if self.fading > 0 {
            self.curves[self.playing ^ 1].settings(drive, bias, held, false);
        }
        let still = steady(tone);
        match still {
            Some(hz) if still != self.tone_held => {
                self.tone_coef.fill(tone_coef(hz, self.sample_rate));
            }
            Some(_) => {}
            None => {
                for (c, hz) in self.tone_coef.iter_mut().zip(tone) {
                    *c = tone_coef(*hz, self.sample_rate);
                }
            }
        }
        self.tone_held = still;

        let stereo = kit::connected(inputs, PortId::AudioInput1);
        let fading = self.fading;
        for (channel, out) in [&mut *left, &mut *right].into_iter().enumerate() {
            if channel == 1 && !stereo {
                break;
            }
            let port = [PortId::AudioInput0, PortId::AudioInput1][channel];
            let input = &mut self.input[..frames];
            kit::mix_input(inputs, port, input);
            for x in input.iter_mut() {
                *x = kit::sound(*x);
            }
            let out = &mut out[..frames];
            let side = &mut self.sides[channel];
            let mut left_to_fade = fading;
            let mut at = 0;
            while at < frames {
                let mut n = CHUNK.min(frames - at);
                if left_to_fade > 0 {
                    n = n.min(left_to_fade);
                }
                let x = &input[at..at + n];
                let (mut even, mut odd) = ([0.0; CHUNK], [0.0; CHUNK]);
                side.rate.up(x, &mut even[..n], &mut odd[..n]);
                let (mut wet0, mut wet1) = ([0.0; CHUNK], [0.0; CHUNK]);
                let halves = [&even[..n], &odd[..n]];
                let step = 1.0 / self.fade_frames.max(1) as f32;
                let old = left_to_fade as f32 * step;
                let playing = if left_to_fade > 0 {
                    let wet = [&mut wet0[..n], &mut wet1[..n]];
                    let curve = &mut self.curves[self.playing ^ 1];
                    curve.run(channel, at, halves, wet, (old, -step), self.mean_coef);
                    (1.0 - old, step)
                } else {
                    (1.0, 0.0)
                };
                let wet = [&mut wet0[..n], &mut wet1[..n]];
                self.curves[self.playing].run(channel, at, halves, wet, playing, self.mean_coef);
                left_to_fade -= n.min(left_to_fade);
                // Down again, behind the two frames before it.
                let mut wet = [0.0; CHUNK + 2];
                wet[..2].copy_from_slice(&side.before);
                side.rate.down(&wet0[..n], &wet1[..n], &mut wet[2..n + 2]);
                side.before = [wet[n], wet[n + 1]];
                // The averages of the curve dull the treble (1.1 dB at 15 kHz):
                // three taps that lift it by as much.
                const LIFT: f32 = 0.049;
                let mut flat = [0.0; CHUNK];
                for i in 0..n {
                    flat[i] = wet[i + 1] + LIFT * (2.0 * wet[i + 1] - wet[i] - wet[i + 2]);
                }
                let mut dry = [0.0; CHUNK + LATENCY];
                dry[..LATENCY].copy_from_slice(&side.dry);
                dry[LATENCY..LATENCY + n].copy_from_slice(x);
                side.dry.copy_from_slice(&dry[n..n + LATENCY]);
                let coef = &self.tone_coef[at..at + n];
                let (mix, gain) = (&mix[at..at + n], &gain[at..at + n]);
                let (mut low, [mut before, mut high]) = (side.tone, side.dc);
                let out = &mut out[at..at + n];
                for i in 0..n {
                    // (The tiny number keeps the tail out of the denormals.)
                    high = (flat[i] - before + 1e-20) + self.dc_keep * high;
                    before = flat[i];
                    low = (1.0 - coef[i]) * low + coef[i] * high;
                    out[i] = gain[i] * (dry[i] + mix[i] * (low - dry[i]));
                }
                (side.tone, side.dc) = (low, [before, high]);
                at += n;
            }
            kit::flush(std::slice::from_mut(&mut side.tone));
        }
        self.fading = fading.saturating_sub(frames);
        for curve in &mut self.curves {
            kit::flush(&mut curve.mean);
        }
        if !stereo {
            right[..frames].copy_from_slice(&left[..frames]);
        }
    }

    fn reset(&mut self) {
        self.started = false;
        self.fading = 0;
        self.tone_held = None;
        for side in &mut self.sides {
            side.rate.reset();
            side.before = [0.0; 2];
            side.dc = [0.0; 2];
            side.tone = 0.0;
            side.dry = [0.0; LATENCY];
        }
        for lane in [
            &mut self.drive,
            &mut self.bias,
            &mut self.tone,
            &mut self.mix,
            &mut self.gain,
        ] {
            lane.snap();
        }
    }

    fn bypass(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        pass_stereo(inputs, outputs, frames);
    }
}

/// What the tests of the modules built on these curves measure with.
#[cfg(test)]
pub(super) mod probe {
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules;
    use crate::traits::{Inputs, Outputs, PortId};

    pub const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;

    /// A sound to play through a module, and how it is set.
    pub struct Take<'a> {
        pub module: &'a str,
        pub rate: f32,
        pub set: &'a [(&'a str, f32)],
        /// Later settings, by the frame (the start of its block).
        pub turn: &'a [(usize, &'a str, f32)],
        pub inputs: &'a [(PortId, &'a [f32])],
    }

    impl Take<'_> {
        /// The left and the right output.
        pub fn play(&self) -> [Vec<f32>; 2] {
            let mut node = modules::build(self.module, self.rate, BLOCK)
                .or_else(|| modules::build_insert(self.module, self.rate, BLOCK))
                .expect("a module");
            let spec = modules::spec_of(self.module)
                .or_else(|| modules::insert_spec_of(self.module))
                .expect("a module");
            let index = |key: &str| spec.param_index(key).expect("a parameter");
            for (key, value) in self.set {
                let module = node.as_module().expect("a module");
                module.set_param(index(key), *value);
            }
            node.prepare();
            let total = self.inputs[0].1.len();
            let mut out = [vec![0.0; total], vec![0.0; total]];
            for from in (0..total).step_by(BLOCK) {
                let to = (from + BLOCK).min(total);
                for (_, key, value) in self.turn.iter().filter(|t| (from..to).contains(&t.0)) {
                    let module = node.as_module().expect("a module");
                    module.set_param(index(key), *value);
                }
                let [left, right] = &mut out;
                let (left, right) = (&mut left[from..to], &mut right[from..to]);
                if let Some(effect) = node.as_stereo_effect() {
                    for (port, sound) in self.inputs {
                        let side = match port {
                            PortId::AudioInput0 => &mut *left,
                            _ => &mut *right,
                        };
                        side.copy_from_slice(&sound[from..to]);
                    }
                    effect.process_stereo(left, right);
                    continue;
                }
                let sources: Vec<_> = self
                    .inputs
                    .iter()
                    .map(|(port, buffer)| {
                        let source = ModulationSource {
                            buffer: &buffer[from..to],
                            amount: 1.0,
                            mod_type: ModulationType::Additive,
                            transformation: ModulationTransformation::None,
                        };
                        (*port, [source])
                    })
                    .collect();
                let mut inputs = Inputs::new();
                for (port, source) in &sources {
                    inputs.insert(*port, source);
                }
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, left);
                outputs.insert(PortId::AudioOutput1, right);
                node.process(&inputs, &mut outputs, to - from);
            }
            out
        }
    }

    /// `x` through a module at 48 kHz.
    pub fn through(module: &str, set: &[(&str, f32)], x: &[f32]) -> Vec<f32> {
        let take = Take {
            module,
            rate: RATE,
            set,
            turn: &[],
            inputs: &[(PortId::AudioInput0, x)],
        };
        let [left, _] = take.play();
        left
    }

    /// A sine whose RMS is `level`; `turn` is its frequency over the rate.
    pub fn sine(turn: f64, level: f32, frames: usize) -> Vec<f32> {
        let peak = level as f64 * std::f64::consts::SQRT_2;
        (0..frames)
            .map(|i| (peak * (std::f64::consts::TAU * turn * i as f64).sin()) as f32)
            .collect()
    }

    /// A saw without aliases whose RMS is `level`.
    pub fn saw(turn: f64, level: f32, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames];
        for k in 1..=(0.45 / turn) as usize {
            for (o, x) in out.iter_mut().zip(sine(turn * k as f64, 1.0, frames)) {
                *o += x / k as f32;
            }
        }
        let scale = level / rms(&out);
        out.iter().map(|x| x * scale).collect()
    }

    pub fn rms(x: &[f32]) -> f32 {
        let power = x.iter().map(|x| *x as f64 * *x as f64).sum::<f64>();
        (power / x.len() as f64).sqrt() as f32
    }

    pub fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    pub fn db(ratio: f32) -> f32 {
        20.0 * ratio.max(1e-12).log10()
    }

    /// One line of the spectrum of `x`, through a Hann window: cosine and sine part,
    /// as large as the sine's peak.
    fn line(x: &[f32], turn: f64) -> (f64, f64) {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let (s, c) = (std::f64::consts::TAU * turn * i as f64).sin_cos();
            re += w * *v as f64 * c;
            im += w * *v as f64 * s;
        }
        let scale = 2.0 / x.len() as f64;
        (re * scale, im * scale)
    }

    /// The RMS of the sine at `turn` in `x`.
    pub fn level_at(x: &[f32], turn: f64) -> f32 {
        let (re, im) = line(x, turn);
        ((re * re + im * im) / 2.0).sqrt() as f32
    }

    /// How many cents above `turn` the sine near it in `x` is: by how much its phase
    /// runs ahead from one half of `x` to the other.
    pub fn cents(x: &[f32], turn: f64) -> f64 {
        let half = x.len() / 2;
        let phase = |x: &[f32]| {
            let (re, im) = line(x, turn);
            re.atan2(im) / std::f64::consts::TAU
        };
        let ahead = phase(&x[half..]) - phase(&x[..half]) - turn * half as f64;
        let ahead = ahead - ahead.round();
        1200.0 * (1.0 + ahead / (turn * half as f64)).log2()
    }

    /// What of a sine near `hz` comes back at frequencies that are not its harmonics,
    /// against those that are, in dB. The sine fits the measured stretch exactly, so
    /// whatever its harmonics do not account for is alias.
    pub fn alias(module: &str, set: &[(&str, f32)], hz: f32) -> f32 {
        const FRAMES: usize = 1 << 13;
        let cycles = (hz / RATE * FRAMES as f32) as usize | 1;
        let turn = cycles as f64 / FRAMES as f64;
        let y = through(module, set, &sine(turn, 0.3, 4 * FRAMES));
        let y = &y[3 * FRAMES..];
        let bin = |k: usize| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, v) in y.iter().enumerate() {
                let (s, c) =
                    (std::f64::consts::TAU * ((k * i) % FRAMES) as f64 / FRAMES as f64).sin_cos();
                re += *v as f64 * c;
                im += *v as f64 * s;
            }
            2.0 * (re * re + im * im) / FRAMES as f64
        };
        let harmonics = (1..)
            .map(|k| k * cycles)
            .take_while(|k| *k < FRAMES / 2)
            .map(bin)
            .sum::<f64>();
        let mean = y.iter().map(|v| *v as f64).sum::<f64>() / FRAMES as f64;
        let all = y.iter().map(|v| (*v as f64 - mean).powi(2)).sum::<f64>();
        db(((all - harmonics).max(0.0) / harmonics).sqrt() as f32)
    }

    /// The sharpest corner in `x`: its fourth difference, which leaves next to
    /// nothing of a tone in the bass and all of a click.
    pub fn corner(x: &[f32]) -> f32 {
        let fourth = |w: &[f32]| w[0] - 4.0 * w[1] + 6.0 * w[2] - 4.0 * w[3] + w[4];
        x.windows(5).fold(0.0, |m, w| m.max(fourth(w).abs()))
    }
}

#[cfg(test)]
mod tests {
    use super::probe::*;
    use super::*;

    const SHAPE_NAMES: [&str; 4] = ["Soft", "Hard", "Fold", "Rectify"];

    #[test]
    fn the_curves_are_the_mean_between_their_two_points() {
        type Pair = (fn(f32, f32) -> f32, fn(f64) -> f64);
        let curves: [Pair; 4] = [
            (soft, |x| x / (1.0 + x * x).sqrt()),
            (hard, |x| x.clamp(-1.0, 1.0)),
            (magnitude, f64::abs),
            (folded, f64::sin),
        ];
        let points = [
            -7.3, -1.2, -1.0, -0.3, -1e-4, 0.0, 1e-4, 0.3, 0.999, 1.0, 1.8, 6.0,
        ];
        for (which, (fast, curve)) in curves.iter().enumerate() {
            for a in points {
                for b in points {
                    const STEPS: usize = 4_000;
                    let step = (b - a) / STEPS as f64;
                    let mean = (0..STEPS)
                        .map(|i| curve(a + (i as f64 + 0.5) * step))
                        .sum::<f64>()
                        / STEPS as f64;
                    let got = fast(a as f32, b as f32) as f64;
                    assert!((got - mean).abs() < 2e-5, "{which} {a} {b}: {got} {mean}");
                }
            }
        }
    }

    #[test]
    fn the_level_stays_whatever_the_curve_the_drive_and_the_bias() {
        let notes = [
            sine(220.0 / RATE as f64, 0.3, 9_600),
            saw(110.0 / RATE as f64, 0.3, 9_600),
        ];
        for shape in 0..4 {
            for drive in [0.0, 0.3, 0.6, 1.0] {
                for bias in [-0.6, 0.0, 1.0] {
                    for x in &notes {
                        let set = [("shape", shape as f32), ("drive", drive), ("bias", bias)];
                        let y = through("shaper", &set, x);
                        let level = db(rms(&y[2_400..]) / 0.3);
                        let name = SHAPE_NAMES[shape];
                        assert!(level.abs() < 2.5, "{name} {drive} {bias}: {level} dB");
                        assert!(peak(&y) < 1.6, "{name} {drive} {bias}: {}", peak(&y));
                    }
                }
            }
        }
    }

    #[test]
    fn aliases_stay_under_the_harmonics() {
        for (shape, drive, hz, most) in [
            (0, 0.4, 1_244.0, -100.0),
            (0, 0.4, 3_002.0, -68.0),
            (0, 1.0, 1_244.0, -36.0),
            (1, 0.4, 1_244.0, -62.0),
            (2, 0.7, 1_244.0, -100.0),
            (2, 0.7, 3_002.0, -80.0),
            (3, 0.4, 1_244.0, -54.0),
        ] {
            let got = alias("shaper", &[("shape", shape as f32), ("drive", drive)], hz);
            assert!(
                got < most,
                "{} {drive} {hz} Hz: {got} dB",
                SHAPE_NAMES[shape]
            );
        }
    }

    #[test]
    fn a_drive_of_nothing_is_a_straight_wire() {
        for hz in [50.0, 1_000.0, 10_000.0, 15_000.0] {
            let turn = (hz / RATE) as f64;
            let y = through("shaper", &[("drive", 0.0)], &sine(turn, 0.01, 19_200));
            let level = db(level_at(&y[9_600..], turn) / 0.01);
            assert!(level.abs() < 0.4, "{hz} Hz: {level} dB");
        }
    }

    #[test]
    fn bias_brings_the_even_harmonics_and_the_rectifier_the_octave() {
        let turn = 220.0 / RATE as f64;
        let harmonic = |set: &[(&str, f32)], k: f64| {
            let y = through("shaper", set, &sine(turn, 0.3, 28_800));
            db(level_at(&y[9_600..], k * turn) / 0.3)
        };
        for shape in [0.0, 1.0, 2.0] {
            let straight = harmonic(&[("shape", shape), ("drive", 0.5)], 2.0);
            let biased = harmonic(&[("shape", shape), ("drive", 0.5), ("bias", 0.5)], 2.0);
            assert!(straight < -80.0, "{shape}: {straight} dB without bias");
            assert!(biased > -25.0, "{shape}: {biased} dB with bias");
        }
        let octave = harmonic(&[("shape", 3.0)], 2.0);
        let note = harmonic(&[("shape", 3.0)], 1.0);
        assert!(octave > -3.0 && note < -60.0, "{octave} {note}");
        assert!(harmonic(&[("shape", 3.0), ("bias", 1.0)], 1.0) > -6.0);
    }

    /// A bias swept by an oscillator is a change of tone. The offset it makes on its
    /// way through the curve must not reach the speaker.
    #[test]
    fn a_moving_bias_makes_no_sound_of_its_own() {
        let quiet = vec![0.0; 24_000];
        let slow = sine(4.0 / RATE as f64, 0.5, quiet.len());
        for shape in 0..4 {
            let take = Take {
                module: "shaper",
                rate: RATE,
                set: &[("shape", shape as f32), ("drive", 0.7)],
                turn: &[],
                inputs: &[(PortId::AudioInput0, &quiet), (PortId::ParamMod2, &slow)],
            };
            let [y, _] = take.play();
            assert!(peak(&y) < 2e-2, "{}: {}", SHAPE_NAMES[shape], peak(&y));
        }
    }

    #[test]
    fn the_dry_sound_is_the_input_a_little_later() {
        let x = saw(330.0 / RATE as f64, 0.3, 4_800);
        let y = through("shaper", &[("mix", 0.0)], &x);
        for (i, (y, x)) in y[LATENCY..].iter().zip(&x).enumerate() {
            assert!((y - x).abs() < 1e-6, "{i}: {y} {x}");
        }
        // The driven sound comes at the same time: they add up without a hole.
        let turn = 6_000.0 / RATE as f64;
        let x = sine(turn, 0.02, 9_600);
        let both = through("shaper", &[("drive", 0.0), ("mix", 0.5)], &x);
        let level = db(level_at(&both[4_800..], turn) / 0.02);
        assert!(level.abs() < 0.3, "{level} dB");
    }

    #[test]
    fn turning_anything_makes_no_click() {
        let x = sine(110.0 / RATE as f64, 0.3, 19_200);
        for (key, value) in [
            ("shape", 1.0),
            ("shape", 3.0),
            ("drive", 0.9),
            ("bias", 0.8),
        ] {
            let play = |set: &[(&str, f32)], turn: &[(usize, &str, f32)]| {
                let take = Take {
                    module: "shaper",
                    rate: RATE,
                    set,
                    turn,
                    inputs: &[(PortId::AudioInput0, &x)],
                };
                let [y, _] = take.play();
                y
            };
            let turned = corner(&play(&[], &[(9_600, key, value)])[8_000..12_000]);
            // As sharp as the sound is by itself then. (The small number: where a
            // smoothed setting sets off, its slope jumps.)
            let after = corner(&play(&[(key, value)], &[])[8_000..12_000]);
            assert!(
                turned < 1.5 * after + 5e-3,
                "{key} {value}: {turned} {after}"
            );
        }
    }
}
