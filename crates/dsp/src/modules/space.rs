//! A reverb: rooms, plates, halls and spaces no building has.
//!
//! The sound first runs through a diffuser: four steps of eight delays, each
//! followed by a mixing matrix, that turn one click into 4096 echoes within the
//! time of the first reflections. It only feeds forward, so it adds no ring of
//! its own. Then it circulates in the tank: sixteen delay lines whose outputs a
//! Hadamard matrix mixes back into all of them (a feedback delay network, after
//! Jot). The matrix keeps the energy exactly, so what dies, dies in the filters
//! at the ends of the lines, and they are designed from decay times: each line
//! loses the share its length asks for at every frequency.
//!
//! A tank of fixed delays has fixed resonances, which a drum hit leaves ringing.
//! Every line's length therefore wanders by a fraction of a millisecond at a
//! speed of its own: the resonances smear into each other and the tail is as
//! smooth as decaying noise, while the pitch of a held note moves by a few cents
//! in all directions at once, which is no wobble.

use std::f32::consts::SQRT_2;

use cubed_simd::f32x4;

use super::kit::{self, sin_cycle, time_coef};
use super::lines::{self, frac, Ring, CHUNK, COUNT};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const STYLE: usize = 1;
const SIZE: usize = 2;
const DECAY: usize = 3;
const PREDELAY: usize = 4;
const LOW_DECAY: usize = 5;
const HIGH_DECAY: usize = 6;
const LOW_CUT: usize = 7;
const HIGH_CUT: usize = 8;
const EARLY: usize = 9;
const MOD_DEPTH: usize = 10;
const MOD_RATE: usize = 11;
const WIDTH: usize = 12;
const SHIMMER: usize = 13;
const FREEZE: usize = 14;
const MIX: usize = 15;
const PARAMS: usize = 16;

/// The delay lines of the tank.
const LINES: usize = 16;
/// The channels of the diffuser, and its steps.
const CHANNELS: usize = 8;
const STEPS: usize = 4;

type Rows<const N: usize> = [[f32; CHUNK]; N];

/// What makes a style: how long each step of the diffuser spreads the sound, and
/// the shortest and longest line of the tank, in ms.
#[derive(Clone, Copy)]
struct Style {
    diffusion: [f32; STEPS],
    shortest: f32,
    longest: f32,
}

/// Room, Chamber, Plate, Hall, Vast. The lines are longer than the walls of a
/// small room are apart: the more delay in the tank, the denser its resonances,
/// and the diffuser already tells how near the walls are.
const STYLES: [Style; 5] = [
    Style {
        diffusion: [2.6, 4.6, 7.9, 13.0],
        shortest: 21.0,
        longest: 67.0,
    },
    Style {
        diffusion: [3.7, 6.7, 12.0, 19.0],
        shortest: 23.0,
        longest: 73.0,
    },
    Style {
        diffusion: [1.7, 4.3, 9.1, 17.0],
        shortest: 23.0,
        longest: 79.0,
    },
    Style {
        diffusion: [7.9, 13.0, 23.0, 37.0],
        shortest: 31.0,
        longest: 107.0,
    },
    Style {
        diffusion: [17.0, 31.0, 53.0, 89.0],
        shortest: 41.0,
        longest: 131.0,
    },
];
const SMALLEST: f32 = 0.5;
const LARGEST: f32 = 1.5;
const MAX_PREDELAY_MS: f32 = 250.0;
const MAX_DEPTH_MS: f32 = 1.0;

/// Where each line is on its way at the start: the golden ratio spreads any number
/// of phases evenly.
fn phases() -> [f32; LINES] {
    std::array::from_fn(|k| frac(k as f32 * 0.618_034))
}

/// The tank's lines follow the size by less than the diffuser does, for the
/// density of their resonances.
fn line_scale(size: f32) -> f32 {
    size.powf(0.6)
}

/// All the delays, in samples.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    /// The first step's include the predelay.
    steps: [[usize; CHANNELS]; STEPS],
    lines: [usize; LINES],
}

impl Shape {
    fn new(style: usize, size: f32, predelay_ms: f32, rate: f32) -> Shape {
        let style = &STYLES[style.min(STYLES.len() - 1)];
        let per_ms = rate * 0.001;
        let mut rng = kit::Rng::new(SEED);
        // Every step's delays are spread evenly over its time, each anywhere in
        // its share of it.
        let steps = std::array::from_fn(|s| {
            let longest = style.diffusion[s] * size * per_ms;
            let before = if s == 0 { predelay_ms * per_ms } else { 0.0 };
            std::array::from_fn(|c| {
                let at = (c as f32 + rng.unit()) / CHANNELS as f32;
                (before + at * longest) as usize
            })
        });
        // The lines are spread evenly in ratio; lines next to each other in the
        // matrix are far apart in length.
        let ratio = style.longest / style.shortest;
        let unit = style.shortest * line_scale(size) * per_ms;
        let lines = std::array::from_fn(|k| {
            let at = (k * 7 % LINES) as f32 + 0.6 * rng.unit();
            (unit * ratio.powf(at / LINES as f32)) as usize
        });
        Shape { steps, lines }
    }
}

/// Picks the delays within their shares and the signs of the diffuser. Any seed
/// works; of eighty this one had the smoothest tails and the evenest colour.
const SEED: u64 = 43;

/// How fast the tank loses sound, in halvings of the amplitude a sample: in the
/// middle, and how much more the shelves take below and above.
#[derive(Clone, Copy, PartialEq)]
struct Loss {
    mid: f32,
    low: f32,
    high: f32,
}

/// The corners of the two shelves.
const LOW_HZ: f32 = 250.0;
const HIGH_HZ: f32 = 4000.0;

impl Loss {
    /// `decay` seconds for 60 dB at 1 kHz, `low` and `high` times that at 125 Hz
    /// and at 8 kHz, where `spent` halvings a sample are lost anyway.
    fn new(decay: f32, low: f32, high: f32, spent: f32, rate: f32) -> Loss {
        // 60 dB are log2(1000) halvings.
        let unit = 1000.0_f32.log2() / (decay * rate);
        // The shelves are gentle, and each reaches into the frequency the other
        // two are asked for: with the share of its decibels each has at the three
        // frequencies, the three losses are three linear equations.
        let row = |f: f32, want: f32| {
            let near = 1.0 / (1.0 + (f / LOW_HZ).powi(2));
            let far = 1.0 / (1.0 + (HIGH_HZ / f).powi(2));
            [near, far, want]
        };
        let (a, b, c) = (
            row(125.0, 1.0 / low),
            row(1000.0, 1.0),
            row(8000.0, 1.0 / high - spent / unit),
        );
        let (a, c): ([f32; 3], [f32; 3]) = (
            std::array::from_fn(|i| a[i] - b[i]),
            std::array::from_fn(|i| c[i] - b[i]),
        );
        let det = a[0] * c[1] - a[1] * c[0];
        let l = (a[2] * c[1] - a[1] * c[2]) / det;
        let h = (a[0] * c[2] - a[2] * c[0]) / det;
        // Something is lost at every frequency, whatever is asked for.
        let m = (b[2] - l * b[0] - h * b[1]).max(0.05);
        Loss {
            mid: unit * m,
            low: unit * l.max(-0.95 * m),
            high: unit * h.max(-0.3 * m),
        }
    }

    /// Part of the way to `other`; all of it if it is near.
    fn towards(self, other: Loss, part: f32) -> Loss {
        let step = |a: f32, b: f32| {
            let next = a + part * (b - a);
            if (b - next).abs() < 1e-3 * other.mid {
                b
            } else {
                next
            }
        };
        Loss {
            mid: step(self.mid, other.mid),
            low: step(self.low, other.low),
            high: step(self.high, other.high),
        }
    }
}

