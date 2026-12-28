//! What sets the air going: two folds in a larynx, or the membranes of a bird's syrinx.
//!
//! A valve in the air's way swings on its own mass and tension and is blown open by the
//! pressure under it. Its lower edge runs ahead of its upper one, and the air goes through
//! where they are nearest (Titze's kinematic folds, 1984): so it opens softly and is shut
//! hard, and the more so the harder it is blown. The swing itself is a limit cycle that needs
//! a least pressure and a few turns to grow (what Mindlin and Laje reduce the syrinx to). The
//! flow is Bernoulli's against the pressure that stands in the tube above, solved in closed
//! form, so the tube bends every pulse as it does in a throat.
//!
//! One turn hands the next what it did not use up. That return map is the logistic one: as
//! `rasp` rises the voice first doubles its period, then doubles it again and falls into
//! chaos, with windows of order between, which is the way real folds go when they are driven
//! too hard (Titze, Herzel, Fitch). Its mean is taken out, so a rough voice is still on its
//! note.
//!
//! Chaos of every turn against the next is noise to the ear, though, and a big beast is not
//! hoarse: its folds fall in step over two, three or four turns, stay there for a few dozen,
//! and tip over into another pattern (Anikin and others, "Harsh is large", 2021). `order` goes
//! from the one to the other: what is left are tones below the note, which make it larger. A
//! pattern is in how hard the turns are and leaves their time alone, as in ANGUS (Liuni and
//! others, 2020), whose growls were not told from real ones.

use super::super::kit::{sin_cycle, Rng};

/// Two valves: a larynx uses the second when it sounds on two notes at once, a bird has two.
pub const VALVES: usize = 2;

/// What the player's body does, for a few frames.
#[derive(Clone, Copy, Debug)]
pub struct Air {
    /// The pressure under the valve; 1 is somebody who talks.
    pub push: f32,
    /// The gap when it does not swing: 0 the edges just touch, above 1 they never do.
    pub rest: f32,
    /// How far the lower edge runs ahead, in cycles.
    pub lag: f32,
    /// How far each valve would swing.
    pub swing: [f32; VALVES],
    pub rasp: f32,
    /// How far the rasp keeps to a pattern of turns.
    pub order: f32,
    /// The false folds above, which shut every second time.
    pub growl: f32,
    /// How deep something loose shuts the way, `loose` cycles a step.
    pub flutter: f32,
    pub loose: f32,
    /// The noise of the air in the slit, already scaled to the step, and its low-pass.
    pub breath: f32,
    pub soft: f32,
    /// How sharp the edges are when they meet: the low-pass of the gap.
    pub keen: f32,
}

impl Air {
    pub const STILL: Air = Air {
        push: 0.0,
        rest: 0.5,
        lag: 0.1,
        swing: [0.0; VALVES],
        rasp: 0.0,
        order: 0.0,
        growl: 0.0,
        flutter: 0.0,
        loose: 0.0005,
        breath: 0.0,
        soft: 0.3,
        keen: 0.5,
    };

    /// Part of the way to another.
    pub fn toward(&self, to: &Air, part: f32) -> Air {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Air {
            push: mix(self.push, to.push),
            rest: mix(self.rest, to.rest),
            lag: mix(self.lag, to.lag),
            swing: std::array::from_fn(|k| mix(self.swing[k], to.swing[k])),
            rasp: mix(self.rasp, to.rasp),
            order: to.order,
            growl: mix(self.growl, to.growl),
            flutter: mix(self.flutter, to.flutter),
            loose: mix(self.loose, to.loose),
            breath: mix(self.breath, to.breath),
            soft: mix(self.soft, to.soft),
            keen: mix(self.keen, to.keen),
        }
    }
}

/// The least pressure that keeps a valve swinging.
const THRESHOLD: f32 = 0.04;
/// The swing a turn grows by at most, and the one it starts from.
const GROWTH: f32 = 0.55;
const SEED: f32 = 0.12;

/// How strong the turns of a pattern are against each other, over two, three and four turns.
/// Each is as much above as below nothing, which keeps the voice on its note.
const PATTERNS: [&[f32]; 5] = [
    &[0.85, -0.85],
    &[1.0, -0.65, -0.35],
    &[1.0, -0.6, 0.35, -0.75],
    &[0.9, 0.15, -1.05],
    &[0.7, -0.5, 0.55, -0.75],
];

