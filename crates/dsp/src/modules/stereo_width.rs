//! Stereo width by mid and side, with the bass kept in the middle, and a spread that gives
//! a side to a sound that has none.
//!
//! The spread puts the middle, without its bass, a little later and smeared by three
//! all-passes, on the side: more of it left at some frequencies and right at others. On one speaker the side cancels
//! and what is left is exactly the middle.

use super::kit::{self, one_pole, DelayLine, Glide};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const WIDTH: usize = 1;
const BASS_MONO: usize = 2;
const SPREAD: usize = 3;

/// The all-passes one after the other: how long each holds the sound, and what it feeds back.
/// The times have no common beat.
const SMEAR_SECONDS: [f32; 3] = [0.0053, 0.0089, 0.0147];
const SMEAR: f32 = 0.6;
/// All of it is so much later than the middle. An all-pass lets a part through at once, turned
/// over: at the same moment as the middle it would make one side louder by a decibel.
const LATER_SECONDS: f32 = 0.0017;
/// The spread leaves the bass alone.
const SPREAD_ABOVE_HZ: f32 = 250.0;

/// What the spread adds to the side.
struct Smear {
    /// The middle's high-pass, two poles.
    coef: f32,
    low: [f32; 2],
    later: DelayLine,
    late: usize,
    lines: [DelayLine; 3],
    delays: [usize; 3],
    /// How much of the middle goes in: it comes in gently, or its first moment would come back
    /// from the lines as a row of clicks.
    fill: f32,
    fill_coef: f32,
}

impl Smear {
    fn new(rate: f32) -> Smear {
        let frames = |seconds: f32| ((seconds * rate).round() as usize).max(1);
        let (late, delays) = (frames(LATER_SECONDS), SMEAR_SECONDS.map(frames));
        Smear {
            coef: one_pole(SPREAD_ABOVE_HZ, rate),
            low: [0.0; 2],
            later: DelayLine::new(late),
            late,
            lines: delays.map(DelayLine::new),
            delays,
            fill: 0.0,
            fill_coef: kit::time_coef(0.01, rate),
        }
    }

    #[inline(always)]
    fn next(&mut self, mid: f32) -> f32 {
        self.fill += self.fill_coef * (1.0 - self.fill);
        let mut x = self.fill * kit::sound_under(mid, kit::GARBAGE * kit::LIFT);
        for low in &mut self.low {
            *low += self.coef * (x - *low);
            x -= *low;
        }
        self.later.write(x);
        x = self.later.tap(self.late);
        for (line, delay) in self.lines.iter_mut().zip(self.delays) {
            // (What was written `delay` frames ago: this frame's is not in it yet.)
            let held = line.tap(delay - 1);
            let y = held - SMEAR * x;
            line.write(x + SMEAR * y + 1e-20);
            x = y;
        }
        x
    }

    fn clear(&mut self) {
        self.fill = 0.0;
        self.low = [0.0; 2];
        self.later.clear();
        self.lines.iter_mut().for_each(DelayLine::clear);
    }
}

pub struct StereoWidth {
    sample_rate: f32,
    width: Glide,
    /// The side signal's high-pass, two poles.
    coef: f32,
    low: [f32; 2],
    spread: Glide,
    smear: Smear,
    /// The spread sounds, or is on its way out.
    spreads: bool,
}

impl EffectModule for StereoWidth {
    const SPEC: NodeSpec = NodeSpec::module(
        "stereo_width",
        "Stereo width",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("width", "Width", 0.0, 2.0, 1.0),
            ParamSpec::float("bassMono", "Mono below", 0.0, 500.0, 0.0).unit("Hz"),
            ParamSpec::float("spread", "Spread", 0.0, 1.0, 0.0).glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        StereoWidth {
            sample_rate: ctx.sample_rate,
            width: Glide::new(1.0, 0.01, ctx.sample_rate),
            coef: 0.0,
            low: [0.0; 2],
            spread: Glide::new(0.0, 0.01, ctx.sample_rate),
            smear: Smear::new(ctx.sample_rate),
            spreads: false,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            WIDTH => self.width.set(value),
            BASS_MONO => self.coef = one_pole(value, self.sample_rate),
            SPREAD => {
                self.spread.set(value);
                self.spreads = self.spreads || value != 0.0;
            }
            _ => {}
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right) {
            let mid = 0.5 * (*l + *r);
            let mut side = 0.5 * (*l - *r);
            if self.spreads {
                side += self.spread.next() * self.smear.next(mid);
            }
            for low in &mut self.low {
                *low += self.coef * (side - *low);
                side -= *low;
            }
            side *= self.width.next();
            *l = mid + side;
            *r = mid - side;
        }
        kit::flush(&mut self.low);
        if self.spreads {
            kit::flush(&mut self.smear.low);
            if self.spread.target() == 0.0 && self.spread.value() == 0.0 {
                // Gone. What is left in it would come back with the next spread.
                self.spreads = false;
                self.smear.clear();
            }
        }
    }

