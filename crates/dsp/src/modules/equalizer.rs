//! An equaliser with two shelves, four bells and a low and a high cut of up to
//! 48 dB an octave: the tone controls of a channel strip. Flat it passes the
//! sound on bit for bit, and a band that is flat costs nothing.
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

use super::svf::{self, Section};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

mod design;
use design::{butterworth, Biquad, Kind, SLOPES};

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
const LOW_CUT_SLOPE: usize = 14;
const HIGH_CUT_SLOPE: usize = 15;
const LOW_Q: usize = 16;
const HIGH_Q: usize = 17;
const MID3_FREQ: usize = 18;
const MID3_GAIN: usize = 19;
const MID3_Q: usize = 20;
const MID4_FREQ: usize = 21;
const MID4_GAIN: usize = 22;
const MID4_Q: usize = 23;
const PARAMS: usize = 24;

/// A cut at the end of its range is off.
const LOW_CUT_OFF: f64 = 10.0;
const HIGH_CUT_OFF: f64 = 22_000.0;
const MOST_DB: f64 = 18.0;
/// The Q of a shelf that bends without a hump: the root of a half, to as many digits as a file
/// and a screen have.
#[allow(clippy::approx_constant)]
const SHELF_Q: f64 = 0.7071;
/// The choices of a cut's slope, in dB an octave.
const SLOPE_NAMES: &[&str] = &["12", "24", "48"];
/// 24 dB over full scale: every band turned up on one spot stops here.
const CEILING: f32 = 16.0;

/// Frames between two designs of a filter on the move, whose coefficients go in
/// straight lines from one to the next.
const TICK: usize = 32;
/// How long a setting takes to cover 63 % of a step.
const GLIDE_SECONDS: f64 = 0.015;

const COUNT: usize = 14;

/// The filters in the order the sound goes through them, and where their settings are
/// among the module's: frequency, gain and Q; of a cut frequency and slope, and then which
/// of its sections this is. (The first six were there first, and a patch keeps its sound to
/// the bit: what was added later comes behind them.)
const FILTERS: [(Kind, [usize; 3]); COUNT] = [
    (Kind::LowCut, [LOW_CUT, LOW_CUT_SLOPE, 0]),
    (Kind::LowShelf, [LOW_FREQ, LOW_GAIN, LOW_Q]),
    (Kind::Bell, [MID1_FREQ, MID1_GAIN, MID1_Q]),
    (Kind::Bell, [MID2_FREQ, MID2_GAIN, MID2_Q]),
    (Kind::HighShelf, [HIGH_FREQ, HIGH_GAIN, HIGH_Q]),
    (Kind::HighCut, [HIGH_CUT, HIGH_CUT_SLOPE, 0]),
    (Kind::Bell, [MID3_FREQ, MID3_GAIN, MID3_Q]),
    (Kind::Bell, [MID4_FREQ, MID4_GAIN, MID4_Q]),
    (Kind::LowCut, [LOW_CUT, LOW_CUT_SLOPE, 1]),
    (Kind::LowCut, [LOW_CUT, LOW_CUT_SLOPE, 2]),
    (Kind::LowCut, [LOW_CUT, LOW_CUT_SLOPE, 3]),
    (Kind::HighCut, [HIGH_CUT, HIGH_CUT_SLOPE, 1]),
    (Kind::HighCut, [HIGH_CUT, HIGH_CUT_SLOPE, 2]),
    (Kind::HighCut, [HIGH_CUT, HIGH_CUT_SLOPE, 3]),
];

/// One filter of the chain: where its settings are and where they go.
#[derive(Clone, Copy)]
struct Filter {
    kind: Kind,
    /// Octaves above 1 Hz, dB, octaves of Q (of a cut and a shelf above the flat one).
    /// A cut's "gain" is how much of it there is, 0 or 1.
    at: [f64; 3],
    target: [f64; 3],
    section: Section,
    moving: bool,
}

