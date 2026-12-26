//! The filter: a ladder of diodes, and what stands round it.
//!
//! Two transistors take the wave as a difference of voltages and turn it into a difference of
//! currents. It climbs four stages, each a capacitor between two legs that are held up by a pair of
//! diodes. In a ladder of transistors each stage hears only the one below it; here each is loaded by
//! the one above too, so that the four corners spread out: 6.7, 14.1, 9.5 in the place of 4, 6, 4 (Tim
//! Stinchcombe's analysis). That is the soft shoulder of this filter, and why it needs a loop gain of
//! 17 to sing where the other needs 4. The lowest capacitor is about half as large as the others.
//!
//! A difference `v` of voltages over a pair of diodes, or into a pair of transistors, is a current of
//! `tanh(v / 2VT)`: that bends every stage, and all of it is solved here together, in voltages of `2VT`
//! (52 mV):
//!
//! ```text
//! x1' = w (33/18) (tanh(in - back) - tanh(x1 - x2))
//! x2' = w (tanh(x1 - x2) - tanh(x2 - x3))
//! x3' = w (tanh(x2 - x3) - tanh(x3 - x4))
//! x4' = w (tanh(x3 - x4) - tanh(x4)) - what the amplifier behind it draws
//! ```
//!
//! The amplifier behind the ladder is another pair of transistors, so the sound is held within its
//! `tanh` once more. A capacitor stands before every stage of the way back: the resonance loses the
//! deep notes, and the lower the filter stands the less it rings.
//!
//! The figures are from Roland's service notes for the TB-303 (1982), where not otherwise said.

use cubed_simd::{f32x4, fast, num::SimdFloat};

use super::super::kit::{flush, sin_cycle, tanh};

/// What the resonance's way round multiplies by at full resonance. Stinchcombe works out 18.7 from the
/// two 22k of the amplifier and the 10k and 2.2k before the ladder's other input, and a simulation of
/// the whole filter behaves as 18.2: that sings by itself above 2 kHz. The instrument is said not to
/// (Robin Whittle), so this is a little less, just under what it takes at 6 kHz: a choice.
const LOOP: f32 = 17.4;
/// The lowest capacitor is 0.018 uF, the others 0.033 uF.
const LOWEST: f32 = 33.0 / 18.0;
/// The ladder sings at this many times the corner of one stage (`2^(1/2)` for a lowest capacitor of
/// exactly half).
pub const SINGS_AT: f32 = 1.384;
/// The amplifier behind the ladder hangs on it by 0.1 uF a side: 100k to its bias, and the bases of its
/// transistors, 25k a side for small signals and less of a load where they are bent. (That is a
/// current gain of 250, a guess: the notes only name the type.) Per second: what 0.033 uF loses to
/// them, and how fast the 0.1 uF follow.
const DRAWN: [f32; 2] = [151.0, 599.0];
const FOLLOW: [f32; 2] = [100.0, 395.0];
/// The high-passes on the rest of the way to the ladder's other input, in radians per second:
/// 1 uF into 50k, 1 uF into 100k, 1 uF into 12.2k.
const COUPLED: [f32; 3] = [20.0, 10.0, 82.0];

/// `tanh(x) / x` of four numbers.
#[inline(always)]
fn bend(x: f32x4) -> f32x4 {
    let one = |v: f32| f32x4::splat(v);
    let size = x.simd_max(-x).simd_max(one(1e-6));
    let held = size.simd_min(one(4.97));
    let x2 = held * held;
    let num = one(135_135.0) + x2 * (one(17_325.0) + x2 * (one(378.0) + x2));
    let den = one(135_135.0) + x2 * (one(62_370.0) + x2 * (one(3_150.0) + x2 * one(28.0)));
    // (Beyond where the quotient ends at 1 the bend is one over the size.)
    num * held / (den * size)
}

pub struct Ladder {
    /// Seconds of one step.
    step: f32,
    s: [f32; 4],
    /// Where the bent stages stood last: the slopes of the next step start from there.
    x: [f32; 4],
    into: f32,
    /// What the amplifier's capacitors hold, and those of the way back.
    held: f32,
    coupled: [f32; 3],
    ease: [f32; 3],
    follow: [f32; 2],
    drawn: [f32; 2],
}

