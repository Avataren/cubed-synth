//! The bow arm of somebody who plays alone, which is never still, and what it does between two
//! notes.
//!
//! The sizes are those of a violinist's strokes that were measured (M. Demoucron, "On the
//! control of virtual violins", 2008, chapter 6). The speed of the bow trembles, by as many
//! centimetres a second whatever it is, so that a slow bow trembles most. It grows for the first
//! second of a stroke, while the bow is drawn nearer to the bridge, and goes out again where it
//! turns. The force has no life of its own: a string takes a quicker bow only if it is pressed
//! harder, and with a force that goes along no deep string slips twice in a turn.
//!
//! Between two strokes the bow stops and turns. The sound falls by some ten decibels for a tenth
//! of a second, and the new stroke begins softer than the old one ended. Quick strokes have no
//! time for that: how much of it there is goes by the length of the note before, for how long the
//! new one will be nobody knows as it begins.

use crate::modules::kit::{exp2, Rng};
use crate::phrase::Before;

/// How far the speed trembles as a note begins and how much more after each second, for who
/// holds one for long draws the bow slowly, and the most: parts of the speed, as a root mean
/// square, of either of two [`Band`]s.
const TREMOR: [f32; 3] = [0.025, 0.01, 0.055];
/// Where these are, in Hz: a real arm's tremor is about as strong from 2 to 6 Hz as from there
/// to 14.
const TREMBLES: [f32; 2] = [9.2, 3.5];
/// How much faster the bow gets, from when, and how soon half of that is there, in seconds. (The
/// first moments of a note have a swell of their own.)
const GROWS: f32 = 0.2;
const GROWS_FROM: f32 = 0.3;
const GROWS_SECONDS: f32 = 0.35;
/// How far from the bridge the bow is as a stroke begins, further on and before it turns, against
/// where the note is played, and how many seconds it takes for half of the way.
const PLACES: [f32; 3] = [1.14, 0.93, 1.10];
const PLACE_SECONDS: f32 = 0.25;
/// How long before its end the bow goes out.
const ENDS_SECONDS: f32 = 0.5;
/// How far it strays from there, as a root mean square, and how long half of that lasts.
const STRAYS: f32 = 0.04;
const STRAY_SECONDS: f32 = 0.35;

/// How much slower than usual the bow is where it turns, how much less of the string is heard, for
/// the hair damps it, and how soon half of that is over.
const TURNS: f32 = 0.95;
const DAMPS: f32 = 0.4;
const TURN_SECONDS: f32 = 0.024;
/// How much softer a stroke begins that follows another, and how soon half of that is over.
const SOFTER: f32 = 0.3;
const SOFT_SECONDS: f32 = 0.2;
/// The length of the note before from which on the bow turns with a breath, and by how much longer
/// it has all of it; and the same for the softer beginning.
const TURN_FROM: [f32; 2] = [0.25, 0.45];
const SOFT_FROM: [f32; 2] = [0.4, 0.6];

/// Noise around a frequency, about as wide as it is high, with a mean square of 1.
#[derive(Clone, Copy, Debug)]
struct Band {
    g: f32,
    keep: f32,
    gain: f32,
    low: f32,
    band: f32,
}

/// 1 over the sharpness of a [`Band`].
const WIDTH: f32 = 0.9;

impl Band {
    fn new(hz: f32, dt: f32) -> Band {
        let turn = std::f32::consts::PI * hz * dt;
        let g = turn.min(1.0).tan();
        Band {
            g,
            keep: 1.0 / (1.0 + g * (g + WIDTH)),
            // (What it lets through of a draw a look, whose mean square is 1.)
            gain: (WIDTH / turn).sqrt(),
            low: 0.0,
            band: 0.0,
        }
    }

    fn next(&mut self, noise: f32) -> f32 {
        let band = self.keep * (self.band + self.g * (noise - self.low));
        let low = self.low + self.g * band;
        self.band = 2.0 * band - self.band;
        self.low = 2.0 * low - self.low;
        band * self.gain
    }
}

/// What comes between two strokes, 0 to 1 each.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Breath {
    /// How far the sound falls where the bow turns.
    pub turn: f32,
    /// How much softer than the last one ended the new stroke begins, and without a bite.
    pub soft: f32,
}