/// What reading between samples loses at `f` (of the sample rate) while the delay
/// wanders, in halvings.
fn between_samples(f: f32) -> f32 {
    const PLACES: usize = 16;
    let power = |t: f32| {
        // The weights of the samples around, as in `Ring::glide`.
        let (t2, t3) = (t * t, t * t * t);
        let weights = [
            -0.5 * t + t2 - 0.5 * t3,
            1.0 - 2.5 * t2 + 1.5 * t3,
            0.5 * t + 2.0 * t2 - 1.5 * t3,
            -0.5 * t2 + 0.5 * t3,
        ];
        let sum = |at: fn(f32) -> f32| {
            let of = |(i, w): (usize, &f32)| w * at(std::f32::consts::TAU * f * i as f32);
            weights.iter().enumerate().map(of).sum::<f32>()
        };
        sum(f32::cos).powi(2) + sum(f32::sin).powi(2)
    };
    let mean = (0..PLACES)
        .map(|i| power((i as f32 + 0.5) / PLACES as f32))
        .sum::<f32>()
        / PLACES as f32;
    -0.5 * mean.log2()
}

/// The tank's absorption, a second-order filter a line: the loss of its length
/// with a low and a high shelf.
#[derive(Clone, Copy)]
struct Absorb {
    b: [[f32; LINES]; 3],
    a: [[f32; LINES]; 2],
}

impl Absorb {
    fn new(loss: Loss, lines: &[f32; LINES], corners: [f32; 2]) -> Absorb {
        let mut absorb = Absorb {
            b: [[0.0; LINES]; 3],
            a: [[0.0; LINES]; 2],
        };
        let [low, high] = corners;
        for k in 0..LINES {
            let d = lines[k];
            let mid = kit::exp2(-loss.mid * d);
            // First-order shelves with half their decibels at the corner: with
            // the square root of the gain in the corner's place, that holds for
            // any gain, so lines of any length agree.
            let root = kit::exp2(-0.5 * loss.low * d);
            let n = 1.0 / (1.0 + low / root);
            let l = [
                (1.0 + low * root) * n,
                (low * root - 1.0) * n,
                (low / root - 1.0) * n,
            ];
            let root = kit::exp2(-0.5 * loss.high * d);
            let n = 1.0 / (1.0 + high * root);
            let h = [
                (root + high) * root * n,
                (high - root) * root * n,
                (high * root - 1.0) * n,
            ];
            absorb.b[0][k] = mid * l[0] * h[0];
            absorb.b[1][k] = mid * (l[0] * h[1] + l[1] * h[0]);
            absorb.b[2][k] = mid * l[1] * h[1];
            absorb.a[0][k] = l[2] + h[2];
            absorb.a[1][k] = l[2] * h[2];
        }
        absorb
    }
}

/// The input's low and high cut, both sides at once.
#[derive(Clone, Copy)]
struct Cut {
    /// Low cut: a second-order Butterworth high-pass (a trapezoidal state
    /// variable filter).
    g: f32,
    a1: f32,
    /// High cut: one pole.
    h: f32,
    state: [[f32; 2]; 3],
}

impl Cut {
    fn set(&mut self, low_hz: f32, high_hz: f32, rate: f32) {
        let tan = |hz: f32| (std::f32::consts::PI * hz.min(0.47 * rate) / rate).tan();
        self.g = tan(low_hz);
        self.a1 = 1.0 / (1.0 + self.g * (self.g + SQRT_2));
        let h = tan(high_hz);
        self.h = h / (1.0 + h);
    }

    #[inline(always)]
    fn run(&mut self, left: &mut [f32], right: &mut [f32]) {
        // Both sides as lanes; the other two stay silent.
        let both = |x: [f32; 2]| f32x4::from_array([x[0], x[1], 0.0, 0.0]);
        let [mut s1, mut s2, mut s3] = self.state.map(both);
        let v = f32x4::splat;
        let (g, gk, a1, h) = (v(self.g), v(self.g + SQRT_2), v(self.a1), v(self.h));
        for (l, r) in left.iter_mut().zip(right) {
            let x = f32x4::from_array([*l, *r, 0.0, 0.0]);
            let high = (x - gk * s1 - s2) * a1;
            let step = g * high;
            let band = s1 + step;
            s1 = band + step;
            let step = g * band;
            s2 += step + step;
            let step = (high - s3) * h;
            let y = s3 + step;
            s3 = y + step;
            [*l, *r, ..] = y.to_array();
        }
        self.state = [s1, s2, s3].map(|s| {
            let [l, r, ..] = s.to_array();
            [l, r]
        });
        kit::flush(self.state.as_flattened_mut());
    }
}

/// The filters of four lines as lanes: biquads in transposed direct form.
#[derive(Clone, Copy)]
struct Four {
    b0: f32x4,
    b1: f32x4,
    b2: f32x4,
    a1: f32x4,
    a2: f32x4,
}

impl Four {
    /// The filters of lines `k` to `k + 3`.
    #[inline(always)]
    fn of(absorb: &Absorb, k: usize) -> Four {
        let load = f32x4::from_slice;
        Four {
            b0: load(&absorb.b[0][k..k + 4]),
            b1: load(&absorb.b[1][k..k + 4]),
            b2: load(&absorb.b[2][k..k + 4]),
            a1: load(&absorb.a[0][k..k + 4]),
            a2: load(&absorb.a[1][k..k + 4]),
        }
    }

    /// `part` of the way from these coefficients to others.
    #[inline(always)]
    fn towards(&self, to: &Four, part: f32) -> Four {
        let part = f32x4::splat(part);
        Four {
            b0: (to.b0 - self.b0) * part,
            b1: (to.b1 - self.b1) * part,
            b2: (to.b2 - self.b2) * part,
            a1: (to.a1 - self.a1) * part,
            a2: (to.a2 - self.a2) * part,
        }
    }

    #[inline(always)]
    fn advance(&mut self, step: &Four, frames: f32) {
        let frames = f32x4::splat(frames);
        self.b0 += step.b0 * frames;
        self.b1 += step.b1 * frames;
        self.b2 += step.b2 * frames;
        self.a1 += step.a1 * frames;
        self.a2 += step.a2 * frames;
    }

