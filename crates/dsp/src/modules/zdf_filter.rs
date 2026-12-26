//! The synth's filter: a clean two- or four-pole filter, a ladder and a comb, each
//! solved without a delay in its feedback.
//!
//! A filter's resonance is feedback, and a digital one that takes last sample's
//! output for it is late by a sample: it plays flat, more so the higher it is set,
//! and blows up if the cutoff moves fast. Here each sample's feedback is solved for
//! (trapezoidal integrators: Zavalishin, "The Art of VA Filter Design"), so the
//! cutoff is where it says at every sample rate, and may move at audio rate.
//!
//! The three families:
//!
//! - *Clean*: a state variable filter, 12 dB an octave, or two in a row for 24.
//!   The bass keeps its level at any resonance. The resonance is held by the
//!   energy it has: a loud peak damps itself, so it sings without screeching, and
//!   from about 0.87 on the filter oscillates, a pure sine. The energy of a sine is
//!   the same all along its cycle, so this makes no harmonics, as a clipper in the
//!   loop would.
//! - *Ladder*: four one-pole stages in a ring with a saturating input, tapped after
//!   two or four of them; the other responses are mixed from the stages. Rounder,
//!   the resonance gives way to a loud sound; it oscillates from about 0.94 on. The
//!   bass it loses to its own feedback in the original is put back.
//! - *Comb*: a tuned delay with feedback, a resonance at every harmonic of the
//!   cutoff, or at every odd one (a tube closed at one end). The cutoff is the
//!   pitch, the resonance how long it rings, `morph` dulls it.
//!
//! The cutoff's range is ten octaves, so a modulation amount of 0.1 is an octave.
//! Key tracking turns around the A below middle C (220 Hz): with it at 1, a cutoff
//! of 220 Hz, or any octave of it, plays the notes in tune, as an oscillating
//! filter or as a string.

use cubed_simd::fast::Bounded;
use std::ops::{Add, Div, Mul, Sub};

use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::kit::{self, Edge, Gate, Lane};
use super::shaper::{pass_stereo, steady, Halfband, CHUNK};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const MODEL: usize = 1;
const MODE: usize = 2;
const CUTOFF: usize = 3;
const RESONANCE: usize = 4;
const DRIVE: usize = 5;
const MORPH: usize = 6;
const KEY_TRACK: usize = 7;
const GAIN: usize = 8;

/// The pitch at which key tracking leaves the cutoff alone.
const TRACK_HZ: f32 = 220.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    Clean12,
    Clean24,
    Ladder12,
    Ladder24,
    Comb,
    CombOdd,
}

const MODELS: [Model; 6] = [
    Model::Clean12,
    Model::Clean24,
    Model::Ladder12,
    Model::Ladder24,
    Model::Comb,
    Model::CombOdd,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Low,
    Band,
    High,
    Notch,
    Peak,
    /// `morph` goes from low to high, through the band or through the notch.
    LowBandHigh,
    LowNotchHigh,
}

const MODES: [Mode; 7] = [
    Mode::Low,
    Mode::Band,
    Mode::High,
    Mode::Notch,
    Mode::Peak,
    Mode::LowBandHigh,
    Mode::LowNotchHigh,
];

/// How much of each response is in the output.
#[derive(Clone, Copy, Default)]
struct Blend {
    dry: f32,
    low: f32,
    band: f32,
    high: f32,
    notch: f32,
}

impl Mode {
    #[inline(always)]
    fn blend(self, morph: f32) -> Blend {
        let mut blend = Blend::default();
        let (low, high) = (
            (1.0 - 2.0 * morph).at_least(0.0),
            (2.0 * morph - 1.0).at_least(0.0),
        );
        let middle = 1.0 - low - high;
        match self {
            Mode::Low => blend.low = 1.0,
            Mode::Band => blend.band = 1.0,
            Mode::High => blend.high = 1.0,
            Mode::Notch => blend.notch = 1.0,
            Mode::Peak => (blend.dry, blend.band) = (1.0, 1.0),
            Mode::LowBandHigh => (blend.low, blend.band, blend.high) = (low, middle, high),
            Mode::LowNotchHigh => (blend.low, blend.notch, blend.high) = (low, middle, high),
        }
        blend
    }
}

// ---------------------------------------------------------------------------
// Fast maths for the coefficients, in loops the compiler vectorizes

/// `sin(x)` for -pi/2..pi/2, error under 4e-6: a cutoff within 0.01 cents.
#[inline(always)]
fn sine(x: f32) -> f32 {
    let z = x * x;
    let p = 1.0 / 362_880.0;
    let p = p * z - 1.0 / 5_040.0;
    let p = p * z + 1.0 / 120.0;
    let p = p * z - 1.0 / 6.0;
    x * (p * z + 1.0)
}

/// `log2(x)` for a normal positive `x`, error under 1e-6.
#[inline(always)]
fn log2(x: f32) -> f32 {
    const ROOT_HALF: i32 = 0x3f35_04f3;
    let bits = x.to_bits() as i32;
    let exponent = (bits - ROOT_HALF) >> 23;
    let m = f32::from_bits((bits - (exponent << 23)) as u32);
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let p = 0.412_198_6_f32;
    let p = p * t2 + 0.577_078_04;
    let p = p * t2 + 0.961_796_7;
    let p = p * t2 + 2.885_39;
    exponent as f32 + p * t
}

// ---------------------------------------------------------------------------
// One filter with its state

/// The arrays of [`Core::coefs`], by what the clean filter, the ladder and the
/// comb keep in them.
const COEFS: usize = 11;
/// Clean: sin * cos of half the cutoff's angle, sin^2, cos^2, the damping, what
/// the energy adds to it, the first section's divisor.
const SC: usize = 0;
const SS: usize = 1;
const CC: usize = 2;
const DAMP: usize = 3;
const LIMIT: usize = 4;
const FIRST: usize = 5;
/// Ladder: a stage's gain, the feedback, what solves the loop, the input's gain.
const STAGE: usize = 0;
const FEEDBACK: usize = 1;
const SOLVE: usize = 2;
const INPUT: usize = 3;
/// All but the comb: the blend.
const DRY: usize = 6;
const LOW: usize = 7;
const BAND: usize = 8;
const HIGH: usize = 9;
const NOTCH: usize = 10;
/// Comb: whole samples of delay, the all-pass that makes the rest of it, the
/// damping filter, the feedback, the input's gain, the whole delay.
const TAP: usize = 0;
const PASS: usize = 1;
const DULL: usize = 2;
const LOOP: usize = 3;
const INTO: usize = 4;
const DELAY: usize = 5;

/// The damping of a Butterworth filter's two sections, and of one alone.
const FIRST_DAMP: f32 = 1.847_759;
const SECOND_DAMP: f32 = 0.765_366_9;
const ONE_DAMP: f32 = std::f32::consts::SQRT_2;

/// How far below nothing the damping goes at full resonance, and the energy at
/// which it is back at nothing: the level the filter oscillates at (its square).
const OSCILLATE: f32 = 0.12;
const OSCILLATE_ENERGY: f32 = 0.2;

/// The ladder's feedback at full resonance; it oscillates from 4 on.
const LADDER_FEEDBACK: f32 = 4.4;

/// How long an oscillating filter takes to fall silent once the key is up, if
/// nothing after it closes: no voice sounds for ever.
const RELEASE_SECONDS: f32 = 3.0;

/// The comb's lowest pitch.
const COMB_LOW_HZ: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Setting {
    hz: f32,
    resonance: f32,
    morph: f32,
    released: bool,
}

/// The settings of a block, one value a frame.
#[derive(Clone, Copy)]
struct Settings<'a> {
    hz: &'a [f32],
    resonance: &'a [f32],
    morph: &'a [f32],
    released: bool,
    /// The one value of each that does not move over the whole block.
    held: Option<Setting>,
}

struct Core {
    model: Model,
    mode: Mode,
    sample_rate: f32,
    coefs: [Vec<f32>; COEFS],
    held: Option<Setting>,
    /// The integrators: `[state][side]`, four of them in the ladder and in the
    /// clean 24 dB filter (its first section's, its second's).
    state: [[f32; 2]; 4],
    /// The clean filter's energy a sample ago.
    energy: [f32; 2],
    comb: [CombLine; 2],
    dc_keep: f32,
}

