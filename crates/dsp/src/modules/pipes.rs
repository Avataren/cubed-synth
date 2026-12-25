//! The ranks of a pipe organ, for the `harmonic` node: what each pipe adds to its sines.
//!
//! A drawbar draws a rank here, and a key sounds one pipe of each. A pipe is a thing of its
//! own: it has its own harmonics (many in the bass, few in the treble, as organ builders
//! scale them), its own hair's breadth from the pitch, so that ranks beat slowly with one
//! another, and its own place, C and C sharp on opposite sides of the case. And it speaks by
//! itself: at first the upper harmonics are there, too loud, with a rush of air, then the
//! note settles under them, in the bass after a tenth of a second and more, in the treble
//! at once. High ranks break back an octave where their pipes would be too small, so the
//! top of the keyboard is full rather than shrill.
//!
//! How the harmonics come and by how much they are too loud was measured on recordings of
//! single pipes.

use super::kit::{self, Rng};

/// Pipes a key sounds: as many as there are drawbars.
pub(super) const RANKS: usize = 9;

/// A rank: its drawbar, how many times the key's pitch it sounds, and its sines, from which
/// lane on and how many. Ranks that are drawn together are next to each other, as whole
/// groups of lanes that are silent cost nothing.
#[derive(Clone, Copy)]
pub(super) struct Rank {
    pub bar: usize,
    ratio: f32,
    /// Where in its turn it begins.
    pub phase: f32,
    pub from: usize,
    pub count: usize,
}

const fn rank(bar: usize, ratio: f32, phase: f32, from: usize, count: usize) -> Rank {
    Rank {
        bar,
        ratio,
        phase,
        from,
        count,
    }
}

#[rustfmt::skip]
pub(super) const RANK: [Rank; RANKS] = [
    rank(2, 1.0, 0.0, 0, 14),
    rank(3, 2.0, 0.25, 14, 10),
    rank(4, 3.0, 0.25, 24, 6),
    rank(5, 4.0, 0.5, 30, 8),
    rank(7, 6.0, 0.0, 38, 5),
    rank(8, 8.0, 0.75, 43, 5),
    rank(0, 0.5, 0.25, 48, 10),
    rank(1, 1.5, 0.0, 58, 4),
    rank(6, 5.0, 0.0, 62, 2),
];

/// A pipe of an upper rank is not tuned higher than this: it repeats the octave below.
const SMALLEST: f32 = 3_200.0;
const MIDDLE_C: f32 = 261.63;

/// One pipe.
#[derive(Clone, Copy, Default)]
pub(super) struct Pipe {
    /// Times the key's pitch.
    pub ratio: f32,
    /// Next to its neighbours.
    pub loud: f32,
    /// How far from the key's pitch at middle C its own is, in octaves.
    pub octaves: f32,
    /// How much of its speech is still to come, 1 to 0, and how fast that goes, in octaves
    /// a second.
    pub speech: f32,
    settle: f32,
    /// What the wind makes of its level just now.
    pub breath: f32,
    /// Left or right in the case, -1 to 1.
    pub place: f32,
}

impl Pipe {
    /// The pipe of rank `r` for a key.
    pub fn of(r: usize, hz: f32, key: i32) -> Pipe {
        let mut ratio = RANK[r].ratio;
        while ratio >= 3.0 && ratio * hz > SMALLEST {
            ratio *= 0.5;
        }
        // The same pipe every time: as well as its tuner could, and as it stands.
        let mut own = Rng::new(0x0f1e ^ (key as u64) << 8 ^ (r as u64) << 24);
        let cents = 1.6 * own.bipolar();
        let side = if key & 1 == 0 { 1.0 } else { -1.0 };
        let across = if r & 1 == 0 { 0.6 } else { -0.8 };
        let octaves = (ratio * hz / MIDDLE_C).max(1e-3).log2();
        Pipe {
            ratio: ratio * kit::exp2(cents * (1.0 / 1200.0)),
            // A big pipe takes more wind than a small one, and gives more.
            loud: kit::exp2(0.08 * own.bipolar() - 0.25 * octaves),
            octaves,
            speech: 0.0,
            settle: 0.0,
            breath: 1.0,
            place: side * across,
        }
    }

    /// How much longer (or shorter) it takes over things than one at middle C.
    pub fn slowness(&self) -> f32 {
        kit::exp2((-0.6 * self.octaves).max(-2.5).min(1.6))
    }

    /// Octaves of amplitude by which its harmonics fall an octave, where one at middle C
    /// has `tilt`.
    pub fn tilt(&self, tilt: f32) -> f32 {
        let more = if self.octaves > 0.0 { 0.5 } else { 0.3 };
        // The smallest are no longer than a finger, and nearly pure.
        let small = 0.6 * (self.octaves - 2.5).max(0.0);
        (tilt + more * self.octaves + small).max(0.0)
    }

    /// It is to speak, over about `attack` seconds.
    pub fn speak(&mut self, attack: f32) {
        self.speech = 1.0;
        // Down to a tenth in twice the time the note takes to come.
        self.settle = 1.66 / (attack * self.slowness()).max(0.004);
    }

    /// The next moment of its speech, and of the wind in it.
    pub fn go_on(&mut self, time: f32, chiff: f32, wind: f32, rng: &mut Rng) {
        if self.speech > 0.0 {
            self.speech *= kit::exp2(-self.settle * time);
            if self.speech < 1e-3 {
                self.speech = 0.0;
            }
        }
        let rush = wind + 0.5 * chiff * self.speech;
        self.breath = 1.0 + rush * rng.bipolar();
    }
}

/// How much too loud harmonic `n` (from 1) is as a pipe begins to speak.
pub(super) fn overblown(n: usize, chiff: f32) -> f32 {
    match n {
        1 => 0.0,
        2..=4 => 5.0 * chiff,
        _ => 3.0 * chiff,
    }
}
