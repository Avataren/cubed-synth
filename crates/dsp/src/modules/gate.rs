//! A gate: what is quieter than the threshold is turned down.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};
use crate::nodes::dynamics::{level_db, step_coef, GainLine, Heard, Hold, FLOOR_DB, STEP};
use crate::nodes::effect_kit::{ramp_frames, Ramp, CHUNK};

/// Once it is open it closes this much under the threshold, so that a sound that stands right at
/// the threshold does not make it flutter.
const APART_DB: f32 = 4.0;

const THRESHOLD: usize = 1;
const RATIO: usize = 2;
const RANGE: usize = 3;
const ATTACK: usize = 4;
const HOLD: usize = 5;
const RELEASE: usize = 6;
const KEY_LOW: usize = 7;
const KEY_HIGH: usize = 8;

pub struct Gate {
    sample_rate: f32,
    heard: Heard,
    level: Hold,
    line: GainLine,
    settings: Settings,
    swing: Swing,
    /// The most it has turned down in the block, in dB.
    most: f32,
    /// It has sounded since it was reset: a new setting may not jump.
    running: bool,
}

struct Settings {
    threshold_db: Ramp,
    ratio: Ramp,
    range_db: Ramp,
    /// The coefficients of one step.
    attack: f32,
    release: f32,
    /// The steps it waits before it closes.
    hold: u32,
}

impl Settings {
    fn ramps(&mut self) -> [&mut Ramp; 3] {
        [&mut self.threshold_db, &mut self.ratio, &mut self.range_db]
    }

    fn moving(&self) -> bool {
        self.threshold_db.moving() || self.ratio.moving() || self.range_db.moving()
    }

    /// Whether a sound of this level opens the gate or keeps it open, and how far it is turned
    /// down.
    fn curve(&self, level: f32, open: bool) -> (bool, f32) {
        let threshold = self.threshold_db.value();
        let open = level > threshold || (open && level >= threshold - APART_DB);
        if open {
            return (true, 0.0);
        }
        let under = (threshold - level).max(0.0);
        (
            false,
            (under * (self.ratio.value() - 1.0)).min(self.range_db.value()),
        )
    }
}

/// Where the gate is on its way.
#[derive(Clone, Copy)]
struct Swing {
    /// `None` until it has heard something: then it starts where that sound puts it.
    open: Option<bool>,
    /// The steps left before it closes.
    wait: u32,
    /// How far it turns down.
    db: f32,
}

impl Swing {
    const START: Swing = Swing {
        open: None,
        wait: 0,
        db: 0.0,
    };

    fn step(&mut self, level: f32, settings: &Settings) -> f32 {
        let (open, wanted) = settings.curve(level, self.open == Some(true));
        if self.open.is_none() {
            self.db = wanted;
        }
        self.open = Some(open);
        if wanted <= self.db {
            self.wait = settings.hold;
            self.db = wanted + settings.attack * (self.db - wanted);
            if self.db < 1e-6 {
                self.db = 0.0;
            }
        } else if self.wait > 0 {
            self.wait -= 1;
        } else {
            self.db = wanted + settings.release * (self.db - wanted);
        }
        self.db
    }

    /// So many steps of silence at once.
    fn rest(&mut self, steps: u32, settings: &Settings) {
        let (_, wanted) = settings.curve(FLOOR_DB, false);
        self.open = Some(false);
        let (coef, steps) = if wanted <= self.db {
            (settings.attack, steps)
        } else {
            let left = steps.saturating_sub(self.wait);
            self.wait = self.wait.saturating_sub(steps);
            (settings.release, left)
        };
        self.db = wanted + coef.powi(steps.min(1 << 30) as i32) * (self.db - wanted);
    }
}

