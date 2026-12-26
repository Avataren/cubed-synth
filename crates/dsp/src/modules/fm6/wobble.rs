//! What moves a whole DX7 voice: its LFO, which bends the pitch and takes from the
//! operators' levels, and the envelope of its pitch. Settings are the instrument's numbers.
//!
//! The laws are those that were measured on DX7s and are written down in the open: by Raph
//! Levien and Pascal Gauthier in msfa (Apache 2.0), and in the instrument's own program.

use super::kit::{self, Rng};

/// Octaves the pitch goes for a level of 99 at each sensitivity.
const PITCH_SENSE: [f32; 8] = [0.0, 10.0, 20.0, 33.0, 55.0, 92.0, 153.0, 255.0];
/// How much of the tremolo an operator takes at each sensitivity.
const LEVEL_SENSE: [f32; 4] = [0.0, 0.2588, 0.4274, 1.0];

pub(super) const WAVES: &[&str] = &[
    "Triangle",
    "Saw down",
    "Saw up",
    "Square",
    "Sine",
    "Sample and hold",
];

/// The DX7's way from 0 to 99 to a depth of 0 to 1.
fn depth(value: f32) -> f32 {
    (value * (165.0 / 64.0)).floor() * (1.0 / 256.0)
}

/// Cycles a second, 0.06 to 49.
pub(super) fn speed(value: f32) -> f32 {
    let steps = (value * (165.0 / 64.0)).floor().max(1.0);
    let steep = 11.0 + ((steps - 160.0).max(0.0) * 0.25).floor();
    steps * steep * (1.0 / 176.0)
}

/// The LFO's settings.
#[derive(Clone, Copy)]
pub(super) struct Settings {
    pub wave: usize,
    /// Cycles a second.
    pub hz: f32,
    /// 0 to 99.
    pub delay: f32,
    /// It begins anew with every key; else it runs on, the same for all voices.
    pub sync: bool,
    /// 0 to 99.
    pub to_pitch: f32,
    pub to_level: f32,
    /// 0 to 7.
    pub sense: f32,
    /// The pitch envelope, in octaves a second and octaves.
    pub rates: [f32; 4],
    pub levels: [f32; 4],
}

impl Settings {
    pub const STILL: Settings = Settings {
        wave: 0,
        hz: 6.0,
        delay: 0.0,
        sync: true,
        to_pitch: 0.0,
        to_level: 0.0,
        sense: 0.0,
        rates: [12.0; 4],
        levels: [0.0; 4],
    };
}

/// How fast the pitch goes at a rate of 0 to 99, in octaves a second.
pub(super) fn pitch_speed(rate: f32) -> f32 {
    #[rustfmt::skip]
    const RATES: [u8; 100] = [
        1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14,
        14, 15, 16, 16, 17, 18, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 30, 31, 33, 34,
        36, 37, 38, 39, 41, 42, 44, 46, 47, 49, 51, 53, 54, 56, 58, 60, 62, 64, 66, 68, 70,
        72, 74, 76, 79, 82, 85, 88, 91, 94, 98, 102, 106, 110, 115, 120, 125, 130, 135, 141,
        147, 153, 159, 165, 171, 178, 185, 193, 202, 211, 232, 243, 254, 255,
    ];
    RATES[(rate as usize).min(99)] as f32 * (1.0 / 21.3)
}

/// How far a level of 0 to 99 is from the note, in octaves; 50 is the note.
pub(super) fn pitch_level(level: f32) -> f32 {
    /// The steps at the two ends, in 32nds of an octave; between them each is one.
    const LOW: [i8; 18] = [
        -128, -116, -104, -95, -85, -76, -68, -61, -56, -52, -49, -46, -43, -41, -39, -37, -35, -33,
    ];
    const HIGH: [i8; 15] = [
        35, 38, 40, 43, 46, 49, 53, 58, 65, 73, 82, 92, 103, 115, 127,
    ];
    let level = (level as usize).min(99);
    let steps = match level {
        0..=17 => LOW[level],
        18..=84 => level as i8 - 50,
        _ => HIGH[level - 85],
    };
    steps as f32 * (1.0 / 32.0)
}

/// What moves a voice, and where it is.
pub(super) struct Wobble {
    pub set: Settings,
    /// Of the LFO, in cycles. (A run of hours must not leave the other voices': twice the
    /// digits.)
    phase: f64,
    held: f32,
    rng: Rng,
    /// Seconds since the key.
    since: f32,
    /// The pitch envelope: the stage it is in (4: it stays) and its octaves.
    stage: usize,
    pitch: f32,
}