impl Ladder {
    /// For `rate` steps a second.
    pub fn new(rate: f32) -> Ladder {
        Ladder {
            step: 1.0 / rate,
            s: [0.0; 4],
            x: [0.0; 4],
            into: 0.0,
            held: 0.0,
            coupled: [0.0; 3],
            ease: COUPLED.map(|w| 1.0 - (-w / rate).exp()),
            follow: FOLLOW.map(|w| w / rate),
            drawn: DRAWN.map(|w| 0.5 * w / rate),
        }
    }

    /// The coefficient for a ladder that sings at `hz`.
    #[inline]
    pub fn tuned(&self, hz: f32) -> f32 {
        let turn = 0.5 * fast::min(hz * self.step, 0.42);
        sin_cycle(turn) / (sin_cycle(turn + 0.25) * SINGS_AT)
    }

    /// One step: `input` in units of 2VT, `g` from [`Ladder::tuned`], `resonance` 1 for the
    /// instrument's most. Gives what the amplifier behind the ladder puts out, -1 to 1, behind its
    /// capacitor.
    #[inline(always)]
    pub fn next(&mut self, input: f32, g: f32, resonance: f32) -> f32 {
        let around = LOOP * resonance;
        let (s, h) = (self.s, self.held);
        let back = around * (self.coupled[0] + self.coupled[1] + self.coupled[2]);
        let g1 = g * LOWEST;
        // The curves' slopes are taken where the step before stood. (A second pass, with those of what
        // the first one found, moves no partial by more than 0.2 dB.)
        let x = self.x;
        let r = bend(f32x4::from_array([
            self.into,
            x[0] - x[1],
            x[1] - x[2],
            x[2] - x[3],
        ]))
        .to_array();
        let out = bend(f32x4::from_array([x[3], x[3] - h, 0.0, 0.0])).to_array();
        let l = self.drawn[0] + self.drawn[1] * out[1];
        let (u1, u2, u3) = (g * r[1], g * r[2], g * r[3]);
        let (e2, e3, e4) = (s[1], s[2], s[3] + l * h);
        // Each stage hears the one below it and the one above, and the lowest the highest by the way
        // back. Solved without a division for each stage, which would have to wait for the one before:
        // the determinants of the upper one, two and three stages, and what each is with the lowest at
        // nothing, times its determinant.
        let (a2, a3) = (1.0 + u1 + u2, 1.0 + u2 + u3);
        let q4 = 1.0 + u3 + g * out[0] + l;
        let q3 = a3 * q4 - u3 * u3;
        let q2 = a2 * q3 - u2 * u2 * q4;
        let n3 = e3 * q4 + u3 * e4;
        let n2 = e2 * q3 + u2 * n3;
        let top = e4 * (a3 * a2 - u2 * u2) + u3 * (e3 * a2 + u2 * e2);
        // The way back closes over the lowest.
        let turn = around * out[1];
        let slope = u1 * u2 * u3;
        let (from, up) = (g1 * r[0], g1 * r[1]);
        let d = q2 * (1.0 + up) - up * u1 * q3 + from * turn * slope;
        let input = input + turn * h + back;
        let n1 = q2 * (s[0] + from * input) - from * turn * top + up * n2;
        let one = f32x4::splat(1.0) / f32x4::from_array([d, q2, q3, q4]);
        let [d, i2, i3, i4] = one.to_array();
        let x1 = n1 * d;
        let x2 = (n2 + u1 * q3 * x1) * i2;
        let x3 = (n3 + u2 * q4 * x2) * i3;
        let x = [x1, x2, x3, (e4 + u3 * x3) * i4];
        for k in 0..4 {
            self.s[k] = 2.0 * x[k] - s[k];
        }
        (self.x, self.into) = (x, input - turn * x[3]);
        // The amplifier, and the capacitors after it one behind the other.
        let over = x[3] - h;
        let mut wave = tanh(over);
        self.held += (self.follow[0] + self.follow[1] * out[1]) * over;
        let heard = wave - self.coupled[0];
        for (held, ease) in self.coupled.iter_mut().zip(self.ease) {
            wave -= *held;
            *held += ease * wave;
        }
        heard
    }

    pub fn silence(&mut self) {
        (self.s, self.x, self.coupled) = ([0.0; 4], [0.0; 4], [0.0; 3]);
        (self.into, self.held) = (0.0, 0.0);
    }

    pub fn flush(&mut self) {
        flush(&mut self.s);
        flush(&mut self.x);
        flush(&mut self.coupled);
        flush(std::slice::from_mut(&mut self.held));
        flush(std::slice::from_mut(&mut self.into));
    }
}
