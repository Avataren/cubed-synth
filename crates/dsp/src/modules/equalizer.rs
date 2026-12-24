//! A four band equaliser with a low and a high cut: the tone controls of a
//! channel strip. Flat it passes the sound on bit for bit, and a band that is
//! flat costs nothing.
//!
//! Its curves are those of the analogue circuits it is named after, up to the top
//! of the hearing range and at every sample rate. The usual digital design (the
//! bilinear transform) squeezes everything above the band into what is left below
//! half the sample rate, so that a boost at 12 kHz is much narrower at 44.1 kHz
//! than at 96. Here the poles are the analogue ones, sampled, and the zeros are
//! placed so that the response is right at 0 Hz, at the band and at half the
//! sample rate (after Martin Vicanek, "Matched Second Order Digital Filters",
//! 2016). A cut is the exact inverse of the boost, and a high shelf is a low
//! shelf's inverse and a gain, so one well behaved design makes all of them.

use cubed_simd::Simd;

use super::kit;
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const LOW_CUT: usize = 1;
const LOW_FREQ: usize = 2;
const LOW_GAIN: usize = 3;
const MID1_FREQ: usize = 4;
const MID1_GAIN: usize = 5;
const MID1_Q: usize = 6;
const MID2_FREQ: usize = 7;
const MID2_GAIN: usize = 8;
const MID2_Q: usize = 9;
const HIGH_FREQ: usize = 10;
const HIGH_GAIN: usize = 11;
const HIGH_CUT: usize = 12;
const LEVEL: usize = 13;

/// A cut at the end of its range is off.
const LOW_CUT_OFF: f64 = 10.0;
const HIGH_CUT_OFF: f64 = 22_000.0;
const MOST_DB: f64 = 18.0;
/// 24 dB over full scale: every band turned up on one spot stops here.
const CEILING: f32 = 16.0;

/// Frames between two designs of a filter on the move, whose coefficients go in
/// straight lines from one to the next.
const TICK: usize = 32;
/// How long a setting takes to cover 63 % of a step.
const GLIDE_SECONDS: f64 = 0.015;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    LowCut,
    LowShelf,
    Bell,
    HighShelf,
    HighCut,
}

/// Which setting a filter's part is, by the module's parameter.
const FILTERS: [(Kind, [usize; 3]); 6] = [
    (Kind::LowCut, [LOW_CUT, 0, 0]),
    (Kind::LowShelf, [LOW_FREQ, LOW_GAIN, 0]),
    (Kind::Bell, [MID1_FREQ, MID1_GAIN, MID1_Q]),
    (Kind::Bell, [MID2_FREQ, MID2_GAIN, MID2_Q]),
    (Kind::HighShelf, [HIGH_FREQ, HIGH_GAIN, 0]),
    (Kind::HighCut, [HIGH_CUT, 0, 0]),
];

/// A second order digital filter: `b` over `1, a1, a2`.
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

/// An analogue one, highest power first, with 1 as its frequency.
struct Analogue {
    num: [f64; 3],
    den: [f64; 3],
}

impl Analogue {
    /// The squared magnitude at `w`.
    fn power(&self, w: f64) -> f64 {
        let part = |[a, b, c]: [f64; 3]| (c - a * w * w).powi(2) + (b * w).powi(2);
        part(self.num) / part(self.den)
    }

