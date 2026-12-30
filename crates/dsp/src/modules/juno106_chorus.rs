//! The chorus of a Juno-106: one copy a side out of a bucket-brigade delay that a triangle
//! shortens and lengthens, the right side's against the left's.
//!
//! What makes it, from the diagram of the jack board in Roland's Service Notes (July 1984):
//!
//! - The voices come in mono. Each side is the sound as it is, through 47 kilohms, and its
//!   copy, through 39: that alone makes the copy 1.6 dB louder. The button for "off" mutes the copies and
//!   leaves the rest alone, so the chorus is louder than none.
//! - Before each delay and behind it stand the same two pairs of filter stages, and one
//!   resistor and capacitor more: together nine poles from about 8 kHz up. The copy is
//!   duller than the sound, and that is part of why the two do not cancel in the highs.
//! - I and II are the same but for the triangle's rate: a transistor puts a second resistor
//!   beside the first. The swing stays.
//!
//! The movement is our own measurement on public recordings of a Juno-106's factory patches
//! (synthmania.com; nothing of them is in this repository), from how far and how fast the
//! copies' harmonics go up and down beside the sound's. II goes round 0.89 times a second, by
//! 1.98 ms to either side of 3.7; of I only the speed of the triangle shows, which with the
//! same swing is 0.53 Hz. The diagram's parts come to 0.55 and 0.90. The copy is 2 to 3 dB
//! louder than the sound, so the delay chip adds about one to the resistors' 1.6.
//!
//! The Juno-60, whose chorus has the same delay chips, was measured at 0.51 and 0.86 Hz and
//! from 1.5 to 5.4 ms (github.com/pendragon-andyh/Juno60, and issue 2 of
//! github.com/jpcima/rc-effect-playground). Its third sound, both buttons at once, is here too,
//! from the first of these. That source calls it mono; the notes of the KR-106
//! (github.com/kayrockscreenprinting/ultramaster_kr106), measured on a Juno-6, have the sides
//! against each other as in the other two, and so has this.
//!
//! The hiss of the delay chips is there to be turned on and is off by default.

use super::kit::{Glide, Rng};
use super::lines::{self, SincLine};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const MODE: usize = 1;
const SPEED: usize = 2;
const DEPTH: usize = 3;
const WET: usize = 4;
const HISS: usize = 5;

/// The triangle's rate in Hz and the delay's middle and swing in seconds.
struct Motion {
    hz: f32,
    middle: f32,
    swing: f32,
}

const MOTIONS: [Motion; 3] = [
    Motion {
        hz: 0.53,
        middle: 0.003_7,
        swing: 0.001_98,
    },
    Motion {
        hz: 0.892,
        middle: 0.003_7,
        swing: 0.001_98,
    },
    // As it was measured on a Juno-60: fast and narrow, more a shiver than a chorus.
    Motion {
        hz: 9.75,
        middle: 0.003_39,
        swing: 0.000_17,
    },
];
const OFF: usize = 3;

/// The copy against the sound: 47 over 39 kilohms, and what the delay chip adds.
const COPY: f32 = 47.0 / 39.0 * 1.1;
/// The hiss of one side at full knob, RMS: 60 dB under a loud sound. (A guess; the chips'
/// data sheet has 85 dB between their loudest and their noise.)
const HISS_LEVEL: f32 = 3e-4;

/// The pairs of filter stages: both resistors 22 kilohms, and the two capacitors in farads.
const PAIRS: [[f64; 2]; 2] = [[820e-12, 680e-12], [1.8e-9, 270e-12]];
const RESISTOR: f64 = 22e3;
/// The single stage before the delay: 10 kilohms and 2.2 nanofarads.
const SINGLE: f64 = 10e3 * 2.2e-9;

/// A second order filter, `b0 b1 b2 a1 a2`, and its memory.
#[derive(Clone, Copy, Default)]
struct Pair {
    c: [f32; 5],
    s: [f32; 2],
}

impl Pair {
    /// `1 / (1 + b s + c s^2)`, right in level and slope at its corner.
    fn low_pass(b: f64, c: f64, sample_rate: f64) -> Pair {
        let corner = 1.0 / c.max(1e-30).sqrt();
        // Above the audible the corner is put as high as the rate allows.
        let corner = corner.min(0.9 * std::f64::consts::PI * sample_rate);
        let k = corner / (corner / (2.0 * sample_rate)).tan();
        let (x, y) = (b * k, c * k * k);
        let a0 = 1.0 + x + y;
        let c = [1.0, 2.0, 1.0, 2.0 * (1.0 - y), 1.0 - x + y].map(|v| (v / a0) as f32);
        Pair { c, s: [0.0; 2] }
    }

    #[inline(always)]
    fn next(&mut self, x: f32) -> f32 {
        let [b0, b1, b2, a1, a2] = self.c;
        let y = b0 * x + self.s[0];
        self.s[0] = b1 * x - a1 * y + self.s[1];
        self.s[1] = b2 * x - a2 * y;
        y
    }
}

