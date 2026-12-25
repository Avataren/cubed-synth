//! How loud the reed is, whatever it is set to.
//!
//! The wave inside is 30 dB larger in one tube than in another and hardly tells how hard the
//! note is blown. What a setting will give is estimated first (from a few thousand settings
//! that were tried), so the start of a note is right already; then the sound is listened to and
//! the rest is made up for, slowly.

use super::bore::log2;
use super::player::part;

/// A product of two things that are known of a setting, and how much it counts for.
pub type Term = (u8, u8, f32);

pub fn estimate<const N: usize>(of: &[Term], known: &[f32; N]) -> f32 {
    let term = |&(a, b, k): &Term| k * known[a as usize] * known[b as usize];
    of.iter().map(term).sum()
}

pub struct Level {
    /// The power of the sound, and how long it has been listened to.
    power: f32,
    heard: f32,
    seconds: f32,
    /// How fast it learns at first.
    quick: f32,
    /// What the sound was expected to be, and what that is off by, in dB.
    gives: f32,
    wrong: f32,
    gain: f32,
    step: f32,
}

/// A power in dB.
fn in_db(power: f32) -> f32 {
    3.010_3 * log2(power.max(1e-12))
}

/// So that a gain of 0.5 is about as loud as the other generators.
const LOUDNESS: f32 = -10.5;
/// The most the estimate may be wrong.
const MOST: f32 = 15.0;
/// No wave may be larger than this, whatever is done to the reed.
const PEAK: f32 = 2.5;

impl Level {
    pub fn new() -> Level {
        Level {
            power: 0.0,
            heard: 0.0,
            seconds: 0.0,
            quick: 0.015,
            gives: 0.0,
            wrong: 0.0,
            gain: 0.0,
            step: 0.0,
        }
    }

    /// A new note.
    pub fn start(&mut self, fresh: bool) {
        if fresh {
            (self.power, self.gain, self.wrong) = (0.0, 0.0, 0.0);
        }
        (self.seconds, self.heard, self.quick) = (0.0, 0.0, 0.015);
    }

    /// Other fingers: what was learned of the last note says little of this one.
    pub fn leap(&mut self) {
        self.wrong *= 0.5;
        (self.seconds, self.heard, self.quick) = (0.0, 0.0, 0.06);
    }

    /// The next tick: a breath of `breath` in a reed that is expected to give `gives` dB.
    /// (Of one that is no longer blown nothing is expected: the last of its wave dies away.)
    pub fn look(
        &mut self,
        breath: f32,
        gives: Option<f32>,
        hz: f32,
        trust: f32,
        dt: f32,
        frames: usize,
    ) {
        self.gives = gives.unwrap_or(self.gives);
        let gives = self.gives;
        self.seconds += dt;
        let cycles = self.seconds * hz;
        if trust > 0.0 && cycles > 1.5 && self.heard > 0.0 {
            let off = in_db(self.power) - gives;
            let to = off.max(-MOST).min(MOST);
            // Quick at first, for what is off by much; then as slow as a player's ear.
            let time = self.quick + 0.5 * self.seconds.min(1.0);
            self.wrong += trust * (to - self.wrong) * part(dt, time);
        }
        let loud = breath.max(0.0);
        let loud = loud * loud.sqrt().sqrt();
        let mut db = (LOUDNESS - gives - self.wrong).min(60.0);
        if self.heard > 1.0 {
            // A wave that comes out much too large is held down at once.
            db = db.min(LOUDNESS + 5.0 - in_db(self.power));
        }
        let to = loud * super::super::kit::db_gain(db);
        self.step = (to - self.gain) / frames as f32;
    }

    /// Listens to the next frames and sets their level.
    pub fn play(&mut self, sound: &mut [f32], rate: f32, hz: f32) {
        let mut sum = 0.0;
        for x in sound.iter_mut() {
            sum += *x * *x;
            self.gain += self.step;
            *x = (*x * self.gain).max(-PEAK).min(PEAK);
        }
        self.hear(sum, sound.len(), rate, hz);
    }

    /// The same for two sides.
    pub fn play_both(&mut self, left: &mut [f32], right: &mut [f32], rate: f32, hz: f32) {
        let mut sum = 0.0;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            sum += 0.5 * (*l * *l + *r * *r);
            self.gain += self.step;
            *l = (*l * self.gain).max(-PEAK).min(PEAK);
            *r = (*r * self.gain).max(-PEAK).min(PEAK);
        }
        self.hear(sum, left.len(), rate, hz);
    }

    fn hear(&mut self, sum: f32, frames: usize, rate: f32, hz: f32) {
        // Some three cycles, or the level would follow the wave.
        let dt = frames as f32 / rate;
        self.heard += dt * hz;
        let k = part(dt, 3.0 / hz)
            .max(dt * hz / self.heard.max(1e-3))
            .min(1.0);
        self.power += k * (sum / frames.max(1) as f32 - self.power);
    }
}
