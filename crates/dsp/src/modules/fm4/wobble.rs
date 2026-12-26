//! The LFO of a TX81Z's voice: four waves that bend the pitch and take from the levels of the
//! operators that feel it, a wait after the key, and a way of its own to begin with the key.

use super::super::kit::{exp2, Rng};
use super::laws;
use super::voice::SEGMENT;

pub const WAVES: &[&str] = &["Saw up", "Square", "Triangle", "Sample and hold"];
const NOISE: usize = 3;

/// The settings, 0 to 99 each if nothing else is said.
#[derive(Clone, Copy)]
pub struct Settings {
    pub wave: usize,
    pub speed: f32,
    pub delay: f32,
    /// It begins anew with every key. Each note has an LFO of its own here; the instrument has
    /// one for all notes of a voice, so there a new key begins it, and its delay, anew for those
    /// that sound already too.
    pub sync: bool,
    pub to_pitch: f32,
    pub to_level: f32,
    /// What the wheel adds to both when it is all the way up.
    pub wheel_to_pitch: f32,
    pub wheel_to_level: f32,
    /// 0 to 7 and 0 to 3.
    pub pitch_sense: f32,
    pub level_sense: f32,
}

/// A stretch of a segment through which the LFO stands still.
#[derive(Clone, Copy)]
pub struct Run {
    /// In the chip's samples.
    pub length: usize,
    /// By what the pitch is multiplied, and the level of an operator that feels it.
    pub bend: f32,
    pub left: f32,
}

impl Run {
    /// A whole segment in which nothing jumps.
    const ALL: Run = Run {
        length: SEGMENT,
        bend: 1.0,
        left: 1.0,
    };
}

/// The noise draws at most every fourth sample.
const RUNS: usize = SEGMENT / 3 + 1;

pub struct Wobble {
    pub set: Settings,
    runs: [Run; RUNS],
    count: usize,
    /// Cycles a second, or numbers a second of the noise.
    hz: f32,
    wait: f32,
    /// In cycles. (A run of hours must not leave the other voices': twice the digits.)
    phase: f64,
    held: f32,
    rng: Rng,
    /// Seconds since the key.
    since: f32,
}

/// What it makes of a moment, in octaves: how far the pitch is off, and what an operator loses
/// that feels it.
#[derive(Clone, Copy, Default)]
pub struct Moved {
    pub pitch: f32,
    pub level: f32,
}

impl Wobble {
    pub fn new() -> Wobble {
        Wobble {
            set: Settings {
                wave: 2,
                speed: 35.0,
                delay: 0.0,
                sync: false,
                to_pitch: 0.0,
                to_level: 0.0,
                wheel_to_pitch: 0.0,
                wheel_to_level: 0.0,
                pitch_sense: 0.0,
                level_sense: 0.0,
            },
            runs: [Run::ALL; RUNS],
            count: 1,
            hz: laws::lfo_speed(35.0, false),
            wait: 0.0,
            phase: 0.0,
            held: 0.5,
            // The same for every voice: they share the instrument's one LFO.
            rng: Rng::new(81),
            since: 0.0,
        }
    }

    /// Call it when the settings have changed.
    pub fn tune(&mut self) {
        self.hz = laws::lfo_speed(self.set.speed, self.set.wave == NOISE);
        self.wait = laws::lfo_wait(self.set.delay);
    }

    pub fn note_on(&mut self) {
        if self.set.sync {
            self.phase = 0.0;
        }
        self.since = 0.0;
    }

    pub fn pass(&mut self, seconds: f32) {
        self.since += seconds;
        self.phase += (seconds * self.hz) as f64;
        if self.phase >= 1.0 {
            self.phase -= self.phase.floor();
            self.held = self.rng.unit();
        }
    }

    /// The wave as the pitch has it, -1 to 1, and as the levels do, 0 to 1 of what is taken:
    /// least where the pitch is highest.
    fn wave(&self) -> (f32, f32) {
        let p = self.phase as f32;
        match self.set.wave {
            0 => (2.0 * p - 2.0 * (p >= 0.5) as u8 as f32, 1.0 - p),
            1 => {
                let first = (p < 0.5) as u8 as f32;
                (2.0 * first - 1.0, first)
            }
            2 => {
                let quarter = p + 0.25 - (p >= 0.75) as u8 as f32;
                (1.0 - (4.0 * quarter - 2.0).abs(), (2.0 * p - 1.0).abs())
            }
            _ => (2.0 * self.held - 1.0, self.held),
        }
    }

    /// The stretches of the last segment, in all of it.
    pub fn runs(&self) -> &[Run] {
        &self.runs[..self.count]
    }

    /// Lets a segment go by, with the wheel at 0 to 1, and says what the LFO makes of all of it.
    /// The noise jumps within a segment: that is in its [`runs`](Wobble::runs).
    pub fn segment(&mut self, wheel: f32) -> Moved {
        (self.runs[0], self.count) = (Run::ALL, 1);
        let most = self.depth(wheel);
        if self.set.wave != NOISE || (most.pitch == 0.0 && most.level == 0.0) {
            self.pass(laws::SEGMENT_SECONDS);
            let (up, taken) = self.wave();
            return Moved {
                pitch: up * most.pitch,
                level: taken * most.level,
            };
        }
        self.since += laws::SEGMENT_SECONDS;
        let step = self.hz as f64 / laws::CHIP_RATE;
        let (mut from, mut count) = (0, 0);
        for at in 0..SEGMENT {
            self.phase += step;
            if self.phase < 1.0 {
                continue;
            }
            self.phase -= 1.0;
            if at > from && count < RUNS - 1 {
                self.runs[count] = self.run(at - from, most);
                (from, count) = (at, count + 1);
            }
            self.held = self.rng.unit();
        }
        self.runs[count] = self.run(SEGMENT - from, most);
        self.count = count + 1;
        Moved::default()
    }

    fn run(&self, length: usize, most: Moved) -> Run {
        let (up, taken) = self.wave();
        Run {
            length,
            bend: exp2(up * most.pitch),
            left: exp2(-taken * most.level),
        }
    }

    /// How far it goes at most now. The wait and the slow opening are for the depth the voice has
    /// by itself; what the wheel adds is there at once.
    fn depth(&self, wheel: f32) -> Moved {
        let s = &self.set;
        let (by_pitch, by_level) = (wheel * s.wheel_to_pitch, wheel * s.wheel_to_level);
        let bends = (s.to_pitch > 0.0 || by_pitch > 0.0) && s.pitch_sense > 0.0;
        let dips = (s.to_level > 0.0 || by_level > 0.0) && s.level_sense > 0.0;
        if !bends && !dips {
            return Moved::default();
        }
        let opened = if self.wait > 0.0 {
            ((self.since - self.wait) / self.wait).max(0.0).min(1.0)
        } else {
            1.0
        };
        let mut moved = Moved::default();
        if bends {
            let depth = laws::lfo_to_pitch(s.to_pitch * opened + by_pitch);
            moved.pitch = depth * laws::PITCH_SENSE[(s.pitch_sense as usize).min(7)];
        }
        if dips {
            let depth = laws::lfo_to_level(s.to_level * opened + by_level);
            moved.level = depth * laws::LEVEL_SENSE[(s.level_sense as usize).min(3)];
        }
        moved
    }
}
