//! An amplifier for one note alone.
//!
//! Notes that distort together give their sums and differences too: right for a guitar into one
//! amplifier, but of a full chord it leaves little but those. Behind a pickup with an output for
//! every string each is distorted for itself, and the chord is as clear as its notes. Here a note goes through a tube of its own; how much of
//! the work is left to the amplifier after it, where all notes meet, is for the patch to say.

use std::f32::consts::TAU;

use crate::modules::shaper::soft;

/// The size of a note that comes out as loud as it goes in.
const USUAL: f32 = 0.35;
/// The tube is run a little off centre, for some even partials.
const WARM: f32 = 0.22;

#[derive(Clone, Copy, Debug, Default)]
pub struct Drive {
    /// Into the curve, and back to the level it had.
    gain: f32,
    back: f32,
    last: f32,
    /// What the bend of the curve leaves beside zero.
    slow: f32,
}

impl Drive {
    /// `amount` from 0 (straight through, untouched) to 1. The strings come through the
    /// pickup, which has taken what would fold back; the mean of the curve over each step
    /// takes care of the rest.
    pub fn run(&mut self, amount: f32, rate: f32, x: &mut [f32]) {
        if amount <= 0.0 && self.gain == 0.0 {
            return;
        }
        let gain = 0.6 * 100.0f32.powf(amount.max(0.0).min(1.0));
        let back = (1.0 + (gain * USUAL).powi(2)).sqrt() / gain;
        if self.gain == 0.0 {
            (self.gain, self.back, self.last) = (gain, back, WARM);
        }
        let part = 1.0 / x.len().max(1) as f32;
        let (up, down) = ((gain - self.gain) * part, (back - self.back) * part);
        let rest = soft(WARM, WARM);
        let leak = TAU * 12.0 / rate;
        for x in x {
            self.gain += up;
            self.back += down;
            let now = self.gain * *x + WARM;
            let y = (soft(self.last, now) - rest) * self.back;
            self.last = now;
            self.slow += leak * (y - self.slow);
            *x = y - self.slow;
        }
        if amount <= 0.0 || self.slow.abs() < 1e-20 {
            self.slow = 0.0;
        }
    }
}
