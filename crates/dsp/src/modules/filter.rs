//! One filter to sweep: low pass, high pass, band pass or notch, 12 or 24 dB an octave,
//! with a resonance that rings at its end and never howls.
//!
//! Two state variable filters in a row (Andrew Simper's form). Without resonance they are a
//! Butterworth filter; the resonance takes the damping of the second one down, and of a band
//! pass or a notch that of both, which makes the band narrower. The first one fades in for
//! the steeper slope. Every setting glides, the kinds too: a low pass becomes a high pass by
//! way of a notch.

use std::f64::consts::{PI, SQRT_2};

use super::svf::{self, Section};
use super::{kit, Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const KIND: usize = 1;
const SLOPE: usize = 2;
const CUTOFF: usize = 3;
const RESONANCE: usize = 4;

/// Frames between two designs of a filter on the move, whose coefficients go in straight
/// lines from one to the next.
const TICK: usize = 16;
/// How long a setting takes to cover 63 % of a step.
const GLIDE_SECONDS: f64 = 0.01;
/// The dampings of a Butterworth filter of the fourth order. (The second order's is the
/// square root of 2.)
const WIDE: f64 = 1.847_759_065;
const NARROW: f64 = 0.765_366_865;
/// The damping of a full resonance: 26 dB over the sound at the cutoff.
const LEAST: f64 = 0.05;

/// The settings as they are on their way: how much there is of each kind, how much of the
/// first section, octaves above 1 Hz, and the resonance.
const LOW: usize = 0;
const HIGH: usize = 1;
const BAND: usize = 2;
const NOTCH: usize = 3;
const FIRST: usize = 4;
const OCTAVES: usize = 5;
const RINGS: usize = 6;
type Settings = [f64; 7];

pub struct Filter {
    rate: f64,
    glide: f64,
    at: Settings,
    target: Settings,
    sections: [Section; 2],
    moving: bool,
    /// Frames to the next tick while something moves, on a grid of its own so that the
    /// block size does not matter.
    left: usize,
    /// No sound has gone through yet: settings jump.
    fresh: bool,
}

impl Filter {
    fn coefs(&self) -> [svf::Coefs; 2] {
        let s = &self.at;
        // (Under half the sample rate, wherever that is.)
        let g = (PI * (s[OCTAVES].exp2() / self.rate).min(0.48)).tan();
        // Both ends of the slope are Butterworth filters; the second section's damping goes
        // from the one's to the other's.
        let second = SQRT_2 * (NARROW / SQRT_2).powf(s[FIRST]);
        let bands = s[BAND] + s[NOTCH];
        let first = WIDE * (LEAST / NARROW).powf(s[RINGS] * bands);
        let second = second * (LEAST / second).powf(s[RINGS]);
        [(first, s[FIRST]), (second, 1.0)].map(|(k, amount)| {
            // What each kind takes of the input, the band-pass and the low-pass.
            let m0 = s[HIGH] + s[NOTCH];
            let m1 = k * (s[BAND] - s[HIGH] - s[NOTCH]);
            let m2 = s[LOW] - s[HIGH];
            let c1 = 1.0 / (1.0 + g * (g + k));
            [
                c1,
                g * c1,
                g * g * c1,
                1.0 + amount * (m0 - 1.0),
                amount * m1,
                amount * m2,
            ]
            .map(|c| c as f32)
        })
    }

    fn snap(&mut self) {
        self.at = self.target;
        self.moving = false;
        let coefs = self.coefs();
        for (section, coefs) in self.sections.iter_mut().zip(coefs) {
            section.hold(coefs);
        }
        if self.at[FIRST] == 0.0 {
            // It is not run, and starts from nothing.
            self.sections[0].silence();
        }
    }

    fn tick(&mut self) {
        if self.at == self.target {
            self.snap();
            return;
        }
        for (at, target) in self.at.iter_mut().zip(self.target) {
            *at += self.glide * (target - *at);
            if (target - *at).abs() < 1e-4 {
                *at = target;
            }
        }
        let coefs = self.coefs();
        for (section, coefs) in self.sections.iter_mut().zip(coefs) {
            section.head_for(coefs, TICK);
        }
    }
}

impl EffectModule for Filter {
    const SPEC: NodeSpec = NodeSpec::module(
        "filter",
        "Filter",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration(
                "kind",
                "Kind",
                &["Low pass", "High pass", "Band pass", "Notch"],
                0,
            )
            .glides(),
            // dB an octave.
            ParamSpec::enumeration("slope", "Slope", &["12", "24"], 1).glides(),
            ParamSpec::float("cutoff", "Cutoff", 20.0, 20_000.0, 20_000.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("resonance", "Resonance", 0.0, 1.0, 0.0).glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate as f64;
        let mut filter = Filter {
            rate,
            glide: 1.0 - (-(TICK as f64) / (GLIDE_SECONDS * rate)).exp(),
            at: [0.0; 7],
            target: [1.0, 0.0, 0.0, 0.0, 1.0, 20_000f64.log2(), 0.0],
            sections: [Section::default(); 2],
            moving: false,
            left: 0,
            fresh: true,
        };
        filter.snap();
        filter
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let value = value as f64;
        match index {
            KIND => {
                for (kind, target) in self.target[LOW..=NOTCH].iter_mut().enumerate() {
                    *target = (kind == value as usize) as u8 as f64;
                }
            }
            SLOPE => self.target[FIRST] = value,
            CUTOFF => self.target[OCTAVES] = value.log2(),
            RESONANCE => self.target[RINGS] = value,
            _ => return,
        }
        if self.fresh {
            self.snap();
        } else {
            self.moving = self.moving || self.at != self.target;
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.fresh = false;
        for side in [&mut *left, &mut *right] {
            for x in side {
                *x = kit::sound_under(*x, kit::GARBAGE * kit::LIFT);
            }
        }
        let mut at = 0;
        while at < left.len() {
            let mut n = left.len() - at;
            if self.moving {
                if self.left == 0 {
                    self.left = TICK;
                    self.tick();
                }
                n = n.min(self.left);
                self.left -= n;
            } else {
                self.left = 0;
            }
            // The slope of 12 dB is the second section alone.
            let first = self.at[FIRST] == 0.0 && !self.moving;
            let sections = self.sections.iter_mut().skip(first as usize);
            let (l, r) = (&mut left[at..at + n], &mut right[at..at + n]);
            svf::run::<2>(sections, l, r, self.moving);
            at += n;
        }
        self.sections.iter_mut().for_each(Section::flush);
    }

    fn reset(&mut self) {
        self.sections.iter_mut().for_each(Section::silence);
        self.snap();
        self.left = 0;
        self.fresh = true;
    }

    fn memory_samples(&self) -> Option<usize> {
        // Half a wave of the lowest cutoff: so long it may pass through nothing.
        Some((0.025 * self.rate) as usize)
    }

    fn response(&self, hz: f64) -> Option<f64> {
        let sections = self.sections.iter();
        let db = sections.map(|s| svf::response(&s.coefs, hz / self.rate));
        Some(db.sum())
    }
}

#[cfg(test)]
mod tests {
    use super::super::shaper::probe::{corner, sine, Take};
    use super::*;
    use crate::modules;
    use crate::traits::PortId;

    const RATES: [f32; 5] = [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0];

    fn drawn(rate: f32, kind: usize, slope: usize, hz: f32, rings: f32, at: &[f32]) -> Vec<f32> {
        let values = [1.0, kind as f32, slope as f32, hz, rings];
        modules::response("filter", &values, rate, at).unwrap()
    }

    fn play(rate: f32, set: &[(&str, f32)], turn: &[(usize, &str, f32)], x: &[f32]) -> Vec<f32> {
        let take = Take {
            module: "filter",
            rate,
            set,
            turn,
            inputs: &[(PortId::AudioInput0, x), (PortId::AudioInput1, x)],
        };
        let [left, right] = take.play();
        assert_eq!(left, right);
        left
    }

    #[test]
    fn it_is_a_butterworth_filter_without_resonance() {
        for rate in RATES {
            // The bilinear transform bends the scale towards half the rate.
            let bent = |hz: f32| (std::f32::consts::PI * hz / rate).tan();
            for hz in [40.0, 300.0, 1_200.0, 5_000.0] {
                for (slope, order) in [(0, 2), (1, 4)] {
                    let want = |over: f32| -10.0 * (1.0 + over.powi(2 * order)).log10();
                    let at = [0.25 * hz, 0.5 * hz, hz, 2.0 * hz];
                    let low = drawn(rate, 0, slope, hz, 0.0, &at);
                    let high = drawn(rate, 1, slope, hz, 0.0, &at);
                    for ((low, high), at) in low.into_iter().zip(high).zip(at) {
                        let over = bent(at) / bent(hz);
                        let off = (low - want(over))
                            .abs()
                            .max((high - want(1.0 / over)).abs());
                        assert!(off < 0.02, "{rate} {hz} {slope} at {at}: {low} {high}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_band_is_at_the_cutoff_and_the_resonance_ends_at_26_db() {
        for rate in RATES {
            for slope in 0..2 {
                for rings in [0.0, 0.25, 1.0] {
                    let at = |kind: usize, hz: f32| drawn(rate, kind, slope, hz, rings, &[hz])[0];
                    for hz in [20.0, 1_000.0, 9_000.0] {
                        assert!(at(2, hz).abs() < 0.1, "band at {hz}: {} dB", at(2, hz));
                        assert!(at(3, hz) < -40.0, "notch at {hz}: {} dB", at(3, hz));
                        let peak = at(0, hz);
                        let least = if rings == 1.0 { 20.0 } else { -3.1 };
                        assert!(peak > least && peak < 26.1, "{rings} at {hz}: {peak} dB");
                    }
                }
            }
        }
    }

    #[test]
    fn the_drawn_curve_is_the_one_that_is_heard() {
        let at = [100.0, 800.0, 1_200.0, 1_500.0, 5_000.0];
        for kind in 0..4 {
            for slope in 0..2 {
                let set = [
                    ("kind", kind as f32),
                    ("slope", slope as f32),
                    ("cutoff", 1_200.0),
                    ("resonance", 0.4),
                ];
                let mut impulse = vec![0.0; 24_000];
                impulse[0] = 1.0;
                let out = play(48_000.0, &set, &[], &impulse);
                for (hz, drawn) in at
                    .iter()
                    .zip(drawn(48_000.0, kind, slope, 1_200.0, 0.4, &at))
                {
                    let (mut re, mut im) = (0.0, 0.0);
                    for (i, y) in out.iter().enumerate() {
                        let turn = std::f64::consts::TAU * *hz as f64 * i as f64 / 48_000.0;
                        re += *y as f64 * turn.cos();
                        im += *y as f64 * turn.sin();
                    }
                    let heard = 10.0 * (re * re + im * im).log10();
                    let off = (heard - drawn as f64).abs();
                    assert!(
                        off < 0.01 || (heard < -60.0 && drawn < -60.0),
                        "{kind} {slope} {hz} Hz: {heard} dB, drawn {drawn}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_sweep_and_a_change_of_kind_do_not_click() {
        let x = sine(110.0 / 48_000.0, 0.3, 24_000);
        let base = [("cutoff", 900.0), ("resonance", 0.25)];
        for (key, value) in [
            ("kind", 1.0),
            ("kind", 2.0),
            ("kind", 3.0),
            ("slope", 0.0),
            ("cutoff", 60.0),
            ("cutoff", 20_000.0),
            ("resonance", 1.0),
        ] {
            let there = corner(&play(48_000.0, &base, &[(9_700, key, value)], &x)[8_000..14_000]);
            // The tone's own corner is 2e-8; that of a step 60 dB under it would be 1.3e-3.
            assert!(there < 1e-3, "{key} to {value}: {there}");
        }
    }

    #[test]
    fn it_stands_still_at_every_rate_and_at_both_ends() {
        let mut rng = kit::Rng::new(5);
        for rate in RATES {
            let x: Vec<f32> = (0..rate as usize).map(|_| 0.1 * rng.bipolar()).collect();
            let rms = |x: &[f32]| (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt();
            for kind in 0..4 {
                for cutoff in [20.0, 20_000.0] {
                    let set = [
                        ("kind", kind as f32),
                        ("cutoff", cutoff),
                        ("resonance", 1.0),
                    ];
                    let db = 20.0 * (rms(&play(rate, &set, &[], &x)) / rms(&x)).log10();
                    assert!(db < 24.0, "{rate} {kind} {cutoff}: {db} dB");
                }
            }
        }
    }
}