pub struct BbdChorus {
    rate: f32,
    mode: usize,
    /// Which movement is heard, or was before the chorus went off.
    motion: usize,
    /// The triangle's place in its turn.
    phase: f64,
    /// The delay's middle and swing in samples.
    middle: Glide,
    swing: Glide,
    speed: f32,
    depth: f32,
    wet: f32,
    copy: Glide,
    hiss: f32,
    line: SincLine,
    /// The filters before and behind the delay in one: what goes into it is mono, and a
    /// delay does not mind which side of it a filter stands.
    filters: [Pair; 4],
    single: f32,
    held: f32,
    rng: Rng,
    dull: [f32; 2],
    dull_coef: f32,
}

impl BbdChorus {
    fn aim(&mut self) {
        if self.mode != OFF {
            self.motion = self.mode;
        }
        let motion = &MOTIONS[self.motion];
        self.middle.set(motion.middle * self.rate);
        self.swing.set(motion.swing * self.depth * self.rate);
        let on = (self.mode != OFF) as u32 as f32;
        self.copy.set(COPY * self.wet * on);
    }

    fn turns(&self) -> f64 {
        (MOTIONS[self.motion].hz * self.speed) as f64 / self.rate as f64
    }
}

impl EffectModule for BbdChorus {
    const SPEC: NodeSpec = NodeSpec::module(
        "bbd_chorus",
        "Chorus of a Juno",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration("mode", "Mode", &["I", "II", "I and II", "Off"], 0),
            ParamSpec::float("speed", "Speed", 0.25, 4.0, 1.0).log(),
            ParamSpec::float("depth", "Depth", 0.0, 1.5, 1.0),
            ParamSpec::float("wet", "Copies", 0.0, 1.5, 1.0),
            ParamSpec::float("hiss", "Hiss", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate;
        let glide = |value: f32| Glide::new(value, 0.02, rate);
        let pair = |[over, under]: [f64; 2]| {
            let (r, fs) = (RESISTOR, rate as f64);
            Pair::low_pass(2.0 * r * under, r * r * over * under, fs)
        };
        // The longest delay there is at one and a half times the swing, and room.
        let longest = (0.0067 * rate) as usize + 8;
        BbdChorus {
            rate,
            mode: 0,
            motion: 0,
            phase: 0.0,
            middle: glide(0.0),
            swing: glide(0.0),
            speed: 1.0,
            depth: 1.0,
            wet: 1.0,
            copy: glide(COPY),
            hiss: 0.0,
            line: SincLine::new(longest),
            filters: [
                pair(PAIRS[0]),
                pair(PAIRS[1]),
                pair(PAIRS[0]),
                pair(PAIRS[1]),
            ],
            single: super::kit::time_coef(SINGLE as f32, rate),
            held: 0.0,
            rng: Rng::new(ctx.seed),
            dull: [0.0; 2],
            dull_coef: super::kit::one_pole(6000.0, rate),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            MODE => self.mode = value as usize,
            SPEED => self.speed = value,
            DEPTH => self.depth = value,
            WET => self.wet = value,
            HISS => self.hiss = value,
            _ => {}
        }
        self.aim();
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        lines::clean(left, right, lines::LOUDEST);
        let step = self.turns();
        // (What a low-pass leaves of white noise, undone.)
        let hiss = self.hiss * HISS_LEVEL * 2.4;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let mut x = 0.5 * (*l + *r) + lines::TRACE;
            for filter in &mut self.filters {
                x = filter.next(x);
            }
            self.held += self.single * (x - self.held);
            self.line.write(self.held);

            self.phase += step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
            let turn = self.phase as f32;
            let triangle = 1.0 - 4.0 * (turn - 0.5).abs();
            let (middle, swing) = (self.middle.next(), self.swing.next() * triangle);
            let mut copies = [
                self.line.read(middle + swing),
                self.line.read(middle - swing),
            ];
            if hiss > 0.0 {
                for (copy, dull) in copies.iter_mut().zip(&mut self.dull) {
                    *dull += self.dull_coef * (self.rng.bipolar() - *dull);
                    *copy += hiss * *dull;
                }
            }
            let gain = self.copy.next();
            *l += gain * copies[0];
            *r += gain * copies[1];
        }
    }

    fn reset(&mut self) {
        self.phase = 0.0;
        self.line.clear();
        self.filters.iter_mut().for_each(|f| f.s = [0.0; 2]);
        self.held = 0.0;
        self.dull = [0.0; 2];
        for glide in [&mut self.middle, &mut self.swing, &mut self.copy] {
            glide.snap();
        }
    }

    /// The hiss goes on for as long as there is any.
    fn memory_samples(&self) -> Option<usize> {
        let hisses = self.hiss > 0.0 && self.mode != OFF;
        (!hisses).then_some((0.012 * self.rate) as usize)
    }

    fn skip(&mut self, samples: usize) {
        self.phase = (self.phase + self.turns() * samples as f64).fract();
    }
}

#[cfg(test)]
mod tests {
    use super::super::lines::measure::{both, build, click, play, resets, run, silent, sine};
    use super::*;

    const RATE: f32 = 48_000.0;