    /// The same filter at `hz` for sound at `rate`.
    fn sampled(&self, hz: f64, rate: f64) -> Biquad {
        use std::f64::consts::{FRAC_PI_2, PI};
        let w0 = 2.0 * PI * hz / rate;
        // e^(pole): the poles where a sampled decay has them.
        let [a, b, c] = self.den;
        let natural = w0 * (c / a).sqrt();
        let damping = b / (2.0 * (a * c).sqrt());
        let r = (-damping * natural).exp();
        let turn = (1.0 - damping * damping).abs().sqrt() * natural;
        let turn = if damping < 1.0 {
            turn.cos()
        } else {
            turn.cosh()
        };
        let (a1, a2) = (-2.0 * r * turn, r * r);
        // |H|^2 is a line in these three over the same in the b's, so three points
        // of the analogue response give the three numbers there.
        let den = [(1.0 + a1 + a2).powi(2), (1.0 - a1 + a2).powi(2), -4.0 * a2];
        let w = w0.min(FRAC_PI_2);
        let s = (0.5 * w).sin().powi(2);
        let c = 1.0 - s;
        let n0 = den[0] * self.power(0.0);
        let n1 = den[1] * self.power(PI / w0);
        let at = (den[0] * c + den[1] * s + den[2] * 4.0 * c * s) * self.power(w / w0);
        let n2 = (at - n0 * c - n1 * s) / (4.0 * c * s);
        // Back to a numerator, the one with its zeros inside the unit circle.
        let (n0, n1) = (n0.max(0.0).sqrt(), n1.max(0.0).sqrt());
        let half = 0.5 * (n0 + n1);
        let b0 = 0.5 * (half + (half * half + n2).max(0.0).sqrt());
        Biquad {
            b: [b0, 0.5 * (n0 - n1), -n2 / (4.0 * b0)],
            a: [a1, a2],
        }
    }
}

impl Biquad {
    fn design(kind: Kind, hz: f64, db: f64, q: f64, rate: f64) -> Biquad {
        const FLAT: f64 = std::f64::consts::SQRT_2;
        // The square root of the gain, of a boost: a cut is its inverse.
        let a = 10f64.powf(db.abs() / 40.0);
        let shelf = |hz: f64| {
            let b = a.sqrt() * FLAT;
            Analogue {
                num: [a, a * b, a * a],
                den: [a, b, 1.0],
            }
            .sampled(hz, rate)
        };
        match kind {
            Kind::Bell => {
                let bell = Analogue {
                    num: [1.0, a / q, 1.0],
                    den: [1.0, 1.0 / (a * q), 1.0],
                }
                .sampled(hz, rate);
                bell.inverse_if(db < 0.0)
            }
            Kind::LowShelf => shelf(hz).inverse_if(db < 0.0),
            // A boost above is a boost everywhere and a cut below.
            Kind::HighShelf => {
                let gain = if db < 0.0 { 1.0 / (a * a) } else { a * a };
                let mut high = shelf(hz).inverse_if(db > 0.0);
                high.b.iter_mut().for_each(|b| *b *= gain);
                high
            }
            Kind::HighCut => Analogue {
                num: [0.0, 0.0, 1.0],
                den: [1.0, FLAT, 1.0],
            }
            .sampled(hz, rate),
            // So far down that the two designs are one.
            Kind::LowCut => {
                let g = (std::f64::consts::PI * hz / rate).tan();
                let a0 = 1.0 + g * (g + FLAT);
                Biquad {
                    b: [1.0 / a0, -2.0 / a0, 1.0 / a0],
                    a: [2.0 * (g * g - 1.0) / a0, (1.0 + g * (g - FLAT)) / a0],
                }
            }
        }
    }

    fn inverse_if(self, inverse: bool) -> Biquad {
        if !inverse {
            return self;
        }
        let [b0, b1, b2] = self.b;
        let [a1, a2] = self.a;
        Biquad {
            b: [1.0 / b0, a1 / b0, a2 / b0],
            a: [b1 / b0, b2 / b0],
        }
    }

    /// The same filter as a state variable filter (Andrew Simper's), which keeps
    /// its precision in `f32` at any frequency and stays calm while its
    /// coefficients move: `[a1, a2, a3, m0, m1, m2]`.
    fn state_variable(&self) -> [f64; 6] {
        let [b0, b1, b2] = self.b;
        let [a1, a2] = self.a;
        let scale = 4.0 / (1.0 - a1 + a2);
        let g = ((1.0 + a1 + a2) / (1.0 - a1 + a2)).max(1e-18).sqrt();
        let k = (1.0 - a2) * scale / (2.0 * g);
        // The numerator as so much of the input, the band-pass and the low-pass:
        // compared at half the sample rate, between its ends, and at 0 Hz.
        let m0 = (b0 - b1 + b2) * scale / 4.0;
        let m1 = (b0 - b2) * scale / (2.0 * g) - m0 * k;
        let m2 = (b0 + b1 + b2) * scale / (4.0 * g * g) - m0;
        let c1 = 1.0 / (1.0 + g * (g + k));
        [c1, g * c1, g * g * c1, m0, m1, m2]
    }
}