/// What a filter's loop computes with: one side in a float, or both in the first
/// lanes of a vector for the same price.
trait Lanes:
    Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self>
{
    const STEREO: bool;
    fn all(x: f32) -> Self;
    fn sides(x: [f32; 2]) -> Self;
    fn parts(self) -> [f32; 2];
    fn least(self, other: Self) -> Self;
    fn most(self, other: Self) -> Self;
}

impl Lanes for f32 {
    const STEREO: bool = false;
    #[inline(always)]
    fn all(x: f32) -> f32 {
        x
    }
    #[inline(always)]
    fn sides(x: [f32; 2]) -> f32 {
        x[0]
    }
    #[inline(always)]
    fn parts(self) -> [f32; 2] {
        [self; 2]
    }
    #[inline(always)]
    fn least(self, other: f32) -> f32 {
        self.at_most(other)
    }
    #[inline(always)]
    fn most(self, other: f32) -> f32 {
        self.at_least(other)
    }
}

impl Lanes for f32x4 {
    const STEREO: bool = true;
    #[inline(always)]
    fn all(x: f32) -> f32x4 {
        f32x4::splat(x)
    }
    #[inline(always)]
    fn sides(x: [f32; 2]) -> f32x4 {
        f32x4::from_array([x[0], x[1], 0.0, 0.0])
    }
    #[inline(always)]
    fn parts(self) -> [f32; 2] {
        let [l, r, ..] = self.to_array();
        [l, r]
    }
    #[inline(always)]
    fn least(self, other: f32x4) -> f32x4 {
        self.simd_min(other)
    }
    #[inline(always)]
    fn most(self, other: f32x4) -> f32x4 {
        self.simd_max(other)
    }
}