impl Filter {
    fn new(kind: Kind) -> Filter {
        Filter {
            kind,
            at: [10.0, 0.0, 0.0],
            target: [10.0, 0.0, 0.0],
            section: Section::default(),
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
            let [c1, c2, c3, ..] = self.section.coefs;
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
        self.section.hold(self.coefs_here(rate));
    }

    /// The next tick's way: a part `step` of what is left.
    fn tick(&mut self, step: f64, rate: f64) {
        if !self.moving {
            return;
        }
        if self.at == self.target {
            self.snap(rate);
            return;
        }
        for (at, target) in self.at.iter_mut().zip(self.target) {
            *at += step * (target - *at);
            if (target - *at).abs() < 1e-4 {
                *at = target;
            }
        }
        self.section.head_for(self.coefs_here(rate), TICK);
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
    /// What is louder behind the filters is held. Not a setting: it stays when the rest is reset.
    loudest: f32,
    rate: f64,
    glide: f64,
    /// The settings by the module's numbers.
    settings: [f64; PARAMS],
    filters: [Filter; COUNT],
    level: Level,
    /// Frames to the next tick while something moves, on a grid of its own so that
    /// the block size does not matter.
    left: usize,
    /// No sound has gone through yet: settings jump.
    fresh: bool,
}

impl Equalizer {
    /// Where the settings want filter `which`.
    fn aim(&self, which: usize) -> [f64; 3] {
        let (kind, [hz, second, third]) = FILTERS[which];
        let value = self.settings[hz];
        let on = match kind {
            Kind::LowCut => value > LOW_CUT_OFF * 1.0001,
            Kind::HighCut => value < HIGH_CUT_OFF * 0.9999,
            Kind::Bell => {
                return [
                    value.log2(),
                    self.settings[second],
                    self.settings[third].log2(),
                ]
            }
            // (Exactly 0 at the default.)
            Kind::LowShelf | Kind::HighShelf => {
                let q = self.settings[third] / SHELF_Q as f32 as f64;
                return [value.log2(), self.settings[second], q.log2()];
            }
        };
        let f = &self.filters[which];
        let sections = SLOPES[(self.settings[second] as usize).min(SLOPES.len() - 1)];
        let there = on && third < sections;
        [
            // A cut that is switched off fades out where it is.
            if on || f.is_flat() {
                value.log2()
            } else {
                f.at[0]
            },
            there as u8 as f64,
            // ... and as a section that is not needed any more with the bend it has.
            if third < sections {
                butterworth(sections, third).log2()
            } else {
                f.target[2]
            },
        ]
    }

    fn is_moving(&self) -> bool {
        self.level.is_moving() || self.filters.iter().any(|f| f.moving)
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
            ParamSpec::enumeration("low_cut_slope", "Low cut slope", SLOPE_NAMES, 0)
                .unit("dB/oct")
                .glides(),
            ParamSpec::enumeration("high_cut_slope", "High cut slope", SLOPE_NAMES, 0)
                .unit("dB/oct")
                .glides(),
            ParamSpec::float("low_q", "Low Q", 0.3, 2.0, SHELF_Q)
                .log()
                .glides(),
            ParamSpec::float("high_q", "High Q", 0.3, 2.0, SHELF_Q)
                .log()
                .glides(),
            ParamSpec::float("mid3_freq", "Bell 3", 40.0, 16_000.0, 1_000.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("mid3_gain", "Bell 3 gain", -MOST_DB, MOST_DB, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid3_q", "Bell 3 Q", 0.2, 12.0, 0.9)
                .log()
                .glides(),
            ParamSpec::float("mid4_freq", "Bell 4", 40.0, 16_000.0, 5_000.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("mid4_gain", "Bell 4 gain", -MOST_DB, MOST_DB, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid4_q", "Bell 4 Q", 0.2, 12.0, 0.9)
                .log()
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate as f64;
        Equalizer {
            loudest: CEILING,
            rate,
            glide: 1.0 - (-(TICK as f64) / (GLIDE_SECONDS * rate)).exp(),
            settings: std::array::from_fn(|i| Self::SPEC.params[i].default),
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

    fn lift(&mut self) {
        self.loudest = CEILING * super::kit::LIFT;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let value = value as f64;
        let Some(setting) = self.settings.get_mut(index) else {
            return;
        };
        *setting = value;
        if index == LEVEL {
            self.level.target = value;
            if self.fresh {
                self.level.snap();
            }
            return;
        }
        for (which, (kind, parts)) in FILTERS.into_iter().enumerate() {
            let cut = matches!(kind, Kind::LowCut | Kind::HighCut);
            if !parts[..if cut { 2 } else { 3 }].contains(&index) {
                continue;
            }
            let target = self.aim(which);
            let f = &mut self.filters[which];
            f.target = target;
            if f.is_flat() {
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
            let moving = self.is_moving();
            let filters = self.filters.iter_mut().filter(|f| !f.is_flat());
            let sections = filters.map(|f| &mut f.section);
            let (l, r) = (&mut left[at..at + n], &mut right[at..at + n]);
            svf::run::<COUNT>(sections, l, r, moving);
            self.level
                .run([&mut left[at..at + n], &mut right[at..at + n]]);
            at += n;
        }
        for f in &mut self.filters {
            if f.is_flat() {
                f.section.silence();
            } else {
                f.section.flush();
            }
        }
        let loudest = self.loudest;
        for side in [left, right] {
            for x in side {
                let held = x.max(-loudest).min(loudest);
                *x = if x.is_nan() { 0.0 } else { held };
            }
        }
    }

    fn reset(&mut self) {
        for f in &mut self.filters {
            f.section.silence();
            f.snap(self.rate);
        }
        self.level.snap();
        self.left = 0;
        self.fresh = true;
    }

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }

    fn response(&self, hz: f64) -> Option<f64> {
        let turn = hz / self.rate;
        let filters = self.filters.iter().filter(|f| !f.is_flat());
        let db = filters.map(|f| svf::response(&f.section.coefs, turn));
        Some(db.sum::<f64>() + self.level.at)
    }
}

#[cfg(test)]
mod tests;