    /// The copies alone: what comes out less what went in.
    fn copies(settings: &[(&str, f32)], x: &[f32]) -> [Vec<f32>; 2] {
        let out = play::<BbdChorus>(RATE, settings, &both(x.to_vec()));
        out.map(|y| y.iter().zip(x).map(|(y, x)| y - x).collect())
    }

    /// The delay in milliseconds, from the slope of the phase between two low tones.
    fn delays(settings: &[(&str, f32)], seconds: f32) -> [Vec<f64>; 2] {
        // The phase of a tone at 100 Hz: a cycle is 10 ms, longer than any delay here.
        let hz = 100.0;
        let x = sine(RATE, hz, seconds, 0.5);
        copies(settings, &x).map(|y| {
            y.as_chunks::<480>()
                .0
                .iter()
                .enumerate()
                .skip(4)
                .map(|(block, y)| {
                    let (mut re, mut im) = (0.0, 0.0);
                    for (i, y) in y.iter().enumerate() {
                        let at = std::f64::consts::TAU * hz * (block * 480 + i) as f64 / 48_000.0;
                        re += *y as f64 * at.sin();
                        im -= *y as f64 * at.cos();
                    }
                    let turn = im.atan2(re) / std::f64::consts::TAU;
                    1000.0 / hz * turn.rem_euclid(1.0)
                })
                .collect()
        })
    }

    #[test]
    fn off_is_the_sound_as_it_is() {
        let x = sine(RATE, 440.0, 0.3, 0.5);
        let out = play::<BbdChorus>(RATE, &[("mode", OFF as f32)], &both(x.clone()));
        assert!(out[0] == x && out[1] == x);
    }

    #[test]
    fn the_delay_goes_between_its_ends_and_the_sides_go_against_each_other() {
        for (mode, hz) in [(0.0, 0.53), (1.0, 0.892)] {
            let seconds = 3.0 / hz;
            let [left, right] = delays(&[("mode", mode)], seconds);
            // The filters are a tenth of a millisecond late themselves.
            let late = 0.1;
            for side in [&left, &right] {
                let low = side.iter().copied().fold(f64::INFINITY, f64::min) - late;
                let high = side.iter().copied().fold(0.0, f64::max) - late;
                assert!((1.67..1.87).contains(&low), "{mode}: {low}");
                assert!((5.55..5.8).contains(&high), "{mode}: {high}");
            }
            for (l, r) in left.iter().zip(&right) {
                assert!((l + r - 2.0 * (3.7 + late)).abs() < 0.12, "{l} {r}");
            }
            // The triangle comes round after its period.
            let period = (100.0 / hz).round() as usize;
            for i in 0..left.len() - period {
                assert!((left[i] - left[i + period]).abs() < 0.08, "{mode} {i}");
            }
        }
    }

    #[test]
    fn the_copy_is_louder_in_the_lows_and_dull_in_the_highs() {
        let level = |hz: f64| {
            let x = sine(RATE, hz, 1.0, 0.5);
            let [y, _] = copies(&[("depth", 0.0)], &x);
            let rms = |x: &[f32]| (x.iter().map(|x| (x * x) as f64).sum::<f64>()).sqrt();
            20.0 * (rms(&y[9600..]) / rms(&x[9600..])).log10()
        };
        assert!((level(200.0) - 2.45).abs() < 0.05, "{}", level(200.0));
        assert!((level(3000.0) - 2.4).abs() < 1.5, "{}", level(3000.0));
        assert!(level(9000.0) < -3.0, "{}", level(9000.0));
        assert!(level(15_000.0) < -30.0, "{}", level(15_000.0));
    }

    #[test]
    fn only_a_hiss_that_is_turned_on_is_heard() {
        let quiet = both(silent(24_000));
        let made = play::<BbdChorus>(RATE, &[], &quiet);
        assert!(made.iter().flatten().all(|x| x.abs() < 1e-9));
        let mut hissing = build::<BbdChorus>(RATE, &[("hiss", 1.0)]);
        assert!(hissing.memory_samples().is_none());
        let made = run(&mut hissing, &quiet);
        let rms = (made[0].iter().map(|x| x * x).sum::<f32>() / 24_000.0).sqrt();
        assert!((0.5..1.5).contains(&(rms / HISS_LEVEL)), "{rms}");
        assert!(made[0] != made[1]);
    }

    #[test]
    fn it_forgets_and_starts_anew() {
        resets::<BbdChorus>(&[], &[("mode", 1.0), ("depth", 0.4), ("wet", 0.6)]);
        resets::<BbdChorus>(&[("mode", 2.0)], &[("mode", 3.0)]);
        // What it says it can hold back is all it does.
        let mut chorus = build::<BbdChorus>(RATE, &[("depth", 1.5)]);
        let memory = chorus.memory_samples().unwrap();
        run(&mut chorus, &both(vec![0.9; 48_000]));
        run(&mut chorus, &both(silent(memory)));
        let rest = run(&mut chorus, &both(silent(4800)));
        assert!(rest.iter().flatten().all(|x| x.abs() < 1e-3));
        let y = play::<BbdChorus>(RATE, &[], &both(click(RATE, 0.1)));
        assert!(y[0].iter().all(|x| x.is_finite()));
    }
}