/// `x` held at +-1 by a cubic: only a third harmonic until it is full.
#[inline(always)]
fn saturate<V: Lanes>(x: V) -> V {
    let x = x.most(V::all(-1.5)).least(V::all(1.5));
    x - x * x * x * V::all(4.0 / 27.0)
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let longest = (ctx.sample_rate / COMB_LOW_HZ) as usize + 4;
        Core {
            model: Model::Clean12,
            mode: Mode::Low,
            sample_rate: ctx.sample_rate,
            coefs: std::array::from_fn(|_| vec![0.0; ctx.block_size]),
            held: None,
            state: [[0.0; 2]; 4],
            energy: [0.0; 2],
            comb: [CombLine::new(longest), CombLine::new(longest)],
            dc_keep: 1.0 - kit::one_pole(8.0, ctx.sample_rate),
        }
    }

    fn start(&mut self, model: Model, mode: Mode, sounding: bool) {
        self.model = model;
        self.mode = mode;
        self.held = None;
        self.state = [[0.0; 2]; 4];
        self.energy = [0.0; 2];
        if self.is_comb() {
            for line in &mut self.comb {
                line.clear(sounding);
            }
        }
    }

    fn is_comb(&self) -> bool {
        matches!(self.model, Model::Comb | Model::CombOdd)
    }

    fn is_ladder(&self) -> bool {
        matches!(self.model, Model::Ladder12 | Model::Ladder24)
    }

    /// Works out the coefficients of frames `from..to`, or of the whole block at
    /// once if nothing moves.
    fn prepare(&mut self, settings: &Settings<'_>, from: usize, to: usize) {
        if settings.held.is_some() && settings.held == self.held {
            return;
        }
        self.held = settings.held;
        let (hz, resonance, morph) = (
            &settings.hz[from..to],
            &settings.resonance[from..to],
            &settings.morph[from..to],
        );
        // One value, and the rest is copies of it.
        let one = if settings.held.is_some() {
            1
        } else {
            to - from
        };
        let (hz, resonance, morph) = (&hz[..one], &resonance[..one], &morph[..one]);
        let released = settings.released;
        if self.is_comb() {
            self.comb_coefs(hz, resonance, morph, from);
        } else if self.is_ladder() {
            self.blend_coefs(resonance, morph, from);
            self.ladder_coefs(hz, resonance, released, from);
        } else {
            self.blend_coefs(resonance, morph, from);
            self.clean_coefs(hz, resonance, released, from);
        }
        if settings.held.is_some() {
            for coef in &mut self.coefs {
                let value = coef[from];
                coef.fill(value);
            }
        }
    }

    fn blend_coefs(&mut self, resonance: &[f32], morph: &[f32], from: usize) {
        let mode = self.mode;
        let ladder = self.is_ladder();
        let open = self.open_damping();
        let [.., dry, low, band, high, notch] = &mut self.coefs;
        let n = morph.len();
        let (dry, low) = (&mut dry[from..from + n], &mut low[from..from + n]);
        let (band, high) = (&mut band[from..from + n], &mut high[from..from + n]);
        let notch = &mut notch[from..from + n];
        for i in 0..n {
            let blend = mode.blend(morph[i]);
            let r = resonance[i];
            // The band is as loud as its input at the cutoff. With resonance it
            // narrows: its peak rises by about half of what its width loses, so
            // that noise and single notes both keep their level. Near the top the
            // energy holds it, and an oscillation is to be as loud as the low's.
            let full = if ladder {
                1.0
            } else {
                let r2 = r * r;
                let full = open * (1.0 - 0.75 * r);
                full + r2 * r2 * r2 * r2 * (0.9 - full)
            };
            dry[i] = blend.dry;
            // A bell on the sound as it is, flat without resonance.
            band[i] = blend.band * (full + blend.dry * (r - full));
            low[i] = blend.low;
            // Its resonance has no bass above it to stay level with.
            high[i] = blend.high * (1.0 - 0.12 * r);
            notch[i] = blend.notch;
        }
        if !ladder {
            // Low and high add up to the notch.
            for i in 0..n {
                low[i] += notch[i];
                high[i] += notch[i];
            }
        }
    }

    /// The damping of the clean filter's resonant section without resonance.
    fn open_damping(&self) -> f32 {
        // (A bell has no slope: one section does it.)
        if self.model == Model::Clean24 && self.mode != Mode::Peak {
            SECOND_DAMP
        } else {
            ONE_DAMP
        }
    }

    fn clean_coefs(&mut self, hz: &[f32], resonance: &[f32], released: bool, from: usize) {
        let n = hz.len();
        let angle = std::f32::consts::PI / self.sample_rate;
        let open = self.open_damping();
        // The least damping per sample that is silent `RELEASE_SECONDS` later.
        let least = if released {
            6.9 / (RELEASE_SECONDS * self.sample_rate)
        } else {
            f32::NEG_INFINITY
        };
        let [sc, ss, cc, damp, limit, first, ..] = &mut self.coefs;
        let (sc, ss) = (&mut sc[from..from + n], &mut ss[from..from + n]);
        let (cc, first) = (&mut cc[from..from + n], &mut first[from..from + n]);
        let (damp, limit) = (&mut damp[from..from + n], &mut limit[from..from + n]);
        for i in 0..n {
            let x = hz[i] * angle;
            let (s, c) = (sine(x), sine(std::f32::consts::FRAC_PI_2 - x));
            sc[i] = s * c;
            ss[i] = s * s;
            cc[i] = c * c;
            first[i] = 1.0 / (1.0 + FIRST_DAMP * s * c);
            let r = resonance[i];
            let (r2, left) = (r * r, 1.0 - r);
            let r8 = r2 * r2 * r2 * r2;
            let k = open * left * left * (1.0 + r) - OSCILLATE * r8;
            damp[i] = k.at_least(least / sc[i]);
            limit[i] = r2 * (OSCILLATE / OSCILLATE_ENERGY);
        }
    }

    /// What the ladder takes its input down by, so that its saturation is where a
    /// sound of the usual level just leans on it, and how late in its travel the
    /// resonance sets in. Two stages pass twice the peak of four.
    fn ladder_voice(&self) -> (f32, f32) {
        if self.model == Model::Ladder12 {
            (0.65, 0.6)
        } else {
            (0.45, 0.4)
        }
    }

    fn ladder_coefs(&mut self, hz: &[f32], resonance: &[f32], released: bool, from: usize) {
        let n = hz.len();
        let angle = std::f32::consts::PI / self.sample_rate;
        let settle = if released {
            17.6 / RELEASE_SECONDS
        } else {
            -1e9
        };
        let (level, curve) = self.ladder_voice();
        // How much further up than the low the band is taken, at full resonance.
        let above = if self.model == Model::Ladder24 {
            3.0
        } else {
            1.0
        };
        let [stage, feedback, solve, input, .., low, band, _, notch] = &mut self.coefs;
        let (stage, feedback) = (&mut stage[from..from + n], &mut feedback[from..from + n]);
        let (solve, input) = (&mut solve[from..from + n], &mut input[from..from + n]);
        let (low, band) = (&low[from..from + n], &mut band[from..from + n]);
        let notch = &notch[from..from + n];
        for i in 0..n {
            let x = hz[i] * angle;
            let (s, c) = (sine(x), sine(std::f32::consts::FRAC_PI_2 - x));
            let g = s / (s + c);
            let r = resonance[i];
            // (A notch has nothing where the resonance is: all it would get from it
            // is a tilt.)
            let wanted = LADDER_FEEDBACK * r * (1.0 - curve + curve * r) * (1.0 - 0.6 * notch[i]);
            let k = wanted.at_most(4.0 - settle / hz[i]);
            let g2 = g * g;
            stage[i] = g;
            feedback[i] = k;
            solve[i] = 1.0 / (1.0 + k * g2 * g2);
            // The feedback takes the bass down by 1 + k. The input puts it back
            // where the bass is the sound; a notch has two sides to share it. The
            // band is tapped where the signal is larger: it goes in louder and comes
            // out softer, to saturate and to oscillate at the level the low does.
            let louder = 1.0 + above * r * r;
            let share = band[i].at_most(1.0) * (louder - 1.0);
            input[i] = level * (1.0 + low[i] * k + notch[i] * ((1.0 + k).sqrt() - 1.0) + share);
            band[i] /= louder;
        }
    }

    fn comb_coefs(&mut self, hz: &[f32], resonance: &[f32], morph: &[f32], from: usize) {
        let n = hz.len();
        let rate = self.sample_rate;
        let odd = self.model == Model::CombOdd;
        // Every odd harmonic: half the way round, and back upside down.
        let (turns, sign) = if odd { (0.5, -1.0) } else { (1.0, 1.0) };
        let highest = if odd {
            5_500.0f32.min(0.125 * rate)
        } else {
            10_000.0f32.min(0.25 * rate)
        };
        let [tap, pass, dull, around, into, delay, ..] = &mut self.coefs;
        let (tap, pass) = (&mut tap[from..from + n], &mut pass[from..from + n]);
        let (dull, around) = (&mut dull[from..from + n], &mut around[from..from + n]);
        let (into, delay) = (&mut into[from..from + n], &mut delay[from..from + n]);
        for i in 0..n {
            let f = hz[i].at_least(COMB_LOW_HZ).at_most(highest);
            let turn = f / rate;
            let w = turn * std::f32::consts::TAU;
            let whole = turns / turn;
            // From 10 ms to 30 s until it is 60 dB down, whatever the pitch: what is
            // left after a round, and what is lost.
            let seconds = 0.01 * kit::exp2(11.55 * resonance[i]);
            let time = whole / rate;
            let hold = kit::exp2(-9.965_784 * time / seconds) * (10.0 * resonance[i]).at_most(1.0);
            let lost = 1.0 - hold;
            // The damping, as in a string: a one-pole low-pass takes a share of
            // that loss at the pitch, and n^2 times as much at harmonic n. So the
            // sound gets duller as it rings, high notes and low ones alike.
            let share = 0.9 * kit::exp2(13.3 * (morph[i] - 1.0));
            let corner = turn / (2.0 * share * lost + 1e-9).sqrt();
            let a = kit::exp2(-std::f32::consts::TAU * std::f32::consts::LOG2_E * corner);
            let half = kit::sin_cycle(0.5 * turn);
            let bend = 2.0 * a * half * half;
            let gain = (1.0 - a) / ((1.0 - a) * (1.0 - a) + 2.0 * bend).sqrt();
            // It delays as well (its phase over the frequency); the line is as
            // much shorter.
            let t = a * kit::sin_cycle(turn) / (1.0 - a + bend);
            let late = t * (15.0 + 4.0 * t * t) / (15.0 + 9.0 * t * t) / w;
            let d = whole - late;
            // (Truncated: it is positive, and `floor` is a library call.)
            let k = (d - 0.5) as i32 as f32;
            let rest = d - k;
            delay[i] = d;
            tap[i] = k;
            // A first-order all-pass delays by the rest, exactly so at the pitch.
            pass[i] = sine(0.5 * w * (1.0 - rest)) / sine(0.5 * w * (1.0 + rest));
            dull[i] = a;
            around[i] = sign * (hold / gain).at_most(0.999_99);
            // Noise through a comb gets louder by 1 / sqrt(1 - g^2): taken back,
            // but only so far, or a pluck would leave nothing in a long string.
            into[i] = (1.0 - 0.9 * hold * hold).sqrt();
        }
    }

    /// The filter's frames `from..to`, in place; `right` is empty for a mono sound.
    fn run(&mut self, from: usize, to: usize, left: &mut [f32], right: &mut [f32]) {
        let two = self.model == Model::Clean24 && self.mode != Mode::Peak;
        let stereo = !right.is_empty();
        match self.model {
            Model::Clean12 | Model::Clean24 => match (stereo, two) {
                (false, false) => self.clean::<f32, false>(from, to, left, right),
                (false, true) => self.clean::<f32, true>(from, to, left, right),
                (true, false) => self.clean::<f32x4, false>(from, to, left, right),
                (true, true) => self.clean::<f32x4, true>(from, to, left, right),
            },
            Model::Ladder12 | Model::Ladder24 => match (stereo, self.model) {
                (false, Model::Ladder12) => self.ladder::<f32, false>(from, to, left, right),
                (false, _) => self.ladder::<f32, true>(from, to, left, right),
                (true, Model::Ladder12) => self.ladder::<f32x4, false>(from, to, left, right),
                (true, _) => self.ladder::<f32x4, true>(from, to, left, right),
            },
            Model::Comb | Model::CombOdd => {
                let coef = |index: usize| &self.coefs[index][from..to];
                let coefs = [TAP, PASS, DULL, LOOP, INTO, DELAY].map(coef);
                for (line, audio) in self.comb.iter_mut().zip([left, right]) {
                    if !audio.is_empty() {
                        line.run(coefs, self.dc_keep, audio);
                    }
                }
            }
        }
    }

    /// The state variable filter. Its two integrators are band and low; with the
    /// input still, `band^2 + low^2` only falls while the damping is positive,
    /// however the cutoff moves: that is why nothing can blow it up.
    fn clean<V: Lanes, const TWO: bool>(
        &mut self,
        from: usize,
        to: usize,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let n = to - from;
        let coef = |index: usize| &self.coefs[index][from..to];
        let (sc, ss, cc) = (coef(SC), coef(SS), coef(CC));
        let (damp, limit, first) = (coef(DAMP), coef(LIMIT), coef(FIRST));
        let (dry, low, band, high) = (coef(DRY), coef(LOW), coef(BAND), coef(HIGH));
        let left = &mut left[..n];
        let right = &mut right[..if V::STEREO { n } else { 0 }];
        let [mut b1, mut l1, mut b2, mut l2] = self.state.map(V::sides);
        let mut energy = V::sides(self.energy);
        let (one, half) = (V::all(1.0), V::all(0.5));
        for i in 0..n {
            let mut x = V::sides([left[i], if V::STEREO { right[i] } else { 0.0 }]);
            let (low, high) = (low[i], high[i]);
            if TWO {
                let d = 2.0 * first[i];
                let across = V::all(sc[i] * d);
                let up = x - l1;
                let b = V::all(cc[i] * d - 1.0) * b1 + across * up;
                let l = l1 + (across * b1 + V::all(ss[i] * d) * up);
                let (v1, v2) = (half * (b1 + b), half * (l1 + l));
                (b1, l1) = (b, l);
                // What is neither low nor high (nor both, a notch) is the band.
                let share = FIRST_DAMP * (1.0 - low.at_least(high));
                let top = x - V::all(FIRST_DAMP) * v1 - v2;
                x = V::all(low) * v2 + V::all(share) * v1 + V::all(high) * top;
            }
            // The energy of a sample ago: the division need not wait for the
            // state, and the loop is as short as a linear filter's. Never more
            // damping than two real poles have: with a wild cutoff, more would
            // leave through the high output.
            let k = (V::all(damp[i]) + V::all(limit[i]) * energy).least(V::all(2.0));
            energy = b2 * b2 + l2 * l2;
            let d = V::all(2.0) / (one + k * V::all(sc[i]));
            let across = V::all(sc[i]) * d;
            let up = x - l2;
            let b = (V::all(cc[i]) * d - one) * b2 + across * up;
            let l = l2 + (across * b2 + V::all(ss[i]) * d * up);
            let (v1, v2) = (half * (b2 + b), half * (l2 + l));
            (b2, l2) = (b, l);
            let top = x - k * v1 - v2;
            let out = (V::all(dry[i]) * x + V::all(low) * v2)
                + (V::all(band[i]) * v1 + V::all(high) * top);
            let [l, r] = out.parts();
            left[i] = l;
            if V::STEREO {
                right[i] = r;
            }
        }
        self.state = [b1, l1, b2, l2].map(V::parts);
        self.energy = energy.parts();
    }

    /// The ladder. With `g` a stage's gain now and `h = 1 - g` what its state
    /// brings, the last stage is `g^4 u + sum`, which solves the loop for the
    /// input `u` of the first; then every stage is known at once.
    fn ladder<V: Lanes, const FOUR: bool>(
        &mut self,
        from: usize,
        to: usize,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let n = to - from;
        let coef = |index: usize| &self.coefs[index][from..to];
        let (stage, feedback) = (coef(STAGE), coef(FEEDBACK));
        let (solve, input) = (coef(SOLVE), coef(INPUT));
        let (dry, low, band) = (coef(DRY), coef(LOW), coef(BAND));
        let (high, notch) = (coef(HIGH), coef(NOTCH));
        let left = &mut left[..n];
        let right = &mut right[..if V::STEREO { n } else { 0 }];
        let [mut z0, mut z1, mut z2, mut z3] = self.state.map(V::sides);
        let out = 1.0 / self.ladder_voice().0;
        let two = V::all(2.0);
        for i in 0..n {
            let x = V::sides([left[i], if V::STEREO { right[i] } else { 0.0 }]);
            let g = stage[i];
            let g2 = g * g;
            let (g3, g4) = (g2 * g, g2 * g2);
            let h = V::all(1.0 - g);
            let (g, g2, g3, g4) = (V::all(g), V::all(g2), V::all(g3), V::all(g4));
            let s1 = h * z0;
            let s2 = h * z1 + g * s1;
            let s3 = h * z2 + g * s2;
            let sum = h * ((z3 + g * z2) + (g2 * z1 + g3 * z0));
            let u = saturate((x * V::all(input[i]) - V::all(feedback[i]) * sum) * V::all(solve[i]));
            let (y1, y2) = (g * u + s1, g2 * u + s2);
            let (y3, y4) = (g3 * u + s3, g4 * u + sum);
            z0 = two * y1 - z0;
            z1 = two * y2 - z1;
            z2 = two * y3 - z2;
            z3 = two * y4 - z3;
            // With p for a stage: low p^2 or p^4, high (1 - p)^2 or its square,
            // band p (1 - p) likewise, notch 1 - 2p + 2p^2 likewise.
            let (lows, bands, tops, notches) = if FOUR {
                let (four, six) = (V::all(4.0), V::all(6.0));
                (
                    y4,
                    four * ((y2 - two * y3) + y4),
                    (u + y4) - four * (y1 + y3) + six * y2,
                    u - four * (y1 - y4) + V::all(8.0) * (y2 - y3),
                )
            } else {
                let top = (u - two * y1) + y2;
                (y2, two * (y1 - y2), top, top + y2)
            };
            let mix = (V::all(low[i]) * lows + V::all(band[i]) * bands)
                + (V::all(high[i]) * tops + V::all(notch[i]) * notches);
            let [l, r] = (V::all(dry[i]) * x + V::all(out) * mix).parts();
            left[i] = l;
            if V::STEREO {
                right[i] = r;
            }
        }
        self.state = [z0, z1, z2, z3].map(V::parts);
    }

    /// A note starts at frame `at`: a filter set to oscillate does so from here, at
    /// its full level and from the zero crossing of its sine, instead of waiting for
    /// something to grow from. One that still sounds goes on as it is.
    fn strike(&mut self, at: usize) {
        if self.is_comb() {
            return;
        }
        let coef = |index: usize| self.coefs[index][at];
        let (low, band, high) = (coef(LOW), coef(BAND), coef(HIGH));
        if self.is_ladder() {
            let k = coef(FEEDBACK);
            if k <= 4.0 {
                return;
            }
            // The saturator passes a sine of level a with a gain of 1 - a^2 / 9; it
            // goes on by itself where that times k is 4.
            let level = 3.0 * (1.0 - 4.0 / k).sqrt() / k;
            // Each stage is 45 degrees behind the one before and 3 dB down.
            let stage = |phase: f32| {
                let root = std::f32::consts::SQRT_2;
                [(0.375, 2.0 * root), (0.25, 2.0), (0.125, root), (0.0, 1.0)]
                    .map(|(turn, gain)| level * gain * kit::sin_cycle(phase + turn))
            };
            let four = self.model == Model::Ladder24;
            let out = |[y1, y2, y3, y4]: [f32; 4]| {
                let bands = if four {
                    4.0 * (y2 - 2.0 * y3 + y4)
                } else {
                    2.0 * (y1 - y2)
                };
                let lows = if four { y4 } else { y2 };
                // At the cutoff all that comes through a stage and all that does
                // not are a quarter turn apart: high is low upside down.
                (low - high) * lows + band * bands
            };
            let (now, quarter) = (out(stage(0.0)), out(stage(0.25)));
            let phase = -now.atan2(quarter) / std::f32::consts::TAU;
            let start = stage(phase);
            for s in 0..2 {
                let loudest = self
                    .state
                    .iter()
                    .fold(0.0f32, |m, z| z[s].abs().at_least(m));
                if loudest < 0.1 * level {
                    for (state, y) in self.state.iter_mut().zip(start) {
                        state[s] = y;
                    }
                }
            }
        } else {
            let k = coef(DAMP);
            if k >= 0.0 {
                return;
            }
            let level = (-k / coef(LIMIT)).sqrt();
            let (sine, cosine) = (low - high, band);
            let size = (sine * sine + cosine * cosine).sqrt().at_least(1e-3);
            for s in 0..2 {
                if self.energy[s] < 0.01 * level * level {
                    self.state[2][s] = level * sine / size;
                    self.state[3][s] = -level * cosine / size;
                    self.energy[s] = level * level;
                }
            }
        }
    }

    fn flush(&mut self) {
        for state in &mut self.state {
            kit::flush(state);
        }
        kit::flush(&mut self.energy);
        for line in &mut self.comb {
            kit::flush(&mut line.state);
            kit::flush(&mut line.dc);
            kit::flush(&mut line.lean);
        }
    }
}

