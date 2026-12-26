//! The puff before a bottle's note. A bottle is a spring of air behind a plug of air, and its
//! next resonance is no overtone of the first: some three and a half times as high, and the one
//! after that half as high again. The breath that is not a tone yet rings in both, out of tune
//! with the note, and is gone when the note stands.

use super::super::kit::{db_gain, exp2, one_pole, sin_cycle, Rng};
use super::super::reed::player::part;

const PER_E: f32 = std::f32::consts::LOG2_E;
/// The second resonance to the first: how high, and how loud in dB.
const SECOND: (f32, f32) = (1.5, -8.0);
/// How broad a resonance is, to its pitch: narrow enough to have one, too broad for a tone.
const BROAD: f32 = 0.05;
/// Such a wide, slow jet has little hiss: from so many times the first resonance on, less and less.
const DULL: f32 = 3.0;
/// How loud the loudest puff is to the tone.
const LOUD: f32 = 2.0;
/// It is loudest after this part of its length.
const PEAK: f32 = 0.4;
/// The pitch at which it is as long as the setting says: all of it is slower in a larger bottle.
const MIDDLE_HZ: f32 = 261.6;

/// The settings: how loud to the tone, how high to the note, how long at middle C in seconds.
#[derive(Clone, Copy)]
pub struct Shape {
    pub level: f32,
    pub pitch: f32,
    pub length: f32,
}

pub struct Puff {
    rng: Rng,
    age: f32,
    /// How this note's differs from the last one's.
    much: f32,
    /// What the end of the breath leaves of it.
    held: f32,
    gain: f32,
    air: f32,
    before: [f32; 2],
    rings: [[f32; 2]; 2],
}

impl Puff {
    pub fn new(seed: u64) -> Puff {
        Puff {
            rng: Rng::new(seed),
            age: 0.0,
            much: 0.0,
            held: 0.0,
            gain: 0.0,
            air: 0.0,
            before: [0.0; 2],
            rings: [[0.0; 2]; 2],
        }
    }

    pub fn start(&mut self) {
        self.age = 0.0;
        self.held = 1.0;
        self.much = 1.0 + 0.25 * self.rng.bipolar();
    }

    pub fn reset(&mut self) {
        self.held = 0.0;
        self.still();
    }

    /// Adds the next tick of it to a tone at `hz` that is as loud as `loud`. `stops`: how fast the
    /// breath goes away (a time constant), or 0.
    pub fn add(
        &mut self,
        out: &mut [f32],
        shape: &Shape,
        hz: f32,
        loud: f32,
        stops: f32,
        rate: f32,
    ) {
        let dt = out.len() as f32 / rate;
        self.age += dt;
        if stops > 0.0 {
            self.held -= self.held * part(dt, stops);
        }
        let hz = hz.max(16.0);
        let x = self.age * hz / (PEAK * MIDDLE_HZ * shape.length);
        // Up and down again, both without a corner.
        let rises = x * exp2(PER_E * (1.0 - x));
        let to = LOUD * shape.level * shape.level * loud * self.much * self.held * rises * rises;
        // Below what is heard beside the tone.
        if to.max(self.gain) <= 1e-4 * loud {
            self.still();
            return;
        }
        let ring = |hz: f32, db: f32| {
            let at = (hz / rate).min(0.45);
            // How much is left after a frame, by the width.
            let keeps = exp2(-PER_E * std::f32::consts::PI * BROAD * at);
            let b2 = -keeps * keeps;
            // White noise through it has an RMS of 1.
            let one = (3.0 / (std::f32::consts::PI * BROAD * at)).sqrt() * 0.5 * (1.0 + b2);
            [2.0 * keeps * sin_cycle(at + 0.25), b2, one * db_gain(db)]
        };
        let pitch = shape.pitch * hz;
        let rings = [ring(pitch, 0.0), ring(SECOND.0 * pitch, SECOND.1)];
        let dull = one_pole((DULL * pitch).min(0.45 * rate), rate);
        let step = (to - self.gain) / out.len() as f32;
        for y in out {
            self.gain += step;
            self.air += dull * (self.rng.bipolar() - self.air);
            let x = self.air - self.before[1];
            self.before = [self.air, self.before[0]];
            let mut sum = 0.0;
            for (s, c) in self.rings.iter_mut().zip(&rings) {
                let now = c[2] * x + c[0] * s[0] + c[1] * s[1];
                *s = [now, s[0]];
                sum += now;
            }
            *y += self.gain * sum;
        }
    }

    fn still(&mut self) {
        (self.gain, self.air) = (0.0, 0.0);
        self.before = [0.0; 2];
        self.rings = [[0.0; 2]; 2];
    }
}