impl EffectModule for Gate {
    const SPEC: NodeSpec = NodeSpec::module(
        "gate",
        "Gate",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("threshold_db", "Threshold", -80.0, 0.0, -38.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("ratio", "Ratio", 1.0, 20.0, 3.0)
                .log()
                .glides(),
            ParamSpec::float("range_db", "Range", 0.0, 80.0, 24.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("attack_ms", "Attack", 0.1, 50.0, 1.0)
                .unit("ms")
                .log()
                .glides(),
            ParamSpec::float("hold_ms", "Hold", 0.0, 500.0, 40.0)
                .unit("ms")
                .glides(),
            ParamSpec::float("release_ms", "Release", 5.0, 2_000.0, 120.0)
                .unit("ms")
                .log()
                .glides(),
            // What it hears: everything, or only what is between these two (off at the ends).
            ParamSpec::float("key_low_hz", "Hears above", 20.0, 1_000.0, 20.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("key_high_hz", "Hears below", 60.0, 20_000.0, 20_000.0)
                .unit("Hz")
                .log()
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Gate {
            sample_rate: ctx.sample_rate,
            heard: Heard::new(ctx.sample_rate),
            level: Hold::new(ctx.sample_rate),
            line: GainLine::new(),
            settings: Settings {
                threshold_db: Ramp::new(-38.0),
                ratio: Ramp::new(3.0),
                range_db: Ramp::new(24.0),
                attack: 0.0,
                release: 0.0,
                hold: 0,
            },
            swing: Swing::START,
            most: 0.0,
            running: false,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let frames = if self.running {
            ramp_frames(self.sample_rate)
        } else {
            0
        };
        let settings = &mut self.settings;
        match index {
            THRESHOLD => settings.threshold_db.set(value, frames),
            RATIO => settings.ratio.set(value.max(1.0), frames),
            RANGE => settings.range_db.set(value.max(0.0), frames),
            ATTACK if value.is_finite() => settings.attack = step_coef(value, self.sample_rate),
            // (What is no number becomes 0.)
            HOLD => settings.hold = (value * 1e-3 * self.sample_rate / STEP as f32) as u32,
            RELEASE if value.is_finite() => settings.release = step_coef(value, self.sample_rate),
            KEY_LOW => self.heard.filter.set_low_hz(value),
            KEY_HIGH => self.heard.filter.set_high_hz(value),
            _ => {}
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.block(left, right, None);
    }

    fn render_keyed(&mut self, left: &mut [f32], right: &mut [f32], key: (&[f32], &[f32])) {
        self.block(left, right, Some([key.0, key.1]));
    }

    fn reduction_db(&self) -> f32 {
        self.most
    }

    fn listen(&mut self, on: bool) {
        self.heard.monitor.listen(on, self.running);
    }

    fn reset(&mut self) {
        self.heard.reset();
        self.level.reset();
        self.line = GainLine::new();
        self.swing = Swing::START;
        self.settings.ramps().into_iter().for_each(Ramp::snap);
        (self.most, self.running) = (0.0, false);
    }

    fn memory_samples(&self) -> Option<usize> {
        // Silence in is silence out at once; only the gain goes on, in `skip`.
        let busy = self.settings.moving() || self.heard.monitor.changing();
        Some(if busy { usize::MAX } else { 0 })
    }

    fn skip(&mut self, samples: usize) {
        if !self.running {
            return;
        }
        self.heard.filter.reset();
        // Until the last peak is forgotten step by step, the rest at once.
        let first = samples.min((self.level.steps() as usize * 2 + 2) * STEP);
        let steps = (samples - first) / STEP;
        for _ in 0..first {
            self.next(0.0);
        }
        self.swing.rest(steps as u32, &self.settings);
        for _ in 0..samples - first - steps * STEP {
            self.next(0.0);
        }
        self.line.jump(-self.swing.db);
    }
}

impl Gate {
    /// What a step makes of its peak: the gain in dB.
    #[inline(always)]
    fn step(
        settings: &mut Settings,
        level: &mut Hold,
        swing: &mut Swing,
        most: &mut f32,
        peak: f32,
    ) -> f32 {
        if settings.moving() {
            for ramp in settings.ramps() {
                ramp.skip(STEP as u32);
            }
        }
        let db = swing.step(level_db(level.step(peak)), settings);
        *most = most.max(db);
        -db
    }

    fn next(&mut self, x: f32) -> f32 {
        let Gate {
            settings,
            level,
            swing,
            most,
            line,
            ..
        } = self;
        line.next(x, |peak| Self::step(settings, level, swing, most, peak))
    }

    fn block(&mut self, left: &mut [f32], right: &mut [f32], key: Option<[&[f32]; 2]>) {
        self.running = true;
        self.most = self.swing.db;
        let mut at = 0;
        while at < left.len() {
            let to = (at + CHUNK).min(left.len());
            let (left, right) = (&mut left[at..to], &mut right[at..to]);
            let mut heard = [[0.0; CHUNK]; 2];
            let key = key.map(|key| key.map(|side| &side[at..to]));
            let heard = self
                .heard
                .take(key.unwrap_or([&*left, &*right]), &mut heard);
            let mut gains = [1.0; CHUNK];
            let gains = &mut gains[..left.len()];
            let Gate {
                settings,
                level,
                swing,
                most,
                line,
                ..
            } = self;
            line.run(heard[0], heard[1], gains, |peak| {
                Self::step(settings, level, swing, most, peak)
            });
            for ((l, r), gain) in left.iter_mut().zip(right.iter_mut()).zip(gains) {
                (*l, *r) = (*l * *gain, *r * *gain);
            }
            self.heard.monitor.sound(left, right, heard);
            at = to;
        }
    }
}