/// The pattern a valve's turns are in.
#[derive(Clone, Copy, Default)]
struct Step {
    pattern: usize,
    at: usize,
    /// Turns until it tips over into another.
    left: u32,
}

pub struct Folds {
    phase: [f32; VALVES],
    /// How far it swings now, and what this turn makes of it and of its own length.
    swing: [f32; VALVES],
    kick: [f32; VALVES],
    pace: [f32; VALVES],
    /// The return map, and its mean.
    map: [f32; VALVES],
    mean: [f32; VALVES],
    step: [Step; VALVES],
    /// Their tempo wanders, from turn to turn a little.
    drift: [f32; VALVES],
    odd: bool,
    loose: f32,
    /// The air that went through at the last step.
    pub flow: f32,
    area: [f32; VALVES],
    noise: [f32; 2],
    /// The gap between the folds and the sound from elsewhere, rounded.
    gap: [f32; 2],
    other: [f32; 2],
    rng: Rng,
}

impl Folds {
    pub fn new(rng: Rng) -> Folds {
        Folds {
            phase: [0.0; VALVES],
            swing: [0.0; VALVES],
            kick: [1.0; VALVES],
            pace: [1.0; VALVES],
            map: [0.6; VALVES],
            mean: [0.0; VALVES],
            step: [Step::default(); VALVES],
            drift: [0.0; VALVES],
            odd: false,
            loose: 0.0,
            flow: 0.0,
            area: [0.0; VALVES],
            noise: [0.0; 2],
            gap: [0.0; 2],
            other: [0.0; 2],
            rng,
        }
    }

    /// Nothing moves.
    pub fn still(&mut self) {
        self.swing = [0.0; VALVES];
        self.area = [0.0; VALVES];
        self.kick = [1.0; VALVES];
        self.pace = [1.0; VALVES];
        self.mean = [0.0; VALVES];
        self.flow = 0.0;
        self.noise = [0.0; 2];
        self.gap = [0.0; 2];
        self.other = [0.0; 2];
    }

    /// The next note is on its way: folds that were still begin to swing at `hard`, 0 a
    /// breath, 1 all at once.
    pub fn wake(&mut self, hard: f32) {
        for k in 0..VALVES {
            if self.swing[k] < 0.05 {
                self.phase[k] = 0.0;
                self.swing[k] = SEED + (1.0 - SEED) * hard;
            }
        }
    }

    /// Where the next turn of a valve stands in its pattern. The rougher, the longer they are.
    fn in_step(&mut self, k: usize, rasp: f32) -> f32 {
        let step = &mut self.step[k];
        step.at += 1;
        if step.at >= PATTERNS[step.pattern].len() {
            step.at = 0;
            if step.left == 0 {
                let most = 1.0 + (PATTERNS.len() - 1) as f32 * (1.2 * rasp).min(1.0);
                step.pattern = (self.rng.unit() * most) as usize % PATTERNS.len();
                step.left = 8 + (self.rng.unit() * 24.0) as u32;
            }
            step.left -= 1;
        }
        PATTERNS[step.pattern][step.at]
    }

    /// A valve comes round.
    #[inline(never)]
    fn turn(&mut self, k: usize, air: &Air) {
        self.phase[k] -= (self.phase[k] as i32) as f32;
        let rasp = air.rasp;
        // 2.9 settles, 3 doubles, 3.45 doubles again, 3.57 is chaos.
        let drive = 2.9 + 1.05 * rasp.min(1.0).sqrt();
        let x = self.map[k];
        let next = drive * x * (1.0 - x) + 0.004 * self.rng.bipolar();
        self.map[k] = next.max(0.02).min(0.98);
        let off = (self.map[k] - 0.6) * 2.2;
        self.mean[k] += 0.06 * (off - self.mean[k]);
        let mut off = off - self.mean[k];
        let mut uneven = 0.34;
        if air.order > 0.0 {
            // In how hard they strike and not in when: a stroke that is a few hundredths early or
            // late is on its note still, but its highs are anywhere, and that is noise.
            off += (self.in_step(k, rasp) - off) * air.order;
            uneven *= 1.0 - air.order;
        }
        let off = off * (3.0 * rasp).min(1.0);
        // (Nor by much: folds that hardly swing do not meet, and make no highs. One hard stroke
        // among weak ones is a needle in the highs, which is heard as clipping.)
        let deep = (0.25 + 0.75 * rasp) * (1.0 - 0.6 * air.order);
        // No two turns of a living thing are quite alike.
        let (a, b) = (self.rng.bipolar(), self.rng.bipolar());
        self.kick[k] = (1.0 + off * deep + 0.03 * a).max(0.05);
        self.drift[k] += 0.1 * (b - self.drift[k]);
        let drift = b + (1.3 * self.drift[k] - b) * air.order;
        self.pace[k] = (1.0 - uneven * off * deep + 0.004 * drift)
            .max(0.4)
            .min(2.0);
        let to = air.swing[k] * (1.0 - THRESHOLD / air.push.max(THRESHOLD)).sqrt();
        let swing = self.swing[k];
        self.swing[k] = if to > swing {
            (swing + GROWTH * swing.max(0.02) * (1.0 - swing / to)).min(to)
        } else {
            swing + 0.4 * (to - swing)
        };
        if k == 0 {
            self.odd = !self.odd;
        }
    }

