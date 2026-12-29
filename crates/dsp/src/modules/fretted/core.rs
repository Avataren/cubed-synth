//! The strings of a note, and what is heard of them.

use std::f32::consts::PI;

use super::drive::Drive;
use super::line::{Two, LOWEST, TICK};
use super::neck::{heavy, Settings};
use super::string::{Now, Pace, Str};
use crate::modules::kit::{exp2, one_pole, time_coef, Rng};
use crate::modules::wood::Wood;
use crate::modules::Context;

/// The strings of a note, one or two, and those of the note before that still ring.
const STRINGS: usize = 4;
/// A step of the pitch that is a finger and not a bend, in octaves.
const STEP: f32 = 0.7 / 12.0;
/// How fast a string dies that the hand stops for the next note, in seconds.
const STOPPED: f32 = 0.03;

pub struct Core {
    pace: Pace,
    rng: Rng,
    strings: [Str; STRINGS],
    /// Which two play; the other two die away under them.
    pair: usize,
    was: Now,
    pub changed: bool,
    held: bool,
    /// Where the pitch was a tick ago, in octaves.
    octave: f32,
    /// Frames until the next look.
    pub left: usize,
    coil: Coil,
    drive: Drive,
    drive_by: f32,
    wood: Wood,
    /// The bridge a body hangs on: a heavy one lets the highs through less.
    bridge: f32,
    bridge_coef: f32,
    body: f32,
    awake: bool,
}

impl Core {
    pub fn new(ctx: &Context) -> Core {
        let rate = ctx.sample_rate;
        let ticks = rate / TICK as f32;
        Core {
            pace: Pace {
                rate,
                pitch: time_coef(0.0025, ticks),
                hand: time_coef(0.004, ticks),
            },
            rng: Rng::new(ctx.seed),
            strings: std::array::from_fn(|_| Str::new(rate)),
            pair: 0,
            was: Now::default(),
            changed: true,
            held: false,
            octave: 0.0,
            left: 0,
            coil: Coil::default(),
            drive: Drive::default(),
            drive_by: 0.0,
            wood: Wood::new(rate),
            bridge: 0.0,
            bridge_coef: 1.0,
            body: 0.0,
            awake: false,
        }
    }

    pub fn reset(&mut self) {
        for string in &mut self.strings {
            string.sounds = false;
            string.hand.stop();
        }
        self.coil = Coil::default();
        self.drive = Drive::default();
        self.wood.clear();
        self.bridge = 0.0;
        (self.held, self.awake) = (false, false);
        self.left = 0;
        self.changed = true;
    }

    /// Whether anything is left to be heard.
    pub fn awake(&self) -> bool {
        self.awake
    }

    pub fn note_on(&mut self, now: &Now, set: &Settings, velocity: f32) {
        // The hand that plucks stops what still rings, under the new note.
        for string in &mut self.strings {
            string.letting_goal = set.release / STOPPED;
            string.hand.stop();
        }
        self.pair ^= 2;
        self.held = true;
        self.awake = true;
        self.octave = now.hz.log2();
        let now = &Now {
            hz: (now.hz.max(LOWEST)).min(0.1 * self.pace.rate * set.harmonic.max(1) as f32),
            ..*now
        };
        self.body = set.body;
        if set.body > 0.0 {
            self.wood.settle(set.body_size);
            let corner = heavy(set.body_size).min(0.3 * self.pace.rate);
            self.bridge_coef = one_pole(corner, self.pace.rate);
        }
        let wood = (set.body > 0.0).then_some(&self.wood);
        let count = if set.course > 0 { 2 } else { 1 };
        let pair = &mut self.strings[self.pair..self.pair + 2];
        for (k, string) in pair.iter_mut().enumerate() {
            string.sounds = false;
            if k >= count {
                continue;
            }
            // Never quite as it was tuned.
            let mut cents = 0.4 * self.rng.bipolar();
            if count > 1 {
                cents += (k as f32 - 0.5) * set.spread;
            }
            // The thin one of a pair is an octave up, but for the high ones.
            let octave = k == 1 && set.course == 2 && now.hz < 210.0;
            string.ratio = exp2(cents / 1200.0) * if octave { 2.0 } else { 1.0 };
            string.start(now, set, velocity, wood, self.pace, &mut self.rng);
            if count > 1 {
                let share = if octave { 0.55 } else { 0.72 };
                string.level_goal *= share;
                string.level = string.level_goal;
            }
        }
        self.changed = true;
        self.left = 0;
    }

    pub fn note_off(&mut self, set: &Settings) {
        self.held = false;
        for string in &mut self.strings[self.pair..self.pair + 2] {
            // (A hand that lies on it already may take more than that.)
            string.letting_goal = string.letting_goal.max(1.0);
            if string.sounds && set.scratch > 0.0 && set.release < 1.0 {
                // The finger leaves the winding of a string that still swings.
                let level = 0.6 * set.scratch * string.wound(set) * string.swings();
                string.hand.scrape(level, 0.02, 1_800.0, self.pace.rate);
            }
        }
    }

    #[cfg(test)]
    pub fn power(&self) -> f32 {
        self.strings
            .iter()
            .map(|s| if s.sounds { s.line.power } else { 0.0 })
            .sum()
    }

    #[cfg(test)]
    pub fn frets_are_over(&self) -> bool {
        self.strings
            .iter()
            .filter(|s| s.sounds)
            .all(|s| s.line.frets.round == super::frets::Round::Over)
    }