const THROUGH: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// One filter of the chain: where its settings are and where they go.
#[derive(Clone, Copy)]
struct Filter {
    kind: Kind,
    /// Octaves above 1 Hz, dB, octaves of Q. (A cut's "gain" is how much of it
    /// there is, 0 or 1.)
    at: [f64; 3],
    target: [f64; 3],
    coefs: [f32; 6],
    slope: [f32; 6],
    /// The filter's two integrators, each of the left and the right side.
    state: [[f32; 2]; 2],
    moving: bool,
}

impl Filter {
    fn new(kind: Kind) -> Filter {
        Filter {
            kind,
            at: [10.0, 0.0, 0.0],
            target: [10.0, 0.0, 0.0],
            coefs: THROUGH,
            slope: [0.0; 6],
            state: [[0.0; 2]; 2],
            moving: false,
        }
    }

    fn is_cut(&self) -> bool {
        matches!(self.kind, Kind::LowCut | Kind::HighCut)
    }

    /// Passes everything on, now and until a setting changes.
    fn is_flat(&self) -> bool {
        !self.moving && self.at[1] == 0.0
    }

    fn coefs_here(&self, rate: f64) -> [f32; 6] {
        let [octaves, amount, q] = self.at;
        if amount == 0.0 {
            // As the last design, but adding nothing.
            let [c1, c2, c3, ..] = self.coefs;
            return [c1, c2, c3, 1.0, 0.0, 0.0];
        }
        // (Under half the sample rate, wherever that is.)
        let hz = octaves.exp2().min(0.48 * rate);
        let design = Biquad::design(self.kind, hz, amount, q.exp2(), rate);
        let mut c = design.state_variable();
        if self.is_cut() {
            c[3] = 1.0 + amount * (c[3] - 1.0);
            c[4] *= amount;
            c[5] *= amount;
        }
        c.map(|c| c as f32)
    }

    fn snap(&mut self, rate: f64) {
        self.at = self.target;
        self.moving = false;
        self.slope = [0.0; 6];
        self.coefs = self.coefs_here(rate);
    }

    /// The next tick's way: a part `step` of what is left.
    fn tick(&mut self, step: f64, rate: f64) {
        if !self.moving {
            return;
        }
        if self.at == self.target {
            self.moving = false;
            self.slope = [0.0; 6];
            self.coefs = self.coefs_here(rate);
            return;
        }
        for (at, target) in self.at.iter_mut().zip(self.target) {
            *at += step * (target - *at);
            if (target - *at).abs() < 1e-4 {
                *at = target;
            }
        }
        let next = self.coefs_here(rate);
        self.slope = std::array::from_fn(|i| (next[i] - self.coefs[i]) * (1.0 / TICK as f32));
    }
}

/// The level after the filters, in dB and as the gain it is on its way through.
struct Level {
    at: f64,
    target: f64,
    gain: f32,
    slope: f32,
}

impl Level {
    fn is_moving(&self) -> bool {
        self.at != self.target || self.slope != 0.0
    }

    fn snap(&mut self) {
        self.at = self.target;
        self.gain = 10f64.powf(self.at / 20.0) as f32;
        self.slope = 0.0;
    }

    fn tick(&mut self, step: f64) {
        if self.at == self.target {
            if self.slope != 0.0 {
                self.snap();
            }
            return;
        }
        self.at += step * (self.target - self.at);
        if (self.target - self.at).abs() < 1e-3 {
            self.at = self.target;
        }
        let next = 10f64.powf(self.at / 20.0) as f32;
        self.slope = (next - self.gain) * (1.0 / TICK as f32);
    }

    fn run(&mut self, sides: [&mut [f32]; 2]) {
        if self.at == 0.0 && !self.is_moving() {
            return;
        }
        let frames = sides[0].len();
        for side in sides {
            for (i, x) in side.iter_mut().enumerate() {
                *x *= self.gain + self.slope * (i + 1) as f32;
            }
        }
        self.gain += self.slope * frames as f32;
    }
}