    /// One step: the wave that sets out into the tube, for the one that comes `back`.
    /// `steps` are the cycles each valve goes on by, `other` a sound from elsewhere.
    #[inline(always)]
    pub fn step(
        &mut self,
        air: &Air,
        steps: [f32; VALVES],
        back: f32,
        noise: f32,
        other: f32,
    ) -> f32 {
        let mut gap = 0.0;
        for k in 0..VALVES {
            self.phase[k] += steps[k] * self.pace[k];
            if self.phase[k] >= 1.0 {
                self.turn(k, air);
            }
        }
        for k in 0..VALVES {
            if k > 0 && air.swing[k] <= 0.0 && self.area[k] == 0.0 {
                continue;
            }
            let edge = |lag: f32| sin_cycle(self.phase[k] + lag);
            let swing = self.swing[k] * self.kick[k];
            let area = air.rest + swing * edge(air.lag).min(edge(-air.lag));
            let area = if k == 0 || air.swing[k] > 0.0 {
                area
            } else {
                0.0
            };
            // The mean over the step: the instant it shuts falls between two of them.
            gap += open(self.area[k], area);
            self.area[k] = area;
        }
        if air.growl > 0.0 && self.odd {
            let shut = sin_cycle(0.5 * self.phase[0]);
            gap *= 1.0 - air.growl * shut * shut;
        }
        self.loose += air.loose;
        self.loose -= (self.loose as i32) as f32;
        if air.flutter > 0.0 {
            let shut = sin_cycle(0.5 * self.loose);
            let shut = shut * shut;
            gap *= 1.0 - air.flutter * shut * shut;
        }
        // Flesh is soft: the gap has no corners. (To round the flow instead would bring the
        // answer to the wave in the tube too late, and folds that stand open would feed the
        // tube with its own echo until it whistled by itself.)
        for (rounds, to) in [(&mut self.gap, gap), (&mut self.other, other)] {
            rounds[0] += air.keen * (to - rounds[0]);
            rounds[1] += air.keen * (rounds[0] - rounds[1]);
        }
        let through = flow(air.push - 2.0 * back, self.gap[1]);
        self.flow = through;
        let [first, second] = &mut self.noise;
        *first += air.soft * (noise - *first);
        *second += air.soft * (*first - *second);
        // The wind breaks up with the square of its speed, until it cannot any more.
        let wild = through * through / (1.0 + 0.5 * through * through);
        0.985 * back + through + self.other[1] + *second * air.breath * wild
    }
}

/// The flow through a gap with so much pressure over it, against what it sends into the tube.
/// (More pressure is more flow, by no more than it is itself: so what comes back up the tube
/// is swallowed or turned, never made larger.)
#[inline(always)]
fn flow(drop: f32, gap: f32) -> f32 {
    2.0 * drop * gap / (gap + (gap * gap + 4.0 * drop.abs()).sqrt() + 1e-9)
}

/// The mean of what is above 0 on the straight line from `a` to `b`.
#[inline(always)]
fn open(a: f32, b: f32) -> f32 {
    let (high, low) = (a.max(b), a.min(b));
    if low >= 0.0 {
        0.5 * (a + b)
    } else if high <= 0.0 {
        0.0
    } else {
        0.5 * high * high / (high - low)
    }
}