/// One side of the comb.
struct CombLine {
    line: kit::DelayLine,
    /// The all-pass's last input and output, the damping filter's.
    state: [f32; 3],
    /// A high-pass before the loop: what does not move would go round in it for
    /// as long as the lowest note, unheard.
    dc: [f32; 2],
    /// The same behind it: a sound that is not alike up and down leans on the limiter
    /// with one side, and what that adds goes round as well.
    lean: [f32; 2],
    tap: f32,
}

impl CombLine {
    fn new(longest: usize) -> CombLine {
        CombLine {
            line: kit::DelayLine::new(longest),
            state: [0.0; 3],
            dc: [0.0; 2],
            lean: [0.0; 2],
            tap: 0.0,
        }
    }

    /// Empties the line. In the middle of a sound it starts from where that is: the
    /// jump from nothing would go round and round.
    fn clear(&mut self, sounding: bool) {
        self.line.clear();
        self.state = [0.0; 3];
        self.dc = [if sounding { f32::NAN } else { 0.0 }, 0.0];
        self.lean = [0.0; 2];
        self.tap = 0.0;
    }

    fn run(&mut self, coefs: [&[f32]; 6], dc_keep: f32, audio: &mut [f32]) {
        let n = audio.len();
        let [tap, pass, dull, around, into, delay] = coefs.map(|c| &c[..n]);
        let line = &mut self.line;
        let [mut x1, mut y1, mut low] = self.state;
        let [mut before, mut input] = self.dc;
        if before.is_nan() {
            before = audio[0];
        }
        let [mut last, mut level] = self.lean;
        for i in 0..n {
            // The line's newest sample is one frame old: tap 0 is a delay of 1.
            let k = tap[i].at_least(1.0) as usize - 1;
            if tap[i] != self.tap {
                // Another tap: the all-pass goes on as if it had always been
                // there. Its last output is read between two samples.
                self.tap = tap[i];
                x1 = line.tap(k + 1);
                y1 = line.linear(delay[i]);
            }
            let x = line.tap(k);
            let y = pass[i] * (x - y1) + x1;
            (x1, y1) = (x, y);
            low = y + dull[i] * (low - y);
            input = (audio[i] - before) + dc_keep * input;
            before = audio[i];
            let sum = into[i] * input + around[i] * low;
            // Straight up to 0.9, then bent to stay under 1.5: a limiter that
            // touched quiet sounds would eat a long note.
            let over = (sum.abs() - 0.9).at_least(0.0);
            let held = sum.abs().at_most(0.9) + over / (1.0 + over * (1.0 / 0.6));
            let out = held.copysign(sum);
            line.write(out);
            level = (out - last) + dc_keep * level;
            last = out;
            audio[i] = level;
        }
        self.state = [x1, y1, low];
        self.dc = [before, input];
        self.lean = [last, level];
    }
}