    /// Looks at the controls: where everything goes in the next [`TICK`] frames.
    pub fn tick(&mut self, now: &Now, set: &Settings, velocity: f32) {
        self.left = TICK;
        if !self.awake {
            return;
        }
        let octave = now.hz.max(1.0).log2();
        let step = octave - std::mem::replace(&mut self.octave, octave);
        let wood = (set.body > 0.0).then_some(&self.wood);
        if self.held && step.abs() > STEP {
            for string in &mut self.strings[self.pair..self.pair + 2] {
                if string.sounds {
                    string.stop_at(now, set, velocity, wood, self.pace);
                }
            }
            self.changed = true;
        }
        let moved = std::mem::replace(&mut self.changed, false)
            || Now {
                hz: self.was.hz,
                ..*now
            } != self.was;
        self.was = *now;
        for (k, string) in self.strings.iter_mut().enumerate() {
            if string.sounds {
                let hz = (k & 2 == self.pair).then_some(now.hz);
                string.tick(now, set, hz, moved, wood, self.pace, &mut self.rng);
            }
        }
        self.body += self.pace.hand * (set.body - self.body);
        self.coil.aim(now.tone, now.q(), self.pace.rate);
        self.drive_by = set.drive;
    }

    pub fn run(&mut self, left: &mut [f32], right: &mut [f32]) {
        left.fill(0.0);
        right.fill(0.0);
        if !self.awake {
            return;
        }
        let n = left.len().min(right.len()).min(TICK);
        let (mut heard, mut bridge) = ([0.0f32; TICK], [0.0f32; TICK]);
        let mut rings = false;
        let wooden = self.body > 1e-4;
        for string in &mut self.strings {
            if string.sounds {
                string.run(n, &mut heard, wooden.then_some(&mut bridge), &mut self.rng);
                rings = true;
            }
        }
        self.coil.run(&mut heard[..n]);
        self.drive
            .run(self.drive_by, self.pace.rate, &mut heard[..n]);
        if wooden {
            for x in &mut bridge[..n] {
                self.bridge += self.bridge_coef * (self.body * *x - self.bridge);
                *x = self.bridge;
            }
            if self.bridge.abs() < 1e-20 {
                self.bridge = 0.0;
            }
            self.wood.run(&bridge[..n], &mut left[..n], &mut right[..n]);
            let bare = 1.0 - self.body;
            for ((l, r), x) in left.iter_mut().zip(right).zip(&heard[..n]) {
                *l = ceiling(*l + bare * x);
                *r = ceiling(*r + bare * x);
            }
        } else {
            let heard = heard.map(ceiling);
            left[..n].copy_from_slice(&heard[..n]);
            right[..n].copy_from_slice(&heard[..n]);
        }
        let coil = self.coil.s[0].abs() + self.coil.s[1].abs();
        if !rings && coil < 1e-7 && !(wooden && self.wood.sounds()) {
            self.awake = false;
            self.coil.s = [0.0; 2];
        }
    }

    /// Once a block: nothing that is no number stays.
    pub fn rest(&mut self) {
        let coil = self.coil.s[0].abs() + self.coil.s[1].abs();
        if coil.is_nan() || coil >= 1e4 {
            self.reset();
        }
    }
}

/// Nothing a player does comes near this; settings that no guitar has might, and are held.
fn ceiling(x: f32) -> f32 {
    const FREE: f32 = 4.0;
    let over = (x.abs() - FREE).max(0.0);
    x - x.signum() * over * over / (over + FREE)
}

/// The coil with its cable: it passes the lows, sings a little where it resonates, and lets
/// nothing much through above.
#[derive(Clone, Copy, Debug, Default)]
struct Coil {
    /// Where the knobs stand, and what that makes of the two below.
    knobs: Two,
    goal: Two,
    g: f32,
    r: f32,
    all: f32,
    step: Two,
    s: Two,
}

impl Coil {
    fn aim(&mut self, hz: f32, q: f32, rate: f32) {
        if self.knobs != [hz, q] {
            self.knobs = [hz, q];
            self.goal = [(PI * (hz / rate).min(0.45)).tan(), 1.0 / q];
        } else if self.step == [0.0; 2] {
            return;
        } else {
            [self.g, self.r] = self.goal;
            self.all = 0.0;
        }
        if self.g == 0.0 {
            [self.g, self.r] = self.goal;
        }
        let part = 1.0 / TICK as f32;
        self.step = [
            (self.goal[0] - self.g) * part,
            (self.goal[1] - self.r) * part,
        ];
    }

    fn run(&mut self, x: &mut [f32]) {
        let [mut s0, mut s1] = self.s;
        for x in x.chunks_mut(4) {
            let n = x.len() as f32;
            self.g += n * self.step[0];
            self.r += n * self.step[1];
            let (g, both) = (self.g, self.r + self.g);
            if self.step != [0.0; 2] || self.all == 0.0 {
                self.all = 1.0 / (1.0 + g * both);
            }
            let all = self.all;
            for x in x {
                let high = (*x - both * s0 - s1) * all;
                let band = g * high + s0;
                let low = g * band + s1;
                s0 = g * high + band;
                s1 = g * band + low;
                *x = low;
            }
        }
        // (Denormals, and what a hostile knob may have left.)
        self.s = [s0, s1].map(|s| if s.abs() > 1e-20 { s } else { 0.0 });
    }
}
