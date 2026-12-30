//! More or less of the attack of every stroke, and of what rings after it.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};
use crate::nodes::dynamics::{level_db, step_coef, GainLine, Hold, FLOOR_DB, STEP};
use crate::nodes::effect_kit::{ramp_frames, Ramp, CHUNK};

const ATTACK: usize = 1;
const SUSTAIN: usize = 2;
const LEVEL: usize = 3;

/// The most it adds or takes, in dB.
const MOST_DB: f32 = 12.0;
/// How far apart the followers may get: after a pause they are together again soon.
const APART_DB: f32 = 24.0;
/// How fast the three followers rise and fall, in ms.
const FAST: [f32; 2] = [1.0, 60.0];
const SLOW: [f32; 2] = [25.0, 60.0];
const LONG: [f32; 2] = [1.0, 600.0];

/// Three followers of the level in dB. While a stroke begins the fast one is over the slow one:
/// that is its attack. While it dies away the fast one is under the long one: that is what
/// rings. Only differences of levels count, so soft strokes are treated as loud ones are.
pub struct Transients {
    sample_rate: f32,
    /// -1 to 1.
    attack: Ramp,
    sustain: Ramp,
    /// In dB.
    level: Ramp,
    hold: Hold,
    line: GainLine,
    followers: Followers,
    /// The gain on its way, in dB, without `level`.
    db: f32,
    /// The coefficient of one step of that way.
    smooth: f32,
    most: f32,
    running: bool,
}

/// In dB, and the coefficients of one step up and one down.
struct Followers {
    fast: f32,
    slow: f32,
    long: f32,
    steps: [[f32; 2]; 3],
}

impl Followers {
    fn new(sample_rate: f32) -> Followers {
        Followers {
            fast: FLOOR_DB,
            slow: FLOOR_DB,
            long: FLOOR_DB,
            steps: [FAST, SLOW, LONG].map(|times| times.map(|ms| step_coef(ms, sample_rate))),
        }
    }

    fn reset(&mut self) {
        (self.fast, self.slow, self.long) = (FLOOR_DB, FLOOR_DB, FLOOR_DB);
    }

    /// So many steps at this level; how far the attack stands out, and what rings.
    #[inline(always)]
    fn step(&mut self, level: f32, steps: i32) -> [f32; 2] {
        let follow = |value: f32, [up, down]: [f32; 2]| {
            let coef = if level > value { up } else { down };
            let coef = if steps == 1 { coef } else { coef.powi(steps) };
            level + coef * (value - level)
        };
        let [fast, slow, long] = self.steps;
        self.fast = follow(self.fast, fast);
        self.slow = follow(self.slow, slow).max(self.fast - APART_DB);
        self.long = follow(self.long, long).min(self.fast + APART_DB);
        [self.fast - self.slow, self.long - self.fast].map(|d| d.clamp(0.0, MOST_DB))
    }
}

impl EffectModule for Transients {
    const SPEC: NodeSpec = NodeSpec::module(
        "transients",
        "Transients",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("attack", "Attack", -100.0, 100.0, 0.0)
                .unit("%")
                .glides(),
            ParamSpec::float("sustain", "Sustain", -100.0, 100.0, 0.0)
                .unit("%")
                .glides(),
            ParamSpec::float("level", "Level", -18.0, 18.0, 0.0)
                .unit("dB")
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Transients {
            sample_rate: ctx.sample_rate,
            attack: Ramp::new(0.0),
            sustain: Ramp::new(0.0),
            level: Ramp::new(0.0),
            hold: Hold::new(ctx.sample_rate),
            line: GainLine::new(),
            followers: Followers::new(ctx.sample_rate),
            db: 0.0,
            smooth: step_coef(1.0, ctx.sample_rate),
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
        match index {
            ATTACK => self.attack.set(value * 0.01, frames),
            SUSTAIN => self.sustain.set(value * 0.01, frames),
            LEVEL => self.level.set(value, frames),
            _ => {}
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if !self.running {
            // The level it begins with is there from the first sample.
            self.line.jump(self.level.value());
            self.running = true;
        }
        self.most = (-self.db).max(0.0);
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            let mut gains = [1.0; CHUNK];
            let gains = &mut gains[..left.len()];
            let Transients {
                attack,
                sustain,
                level,
                hold,
                line,
                followers,
                db,
                smooth,
                most,
                ..
            } = self;
            line.run(left, right, gains, |peak| {
                for ramp in [&mut *attack, &mut *sustain, &mut *level] {
                    ramp.skip(STEP as u32);
                }
                let [begins, rings] = followers.step(level_db(hold.step(peak)), 1);
                let wanted = attack.value() * begins + sustain.value() * rings;
                let wanted = wanted.clamp(-MOST_DB, MOST_DB);
                *db = wanted + *smooth * (*db - wanted);
                if db.abs() < 1e-6 {
                    *db = 0.0;
                }
                *most = most.max(-*db);
                *db + level.value()
            });
            for ((l, r), gain) in left.iter_mut().zip(right.iter_mut()).zip(gains) {
                (*l, *r) = (*l * *gain, *r * *gain);
            }
        }
    }

    fn reduction_db(&self) -> f32 {
        self.most
    }

    fn reset(&mut self) {
        for ramp in [&mut self.attack, &mut self.sustain, &mut self.level] {
            ramp.snap();
        }
        self.hold.reset();
        self.line = GainLine::new();
        self.followers.reset();
        (self.db, self.most, self.running) = (0.0, 0.0, false);
    }

    fn memory_samples(&self) -> Option<usize> {
        let ramps = [&self.attack, &self.sustain, &self.level];
        let busy = ramps.iter().any(|ramp| ramp.moving());
        // Silence in is silence out at once; only the followers go on, in `skip`.
        Some(if busy { usize::MAX } else { 0 })
    }

    fn skip(&mut self, samples: usize) {
        if !self.running || samples == 0 {
            return;
        }
        let steps = self.line.skip(samples);
        self.hold.skip(steps);
        let [begins, rings] = self.followers.step(FLOOR_DB, steps.min(1 << 30) as i32);
        let wanted = self.attack.value() * begins + self.sustain.value() * rings;
        self.db = wanted.clamp(-MOST_DB, MOST_DB);
        self.line.jump(self.db + self.level.value());
    }
}