// ---------------------------------------------------------------------------
// Drive

/// The saturation before the filter, at twice the rate: `x / sqrt(1 + (a x)^2)`,
/// averaged between samples as the shaper's curves are, with the level of a sound
/// of the usual loudness made up. `a` is 0 for a drive of 0: a straight wire.
struct Overdrive {
    rate: Halfband,
    last: f32,
}

/// How bent the curve is for a drive of 0 to 1.
#[inline(always)]
fn bend(drive: f32) -> f32 {
    kit::exp2(4.3 * drive) - 1.0
}

impl Overdrive {
    fn new() -> Overdrive {
        Overdrive {
            rate: Halfband::new(),
            last: 0.0,
        }
    }

    fn reset(&mut self) {
        self.rate.reset();
        self.last = 0.0;
    }

    /// The driven sound of `x`, at most [`CHUNK`] frames.
    fn run(&mut self, x: &[f32], drive: &[f32], out: &mut [f32]) {
        let n = x.len();
        let (mut even, mut odd) = ([0.0f32; CHUNK], [0.0f32; CHUNK + 1]);
        let even = &mut even[..n];
        let odd = &mut odd[..=n];
        odd[0] = self.last;
        self.rate.up(x, even, &mut odd[1..]);
        self.last = odd[n];
        let (mut squared, mut makeup) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
        let (squared, makeup) = (&mut squared[..n], &mut makeup[..n]);
        for i in 0..n {
            let a = bend(drive[i]);
            squared[i] = a * a;
            makeup[i] = (1.0 + a * a * 0.09).sqrt();
        }
        let curve = |a2: f32, a: f32, b: f32| {
            (a + b) / ((1.0 + a2 * a * a).sqrt() + (1.0 + a2 * b * b).sqrt())
        };
        let (mut wet0, mut wet1) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
        let (wet0, wet1) = (&mut wet0[..n], &mut wet1[..n]);
        let (before, after) = (&odd[..n], &odd[1..=n]);
        for i in 0..n {
            wet0[i] = makeup[i] * curve(squared[i], before[i], even[i]);
        }
        for i in 0..n {
            wet1[i] = makeup[i] * curve(squared[i], even[i], after[i]);
        }
        self.rate.down(wet0, wet1, out);
    }
}

// ---------------------------------------------------------------------------
// The module

pub struct ZdfFilter {
    model: Model,
    mode: Mode,
    cutoff: Lane,
    resonance: Lane,
    drive: Lane,
    morph: Lane,
    key_track: Lane,
    gain: Lane,
    sample_rate: f32,
    highest_hz: f32,
    hz: Vec<f32>,
    /// What the linear frequency modulation adds and multiplies by.
    add: Vec<f32>,
    mul: Vec<f32>,
    gate: Gate,
    /// Two filters: a change of the model or the mode fades from the old one to
    /// the new.
    cores: [Core; 2],
    playing: usize,
    fading: usize,
    fade_frames: usize,
    started: bool,
    faded: [Vec<f32>; 2],
    overdrive: [Overdrive; 2],
    /// How much of the driven sound is in the filter's input.
    driven: f32,
}