/// What it makes of a moment.
#[derive(Clone, Copy, Default)]
pub(super) struct Moved {
    /// Octaves.
    pub pitch: f32,
    /// 0 to 1, of which an operator takes its share by [`dip`].
    pub level: f32,
}

impl Wobble {
    pub fn new() -> Wobble {
        Wobble {
            set: Settings::STILL,
            phase: 0.0,
            held: 0.5,
            // The same for every voice: they share the DX7's one LFO.
            rng: Rng::new(7),
            since: 0.0,
            stage: 4,
            pitch: 0.0,
        }
    }

    /// Nothing moves but the LFO's time.
    pub fn is_still(&self) -> bool {
        let s = &self.set;
        s.levels == [0.0; 4]
            && self.pitch == 0.0
            && s.to_level == 0.0
            && (s.to_pitch == 0.0 || s.sense == 0.0)
    }

    pub fn note_on(&mut self, fresh: bool) {
        if self.set.sync {
            self.phase = 0.5;
        }
        self.since = 0.0;
        self.stage = 0;
        if fresh {
            self.pitch = self.set.levels[3];
        }
    }

    pub fn note_off(&mut self) {
        self.stage = 3;
    }

    /// The voice falls silent at once; the LFO runs on.
    pub fn stop(&mut self) {
        self.stage = 4;
        self.pitch = 0.0;
    }

    /// `seconds` go by; the pitch's envelope runs `faster`.
    pub fn pass(&mut self, seconds: f32, faster: f32) {
        self.since += seconds;
        self.phase += (seconds * self.set.hz) as f64;
        if self.phase >= 1.0 {
            self.phase -= self.phase.floor();
            self.held = self.rng.unit();
        }
        if self.set.levels == [0.0; 4] && self.pitch == 0.0 {
            return;
        }
        let mut left = seconds * faster;
        while self.stage < 4 && left > 0.0 {
            let away = self.set.levels[self.stage] - self.pitch;
            let step = self.set.rates[self.stage] * left;
            if step < away.abs() {
                self.pitch += step * away.signum();
                return;
            }
            left -= away.abs() / self.set.rates[self.stage];
            self.pitch = self.set.levels[self.stage];
            // The third level lasts as long as the key, the fourth for good.
            self.stage = if self.stage < 2 { self.stage + 1 } else { 4 };
        }
    }

    /// The LFO, 0 to 1.
    fn wave(&self) -> f32 {
        let p = self.phase as f32;
        match self.set.wave {
            0 => 1.0 - (2.0 * p - 1.0).abs(),
            1 => 1.0 - (p + 0.5).fract(),
            2 => (p + 0.5).fract(),
            3 => (p < 0.5) as u8 as f32,
            4 => 0.5 + 0.5 * kit::sin_cycle(p),
            _ => self.held,
        }
    }

    /// How much of the LFO is there: nothing for a while after the key, then it opens.
    fn opened(&self) -> f32 {
        let a = 99.0 - self.set.delay.floor();
        if a >= 99.0 {
            return 1.0;
        }
        let steps = (16.0 + a % 16.0) * kit::exp2(1.0 + (a * (1.0 / 16.0)).floor());
        let wait = 88.0 / steps;
        let open = 88.0 / ((steps * (1.0 / 128.0)).floor() * 128.0).max(128.0);
        ((self.since - wait) / open).max(0.0).min(1.0)
    }

    pub fn now(&self) -> Moved {
        if self.is_still() {
            return Moved::default();
        }
        let (wave, opened) = (self.wave(), self.opened());
        let sense = PITCH_SENSE[(self.set.sense as usize).min(7)] * (1.0 / 256.0);
        Moved {
            pitch: self.pitch + (2.0 * wave - 1.0) * opened * depth(self.set.to_pitch) * sense,
            // Loudest where the pitch is highest.
            level: (1.0 - wave) * opened * depth(self.set.to_level),
        }
    }
}

/// How many octaves an operator of a sensitivity of 0 to 3 loses at [`Moved::level`].
#[inline]
pub(super) fn dip(level: f32, sense: f32) -> f32 {
    if level <= 0.0 || sense <= 0.0 {
        return 0.0;
    }
    // Little at first, silence at the end.
    let taken = level * LEVEL_SENSE[(sense as usize).min(3)];
    0.178 * (kit::exp2(6.46 * taken) - 1.0)
}