pub struct Equalizer {
    rate: f64,
    glide: f64,
    filters: [Filter; FILTERS.len()],
    level: Level,
    /// Frames to the next tick while something moves, on a grid of its own so that
    /// the block size does not matter.
    left: usize,
    /// No sound has gone through yet: settings jump.
    fresh: bool,
}

/// The left and the right side, and two lanes that stay empty.
type Sides = Simd<f32, 4>;

impl Equalizer {
    fn is_moving(&self) -> bool {
        self.level.is_moving() || self.filters.iter().any(|f| f.moving)
    }

    /// The filters over some frames, of one tick if they move.
    fn run(&mut self, left: &mut [f32], right: &mut [f32]) {
        // One frame through all the filters and then the next: a filter waits for
        // its last frame, and while it does the others have work.
        let mut chain = [([Sides::splat(0.0); 6], [Sides::splat(0.0); 2]); FILTERS.len()];
        let mut slopes = [[Sides::splat(0.0); 6]; FILTERS.len()];
        let mut count = 0;
        for f in self.filters.iter().filter(|f| !f.is_flat()) {
            let state = [0, 1].map(|i| Sides::from_array([f.state[i][0], f.state[i][1], 0.0, 0.0]));
            chain[count] = (f.coefs.map(Sides::splat), state);
            slopes[count] = f.slope.map(Sides::splat);
            count += 1;
        }
        let (chain, slopes) = (&mut chain[..count], &slopes[..count]);
        let moving = self.is_moving();
        let two = Sides::splat(2.0);
        for (l, r) in left.iter_mut().zip(right) {
            let mut x = Sides::from_array([*l, *r, 0.0, 0.0]);
            if moving {
                for ((coefs, _), slopes) in chain.iter_mut().zip(slopes) {
                    for (c, slope) in coefs.iter_mut().zip(slopes) {
                        *c += *slope;
                    }
                }
            }
            for ([a1, a2, a3, m0, m1, m2], [s1, s2]) in chain.iter_mut() {
                let v3 = x - *s2;
                let v1 = *a1 * *s1 + *a2 * v3;
                let v2 = *s2 + *a2 * *s1 + *a3 * v3;
                *s1 = two * v1 - *s1;
                *s2 = two * v2 - *s2;
                x = *m0 * x + *m1 * v1 + *m2 * v2;
            }
            [*l, *r, ..] = x.to_array();
        }
        let active = self.filters.iter_mut().filter(|f| !f.is_flat());
        for (f, (coefs, state)) in active.zip(chain) {
            f.coefs = coefs.map(|c| c.to_array()[0]);
            f.state = state.map(|s| [s.to_array()[0], s.to_array()[1]]);
        }
    }
}