impl VoiceModule for ZdfFilter {
    const SPEC: NodeSpec = NodeSpec::module(
        "zdf_filter",
        "Filter",
        Category::Filter,
        &[
            audio_in(PortId::AudioInput0, "In"),
            audio_in(PortId::AudioInput1, "Right in"),
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            modulated(PortId::CutoffMod, "Cutoff (0.1 = 1 octave)"),
            modulated(PortId::ResonanceMod, "Resonance"),
            modulated(PortId::ParamMod1, "Drive"),
            modulated(PortId::ParamMod2, "Morph"),
            modulated(PortId::FrequencyMod, "Cutoff FM"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration(
                "model",
                "Model",
                &[
                    "Clean 12 dB",
                    "Clean 24 dB",
                    "Ladder 12 dB",
                    "Ladder 24 dB",
                    "Comb",
                    "Comb, odd",
                ],
                1,
            ),
            ParamSpec::enumeration(
                "mode",
                "Mode",
                &[
                    "Low",
                    "Band",
                    "High",
                    "Notch",
                    "Peak",
                    "Morph low-band-high",
                    "Morph low-notch-high",
                ],
                0,
            ),
            ParamSpec::float("cutoff", "Cutoff", 20.0, 20_480.0, 20_480.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::CutoffMod),
            ParamSpec::float("resonance", "Resonance", 0.0, 1.0, 0.0)
                .modulated_by(PortId::ResonanceMod),
            ParamSpec::float("drive", "Drive", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod1),
            ParamSpec::float("morph", "Morph", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod2),
            ParamSpec::float("key_track", "Key tracking", 0.0, 1.0, 0.0),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 1.0).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let room = || vec![0.0; ctx.block_size];
        ZdfFilter {
            model: Model::Clean12,
            mode: Mode::Low,
            cutoff: lane(CUTOFF),
            resonance: lane(RESONANCE),
            drive: lane(DRIVE),
            morph: lane(MORPH),
            key_track: lane(KEY_TRACK),
            gain: lane(GAIN),
            sample_rate: ctx.sample_rate,
            highest_hz: (0.49 * ctx.sample_rate).at_most(23_000.0),
            hz: room(),
            add: room(),
            mul: room(),
            gate: Gate::default(),
            cores: [Core::new(ctx), Core::new(ctx)],
            playing: 0,
            fading: 0,
            fade_frames: (0.01 * ctx.sample_rate) as usize,
            started: false,
            faded: [room(), room()],
            overdrive: [Overdrive::new(), Overdrive::new()],
            driven: 0.0,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            MODEL => self.model = MODELS[(value as usize).min(MODELS.len() - 1)],
            MODE => self.mode = MODES[(value as usize).min(MODES.len() - 1)],
            CUTOFF => self.cutoff.set(value),
            RESONANCE => self.resonance.set(value),
            DRIVE => self.drive.set(value),
            MORPH => self.morph.set(value),
            KEY_TRACK => self.key_track.set(value),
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
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let stereo = kit::connected(inputs, PortId::AudioInput1);
        load(inputs, PortId::AudioInput0, left);
        if stereo {
            load(inputs, PortId::AudioInput1, right);
        }
        self.overdrive(inputs, left, stereo.then_some(&mut *right));
        self.track(inputs, frames);

        let hz = &self.hz[..frames];
        let resonance = self.resonance.fill(inputs, frames);
        let morph = self.morph.fill(inputs, frames);

        let first = !self.started;
        self.started = true;
        let wanted = (self.model, self.mode);
        let current = &self.cores[self.playing];
        if first {
            self.cores[self.playing].start(wanted.0, wanted.1, false);
        } else if self.fading == 0 && (current.model, current.mode) != wanted {
            self.playing ^= 1;
            self.cores[self.playing].start(wanted.0, wanted.1, true);
            self.fading = self.fade_frames;
        }
        let fading = self.fading;
        if fading > 0 {
            self.faded[0][..frames].copy_from_slice(left);
            if stereo {
                self.faded[1][..frames].copy_from_slice(right);
            }
        }

        // The gate matters to a filter that oscillates, and its edges are looked
        // for only then.
        let gate = PortId::CombinedGate;
        let gated = kit::connected(inputs, gate);
        let rings = resonance.iter().fold(false, |any, r| any | (*r > 0.8));
        let still = steady(hz).zip(steady(resonance)).zip(steady(morph));
        // Frames of the right side, or nothing of it.
        let side = |from: usize, to: usize| if stereo { from..to } else { 0..0 };
        let mut from = 0;
        let mut struck = false;
        while from < frames {
            let released = gated && !self.gate.is_on();
            let look = if rings {
                from + struck as usize
            } else {
                frames - 1
            };
            let edge = self.gate.next(inputs, gate, look.max(from), frames);
            let (to, edge) = match edge {
                Some((at, edge)) if rings => (at, Some(edge)),
                _ => (frames, None),
            };
            let settings = Settings {
                hz,
                resonance,
                morph,
                released: released && rings,
                held: still.map(|((hz, resonance), morph)| Setting {
                    hz,
                    resonance,
                    morph,
                    released: released && rings,
                }),
            };
            if to > from {
                let core = &mut self.cores[self.playing];
                core.prepare(&settings, from, to);
                if struck {
                    core.strike(from);
                }
                core.run(from, to, &mut left[from..to], &mut right[side(from, to)]);
                if fading > 0 {
                    let core = &mut self.cores[self.playing ^ 1];
                    core.prepare(&settings, from, to);
                    let [l, r] = &mut self.faded;
                    core.run(from, to, &mut l[from..to], &mut r[side(from, to)]);
                }
            }
            struck = edge == Some(Edge::On);
            from = to;
        }

        if fading > 0 {
            let step = 1.0 / self.fade_frames as f32;
            let fade = |out: &mut [f32], old: &[f32]| {
                for (i, (o, old)) in out.iter_mut().zip(old).enumerate() {
                    let weight = step * fading.saturating_sub(i + 1) as f32;
                    *o += weight * (old - *o);
                }
            };
            fade(left, &self.faded[0]);
            if stereo {
                fade(right, &self.faded[1]);
            }
            self.fading = fading.saturating_sub(frames);
            self.cores[self.playing ^ 1].flush();
        }
        self.cores[self.playing].flush();

        let gain = self.gain.fill(inputs, frames);
        if steady(gain) != Some(1.0) {
            for i in 0..frames {
                left[i] *= gain[i];
            }
            if stereo {
                for i in 0..frames {
                    right[i] *= gain[i];
                }
            }
        }
        if !stereo {
            right.copy_from_slice(left);
        }
    }

    fn reset(&mut self) {
        self.started = false;
        self.fading = 0;
        self.driven = 0.0;
        self.gate.reset();
        for overdrive in &mut self.overdrive {
            overdrive.reset();
        }
        for lane in [
            &mut self.cutoff,
            &mut self.resonance,
            &mut self.drive,
            &mut self.morph,
            &mut self.key_track,
            &mut self.gain,
        ] {
            lane.snap();
        }
    }

    fn bypass(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        pass_stereo(inputs, outputs, frames);
    }
}

/// An input as the filter takes it. The offset, far below anything heard, keeps a tail
/// out of the denormals, and its cube in the saturation too.
fn load(inputs: &Inputs<'_>, port: PortId, out: &mut [f32]) {
    kit::mix_input(inputs, port, out);
    for x in out {
        *x = kit::sound(*x) + 1e-12;
    }
}

impl ZdfFilter {
    /// The block's cutoffs in Hz: the setting with its modulation, moved by the note
    /// as far as key tracking says, and by the linear modulation.
    fn track(&mut self, inputs: &Inputs<'_>, frames: usize) {
        let hz = &mut self.hz[..frames];
        hz.copy_from_slice(self.cutoff.fill(inputs, frames));
        let track = self.key_track.fill(inputs, frames);
        let pitch = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) => source.buffer,
            _ => &[],
        };
        if let Some(last) = pitch.last().filter(|_| track.iter().any(|t| *t != 0.0)) {
            let at = |i: usize| pitch.get(i).unwrap_or(last);
            match steady(&pitch[..frames.min(pitch.len())]).zip(steady(track)) {
                Some((pitch, track)) => {
                    let octaves = log2(pitch.at_least(1.0).at_most(1e6) / TRACK_HZ);
                    let ratio = kit::exp2(track * octaves);
                    for hz in hz.iter_mut() {
                        *hz *= ratio;
                    }
                }
                None => {
                    for (i, hz) in hz.iter_mut().enumerate() {
                        let octaves = log2(at(i).at_least(1.0).at_most(1e6) / TRACK_HZ);
                        *hz *= kit::exp2(track[i] * octaves);
                    }
                }
            }
        }
        let (add, mul) = (&mut self.add[..frames], &mut self.mul[..frames]);
        if kit::modulation(inputs, PortId::FrequencyMod, add, mul) {
            for i in 0..frames {
                hz[i] = (hz[i] + add[i]) * mul[i];
            }
        }
        for hz in hz.iter_mut() {
            *hz = hz.at_least(8.0).at_most(self.highest_hz);
        }
    }

