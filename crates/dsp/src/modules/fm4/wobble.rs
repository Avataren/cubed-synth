//! The LFO of a TX81Z's voice: four waves that bend the pitch and take from the levels of the
//! operators that feel it, a wait after the key, and a way of its own to begin with the key.

use super::super::kit::Rng;
use super::laws;

pub const WAVES: &[&str] = &["Saw up", "Square", "Triangle", "Sample and hold"];
const NOISE: usize = 3;

/// The settings, 0 to 99 each if nothing else is said.
#[derive(Clone, Copy)]
pub struct Settings {
    pub wave: usize,
    pub speed: f32,
    pub delay: f32,
    /// It begins anew with every key.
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

pub struct Wobble {
    pub set: Settings,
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

    /// Where it is now, with the wheel at 0 to 1. The wait and the slow opening are for the depth
    /// the voice has by itself; what the wheel adds is there at once.
    pub fn now(&self, wheel: f32) -> Moved {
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
        let (up, taken) = self.wave();
        let mut moved = Moved::default();
        if bends {
            let depth = laws::lfo_to_pitch(s.to_pitch * opened + by_pitch);
            moved.pitch = up * depth * laws::PITCH_SENSE[(s.pitch_sense as usize).min(7)];
        }
        if dips {
            let depth = laws::lfo_to_level(s.to_level * opened + by_level);
            moved.level = taken * depth * laws::LEVEL_SENSE[(s.level_sense as usize).min(3)];
        }
        moved
    }
}