    #[inline(always)]
    fn next(&self, x: f32x4, s1: &mut f32x4, s2: &mut f32x4) -> f32x4 {
        let y = self.b0 * x + *s1;
        *s1 = self.b1 * x - self.a1 * y + *s2;
        *s2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// The smoothed numbers: a chunk goes from one value to the next in a line.
const DRY: usize = 0;
const WET: usize = 1;
const NEAR: usize = 2;
const SIDE: usize = 3;
const SEND: usize = 4;
const RISE: usize = 5;
/// How frozen the tank is, 0 to 1.
const HOLD: usize = 6;
/// The modulation's depth, in samples.
const DEPTH: usize = 7;
const SMOOTHED: usize = 8;

pub struct Space {
    /// What is louder in the input is an accident. Not a setting: it stays when the rest is reset.
    loudest: f32,
    rate: f32,
    settings: [f32; PARAMS],
    /// The settings changed since the network last looked.
    changed: bool,
    /// The settings before the first frame are there at once.
    started: bool,
    /// Where in the chunk the next frame is.
    pos: usize,

    cut: Cut,
    before: [Ring; 2],
    steps: Vec<Ring>,
    signs: [[f32; CHANNELS]; STEPS],
    lines: Vec<Ring>,

    shape: Shape,
    /// The shape the network is changing to: every delay is faded over from the
    /// old length to the new, so that nothing bends or clicks.
    next: Option<Shape>,
    fade: f32,
    fade_step: f32,

    corners: [f32; 2],
    loss: Loss,
    loss_target: Loss,
    /// The filters at the end of the chunk and at its start, and whether they differ.
    absorb: Absorb,
    absorb_from: Absorb,
    turning: bool,
    state: [[f32; LINES]; 2],

    target: [f32; SMOOTHED],
    from: [f32; SMOOTHED],
    to: [f32; SMOOTHED],
    smooth: f32,

    phase: [f32; LINES],
    wander: [f32; LINES],
    offset_from: [f32; LINES],
    offset_to: [f32; LINES],

    shimmer: Shimmer,

    /// How long nothing was heard, in frames.
    silence: usize,
}

/// An octave up, from two heads a side that read the sound at twice the speed
/// and take turns. The heads always land on whole samples, so nothing is
/// interpolated.
struct Shimmer {
    rings: [Ring; 2],
    /// The length of a head's pass, in frames: a multiple of two chunks.
    length: [usize; 2],
    /// Where in its pass the first head is when the chunk begins.
    at: [usize; 2],
    cut: [f32x4; 6],
    coef: [f32; 2],
    out: [[f32; CHUNK]; 2],
    used: bool,
}

impl EffectModule for Space {
    const SPEC: NodeSpec = NodeSpec::module(
        "space",
        "Space reverb",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration(
                "style",
                "Style",
                &["Room", "Chamber", "Plate", "Hall", "Vast"],
                3,
            ),
            ParamSpec::float("size", "Size", SMALLEST as f64, LARGEST as f64, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("decay", "Decay", 0.1, 30.0, 2.2)
                .unit("s")
                .log(),
            ParamSpec::float("predelay", "Predelay", 0.0, MAX_PREDELAY_MS as f64, 10.0).unit("ms"),
            ParamSpec::float("low_decay", "Low decay", 0.3, 2.0, 1.1)
                .unit("x")
                .log(),
            ParamSpec::float("high_decay", "High decay", 0.1, 1.0, 0.4)
                .unit("x")
                .log(),
            ParamSpec::float("low_cut", "Low cut", 20.0, 600.0, 90.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("high_cut", "High cut", 1000.0, 20_000.0, 12_000.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("early", "Early sound", 0.0, 1.0, 0.5),
            ParamSpec::float("mod_depth", "Mod depth", 0.0, MAX_DEPTH_MS as f64, 0.3).unit("ms"),
            ParamSpec::float("mod_rate", "Mod rate", 0.05, 3.0, 1.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("width", "Width", 0.0, 1.0, 1.0),
            ParamSpec::float("shimmer", "Shimmer", 0.0, 1.0, 0.0),
            ParamSpec::boolean("freeze", "Freeze", false),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 0.2),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate;
        // Every ring has room for its longest delay of any style.
        let largest = STYLES.iter().enumerate();
        let largest: Vec<Shape> = largest
            .map(|(style, _)| Shape::new(style, LARGEST, MAX_PREDELAY_MS, rate))
            .collect();
        let most = |of: &dyn Fn(&Shape) -> usize| largest.iter().map(of).max().unwrap_or(0);
        let depth = (MAX_DEPTH_MS * 0.001 * rate) as usize + 1;
        let settings: [f32; PARAMS] = std::array::from_fn(|i| Self::SPEC.params[i].default as f32);
        let shape = Shape::new(3, 1.0, 0.0, rate);
        let loss = Loss::new(2.0, 1.0, 1.0, 0.0, rate);
        // (At 8 kHz the upper corner would be half the rate, where `tan` ends.)
        let tan = |hz: f32| (std::f32::consts::PI * hz.min(0.45 * rate) / rate).tan();
        let corners = [tan(LOW_HZ), tan(HIGH_HZ)];
        let mut rng = kit::Rng::new(SEED ^ 0x5160);
        let zero = [0.0; LINES];
        let absorb = Absorb::new(loss, &shape.lines.map(|d| d as f32), corners);
        Space {
            loudest: lines::LOUDEST,
            rate,
            settings,
            changed: true,
            started: false,
            pos: 0,
            cut: Cut {
                g: 0.0,
                a1: 1.0,
                h: 1.0,
                state: [[0.0; 2]; 3],
            },
            before: std::array::from_fn(|side| {
                let longest = |shape: &Shape| {
                    let channels = (side..CHANNELS).step_by(2);
                    channels.map(|c| shape.steps[0][c]).max().unwrap_or(0)
                };
                Ring::new(most(&longest))
            }),
            steps: (CHANNELS..STEPS * CHANNELS)
                .map(|i| Ring::new(most(&|shape| shape.steps[i / CHANNELS][i % CHANNELS])))
                .collect(),
            // With the gain that keeps the matrix's energy.
            signs: std::array::from_fn(|_| {
                std::array::from_fn(|_| (1.0_f32 / 8.0).sqrt().copysign(rng.bipolar()))
            }),
            lines: (0..LINES)
                .map(|k| Ring::new(most(&|shape| shape.lines[k]) + depth))
                .collect(),
            shape,
            next: None,
            fade: 0.0,
            fade_step: 1.0 / (0.04 * rate / CHUNK as f32).ceil(),
            corners,
            loss,
            loss_target: loss,
            absorb,
            absorb_from: absorb,
            turning: false,
            state: [zero; 2],
            target: [0.0; SMOOTHED],
            from: [0.0; SMOOTHED],
            to: [0.0; SMOOTHED],
            smooth: time_coef(0.015, rate / CHUNK as f32),
            phase: phases(),
            wander: std::array::from_fn(|k| 0.7 + 0.6 * frac(k as f32 * 0.754_877_7)),
            offset_from: zero,
            offset_to: zero,
            shimmer: Shimmer::new(rate),
            silence: 0,
        }
    }

    fn lift(&mut self) {
        self.loudest = lines::LOUDEST * kit::LIFT;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if let Some(setting) = self.settings.get_mut(index) {
            *setting = value;
            self.changed = true;
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut at = 0;
        while at < left.len() {
            if self.pos == 0 {
                self.control();
            }
            let n = (CHUNK - self.pos).min(left.len() - at);
            self.chunk(&mut left[at..at + n], &mut right[at..at + n]);
            self.pos = (self.pos + n) % CHUNK;
            at += n;
        }
    }

    /// It notices by itself when nothing rings any more, and then only its
    /// movement goes on.
    fn memory_samples(&self) -> Option<usize> {
        None
    }

    fn reset(&mut self) {
        for ring in self
            .before
            .iter_mut()
            .chain(&mut self.steps)
            .chain(&mut self.lines)
        {
            ring.clear();
        }
        self.shimmer.reset();
        self.cut.state = [[0.0; 2]; 3];
        self.state = [[0.0; LINES]; 2];
        self.next = None;
        self.fade = 0.0;
        self.pos = 0;
        self.phase = phases();
        self.offset_from = [0.0; LINES];
        self.offset_to = [0.0; LINES];
        self.started = false;
        self.changed = true;
        self.silence = 0;
    }
}

impl Space {
    /// What the settings ask for, looked at between two chunks.
    fn apply(&mut self) {
        let s = &self.settings;
        // A shape on its way in is let in first.
        if self.next.is_none() {
            let shape = Shape::new(s[STYLE] as usize, s[SIZE], s[PREDELAY], self.rate);
            if !self.started {
                self.shape = shape;
            } else if shape != self.shape && s[FREEZE] == 0.0 {
                // (Frozen it keeps its shape: every change would cost the sound that
                // is held some of its level.)
                self.next = Some(shape);
                self.fade = 0.0;
            }
            self.changed = false;
        }
        let shape = self.next.as_ref().unwrap_or(&self.shape);
        let spent = if s[MOD_DEPTH] > 0.0 {
            let mean = shape.lines.iter().sum::<usize>() as f32 / LINES as f32;
            between_samples(8000.0 / self.rate) / mean
        } else {
            0.0
        };
        self.loss_target = Loss::new(s[DECAY], s[LOW_DECAY], s[HIGH_DECAY], spent, self.rate);
        self.cut.set(s[LOW_CUT], s[HIGH_CUT], self.rate);

        // The power a pass through the tank keeps, and with it how much of a
        // steady sound piles up.
        let kept = |d: &usize| kit::exp2(-2.0 * self.loss_target.mid * *d as f32);
        let kept = shape.lines.iter().map(kept).sum::<f32>() / LINES as f32;
        let lost = 1.0 - kept;
        let turn = s[MIX] * std::f32::consts::FRAC_PI_2;
        let hold = s[FREEZE];
        self.target[DRY] = turn.cos();
        // Half way between an even level for drums, whose echo is as loud
        // whatever the decay, and one for held chords, which pile up: a longer
        // decay is louder, as it should be, but no other mix.
        let level = LEVEL * lost.sqrt().sqrt();
        self.target[WET] = if s[MIX] > 0.0 {
            level * turn.sin()
        } else {
            0.0
        };
        self.target[NEAR] = s[EARLY];
        self.target[SIDE] = s[WIDTH];
        self.target[SEND] = 1.0 - hold;
        self.target[RISE] = 1.2 * s[SHIMMER] * lost.sqrt();
        self.target[HOLD] = hold;
        self.target[DEPTH] = s[MOD_DEPTH] * 0.001 * self.rate * (1.0 - hold);
    }

    /// Moves everything that changes slowly on by a chunk.
    fn control(&mut self) {
        if self.changed {
            self.apply();
        }
        self.from = self.to;
        if !self.started {
            self.started = true;
            self.to = self.target;
            self.from = self.target;
            self.loss = self.loss_target;
            self.absorb = self.absorption();
        }
        for (to, target) in self.to.iter_mut().zip(self.target) {
            *to += self.smooth * (target - *to);
            if (target - *to).abs() < 1e-4 {
                *to = target;
            }
        }
        self.absorb_from = self.absorb;
        self.turning = self.next.is_some() || self.loss != self.loss_target;
        if self.next.is_some() {
            self.fade += self.fade_step;
            if self.fade > 1.0 + 0.5 * self.fade_step {
                if let Some(shape) = self.next.take() {
                    self.shape = shape;
                }
                self.fade = 0.0;
            }
        }
        if self.loss != self.loss_target {
            self.loss = self.loss.towards(self.loss_target, self.smooth);
        }
        if self.turning {
            self.absorb = self.absorption();
        }
        let turn = self.settings[MOD_RATE] * CHUNK as f32 / self.rate;
        self.offset_from = self.offset_to;
        for k in 0..LINES {
            self.phase[k] = frac(self.phase[k] + turn * self.wander[k]);
            self.offset_to[k] = self.to[DEPTH] * sin_cycle(self.phase[k]);
        }
        kit::flush(self.state.as_flattened_mut());
    }

    /// The filters for the losses and the lines as they are now: for lengths between
    /// the old and the new while one is faded over into the other.
    fn absorption(&self) -> Absorb {
        let lines = std::array::from_fn(|k| {
            let from = self.shape.lines[k] as f32;
            let to = self.next.as_ref().map_or(from, |next| next.lines[k] as f32);
            from + self.fade * (to - from)
        });
        Absorb::new(self.loss, &lines, self.corners)
    }

    /// A smoothed number at the next frame, and its step from frame to frame.
    #[inline(always)]
    fn ramp(&self, which: usize) -> (f32, f32) {
        let step = (self.to[which] - self.from[which]) * (1.0 / CHUNK as f32);
        (self.from[which] + step * self.pos as f32, step)
    }

    /// How far the change of shape is at the next frame, and its step a frame.
    #[inline(always)]
    fn fading(&self) -> (f32, f32) {
        let step = self.fade_step / CHUNK as f32;
        (self.fade - self.fade_step + step * self.pos as f32, step)
    }

    /// Whether the network has been silent for longer than any echo takes.
    fn asleep(&self) -> bool {
        self.silence as f32 > self.rate
    }

    /// Up to a chunk of frames, within the grid.
    fn chunk(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(CHUNK);
        let (left, right) = (&mut left[..n], &mut right[..n]);
        if lines::clean(left, right, self.loudest) {
            self.silence = 0;
        }
        let (dry, dry_step) = self.ramp(DRY);
        if self.asleep() {
            if (dry, dry_step) != (1.0, 0.0) {
                for i in 0..n {
                    let dry = dry + dry_step * i as f32;
                    left[i] *= dry;
                    right[i] *= dry;
                }
            }
            return;
        }

        let (near, spread) = self.diffuse(left, right);
        let (mut l, mut r) = self.circulate(&spread, n);
        if self.to[RISE] > 0.0 || self.from[RISE] > 0.0 {
            self.shimmer.next([&l, &r], self.pos, n);
        } else if self.shimmer.used {
            // What it still holds would be heard when it is turned up again.
            self.shimmer.reset();
        }

        let (wet, wet_step) = self.ramp(WET);
        let (early, early_step) = self.ramp(NEAR);
        let (side, side_step) = self.ramp(SIDE);
        for i in 0..n {
            let early = early + early_step * COUNT[i];
            l[i] += early * near[0][i];
            r[i] += early * near[1][i];
        }
        if lines::audible(&l[..n]) | lines::audible(&r[..n]) {
            self.silence = 0;
        } else {
            self.silence += n;
        }
        for i in 0..n {
            let t = COUNT[i];
            let (a, b) = (l[i], r[i]);
            // Mono has half the power of two sides that have nothing in common.
            let side = side + side_step * t;
            let level = 1.0 + (1.0 - side) * (1.0 - side) * 0.414;
            let (mid, side) = (0.5 * (a + b), 0.5 * (a - b) * side);
            let wet = (wet + wet_step * t) * level;
            l[i] = wet * (mid + side);
            r[i] = wet * (mid - side);
        }
        for i in 0..n {
            let dry = dry + dry_step * COUNT[i];
            left[i] = dry * left[i] + l[i];
            right[i] = dry * right[i] + r[i];
        }
    }

    /// Runs the input through the diffuser: what is heard of it, left and right,
    /// and its eight channels for the tank.
    #[inline(always)]
    fn diffuse(&mut self, left: &[f32], right: &[f32]) -> (Rows<2>, Rows<CHANNELS>) {
        let n = left.len().min(CHUNK);
        let (send, send_step) = self.ramp(SEND);
        let (rise, rise_step) = self.ramp(RISE);
        let (mut l, mut r) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
        l[..n].copy_from_slice(left);
        r[..n].copy_from_slice(right);
        self.cut.run(&mut l[..n], &mut r[..n]);
        for i in 0..n {
            let t = i as f32;
            let (send, rise) = (send + send_step * t, rise + rise_step * t);
            l[i] = send * (l[i] + rise * self.shimmer.out[0][self.pos + i]);
            r[i] = send * (r[i] + rise * self.shimmer.out[1][self.pos + i]);
        }
        self.before[0].put(&l[..n]);
        self.before[1].put(&r[..n]);

        let fade = self.fading();
        let mut a: Rows<CHANNELS> = [[0.0; CHUNK]; CHANNELS];
        for c in 0..CHANNELS {
            let next = self.next.as_ref().map(|next| next.steps[0][c]);
            // The even channels hear the left side, the odd ones the right.
            tap(
                &self.before[c % 2],
                self.shape.steps[0][c],
                next,
                fade,
                self.signs[0][c],
                &mut a[c][..n],
            );
        }
        self.before[0].advance(n);
        self.before[1].advance(n);
        hadamard8(&mut a, n);
        let mut near: Rows<2> = [[0.0; CHUNK]; 2];
        for s in 1..STEPS {
            for c in 0..CHANNELS {
                let ring = &mut self.steps[(s - 1) * CHANNELS + c];
                ring.put(&a[c][..n]);
                let next = self.next.as_ref().map(|next| next.steps[s][c]);
                tap(
                    ring,
                    self.shape.steps[s][c],
                    next,
                    fade,
                    self.signs[s][c],
                    &mut a[c][..n],
                );
                ring.advance(n);
            }
            hadamard8(&mut a, n);
            if s >= 2 {
                // Two channels a side, with both sides' sound in each.
                let g = if s == 2 { 0.5 } else { 1.0 };
                for i in 0..n {
                    near[0][i] += g * (a[0][i] - a[3][i]);
                    near[1][i] += g * (a[5][i] - a[6][i]);
                }
            }
        }
        (near, a)
    }

    /// A chunk of the tank with `x` coming in: what it gives left and right.
    #[inline(always)]
    fn circulate(&mut self, x: &Rows<CHANNELS>, n: usize) -> ([f32; CHUNK], [f32; CHUNK]) {
        let mut y: Rows<LINES> = [[0.0; CHUNK]; LINES];
        let pos = self.pos as f32;
        for k in 0..LINES {
            let slope = (self.offset_to[k] - self.offset_from[k]) * (1.0 / CHUNK as f32);
            let offset = self.offset_from[k] + slope * pos;
            let (line, y) = (&self.lines[k], &mut y[k][..n]);
            line.glide(self.shape.lines[k] as f32 + offset, slope, y);
            if let Some(next) = &self.next {
                let mut to = [0.0f32; CHUNK];
                line.glide(next.lines[k] as f32 + offset, slope, &mut to[..n]);
                let (from, step) = self.fading();
                for i in 0..n {
                    y[i] += (from + step * i as f32) * (to[i] - y[i]);
                }
            }
        }
        let (hold, hold_step) = self.ramp(HOLD);
        if (hold, hold_step) == (0.0, 0.0) {
            self.absorb(&mut y, n);
        } else if (hold, hold_step) != (1.0, 0.0) {
            // Between two passive things, so passive.
            let whole = y;
            self.absorb(&mut y, n);
            for (y, whole) in y.iter_mut().zip(&whole) {
                for i in 0..n {
                    y[i] += (hold + hold_step * COUNT[i]) * (whole[i] - y[i]);
                }
            }
        }
        hadamard16(&mut y, n);
        let (mut l, mut r) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
        for k in 0..LINES {
            let y = &mut y[k];
            // Which lines a side takes negated: two bent functions of the line's
            // number, so that all lines are as loud on either side, whose
            // difference is balanced, so that the sides have nothing in common.
            let bit = |i: usize| k >> i & 1 == 1;
            let turned = (bit(0) && bit(1)) != (bit(2) && bit(3));
            let (sl, sr) = (
                if turned { -0.25 } else { 0.25 },
                if turned != (bit(0) != bit(2)) {
                    -0.25
                } else {
                    0.25
                },
            );
            let sign = if k < CHANNELS { 1.0 } else { -1.0 };
            let x = &x[k % CHANNELS];
            for i in 0..n {
                // The matrix's gain is 4.
                y[i] *= 0.25;
                l[i] += sl * y[i];
                r[i] += sr * y[i];
                y[i] += sign * x[i];
            }
            self.lines[k].put(&y[..n]);
            self.lines[k].advance(n);
        }
        (l, r)
    }

    /// The filters at the ends of the lines, four lines at a time.
    #[inline(always)]
    fn absorb(&mut self, y: &mut Rows<LINES>, n: usize) {
        // Written out, without closures: whether the compiler inlines those is
        // luck, and a call a sample doubles the cost of the whole reverb.
        let load = f32x4::from_slice;
        let turning = self.turning;
        for k in (0..LINES).step_by(4) {
            let four = k..k + 4;
            let mut filter = Four::of(&self.absorb, k);
            let mut step = filter;
            if turning {
                let from = Four::of(&self.absorb_from, k);
                step = from.towards(&filter, 1.0 / CHUNK as f32);
                filter = from;
                filter.advance(&step, self.pos as f32);
            }
            let mut s1 = load(&self.state[0][four.clone()]);
            let mut s2 = load(&self.state[1][four]);
            let [y0, y1, y2, y3] = &mut y[k..k + 4] else {
                return;
            };
            let mut i = 0;
            while !turning && i + 4 <= n {
                let run = i..i + 4;
                let [a, b, c, d] = transposed([
                    load(&y0[run.clone()]),
                    load(&y1[run.clone()]),
                    load(&y2[run.clone()]),
                    load(&y3[run.clone()]),
                ]);
                let a = filter.next(a, &mut s1, &mut s2);
                let b = filter.next(b, &mut s1, &mut s2);
                let c = filter.next(c, &mut s1, &mut s2);
                let d = filter.next(d, &mut s1, &mut s2);
                let [a, b, c, d] = transposed([a, b, c, d]);
                a.copy_to_slice(&mut y0[run.clone()]);
                b.copy_to_slice(&mut y1[run.clone()]);
                c.copy_to_slice(&mut y2[run.clone()]);
                d.copy_to_slice(&mut y3[run]);
                i += 4;
            }
            while i < n {
                let x = f32x4::from_array([y0[i], y1[i], y2[i], y3[i]]);
                let x = filter.next(x, &mut s1, &mut s2);
                if turning {
                    filter.advance(&step, 1.0);
                }
                [y0[i], y1[i], y2[i], y3[i]] = x.to_array();
                i += 1;
            }
            s1.copy_to_slice(&mut self.state[0][k..k + 4]);
            s2.copy_to_slice(&mut self.state[1][k..k + 4]);
        }
    }
}

#[inline(always)]
fn transposed(m: [f32x4; 4]) -> [f32x4; 4] {
    let (a, c) = m[0].interleave(m[2]);
    let (b, d) = m[1].interleave(m[3]);
    let (p, q) = a.interleave(b);
    let (r, s) = c.interleave(d);
    [p, q, r, s]
}

/// The wet level at a mix of 1, set so that music comes out as loud as it goes
/// in at the default settings.
const LEVEL: f32 = 0.85;

/// A tap of the diffuser, times `gain`; while the shape changes, from the old
/// length to the `next` (`fade` is how far it is, and the step a frame).
#[inline(always)]
fn tap(
    ring: &Ring,
    delay: usize,
    next: Option<usize>,
    fade: (f32, f32),
    gain: f32,
    out: &mut [f32],
) {
    let n = out.len();
    for (o, x) in out.iter_mut().zip(ring.run(delay, n)) {
        *o = gain * x;
    }
    if let Some(next) = next {
        let (from, step) = fade;
        for (i, (o, x)) in out.iter_mut().zip(ring.run(next, n)).enumerate() {
            *o += (from + step * i as f32) * (gain * x - *o);
        }
    }
}

impl Shimmer {
    fn new(rate: f32) -> Shimmer {
        let length = |ms: f32| ((ms * 0.001 * rate) as usize / (2 * CHUNK)).max(1) * 2 * CHUNK;
        let length = [length(90.0), length(107.0)];
        Shimmer {
            rings: length.map(Ring::new),
            length,
            at: [0, 0],
            cut: [f32x4::splat(0.0); 6],
            coef: [kit::one_pole(200.0, rate), kit::one_pole(5500.0, rate)],
            out: [[0.0; CHUNK]; 2],
            used: false,
        }
    }

    fn reset(&mut self) {
        self.rings.iter_mut().for_each(Ring::clear);
        self.at = [0; 2];
        self.cut = [f32x4::splat(0.0); 6];
        self.out = [[0.0; CHUNK]; 2];
        self.used = false;
    }

    /// Hears `n` frames of the tank from frame `pos` of the chunk on; `out` has
    /// them an octave up when the grid comes to that frame again.
    fn next(&mut self, heard: [&[f32; CHUNK]; 2], pos: usize, n: usize) {
        self.used = true;
        // Two poles of low cut and four of high cut, both sides as lanes.
        let (low, high) = (f32x4::splat(self.coef[0]), f32x4::splat(self.coef[1]));
        let [mut a, mut b, mut c, mut d, mut e, mut f] = self.cut;
        let mut cut = [[0.0f32; CHUNK]; 2];
        for i in 0..n {
            let x = f32x4::from_array([heard[0][i], heard[1][i], 0.0, 0.0]);
            a += low * (x - a);
            let x = x - a;
            b += low * (x - b);
            let x = x - b;
            c += high * (x - c);
            d += high * (c - d);
            e += high * (d - e);
            f += high * (e - f);
            [cut[0][i], cut[1][i], ..] = f.to_array();
        }
        self.cut = [a, b, c, d, e, f];
        for state in &mut self.cut {
            kit::flush(state.as_mut_array());
        }
        for side in 0..2 {
            let x = &cut[side];
            let ring = &mut self.rings[side];
            ring.put(&x[..n]);
            let length = self.length[side];
            let out = &mut self.out[side][pos..pos + n];
            out.fill(0.0);
            for head in 0..2 {
                // A pass begins a length back and ends at the newest sample. It
                // is a number of whole chunks.
                let at = (self.at[side] + head * length / 2) % length;
                let x = &ring.run(length - at - pos, 2 * n)[..2 * n];
                // The heads' gains are half a sine each, a straight line within
                // the chunk. Their powers add up to one: they are half a pass
                // apart, and the tail has forgotten itself by then.
                let turn = 0.5 / length as f32;
                let from = sin_cycle(turn * at as f32);
                let to = sin_cycle(turn * (at + CHUNK) as f32);
                let step = (to - from) * (1.0 / CHUNK as f32);
                let from = from + step * pos as f32;
                for i in 0..n {
                    out[i] += (from + step * COUNT[i]) * x[2 * i];
                }
            }
            ring.advance(n);
            if pos + n == CHUNK {
                self.at[side] = (self.at[side] + CHUNK) % length;
            }
        }
    }
}

/// The 4-point Hadamard matrix (gain 2) over four rows.
#[inline(always)]
fn hadamard4(
    a: &mut [f32; CHUNK],
    b: &mut [f32; CHUNK],
    c: &mut [f32; CHUNK],
    d: &mut [f32; CHUNK],
    n: usize,
) {
    for i in 0..n {
        let (s, t) = (a[i] + b[i], a[i] - b[i]);
        let (u, v) = (c[i] + d[i], c[i] - d[i]);
        a[i] = s + u;
        b[i] = t + v;
        c[i] = s - u;
        d[i] = t - v;
    }
}

#[inline(always)]
fn hadamard8(x: &mut Rows<CHANNELS>, n: usize) {
    let (a, b) = x.split_at_mut(4);
    for (a, b) in a.iter_mut().zip(b.iter_mut()) {
        for i in 0..n {
            (a[i], b[i]) = (a[i] + b[i], a[i] - b[i]);
        }
    }
    for x in [a, b] {
        let [a, b, c, d] = x else { return };
        hadamard4(a, b, c, d, n);
    }
}

#[inline(always)]
fn hadamard16(x: &mut Rows<LINES>, n: usize) {
    for x in x.chunks_exact_mut(4) {
        let [a, b, c, d] = x else { return };
        hadamard4(a, b, c, d, n);
    }
    let (a, rest) = x.split_at_mut(4);
    let (b, rest) = rest.split_at_mut(4);
    let (c, d) = rest.split_at_mut(4);
    for (((a, b), c), d) in a.iter_mut().zip(b).zip(c).zip(d) {
        hadamard4(a, b, c, d, n);
    }
}

#[cfg(test)]
mod tests {
    use super::super::lines::measure::*;
    use super::*;

    const NAMES: [&str; 5] = ["room", "chamber", "plate", "hall", "vast"];
    /// Each with a decay it would be used with.
    const USUAL: [f32; 5] = [0.6, 1.2, 1.8, 2.5, 6.0];

    fn wet(style: usize, decay: f32) -> Vec<(&'static str, f32)> {
        vec![
            ("mix", 1.0),
            ("style", style as f32),
            ("decay", decay),
            ("predelay", 0.0),
        ]
    }

    fn seconds(x: &[f32], rate: f32, from: f32, to: f32) -> &[f32] {
        &x[(from * rate) as usize..(to * rate) as usize]
    }

    #[test]
    fn it_decays_as_asked_low_and_high() {
        for (style, decay, rate) in [
            (0, 0.6, 48_000.0),
            (1, 1.2, 48_000.0),
            (2, 1.8, 44_100.0),
            (3, 2.5, 96_000.0),
            (4, 6.0, 44_100.0),
        ] {
            let mut settings = wet(style, decay);
            settings.extend([("low_decay", 1.4), ("high_decay", 0.5), ("low_cut", 20.0)]);
            let x = click(rate, 1.4 * decay + 0.3);
            let [y, _] = play::<Space>(rate, &settings, &both(x));
            for (hz, times, off) in [(125.0, 1.4, 0.2), (1000.0, 1.0, 0.08), (8000.0, 0.5, 0.12)] {
                let part = band(&y, rate, hz * 0.7, hz * 1.41);
                let got = super::super::lines::measure::decay(&part, rate, -5.0, -35.0);
                let ratio = got / (decay * times) as f64;
                assert!(
                    (ratio - 1.0).abs() < off,
                    "{}, {hz} Hz at {rate}: {got} s, {ratio} of what was asked",
                    NAMES[style]
                );
            }
        }
    }

    /// How far the spectrum of a tail stands out of its own surroundings: the
    /// level that one bin in a hundred is above, over the median, in dB; and how
    /// flat it is. Rings are single bins that do.
    fn roughness(tail: &[f32], rate: f32, decay: f32) -> (f64, f64) {
        // Straightened, so that all of it counts.
        let fall = 3.0 * std::f32::consts::LN_10 / (decay * rate);
        let straight: Vec<f32> = (tail.iter().enumerate())
            .map(|(i, x)| x * (fall * i as f32).exp())
            .collect();
        let (bins, width) = spectrum(&straight, rate);
        let bins = &bins[(300.0 / width) as usize..(4000.0 / width) as usize];
        let mut over = Vec::new();
        let (mut mean, mut log) = (0.0, 0.0);
        for part in bins.chunks_exact(200) {
            let mut sorted = part.to_vec();
            sorted.sort_by(f64::total_cmp);
            for bin in part {
                let bin = bin / sorted[100];
                over.push(db(bin));
                mean += bin;
                log += bin.ln();
            }
        }
        over.sort_by(f64::total_cmp);
        let n = over.len() as f64;
        (over[over.len() * 99 / 100], (log / n).exp() / (mean / n))
    }

    #[test]
    fn a_tail_is_as_smooth_as_noise() {
        let rate = 48_000.0;
        let (noise_peaks, noise_flat) = roughness(&noise(90_000, 9, 0.5), rate, 1e9);
        for style in 0..5 {
            // The smallest rooms have the fewest modes to hide one another.
            for (size, more, less) in [(0.5, 2.6, 0.09), (1.0, 1.9, 0.06), (1.5, 1.9, 0.06)] {
                let mut settings = wet(style, 2.5);
                settings.extend([("size", size), ("high_decay", 1.0), ("low_decay", 1.0)]);
                let y = play::<Space>(rate, &settings, &both(click(rate, 2.2)));
                for y in &y {
                    let (peaks, flat) = roughness(seconds(y, rate, 0.25, 2.1), rate, 2.5);
                    let name = NAMES[style];
                    assert!(
                        peaks < noise_peaks + more,
                        "{name} {size}: {peaks} dB, noise {noise_peaks}"
                    );
                    assert!(
                        flat > noise_flat - less,
                        "{name} {size}: {flat}, noise {noise_flat}"
                    );
                }
            }
        }
    }

    /// The echoes of a click pile up to noise at once: as many samples are
    /// further out than the usual deviation as in noise (32 in a hundred).
    #[test]
    fn echoes_build_up_fast() {
        let rate = 48_000.0;
        for (style, from, least) in [
            (0, 0.015, 0.7),
            (1, 0.02, 0.7),
            (2, 0.015, 0.7),
            (3, 0.03, 0.7),
            (4, 0.06, 0.7),
        ] {
            let y = play::<Space>(rate, &wet(style, 2.0), &both(click(rate, 0.3)));
            for part in seconds(&y[0], rate, from, 0.2).chunks_exact(960) {
                let deviation = power(part).sqrt() as f32;
                let outside = part.iter().filter(|x| x.abs() > deviation).count();
                let density = outside as f32 / part.len() as f32 / 0.3173;
                assert!(density > least, "{}: {density}", NAMES[style]);
            }
        }
    }

    #[test]
    fn the_sides_have_nothing_in_common_and_the_same_weight() {
        let rate = 48_000.0;
        for (style, decay) in USUAL.into_iter().enumerate() {
            // Even when all of the sound comes from one side.
            for input in [
                both(noise(96_000, 1, 0.5)),
                [noise(96_000, 1, 0.5), silent(96_000)],
            ] {
                let [l, r] = play::<Space>(rate, &wet(style, decay), &input);
                let (l, r) = (&l[24_000..], &r[24_000..]);
                let both: f64 = l.iter().zip(r).map(|(l, r)| (l * r) as f64).sum();
                let common = both / l.len() as f64 / (power(l) * power(r)).sqrt();
                let name = NAMES[style];
                assert!(common.abs() < 0.12, "{name}: {common}");
                let lean = db(power(l) / power(r));
                assert!(lean.abs() < 1.5, "{name}: leans by {lean} dB");
            }
        }
    }

    #[test]
    fn it_is_as_loud_as_what_goes_in_in_every_style() {
        let rate = 48_000.0;
        let x = noise(48_000 * 4, 1, 0.3);
        // As much of every octave, as in music.
        let mut low = [0.0f32; 3];
        let x: Vec<f32> = (x.iter())
            .map(|x| {
                low[0] = 0.997 * low[0] + 0.03 * x;
                low[1] = 0.96 * low[1] + 0.09 * x;
                low[2] = 0.6 * low[2] + 0.3 * x;
                low[0] + low[1] + low[2]
            })
            .collect();
        let before = power(&x);
        for (style, decay) in USUAL.into_iter().enumerate() {
            let [l, r] = play::<Space>(rate, &wet(style, decay), &both(x.clone()));
            let level = 0.5 * (power(&l[96_000..]) + power(&r[96_000..]));
            let level = db(level / before);
            assert!((-5.0..3.0).contains(&level), "{}: {level} dB", NAMES[style]);
        }
    }

    /// The lines move, but not the pitch: what an ear follows, the middle of a
    /// partial in the tail, strays no more than in a room that stands still (whose
    /// modes near the note have their own say).
    #[test]
    fn a_tail_keeps_the_pitch() {
        let rate = 48_000.0;
        let stray = |depth: f32| {
            let (mut mean, mut square, mut weight) = (0.0, 0.0, 0.0);
            for hz in [220.0, 440.0, 880.0, 1760.0] {
                for style in [2, 3, 4] {
                    let mut x = sine(rate, hz, 1.0, 0.5);
                    x.resize(48_000 * 5 / 2, 0.0);
                    let mut settings = wet(style, 3.0);
                    settings.push(("mod_depth", depth));
                    for y in play::<Space>(rate, &settings, &both(x)) {
                        let tail = &y[(1.05 * rate) as usize..];
                        let all = power(tail);
                        for part in tail.chunks_exact(9600) {
                            let (bins, width) = spectrum(part, rate);
                            let near = (hz * 0.95 / width) as usize..(hz * 1.05 / width) as usize;
                            let sum: f64 = bins[near.clone()].iter().sum();
                            let middle = near.map(|k| bins[k] * k as f64).sum::<f64>() / sum;
                            let off = cents(middle * width, hz);
                            let share = power(part) / all;
                            mean += share * off;
                            square += share * off * off;
                            weight += share;
                        }
                    }
                }
            }
            (mean / weight, (square / weight).sqrt())
        };
        let (still_mean, still) = stray(0.0);
        let (mean, moving) = stray(Space::SPEC.params[MOD_DEPTH].default as f32);
        assert!(
            (mean - still_mean).abs() < 1.0,
            "{mean}, {still_mean} cents"
        );
        assert!(mean.abs() < 4.0, "{mean} cents");
        assert!(moving < still + 1.0, "{moving} cents for {still}");
        assert!(moving < 12.0, "{moving} cents");
    }

    #[test]
    fn frozen_it_neither_grows_nor_fades_and_hears_nothing_new() {
        let rate = 48_000.0;
        let mut space = build::<Space>(rate, &[("mix", 1.0), ("mod_depth", 1.0)]);
        run(&mut space, &both(noise(48_000, 1, 0.5)));
        set(&mut space, "freeze", 1.0);
        run(&mut space, &both(noise(24_000, 2, 0.5)));
        let first = run(&mut space, &both(silent(48_000)));
        // Loud as it may be: it is not let in.
        run(&mut space, &both(noise(48_000 * 15, 3, 1.0)));
        let last = run(&mut space, &both(silent(48_000)));
        let change = db(power(&last[0]) / power(&first[0]));
        assert!(power(&first[0]).sqrt() > 0.02);
        assert!(change.abs() < 0.3, "{change} dB in 16 s");
        // Let go, it fades.
        set(&mut space, "freeze", 0.0);
        run(&mut space, &both(silent(96_000)));
        let after = run(&mut space, &both(silent(24_000)));
        assert!(db(power(&after[0]) / power(&last[0])) < -40.0);
    }

    #[test]
    fn the_most_of_everything_does_not_grow() {
        let rate = 44_100.0;
        for style in 0..5 {
            for size in [0.5, 1.5] {
                let settings = [
                    ("style", style as f32),
                    ("size", size),
                    ("decay", 30.0),
                    ("low_decay", 2.0),
                    ("high_decay", 1.0),
                    ("low_cut", 20.0),
                    ("high_cut", 20_000.0),
                    ("mod_depth", 1.0),
                    ("mod_rate", 3.0),
                    ("shimmer", 1.0),
                    ("early", 1.0),
                    ("mix", 1.0),
                ];
                let mut space = build::<Space>(rate, &settings);
                run(&mut space, &both(noise(44_100 * 4, 1, 0.5)));
                let quiet = both(silent(44_100));
                let first = power(&run(&mut space, &quiet)[0]);
                run(&mut space, &both(silent(44_100 * 6)));
                let later = power(&run(&mut space, &quiet)[0]);
                assert!(first < 0.5, "{}: {first}", NAMES[style]);
                assert!(later < first, "{}: {first}, {later}", NAMES[style]);
            }
        }
    }

    #[test]
    fn the_shimmer_adds_the_octave_and_nothing_else() {
        let rate = 48_000.0;
        // A band of noise, so that no single mode decides on the levels.
        let x = noise(48_000 * 4, 1, 0.5);
        let x = both(band(&x, rate, 520.0, 700.0));
        let level = |shimmer: f32| {
            let mut settings = wet(4, 6.0);
            settings.push(("shimmer", shimmer));
            let [y, _] = play::<Space>(rate, &settings, &x);
            let y = spectrum(&y[96_000..], rate);
            db(between(&y, 1000.0, 1450.0) / between(&y, 500.0, 725.0))
        };
        let [none, some, much] = [0.0, 0.3, 0.6].map(level);
        assert!(none < -45.0, "{none} dB");
        assert!((-16.0..-9.0).contains(&some), "{some} dB");
        assert!((-10.0..-3.0).contains(&much), "{much} dB");

        // One tone: its octaves, each a little broader for the heads that take
        // turns, and nothing in between.
        let mut settings = wet(4, 6.0);
        settings.push(("shimmer", 0.6));
        let [y, _] = play::<Space>(rate, &settings, &both(sine(rate, 500.0, 4.0, 0.3)));
        let y = spectrum(&y[96_000..], rate);
        let own: f64 = (0..6)
            .map(|octave| 500.0 * f64::from(1 << octave))
            .map(|hz| between(&y, hz - 160.0, hz + 160.0))
            .sum();
        let strays = db(1.0 - own / between(&y, 20.0, 24_000.0));
        assert!(strays < -40.0, "{strays} dB");
    }

    #[test]
    fn no_setting_clicks() {
        let rate = 48_000.0;
        let x = sine(rate, 220.0, 2.0, 0.5);
        let changes = [
            ("style", 0.0),
            ("style", 4.0),
            ("size", 0.5),
            ("size", 1.5),
            ("decay", 0.1),
            ("decay", 30.0),
            ("predelay", 200.0),
            ("low_decay", 2.0),
            ("high_decay", 1.0),
            ("low_cut", 500.0),
            ("high_cut", 1000.0),
            ("early", 1.0),
            ("mod_depth", 1.0),
            ("mod_rate", 3.0),
            ("width", 0.0),
            ("freeze", 1.0),
            ("mix", 0.0),
            ("mix", 1.0),
        ];
        // (The shorter the decay, the more a line loses, and the more that changes.)
        for (decay, most) in [(2.2, 0.012), (0.3, 0.004)] {
            for (key, value) in changes {
                let mut space = build::<Space>(rate, &[("mix", 0.5), ("decay", decay)]);
                run(&mut space, &both(x[..48_000].to_vec()));
                set(&mut space, key, value);
                let [y, _] = run(&mut space, &both(x[48_000..].to_vec()));
                let click = peak(&band(&y, rate, 4000.0, 20_000.0)[1000..40_000]);
                assert!(click < most, "{key} {value} at {decay} s: {click}");
            }
        }
    }

    #[test]
    fn predelay_is_as_long_as_it_says() {
        for rate in [44_100.0, 96_000.0] {
            let first = |ms: f32| {
                let mut settings = wet(0, 0.5);
                settings.extend([("predelay", ms), ("size", 0.5)]);
                let [y, _] = play::<Space>(rate, &settings, &both(click(rate, 0.5)));
                y.iter().position(|y| y.abs() > 1e-4).expect("a sound") as f32 / rate
            };
            let later = first(120.0) - first(0.0);
            assert!((later - 0.12).abs() < 0.0005, "{later} s");
        }
    }

    #[test]
    fn a_reset_is_a_fresh_start() {
        for shimmer in [0.0, 0.5] {
            resets::<Space>(
                &[("shimmer", 0.5), ("size", 0.7)],
                &[("shimmer", shimmer), ("size", 1.3), ("style", 2.0)],
            );
        }
    }

    #[test]
    fn dry_is_untouched_and_a_tail_falls_asleep() {
        let rate = 48_000.0;
        let x = noise(48_000, 5, 0.5);
        let [y, _] = play::<Space>(rate, &[("mix", 0.0)], &both(x.clone()));
        assert_eq!(x, y);
        let mut space = build::<Space>(rate, &[("mix", 1.0), ("decay", 1.0)]);
        run(&mut space, &both(x.clone()));
        run(&mut space, &both(silent(48_000 * 4)));
        assert!(space.asleep());
        // And wakes up.
        let [y, _] = run(&mut space, &both(x));
        assert!(power(&y) > 0.001);
    }

    /// The corner of the high shelf is half of such a rate.
    #[test]
    fn it_is_stable_at_the_lowest_rate() {
        let rate = 8000.0;
        for style in 0..5 {
            for (decay, high) in [(0.1, 0.1), (1.7, 1.0), (30.0, 1.0)] {
                let mut settings = wet(style, decay);
                settings.extend([("high_decay", high), ("low_decay", 0.3)]);
                let mut space = build::<Space>(rate, &settings);
                let loud = run(&mut space, &both(noise(16_000, 1, 0.5)));
                assert!(peak(&loud[0]) < 4.0, "{}, {decay}", NAMES[style]);
                let seconds = (4.0 * decay.max(1.0)) as usize;
                let after = run(&mut space, &both(silent(8_000 * seconds)));
                let left = peak(&after[0][8_000 * (seconds - 1)..]);
                assert!(left < 1e-6, "{}, {decay}: {left}", NAMES[style]);
            }
        }
    }

    /// Another room is for what comes after: a sound that is held is not worn down
    /// by every turn of the size.
    #[test]
    fn frozen_it_stays_whatever_is_turned() {
        let rate = 48_000.0;
        let mut space = build::<Space>(rate, &[("mix", 1.0)]);
        run(&mut space, &both(noise(48_000, 1, 0.5)));
        set(&mut space, "freeze", 1.0);
        run(&mut space, &both(silent(12_000)));
        let first = power(&run(&mut space, &both(silent(24_000)))[0]);
        for turn in 0..12 {
            set(&mut space, "size", [0.5, 1.5][turn % 2]);
            set(&mut space, "style", (turn % 5) as f32);
            run(&mut space, &both(silent(4_800)));
        }
        let last = power(&run(&mut space, &both(silent(24_000)))[0]);
        assert!(db(last / first).abs() < 0.5, "{} dB", db(last / first));
        // Let go, it takes the room it was asked for.
        set(&mut space, "freeze", 0.0);
        run(&mut space, &both(silent(12_000)));
        assert!(space.shape == Shape::new(1, 1.5, 10.0, rate));
    }
}