    /// Saturates the input. A drive of 0 costs nothing: the way through the
    /// oversampling is faded in when it is turned up, for it is 17 frames longer.
    fn overdrive(&mut self, inputs: &Inputs<'_>, left: &mut [f32], right: Option<&mut [f32]>) {
        let frames = left.len();
        let drive = self.drive.fill(inputs, frames);
        let on = steady(drive) != Some(0.0);
        if !on && self.driven == 0.0 {
            return;
        }
        // A voice that starts driven has nothing to fade from.
        if !self.started {
            self.driven = 1.0;
        }
        let step = if on { 1.0 } else { -1.0 } / (0.005 * self.sample_rate);
        // The oversampling starts empty: its first frames, a step from nothing into the
        // middle of a sound, are waited for. (The half keeps the way off the 0 that
        // means off.)
        if self.driven == 0.0 {
            self.driven = -step * (Halfband::DELAY as f32 + 0.5);
        }
        let mut driven = self.driven;
        let sides = std::iter::once(left).chain(right);
        for (side, overdrive) in sides.zip(&mut self.overdrive) {
            driven = self.driven;
            for (x, drive) in side.chunks_mut(CHUNK).zip(drive.chunks(CHUNK)) {
                let mut wet = [0.0f32; CHUNK];
                let wet = &mut wet[..x.len()];
                overdrive.run(x, drive, wet);
                for (x, wet) in x.iter_mut().zip(wet) {
                    driven = if on {
                        (driven + step).at_most(1.0)
                    } else {
                        (driven + step).at_least(0.0)
                    };
                    *x += driven.at_least(0.0) * (*wet - *x);
                }
            }
        }
        self.driven = driven;
        if driven == 0.0 {
            for overdrive in &mut self.overdrive {
                overdrive.reset();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::shaper::probe::sine;
    use super::super::shaper::probe::*;
    use crate::traits::PortId;

    const NAMES: [&str; 6] = [
        "clean 12",
        "clean 24",
        "ladder 12",
        "ladder 24",
        "comb",
        "odd comb",
    ];

    /// A note for the filter alone: its gate opens at frame 0 and closes at `off`.
    fn note(rate: f32, set: &[(&str, f32)], hz: f32, x: &[f32], off: usize) -> Vec<f32> {
        let pitch = vec![hz; x.len()];
        let gate: Vec<f32> = (0..x.len())
            .map(|i| (i > 0 && i < off) as u8 as f32)
            .collect();
        let take = Take {
            module: "zdf_filter",
            rate,
            set,
            turn: &[],
            inputs: &[
                (PortId::AudioInput0, x),
                (PortId::GlobalFrequency, &pitch),
                (PortId::CombinedGate, &gate),
            ],
        };
        let [left, _] = take.play();
        left
    }

    /// How much louder the sine at `hz` is behind the filter, in dB, far below any
    /// saturation.
    fn response(set: &[(&str, f32)], hz: f32) -> f32 {
        let turn = (hz / RATE) as f64;
        let y = through("zdf_filter", set, &sine(turn, 1e-3, 38_400));
        db(level_at(&y[19_200..], turn) / 1e-3)
    }

    #[test]
    fn an_oscillating_filter_plays_in_tune_from_the_first_moment() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for model in 0..4 {
                for hz in [55.0, 440.0, 1_760.0, 7_040.0] {
                    let quiet = vec![0.0; (0.5 * rate) as usize];
                    let set = [
                        ("model", model as f32),
                        ("resonance", 1.0),
                        ("cutoff", 220.0),
                        ("key_track", 1.0),
                    ];
                    let y = note(rate, &set, hz, &quiet, usize::MAX);
                    let settled = &y[y.len() / 2..];
                    let name = NAMES[model];
                    let off = cents(settled, (hz / rate) as f64);
                    assert!(off.abs() < 0.5, "{name} {hz} Hz at {rate}: {off} cents");
                    let level = rms(settled);
                    assert!((0.25..0.5).contains(&level), "{name} {hz}: {level}");
                    let start = rms(&y[..(0.02 * rate) as usize]);
                    assert!(start > 0.7 * level, "{name} {hz}: starts at {start}");
                }
            }
        }
    }

    #[test]
    fn a_tenth_of_modulation_is_an_octave() {
        let quiet = vec![0.0; 24_000];
        let (gate, tenth) = (vec![1.0; quiet.len()], vec![0.1; quiet.len()]);
        let take = Take {
            module: "zdf_filter",
            rate: RATE,
            set: &[("resonance", 1.0), ("cutoff", 440.0)],
            turn: &[],
            inputs: &[
                (PortId::AudioInput0, &quiet),
                (PortId::CombinedGate, &gate),
                (PortId::CutoffMod, &tenth),
            ],
        };
        let [y, _] = take.play();
        let off = cents(&y[12_000..], (880.0 / RATE) as f64);
        assert!(off.abs() < 0.5, "{off} cents");
    }

    #[test]
    fn the_slopes_the_cutoff_and_the_bass_are_where_they_should_be() {
        for (model, at_cutoff, octave) in [
            (0, -3.0, 12.0),
            (1, -3.0, 24.0),
            (2, -6.0, 0.0),
            (3, -12.0, 0.0),
        ] {
            let name = NAMES[model];
            let set = |resonance: f32| {
                [
                    ("model", model as f32),
                    ("cutoff", 1_000.0),
                    ("resonance", resonance),
                ]
            };
            let there = response(&set(0.0), 1_000.0);
            assert!((there - at_cutoff).abs() < 0.3, "{name}: {there} dB");
            if octave > 0.0 {
                let slope = response(&set(0.0), 4_000.0) - response(&set(0.0), 8_000.0);
                assert!((slope - octave).abs() < 0.15 * octave, "{name}: {slope} dB");
            }
            // The bass stays, whatever the resonance; the peak grows with it.
            let mut last = there;
            for resonance in [0.3, 0.6, 0.9] {
                let bass = response(&set(resonance), 50.0);
                assert!(bass.abs() < 0.4, "{name} {resonance}: bass at {bass} dB");
                let peak = response(&set(resonance), 1_000.0);
                assert!(peak > last + 2.0, "{name} {resonance}: {peak} after {last}");
                last = peak;
            }
        }
    }

    #[test]
    fn the_modes_are_what_they_are_called() {
        for model in 0..4 {
            let set = |mode: f32, morph: f32| {
                let model = ("model", model as f32);
                [model, ("mode", mode), ("cutoff", 1_000.0), ("morph", morph)]
            };
            let at = |mode: f32| [100.0, 1_000.0, 10_000.0].map(|hz| response(&set(mode, 0.0), hz));
            let name = NAMES[model];
            let [low, middle, high] = at(1.0);
            assert!(
                low < -14.0 && middle.abs() < 0.5 && high < -14.0,
                "{name} band"
            );
            let [low, _, high] = at(2.0);
            assert!(low < -30.0 && high.abs() < 1.5, "{name} high");
            let [low, middle, high] = at(3.0);
            assert!(
                low.abs() < 1.5 && middle < -40.0 && high.abs() < 1.5,
                "{name} notch"
            );
            // A peak without resonance changes nothing.
            assert!(at(4.0).iter().all(|db| db.abs() < 0.1), "{name} peak");
            // The ends of a morph are the low and the high.
            for hz in [300.0, 3_000.0] {
                for mode in [5.0, 6.0] {
                    let low = response(&set(mode, 0.0), hz) - response(&set(0.0, 0.0), hz);
                    let high = response(&set(mode, 1.0), hz) - response(&set(2.0, 0.0), hz);
                    assert!(low.abs() < 0.05 && high.abs() < 0.05, "{name} {mode} {hz}");
                }
            }
        }
    }

    /// The cutoff swept over a saw, for every filter: no resonance may shout.
    #[test]
    fn no_setting_is_much_louder_than_what_goes_in() {
        let x = saw(110.0 / RATE as f64, 0.3, 36_000);
        let sweep: Vec<f32> = (0..x.len())
            .map(|i| 0.1 + 0.85 * i as f32 / x.len() as f32)
            .collect();
        for model in 0..6 {
            for mode in 0..5 {
                for resonance in [0.0, 0.5, 0.8, 1.0] {
                    let take = Take {
                        module: "zdf_filter",
                        rate: RATE,
                        set: &[
                            ("model", model as f32),
                            ("mode", mode as f32),
                            ("cutoff", 20.0),
                            ("resonance", resonance),
                        ],
                        turn: &[],
                        inputs: &[(PortId::AudioInput0, &x), (PortId::CutoffMod, &sweep)],
                    };
                    let [y, _] = take.play();
                    let name = NAMES[model];
                    for part in y.chunks(6_000) {
                        let level = db(rms(part) / 0.3);
                        assert!(level < 12.0, "{name} {mode} {resonance}: {level} dB");
                    }
                    assert!(peak(&y) < 1.8, "{name} {mode} {resonance}: {}", peak(&y));
                }
            }
        }
    }

    #[test]
    fn a_cutoff_that_jumps_at_random_every_sample_blows_nothing_up() {
        let mut seed = 1u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let x: Vec<f32> = (0..48_000).map(|_| 2.0 * random() - 1.0).collect();
        let jumps: Vec<f32> = (0..48_000).map(|_| random()).collect();
        for model in 0..6 {
            for mode in 0..5 {
                let take = Take {
                    module: "zdf_filter",
                    rate: RATE,
                    set: &[
                        ("model", model as f32),
                        ("mode", mode as f32),
                        ("cutoff", 20.0),
                        ("resonance", 1.0),
                    ],
                    turn: &[],
                    inputs: &[(PortId::AudioInput0, &x), (PortId::CutoffMod, &jumps)],
                };
                let [y, _] = take.play();
                assert!(peak(&y) < 12.0, "{} {mode}: {}", NAMES[model], peak(&y));
            }
        }
    }

    /// A burst of noise into the comb is a plucked string.
    #[test]
    fn the_comb_is_a_string_in_tune_that_rings_as_long_high_and_low() {
        for rate in [44_100.0, 96_000.0] {
            for model in [4.0, 5.0] {
                let mut times = Vec::new();
                for hz in [55.0, 220.0, 880.0, 2_637.0] {
                    for damping in [0.0, 0.7] {
                        let mut seed = 7u32;
                        let burst = (rate / hz) as usize;
                        let x: Vec<f32> = (0..(1.2 * rate) as usize)
                            .map(|i| {
                                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                                let noise = (seed >> 8) as f32 / (1 << 23) as f32 - 1.0;
                                if i < burst {
                                    noise
                                } else {
                                    0.0
                                }
                            })
                            .collect();
                        let set = [
                            ("model", model),
                            ("cutoff", 220.0),
                            ("key_track", 1.0),
                            ("resonance", 0.7),
                            ("morph", damping),
                        ];
                        let y = note(rate, &set, hz, &x, usize::MAX);
                        let turn = (hz / rate) as f64;
                        let (early, late) = y[burst..].split_at(rate as usize / 2);
                        let off = cents(early, turn);
                        assert!(off.abs() < 0.6, "{hz} Hz at {rate}, {damping}: {off} cents");
                        let lost = db(level_at(early, turn) / level_at(&late[..early.len()], turn));
                        times.push(60.0 * 0.5 / lost);
                        if model == 5.0 {
                            let even = db(level_at(early, 2.0 * turn) / level_at(early, turn));
                            assert!(even < -25.0, "{hz} Hz: the octave at {even} dB");
                        }
                    }
                }
                let (short, long) = times
                    .iter()
                    .fold((f32::MAX, 0.0f32), |(a, b), t| (a.min(*t), b.max(*t)));
                assert!(short > 2.2 && long < 3.4, "60 dB in {times:?} s");
            }
        }
    }

    #[test]
    fn the_comb_makes_no_dc_of_a_pulse() {
        // A pulse a fifth wide, its mean taken off, and then nothing.
        const PERIOD: usize = 400;
        let mut x: Vec<f32> = (0..48_000)
            .map(|i| if i % PERIOD < PERIOD / 5 { 0.5 } else { -0.125 })
            .collect();
        x.resize(72_000, 0.0);
        for model in [4.0, 5.0] {
            let set = [
                ("model", model),
                ("cutoff", RATE / PERIOD as f32),
                ("resonance", 0.9),
            ];
            let y = through("zdf_filter", &set, &x);
            for part in [&y[28_000..48_000], &y[52_000..]] {
                let mean = part.iter().sum::<f32>() / part.len() as f32;
                assert!(mean.abs() < 0.02, "{}: {mean}", NAMES[model as usize]);
            }
        }
    }

    #[test]
    fn a_released_filter_falls_silent_and_a_struck_one_goes_on() {
        for model in 0..4 {
            let quiet = vec![0.0; 4 * 48_000];
            let set = [
                ("model", model as f32),
                ("resonance", 1.0),
                ("cutoff", 300.0),
            ];
            let y = note(RATE, &set, 220.0, &quiet, 24_000);
            let (held, late) = (rms(&y[12_000..24_000]), rms(&y[180_000..]));
            assert!(late < 1e-3 * held, "{}: {held} {late}", NAMES[model]);
            // Struck again while it sounds, it goes on where it is.
            let gate: Vec<f32> = (0..48_000)
                .map(|i| (i > 0 && !(23_000..24_123).contains(&i)) as u8 as f32)
                .collect();
            let take = Take {
                module: "zdf_filter",
                rate: RATE,
                set: &set,
                turn: &[],
                inputs: &[
                    (PortId::AudioInput0, &quiet[..gate.len()]),
                    (PortId::CombinedGate, &gate),
                ],
            };
            let [y, _] = take.play();
            let (steady, again) = (corner(&y[12_000..22_000]), corner(&y[22_000..26_000]));
            assert!(
                again < 1.5 * steady + 1e-4,
                "{}: {steady} {again}",
                NAMES[model]
            );
        }
    }

    #[test]
    fn turning_anything_makes_no_click() {
        let x = sine(110.0 / RATE as f64, 0.3, 24_000);
        for (key, value) in [
            ("model", 3.0),
            ("model", 4.0),
            ("mode", 2.0),
            ("cutoff", 80.0),
            ("resonance", 0.9),
            ("drive", 0.7),
        ] {
            let set = [("cutoff", 2_000.0), ("resonance", 0.3)];
            let take = Take {
                module: "zdf_filter",
                rate: RATE,
                set: &set,
                turn: &[(12_032, key, value)],
                inputs: &[(PortId::AudioInput0, &x)],
            };
            let [y, _] = take.play();
            let sharpest = corner(&y[11_000..20_000]);
            // (A sample missing from this sine would be 0.03.)
            assert!(sharpest < 5e-3, "{key} {value}: {sharpest}");
        }
    }

    #[test]
    fn drive_comes_in_without_a_click_wherever_the_sound_is() {
        for start in 0..8 {
            // Turned up at eight places of the wave.
            let mut x = vec![0.0; 16 * start];
            x.extend(sine(1.0 / 128.0, 0.35, 19_200));
            let take = Take {
                module: "zdf_filter",
                rate: RATE,
                set: &[],
                turn: &[(9_600, "drive", 0.4)],
                inputs: &[(PortId::AudioInput0, &x)],
            };
            let [y, _] = take.play();
            let (turned, after) = (corner(&y[9_000..12_000]), corner(&y[16_000..]));
            assert!(turned < after + 5e-3, "{start}: {turned} {after}");
        }
    }

    #[test]
    fn drive_changes_the_tone_and_not_the_level_and_does_not_alias() {
        let x = saw(110.0 / RATE as f64, 0.3, 14_400);
        for drive in [0.0, 0.25, 0.5, 1.0] {
            let y = through("zdf_filter", &[("drive", drive)], &x);
            let level = db(rms(&y[4_800..]) / 0.3);
            assert!(level.abs() < 1.5, "{drive}: {level} dB");
        }
        let third = |drive: f32| {
            let turn = 220.0 / RATE as f64;
            let y = through("zdf_filter", &[("drive", drive)], &sine(turn, 0.3, 14_400));
            db(level_at(&y[4_800..], 3.0 * turn) / 0.3)
        };
        assert!(third(0.0) < -90.0 && third(0.3) > -45.0 && third(1.0) > -16.0);
        for (drive, hz, most) in [
            (0.0, 3_002.0, -100.0),
            (0.5, 1_244.0, -100.0),
            (0.5, 3_002.0, -75.0),
            (1.0, 1_244.0, -62.0),
        ] {
            let got = alias("zdf_filter", &[("drive", drive)], hz);
            assert!(got < most, "{drive} {hz} Hz: {got} dB");
        }
    }

    /// Both sides through the vector give what each gives by itself.
    #[test]
    fn the_right_side_is_filtered_as_the_left_is() {
        let (a, b) = (
            saw(110.0 / RATE as f64, 0.3, 9_600),
            saw(165.0 / RATE as f64, 0.2, 9_600),
        );
        for model in 0..6 {
            let set = [
                ("model", model as f32),
                ("cutoff", 700.0),
                ("resonance", 0.7),
                ("drive", 0.3),
            ];
            let take = Take {
                module: "zdf_filter",
                rate: RATE,
                set: &set,
                turn: &[],
                inputs: &[(PortId::AudioInput0, &a), (PortId::AudioInput1, &b)],
            };
            let [left, right] = take.play();
            for (both, alone) in [(left, &a), (right, &b)] {
                let alone = through("zdf_filter", &set, alone);
                for (x, y) in both.iter().zip(&alone) {
                    assert!((x - y).abs() < 2e-3, "{}: {x} {y}", NAMES[model]);
                }
            }
        }
    }
}
