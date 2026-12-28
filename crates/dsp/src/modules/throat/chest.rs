//! What the lips do not say: the body under a voice.
//!
//! The lips let out what is quick and keep back what is slow, so a throat alone has little
//! below its first tone however large it is. In a large animal the rest comes through chest
//! and neck, which the folds shake with every breath they let through. So it is the flow
//! itself, dulled above the tone of the chest, which is the lower the longer the throat.

use super::super::kit;

/// The chest's tone in a throat of one centimetre, Hz.
const TONE: f32 = 1_600.0;
/// So that a whole chest is about as loud as the voice over it.
const LEVEL: f32 = 0.06;

/// A resonant low-pass of two poles.
#[derive(Clone, Copy, Default)]
pub struct Chest {
    amount: f32,
    low: [f32; 3],
    state: [f32; 2],
}

impl Chest {
    pub fn sounds(&self) -> bool {
        self.amount > 0.0
    }

    pub fn reset(&mut self) {
        self.state = [0.0; 2];
    }

    /// `amount` of it under a throat of `size` cm that sings `hz`. (It carries the note, or a
    /// high voice would have none.)
    pub fn follow(&mut self, amount: f32, size: f32, hz: f32, rate: f32) {
        self.amount = amount;
        if amount > 0.0 {
            let hz = (TONE / size).max(1.1 * hz).min(0.1 * rate);
            let turn = (std::f32::consts::PI * hz / rate).tan();
            let one = 1.0 / (1.0 + turn * (0.9 + turn));
            self.low = [one, turn * one, turn * turn * one];
        } else {
            self.state = [0.0; 2];
        }
    }

    #[inline(always)]
    pub fn next(&mut self, flow: f32) -> f32 {
        let low = &self.low;
        let over = flow - self.state[1];
        let slope = low[0] * self.state[0] + low[1] * over;
        let y = self.state[1] + low[1] * self.state[0] + low[2] * over;
        self.state = [2.0 * slope - self.state[0], 2.0 * y - self.state[1]];
        y * self.amount * LEVEL
    }

    pub fn flush(&mut self) {
        kit::flush(&mut self.state);
    }
}
