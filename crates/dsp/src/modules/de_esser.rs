//! A de-esser: the highs of a voice are turned down while an s is louder in them than the rest.

use super::kit::db_gain;
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};
use crate::nodes::dynamics::{level_db, step_coef, Hold, Monitor, STEP};
use crate::nodes::effect_kit::{ramp_frames, Ramp, CHUNK};
use crate::nodes::svf::Svf;

const FREQ: usize = 1;
const THRESHOLD: usize = 2;
const RANGE: usize = 3;
const RELEASE: usize = 4;

/// Under this a sound is too quiet for an s to matter.
const QUIET_DB: f32 = -50.0;
/// How much of what an s is too loud is taken off it.
const SHARE: f32 = 0.75;
const ATTACK_MS: f32 = 1.0;
const SQRT_2: f32 = std::f32::consts::SQRT_2;

/// One filter gives the highs and the band round `freq`; of both as much is taken off as makes a
/// high shelf of any depth whose poles stand still:
/// (G s² + √2 √G s + 1) / (s² + √2 s + 1). With nothing to take off the sound is not touched.
///
/// What counts is the level of the highs against the whole sound, so it does the same to a soft
/// voice as to a loud one.
pub struct DeEsser {
    sample_rate: f32,
    freq: Ramp,
    threshold_db: Ramp,
    range_db: Ramp,
    filter: Svf<2>,
    /// The peaks of the step under way, of the highs and of the whole, and the samples it has.
    peaks: [f32; 2],
    count: usize,
    levels: [Hold; 2],
    /// The coefficients of one step.
    attack: f32,
    release: f32,
    /// The reduction, in dB, and the most there was in the block.
    db: f32,
    most: f32,
    /// How much of the highs and of the band is added (less than nothing) at the start of the
    /// step, and what each sample adds to that.
    shelf: [f32; 2],
    slope: [f32; 2],
    monitor: Monitor,
    running: bool,
}

