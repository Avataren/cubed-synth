//! Reads off the tube, which runs by a clock of its own, at the synth's rate.

use super::super::kit;

pub struct Reader {
    /// Takes out what lies above half the synth's rate, twice over.
    low: [f32; 3],
    smooth: [[f32; 2]; 2],
    /// The last four steps, between which it is read.
    last: [f32; 4],
    /// What was read last, and before.
    past: [f32; 2],
    /// The tube steps otherwise from now on, which skips part of a step: the sound goes on
    /// from where it was, and the difference fades.
    skips: bool,
    bridge: f32,
    fade: f32,
}

impl Reader {
    pub fn new(rate: f32) -> Reader {
        Reader {
            low: low_pass(1.0),
            smooth: [[0.0; 2]; 2],
            last: [0.0; 4],
            past: [0.0; 2],
            skips: false,
            bridge: 0.0,
            fade: (-2_500.0 / rate).exp(),
        }
    }

    pub fn silence(&mut self) {
        self.smooth = [[0.0; 2]; 2];
        self.last = [0.0; 4];
        self.past = [0.0; 2];
        self.skips = false;
        self.bridge = 0.0;
    }

    pub fn flush(&mut self) {
        kit::flush(self.smooth.as_flattened_mut());
        kit::flush(std::slice::from_mut(&mut self.bridge));
    }

    /// The tube takes `clock` steps a frame.
    pub fn follow(&mut self, clock: f32) {
        self.low = low_pass(clock);
    }

    pub fn skip(&mut self) {
        self.skips = true;
    }

    pub fn latest(&self) -> f32 {
        self.last[3].abs()
    }

    /// A step of the tube.
    #[inline(always)]
    pub fn take(&mut self, mut x: f32) {
        for state in &mut self.smooth {
            x = smoothed(x, &self.low, state);
        }
        self.last = [self.last[1], self.last[2], self.last[3], x];
    }

    /// The sound `f` of a step after the third last, by a cubic.
    #[inline(always)]
    pub fn read(&mut self, f: f32) -> f32 {
        let [a, b, c, d] = self.last;
        let c1 = 0.5 * (c - a);
        let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
        let c3 = 0.5 * (d - a) + 1.5 * (b - c);
        let y = ((c3 * f + c2) * f + c1) * f + b;
        if self.skips {
            self.skips = false;
            self.bridge = 2.0 * self.past[0] - self.past[1] - y;
        }
        let y = y + self.bridge;
        self.bridge *= self.fade;
        self.past = [y, self.past[0]];
        y
    }
}

/// Two poles just under half the synth's rate, for a tube of `clock` steps a frame.
fn low_pass(clock: f32) -> [f32; 3] {
    let turn = (std::f32::consts::PI * 0.42 / clock.max(1.0)).tan();
    let one = 1.0 / (1.0 + std::f32::consts::SQRT_2 * turn + turn * turn);
    [one, turn * one, turn * turn * one]
}

/// One step of them. What they remember is the sound itself, so that the clock may jump
/// without a click (A. Simper, "Solving the continuous SVF equations", 2013).
#[inline(always)]
fn smoothed(x: f32, low: &[f32; 3], state: &mut [f32; 2]) -> f32 {
    let over = x - state[1];
    let slope = low[0] * state[0] + low[1] * over;
    let y = state[1] + low[1] * state[0] + low[2] * over;
    *state = [2.0 * slope - state[0], 2.0 * y - state[1]];
    y
}