impl Breath {
    pub fn of(amount: f32, before: Option<Before>) -> Breath {
        let Some(before) = before.filter(|_| amount > 0.0) else {
            return Breath::default();
        };
        let part = |x: f32| x.max(0.0).min(1.0);
        // After a rest there is nothing to turn, and who plays the next note a good deal harder
        // leans into it.
        let near = part(1.5 - before.rest * (1.0 / 0.08));
        let even = part(1.7 - before.harder * (1.0 / 0.15));
        let long = |[from, more]: [f32; 2]| part((before.length - from) / more);
        Breath {
            turn: amount * near * even * long(TURN_FROM),
            soft: amount * near * even * long(SOFT_FROM),
        }
    }
}

/// How the bow is drawn, against what the note asks for.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    pub speed: f32,
    /// How far from the bridge.
    pub place: f32,
    /// How loud the string is heard, so that a stroke is even: nearer to the bridge a bow moves it
    /// more. (Where the bow strays that is heard.)
    pub level: f32,
    /// How hard the bow presses for its speed.
    pub press: f32,
}

impl Way {
    pub const PLAIN: Way = Way {
        speed: 1.0,
        place: 1.0,
        level: 1.0,
        press: 1.0,
    };
}

pub struct Arm {
    tremor: [Band; 2],
    place: f32,
    stray: f32,
    pub breath: Breath,
}

/// Bell-shaped, with a spread of one.
fn bell(rng: &mut Rng) -> f32 {
    rng.bipolar() + rng.bipolar() + rng.bipolar()
}

impl Arm {
    /// `dt`: seconds from one look to the next.
    pub fn new(dt: f32) -> Arm {
        Arm {
            tremor: TREMBLES.map(|hz| Band::new(hz, dt)),
            place: 1.0,
            stray: 0.0,
            breath: Breath::default(),
        }
    }

    /// A stroke begins: how much of a wave there is on the string, against one that follows
    /// nothing. It is more than a bow as slow as this one would settle on: it is still moving from
    /// the last stroke. (From next to nothing one string in fifteen takes half a second to find its
    /// way into Helmholtz's motion as the bow speeds up.)
    pub fn begin(&mut self, breath: Breath) -> f32 {
        self.place = PLACES[0];
        self.breath = breath;
        self.turn(0.0).speed.sqrt().sqrt()
    }

    /// The first moments of a stroke that follows another, `age` seconds into it.
    fn turn(&self, age: f32) -> Way {
        let soft = 1.0 - self.breath.soft * SOFTER * exp2(-age / SOFT_SECONDS);
        let turn = self.breath.turn * exp2(-age / TURN_SECONDS);
        let speed = soft * (1.0 - TURNS * turn);
        Way {
            speed,
            level: 1.0 - DAMPS * turn,
            // (The bow is lifted less than it slows down.)
            press: 1.0 / speed.sqrt(),
            ..Way::PLAIN
        }
    }

    /// The next look at it. `alive`: how much the arm moves, 0 to 1; `left`: seconds until the
    /// bow has come to its end.
    pub fn look(&mut self, rng: &mut Rng, dt: f32, age: f32, left: f32, alive: f32) -> Way {
        let turn = self.turn(age);
        if alive <= 0.0 {
            return turn;
        }
        let [quick, slow] = &mut self.tremor;
        let shake = quick.next(bell(rng)) + slow.next(bell(rng));
        let shake = shake * (TREMOR[0] + TREMOR[1] * age).min(TREMOR[2]);
        let grown = GROWS * (1.0 - exp2((GROWS_FROM - age).min(0.0) / GROWS_SECONDS));

        let [_, near, out] = PLACES;
        let goal = if left < ENDS_SECONDS { out } else { near };
        self.place += (1.0 - exp2(-dt / PLACE_SECONDS)) * (goal - self.place);
        let keep = exp2(-dt / STRAY_SECONDS);
        self.stray = self.stray * keep + (1.0 - keep * keep).sqrt() * bell(rng);
        let level = 1.0 + alive * (self.place - 1.0);
        Way {
            speed: turn.speed * (1.0 + alive * shake) * (1.0 + alive * grown),
            place: level * (1.0 + alive * STRAYS * self.stray),
            level: turn.level * level,
            press: turn.press,
        }
    }
}
