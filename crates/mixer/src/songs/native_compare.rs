//! A song without its effects beside the song with them, as loud as each other, for the ear to
//! compare.

use crate::midi::master::{Limited, Master};
use crate::midi::BLOCK;

/// How long it takes from one to the other.
const CROSS_SECONDS: f32 = 0.02;

/// What is heard instead of the song as it is, while somebody compares.
pub(super) struct Compare {
    /// The soft limiter over the song without its effects.
    limiter: Master,
    /// How much of the bare song is heard, and the gain of both, with where they go.
    bare: Ramp,
    gain: Ramp,
    /// Somebody compares.
    on: bool,
}

/// A number that goes to another in a straight line.
struct Ramp {
    now: f32,
    to: f32,
    step: f32,
}

impl Ramp {
    fn at(now: f32) -> Ramp {
        Ramp {
            now,
            to: now,
            step: 0.0,
        }
    }

    fn set(&mut self, to: f32, frames: f32) {
        (self.to, self.step) = (to, (to - self.now).abs() / frames.max(1.0));
    }

    fn next(&mut self) -> f32 {
        self.now += (self.to - self.now).clamp(-self.step, self.step);
        self.now
    }

    fn is_at(&self, x: f32) -> bool {
        (self.now, self.to) == (x, x)
    }
}

impl Compare {
    /// The song as it is.
    pub fn new(rate: f32) -> Compare {
        Compare {
            limiter: Master::new(1.0, rate),
            bare: Ramp::at(0.0),
            gain: Ramp::at(1.0),
            on: false,
        }
    }

    /// `to`: whether the bare song is heard, and at how many dB; nothing is lifted. `None`: back to
    /// the song as it is.
    pub fn set(&mut self, to: Option<(bool, f32)>, rate: f32) {
        let frames = CROSS_SECONDS * rate;
        let (bare, db) = to.unwrap_or((false, 0.0));
        // (What comes over a wire may be no number.)
        let db = if db.is_finite() { db.min(0.0) } else { 0.0 };
        self.on = to.is_some();
        self.bare.set(bare as u8 as f32, frames);
        self.gain.set(10f32.powf(db / 20.0), frames);
    }

    /// Whether the song is heard as it is.
    pub fn is_out(&self) -> bool {
        !self.on && self.bare.is_at(0.0) && self.gain.is_at(1.0)
    }

    /// The song's limiter hears the bare song, for want of effects.
    pub fn begin_as(&mut self, stage: Option<&Master>) {
        if let Some(stage) = stage {
            self.limiter.begin_as(stage);
        }
    }

    /// Puts what is heard in the place of the song with its effects. `bare` is the song behind
    /// its fader, `limited` how much of the soft limiter it has.
    pub fn run(
        &mut self,
        (left, right): (&mut [f32; BLOCK], &mut [f32; BLOCK]),
        mut bare: ([f32; BLOCK], [f32; BLOCK]),
        limited: Option<&Limited>,
    ) {
        if self.is_out() {
            // (Or its limiter would let the first tenth of a second pass too loud.)
            if limited.is_some() {
                self.limiter.follow(&bare.0, &bare.1);
            }
            return;
        }
        if let Some(limited) = limited {
            self.limiter.run_limiter(&mut bare.0, &mut bare.1, limited);
        }
        for i in 0..BLOCK {
            let (share, gain) = (self.bare.next(), self.gain.next());
            left[i] = (left[i] + (bare.0[i] - left[i]) * share) * gain;
            right[i] = (right[i] + (bare.1[i] - right[i]) * share) * gain;
        }
    }
}