impl EffectModule for DeEsser {
    const SPEC: NodeSpec = NodeSpec::module(
        "de_esser",
        "De-esser",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("freq", "Above", 2_000.0, 12_000.0, 5_500.0)
                .unit("Hz")
                .log()
                .glides(),
            // The s against the whole.
            ParamSpec::float("threshold_db", "Threshold", -30.0, 0.0, -10.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("range_db", "Range", 0.0, 18.0, 8.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("release_ms", "Release", 10.0, 300.0, 50.0)
                .unit("ms")
                .log()
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        DeEsser {
            sample_rate: ctx.sample_rate,
            freq: Ramp::new(5_500.0),
            threshold_db: Ramp::new(-10.0),
            range_db: Ramp::new(8.0),
            filter: Svf::new(),
            peaks: [0.0; 2],
            count: 0,
            levels: [Hold::new(ctx.sample_rate), Hold::new(ctx.sample_rate)],
            attack: step_coef(ATTACK_MS, ctx.sample_rate),
            release: 0.0,
            db: 0.0,
            most: 0.0,
            shelf: [0.0; 2],
            slope: [0.0; 2],
            monitor: Monitor::new(ctx.sample_rate),
            running: false,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let frames = if self.running {
            ramp_frames(self.sample_rate)
        } else {
            0
        };
        match index {
            FREQ => {
                self.freq.set(value, frames);
                self.tune();
            }
            THRESHOLD => self.threshold_db.set(value, frames),
            RANGE => self.range_db.set(value.max(0.0), frames),
            RELEASE if value.is_finite() => self.release = step_coef(value, self.sample_rate),
            _ => {}
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.running = true;
        self.most = self.db;
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            let mut highs = [[0.0; CHUNK]; 2];
            let [high_l, high_r] = &mut highs;
            let (high_l, high_r) = (&mut high_l[..left.len()], &mut high_r[..left.len()]);
            let mut at = 0;
            while at < left.len() {
                if self.count == STEP {
                    self.step();
                }
                let to = (at + STEP - self.count).min(left.len());
                self.run(
                    [&mut left[at..to], &mut right[at..to]],
                    [&mut high_l[at..to], &mut high_r[at..to]],
                );
                at = to;
            }
            self.monitor.sound(left, right, [high_l, high_r]);
        }
        self.filter.flush();
        if !(self.shelf[0].is_finite() && self.shelf[1].is_finite()) {
            self.quiet();
        }
    }

    fn reduction_db(&self) -> f32 {
        self.most
    }

    fn listen(&mut self, on: bool) {
        self.monitor.listen(on, self.running);
    }

    fn reset(&mut self) {
        self.filter.reset();
        self.quiet();
        self.monitor.reset();
        for ramp in [&mut self.freq, &mut self.threshold_db, &mut self.range_db] {
            ramp.snap();
        }
        self.tune();
        (self.most, self.running) = (0.0, false);
    }

    fn memory_samples(&self) -> Option<usize> {
        let ramps = [&self.freq, &self.threshold_db, &self.range_db];
        let busy = ramps.iter().any(|ramp| ramp.moving()) || self.monitor.changing();
        Some(if busy { usize::MAX } else { 1 })
    }

    fn skip(&mut self, _samples: usize) {
        // Any silence is longer than its memory for an s.
        self.filter.reset();
        self.quiet();
    }
}

impl DeEsser {
    fn tune(&mut self) {
        self.filter
            .tune(self.freq.value(), SQRT_2, self.sample_rate);
    }

    /// Nothing heard, nothing taken off.
    fn quiet(&mut self) {
        (self.peaks, self.count) = ([0.0; 2], 0);
        self.levels.iter_mut().for_each(Hold::reset);
        self.db = 0.0;
        (self.shelf, self.slope) = ([0.0; 2], [0.0; 2]);
    }

    /// The end of a step: how deep the shelf shall be at the end of the next.
    fn step(&mut self) {
        if self.freq.moving() {
            self.freq.skip(STEP as u32);
            self.tune();
        }
        self.threshold_db.skip(STEP as u32);
        self.range_db.skip(STEP as u32);

        let [high, whole] = &mut self.levels;
        let high = level_db(high.step(self.peaks[0]));
        let whole = level_db(whole.step(self.peaks[1]));
        (self.peaks, self.count) = ([0.0; 2], 0);
        let mut wanted = 0.0;
        if whole > QUIET_DB {
            let over = (high - whole - self.threshold_db.value()).max(0.0);
            wanted = (SHARE * over).min(self.range_db.value());
        }
        let coef = if wanted > self.db {
            self.attack
        } else {
            self.release
        };
        self.db = wanted + coef * (self.db - wanted);
        if self.db < 1e-6 {
            self.db = 0.0;
        }
        self.most = self.most.max(self.db);

        for (shelf, slope) in self.shelf.iter_mut().zip(self.slope) {
            *shelf += slope * STEP as f32;
        }
        let to = if self.db == 0.0 {
            [0.0; 2]
        } else {
            let root = db_gain(-0.5 * self.db);
            [root * root - 1.0, SQRT_2 * (root - 1.0)]
        };
        for i in 0..2 {
            self.slope[i] = (to[i] - self.shelf[i]) / STEP as f32;
            if to[i] == 0.0 && self.slope[i].abs() < 1e-7 {
                (self.shelf[i], self.slope[i]) = (0.0, 0.0);
            }
        }
    }

    /// Samples of one step.
    fn run(&mut self, [left, right]: [&mut [f32]; 2], [high_l, high_r]: [&mut [f32]; 2]) {
        let sound = left.iter_mut().zip(right.iter_mut());
        let highs = high_l.iter_mut().zip(high_r.iter_mut());
        let [mut high_peak, mut peak] = self.peaks;
        for ((l, r), (high_l, high_r)) in sound.zip(highs) {
            self.count += 1;
            let at = self.count as f32;
            let x = [*l, *r];
            let taps = self.filter.next(x);
            let high = self.filter.high_of(x, &taps);
            let level = high[0].abs().max(high[1].abs());
            high_peak = if level > high_peak { level } else { high_peak };
            let level = l.abs().max(r.abs());
            peak = if level > peak { level } else { peak };
            let of_high = self.shelf[0] + self.slope[0] * at;
            let of_band = self.shelf[1] + self.slope[1] * at;
            *l += of_high * high[0] + of_band * taps.band[0];
            *r += of_high * high[1] + of_band * taps.band[1];
            (*high_l, *high_r) = (high[0], high[1]);
        }
        self.peaks = [high_peak, peak];
    }
}