    fn reset(&mut self) {
        self.low = [0.0; 2];
        self.width.snap();
        self.spread.snap();
        self.spreads = self.spread.target() != 0.0;
        self.smear.clear();
    }

    fn memory_samples(&self) -> Option<usize> {
        if self.spreads {
            // The longest gap between two of its echoes.
            Some((0.03 * self.sample_rate) as usize)
        } else {
            Some(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::shaper::probe::{corner, db, rms, sine, Take};
    use super::*;
    use crate::traits::PortId;

    fn play(set: &[(&str, f32)], turn: &[(usize, &str, f32)], sides: [&[f32]; 2]) -> [Vec<f32>; 2] {
        Take {
            module: "stereo_width",
            rate: 48_000.0,
            set,
            turn,
            inputs: &[
                (PortId::AudioInput0, sides[0]),
                (PortId::AudioInput1, sides[1]),
            ],
        }
        .play()
    }

    fn noise(seed: u64) -> Vec<f32> {
        let mut rng = kit::Rng::new(seed);
        (0..48_000).map(|_| 0.3 * rng.bipolar()).collect()
    }

    #[test]
    fn a_spread_sound_is_wide_and_on_one_speaker_what_it_was() {
        let x = noise(1);
        for (spread, louder) in [(0.35, 0.5), (1.0, 3.0)] {
            let [left, right] = play(&[("spread", spread)], &[], [&x, &x]);
            let sum = left.iter().zip(&right).map(|(l, r)| 0.5 * (l + r));
            let rest: Vec<f32> = sum.zip(&x).map(|(sum, x)| sum - x).collect();
            assert!(db(rms(&rest) / rms(&x)) < -120.0);
            let side: Vec<f32> = (left.iter().zip(&right))
                .map(|(l, r)| 0.5 * (l - r))
                .collect();
            let wide = db(rms(&side) / rms(&x)) - db(spread);
            // (The high-pass takes a little of everything.)
            assert!(wide.abs() < 0.7, "{spread}: the side is {wide} dB off");
            // Neither side is favoured, and it is as much louder as the side adds.
            let by = [&left, &right].map(|y| db(rms(y) / rms(&x)));
            assert!(
                by.iter().all(|by| (by - louder).abs() < 0.4),
                "{spread}: {by:?} dB louder"
            );
        }
    }

    #[test]
    fn a_width_of_nothing_is_mono_and_a_spread_leaves_the_bass() {
        let (x, y) = (noise(2), noise(3));
        let [left, right] = play(&[("spread", 0.7), ("width", 0.0)], &[], [&x, &y]);
        assert_eq!(left, right);
        let low = sine(50.0 / 48_000.0, 0.3, 48_000);
        let [left, right] = play(&[("spread", 0.35)], &[], [&low, &low]);
        let side: Vec<f32> = (left.iter().zip(&right))
            .map(|(l, r)| 0.5 * (l - r))
            .collect();
        assert!(db(rms(&side) / 0.3) < -30.0, "{} dB", db(rms(&side) / 0.3));
    }

    #[test]
    fn spread_comes_and_goes_without_a_click() {
        let x = sine(110.0 / 48_000.0, 0.3, 24_000);
        for (from, to) in [(0.0, 1.0), (1.0, 0.0), (0.35, 0.0)] {
            let [left, _] = play(&[("spread", from)], &[(9_700, "spread", to)], [&x, &x]);
            let there = corner(&left[8_000..16_000]);
            assert!(there < 1e-3, "{from} to {to}: {there}");
        }
        // Switched off it is gone altogether.
        let turn = [(9_700, "spread", 0.0)];
        let [left, right] = play(&[("spread", 0.5)], &turn, [&x, &x]);
        assert_eq!(left[19_200..], right[19_200..]);
    }
}