impl EffectModule for Equalizer {
    const SPEC: NodeSpec = NodeSpec::module(
        "equalizer",
        "Equalizer",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("low_cut", "Low cut", LOW_CUT_OFF, 1_000.0, LOW_CUT_OFF)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("low_freq", "Low", 30.0, 1_000.0, 120.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("low_gain", "Low gain", -MOST_DB, MOST_DB, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid1_freq", "Low mid", 40.0, 16_000.0, 400.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("mid1_gain", "Low mid gain", -MOST_DB, MOST_DB, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid1_q", "Low mid Q", 0.2, 12.0, 0.9)
                .log()
                .glides(),
            ParamSpec::float("mid2_freq", "High mid", 40.0, 16_000.0, 2_500.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("mid2_gain", "High mid gain", -MOST_DB, MOST_DB, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid2_q", "High mid Q", 0.2, 12.0, 0.9)
                .log()
                .glides(),
            ParamSpec::float("high_freq", "High", 1_000.0, 18_000.0, 7_000.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("high_gain", "High gain", -MOST_DB, MOST_DB, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("high_cut", "High cut", 1_000.0, HIGH_CUT_OFF, HIGH_CUT_OFF)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("level", "Level", -MOST_DB, MOST_DB, 0.0)
                .unit("dB")
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate as f64;
        Equalizer {
            rate,
            glide: 1.0 - (-(TICK as f64) / (GLIDE_SECONDS * rate)).exp(),
            filters: FILTERS.map(|(kind, _)| Filter::new(kind)),
            level: Level {
                at: 0.0,
                target: 0.0,
                gain: 1.0,
                slope: 0.0,
            },
            left: 0,
            fresh: true,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let value = value as f64;
        if index == LEVEL {
            self.level.target = value;
            if self.fresh {
                self.level.snap();
            }
            return;
        }
        for (f, (_, params)) in self.filters.iter_mut().zip(FILTERS) {
            let Some(part) = params.iter().position(|p| *p == index) else {
                continue;
            };
            if part == 1 {
                f.target[1] = value;
            } else {
                f.target[part] = value.log2();
            }
            let flat = f.is_flat();
            if f.is_cut() {
                let on = match f.kind {
                    Kind::LowCut => value > LOW_CUT_OFF * 1.0001,
                    _ => value < HIGH_CUT_OFF * 0.9999,
                };
                f.target[1] = on as u8 as f64;
                if !on && !flat {
                    // It fades out where it is.
                    f.target[0] = f.at[0];
                }
            }
            if flat {
                // What adds nothing has no place to come from.
                f.at = [f.target[0], 0.0, f.target[2]];
            }
            if self.fresh {
                f.snap(self.rate);
            } else {
                f.moving = f.at != f.target;
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.fresh = false;
        let flat = self.level.at == 0.0 && self.filters.iter().all(Filter::is_flat);
        if flat && !self.is_moving() {
            self.left = 0;
            return;
        }
        let mut at = 0;
        while at < left.len() {
            let mut n = left.len() - at;
            if self.is_moving() {
                if self.left == 0 {
                    self.left = TICK;
                    for f in &mut self.filters {
                        f.tick(self.glide, self.rate);
                    }
                    self.level.tick(self.glide);
                }
                n = n.min(self.left);
                self.left -= n;
            } else {
                self.left = 0;
            }
            self.run(&mut left[at..at + n], &mut right[at..at + n]);
            self.level
                .run([&mut left[at..at + n], &mut right[at..at + n]]);
            at += n;
        }
        for f in &mut self.filters {
            if f.is_flat() {
                f.state = [[0.0; 2]; 2];
            } else {
                f.state.iter_mut().for_each(|s| kit::flush(s));
            }
        }
        for x in left.iter_mut().chain(right) {
            let held = x.max(-CEILING).min(CEILING);
            *x = if x.is_nan() { 0.0 } else { held };
        }
    }

    fn reset(&mut self) {
        for f in &mut self.filters {
            f.state = [[0.0; 2]; 2];
            f.snap(self.rate);
        }
        self.level.snap();
        self.left = 0;
        self.fresh = true;
    }

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{EffectNode, ModuleNode};
    use crate::traits::StereoEffect;
    use std::f64::consts::TAU;

    const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

    fn node(rate: f32, settings: &[(&str, f32)]) -> EffectNode<Equalizer> {
        let mut node = EffectNode::new(&Context {
            sample_rate: rate,
            block_size: 128,
            seed: 1,
        });
        settings
            .iter()
            .for_each(|(key, value)| set(&mut node, key, *value));
        node
    }

    fn set(node: &mut EffectNode<Equalizer>, key: &str, value: f32) {
        node.set_param(Equalizer::SPEC.param_index(key).expect(key), value);
    }

    fn run(node: &mut EffectNode<Equalizer>, x: &[f32]) -> Vec<f32> {
        let (mut left, mut right) = (x.to_vec(), x.to_vec());
        for (l, r) in left.chunks_mut(128).zip(right.chunks_mut(128)) {
            node.process_stereo(l, r);
        }
        assert_eq!(left, right);
        left
    }

    fn sine(hz: f64, rate: f32, level: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (level * (TAU * hz * i as f64 / rate as f64).sin()) as f32)
            .collect()
    }

    /// The gain at some frequencies, in dB, from the response to an impulse.
    fn gains(rate: f32, settings: &[(&str, f32)], at: &[f64]) -> Vec<f64> {
        let mut impulse = vec![0.0; rate as usize];
        impulse[0] = 1.0;
        let response = run(&mut node(rate, settings), &impulse);
        at.iter()
            .map(|hz| {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, y) in response.iter().enumerate() {
                    let (s, c) = (TAU * hz * i as f64 / rate as f64).sin_cos();
                    re += *y as f64 * c;
                    im += *y as f64 * s;
                }
                10.0 * (re * re + im * im).log10()
            })
            .collect()
    }

    /// The circuits' own curves (the audio equaliser cookbook's prototypes).
    fn bell(hz: f64, f0: f64, db: f64, q: f64) -> f64 {
        let (a, w) = (10f64.powf(db / 40.0), hz / f0);
        let side = |b: f64| (1.0 - w * w).powi(2) + (b * w).powi(2);
        10.0 * (side(a / q) / side(1.0 / (a * q))).log10()
    }

    fn low_shelf(hz: f64, f0: f64, db: f64) -> f64 {
        let (a, w) = (10f64.powf(db / 40.0), hz / f0);
        let b2 = 2.0 * a * w * w;
        let num = (a - w * w).powi(2) + b2;
        let den = (1.0 - a * w * w).powi(2) + b2;
        10.0 * (a * a * num / den).log10()
    }

    const POINTS: [f64; 12] = [
        25.0, 60.0, 120.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 7_000.0, 10_000.0, 13_000.0,
        16_000.0,
    ];

    fn close(what: &str, got: &[f64], want: impl Fn(f64) -> f64, within: f64) {
        for (hz, got) in POINTS.iter().zip(got) {
            let want = want(*hz);
            assert!(
                (got - want).abs() < within,
                "{what} at {hz} Hz: {got:.2} dB for {want:.2}"
            );
        }
    }

    #[test]
    fn the_curves_are_the_analogue_ones_at_every_sample_rate() {
        for rate in RATES {
            for db in [-15.0, -4.0, 6.0, 12.0] {
                let gain = db as f32;
                for (f0, q) in [
                    (100.0, 0.7),
                    (1_000.0, 0.4),
                    (5_000.0, 4.0),
                    (12_000.0, 1.0),
                ] {
                    let settings = [
                        ("mid2_freq", f0 as f32),
                        ("mid2_gain", gain),
                        ("mid2_q", q as f32),
                    ];
                    let got = gains(rate, &settings, &POINTS);
                    let what = format!("{rate}: bell {db} dB at {f0}, Q {q}");
                    close(&what, &got, |hz| bell(hz, f0, db, q), 1.0);
                }
                for f0 in [60.0, 300.0, 1_000.0] {
                    let settings = [("low_freq", f0 as f32), ("low_gain", gain)];
                    let got = gains(rate, &settings, &POINTS);
                    let what = format!("{rate}: low shelf {db} dB at {f0}");
                    close(&what, &got, |hz| low_shelf(hz, f0, db), 0.2);
                }
                for f0 in [1_500.0, 7_000.0, 14_000.0] {
                    let settings = [("high_freq", f0 as f32), ("high_gain", gain)];
                    let got = gains(rate, &settings, &POINTS);
                    let what = format!("{rate}: high shelf {db} dB at {f0}");
                    // The low shelf mirrored.
                    close(&what, &got, |hz| low_shelf(f0 * f0 / hz, f0, db), 0.6);
                }
            }
            let got = gains(rate, &[("low_cut", 120.0)], &POINTS);
            let butterworth = |w: f64| -10.0 * (1.0 + w.powi(4)).log10();
            close("low cut", &got, |hz| butterworth(120.0 / hz), 0.05);
            let got = gains(rate, &[("high_cut", 9_000.0)], &POINTS);
            close("high cut", &got, |hz| butterworth(hz / 9_000.0), 0.8);
        }
    }

    #[test]
    fn flat_is_the_very_same_sound() {
        let mut rng = kit::Rng::new(1);
        let mut noise: Vec<f32> = (0..9_600).map(|_| rng.bipolar()).collect();
        noise[100] = -0.0;
        noise[101] = 1e-40;
        let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        let mut eq = node(48_000.0, &[("low_freq", 300.0), ("mid1_q", 5.0)]);
        assert_eq!(bits(&run(&mut eq, &noise)), bits(&noise));
        // ... and is so again after everything has been moved and put back.
        let moved = [
            ("low_gain", 9.0),
            ("mid1_gain", -9.0),
            ("mid2_gain", 5.0),
            ("high_gain", 9.0),
            ("low_cut", 200.0),
            ("high_cut", 3_000.0),
            ("level", -3.0),
        ];
        moved
            .iter()
            .for_each(|(key, value)| set(&mut eq, key, *value));
        assert_ne!(run(&mut eq, &noise), noise);
        for param in Equalizer::SPEC.params.iter().skip(1) {
            set(&mut eq, param.key, param.default as f32);
        }
        run(&mut eq, &vec![0.0; 24_000]);
        assert_eq!(bits(&run(&mut eq, &noise)), bits(&noise));
    }

    #[test]
    fn a_cut_undoes_a_boost() {
        let boost = [("low_gain", 9.0), ("mid1_gain", 12.0), ("high_gain", 7.0)];
        let cut = boost.map(|(key, db): (&str, f32)| (key, -db));
        let mut rng = kit::Rng::new(2);
        let noise: Vec<f32> = (0..9_600).map(|_| 0.1 * rng.bipolar()).collect();
        let there = run(&mut node(44_100.0, &boost), &noise);
        let back = run(&mut node(44_100.0, &cut), &there);
        for (x, y) in noise.iter().zip(&back) {
            assert!((x - y).abs() < 1e-5, "{x} became {y}");
        }
    }

    #[test]
    fn turning_a_knob_does_not_click() {
        // Every setting from one side to the other under a low tone, whose own
        // steps are small: what is above 2 kHz is what the change adds.
        let rate = 48_000.0;
        let tone = sine(110.0, rate, 0.5, 48_000);
        let cases = [
            ("low_gain", -12.0, 12.0),
            ("low_freq", 40.0, 800.0),
            ("mid1_gain", 12.0, -12.0),
            ("mid1_freq", 60.0, 5_000.0),
            ("mid1_q", 0.3, 8.0),
            ("high_gain", 0.0, 12.0),
            ("low_cut", 10.0, 300.0),
            ("low_cut", 300.0, 10.0),
            ("high_cut", 22_000.0, 1_000.0),
            ("high_cut", 1_000.0, 22_000.0),
            ("level", 6.0, -18.0),
        ];
        for (key, from, to) in cases {
            let mut eq = node(rate, &[("low_gain", 6.0), ("mid1_gain", 6.0)]);
            set(&mut eq, key, from);
            run(&mut eq, &tone);
            set(&mut eq, key, to);
            let out = run(&mut eq, &tone);
            // Fourth differences: 0 for anything that bends smoothly.
            let rough = out
                .windows(5)
                .map(|w| (w[0] - 4.0 * w[1] + 6.0 * w[2] - 4.0 * w[3] + w[4]).abs())
                .fold(0.0f32, f32::max);
            // (The tone peaks at up to 2; a step 60 dB under that would be 1e-2.)
            assert!(rough < 2e-3, "{key} from {from} to {to}: {rough}");
        }
    }

    #[test]
    fn the_lowest_band_is_as_clean_as_the_others() {
        // 30 Hz at 96 kHz, where a plain biquad in f32 hisses.
        let rate = 96_000.0;
        let settings = [("low_freq", 30.0), ("low_gain", 12.0), ("low_cut", 20.0)];
        let n = 96_000;
        let out = run(&mut node(rate, &settings), &sine(1_000.0, rate, 0.5, n));
        // Take the tone away: what is left is the filter's own noise.
        let half = &out[n / 2..];
        let (mut s, mut c) = (0.0, 0.0);
        let angle = |i: usize| TAU * 1_000.0 * i as f64 / rate as f64;
        for (i, y) in half.iter().enumerate() {
            s += *y as f64 * angle(i).sin() * 2.0 / half.len() as f64;
            c += *y as f64 * angle(i).cos() * 2.0 / half.len() as f64;
        }
        let rest = half.iter().enumerate().map(|(i, y)| {
            let tone = s * angle(i).sin() + c * angle(i).cos();
            (*y as f64 - tone).powi(2)
        });
        let db = 10.0 * (rest.sum::<f64>() / half.len() as f64 / (0.5 * (s * s + c * c))).log10();
        assert!(db < -115.0, "{db}");
    }
}
