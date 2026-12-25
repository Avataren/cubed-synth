//! What is in front of the bell: a mute, a plunger, a hand, or the mouth of the player, and
//! the way from there to the listener.
//!
//! A mute is a second, smaller instrument in the bell. It lets sound out through a narrow
//! gap or a tube, which keeps the lows in, and the air inside has resonances of its own
//! that stay where they are while the notes move. What each does here was measured on
//! recordings of a trumpet with and without it: a straight mute takes the low partials down
//! by 20 to 30 dB and leaves all above 2 kHz; a harmon mute lets a little of the lowest out,
//! next to nothing around 1.3 kHz, and rings at 2.5 and 5 kHz. Larger instruments have
//! larger mutes, tuned lower.

use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::super::kit::{self, exp2};
use super::tube::warp;

pub const MUTES: [&str; 8] = [
    "Open", "Straight", "Cup", "Harmon", "Stem in", "Plunger", "Hand", "Mouth",
];
const MOUTH: usize = 7;

/// What a mute does, off (or wide open) and all the way in (or shut).
struct Mute {
    /// How much comes out past it, and what of that: from here up, and up to here (Hz).
    past: [f32; 2],
    from: [f32; 2],
    to: [f32; 2],
    /// The resonances of the air in it: Hz, sharpness, gain.
    rings: [[(f32, f32, f32); 2]; 4],
}

const OFF: [(f32, f32, f32); 2] = [(1000.0, 1.0, 0.0); 2];
/// Neither a low nor a high end.
const ALL: f32 = 20_000.0;

const fn still(hz: f32, sharp: f32, gain: f32) -> [(f32, f32, f32); 2] {
    [(hz, sharp, 0.0), (hz, sharp, gain)]
}

#[rustfmt::skip]
const TABLE: [Mute; 8] = [
    Mute { past: [1.0, 1.0], from: [10.0; 2], to: [ALL; 2], rings: [OFF; 4] },
    // Straight: a cone with a narrow gap around it.
    Mute { past: [1.0, 0.9], from: [10.0, 2100.0], to: [ALL, 14_000.0],
        rings: [still(820.0, 2.5, 0.12), still(1900.0, 3.0, 0.5), still(3000.0, 3.0, 0.8), OFF] },
    // Cup: the same with a cup over it, which keeps the highs in.
    Mute { past: [1.0, 0.25], from: [10.0, 500.0], to: [ALL, 1500.0],
        rings: [still(850.0, 1.6, 0.55), still(1500.0, 3.0, 0.3), still(2700.0, 3.0, 0.12), OFF] },
    // Harmon, its stem taken out: a hole in a hollow bulb.
    Mute { past: [1.0, 0.5], from: [10.0, 3600.0], to: [ALL, 12_000.0],
        rings: [still(230.0, 0.8, 0.4), still(2500.0, 4.5, 1.3), still(4900.0, 4.0, 1.0), still(7600.0, 4.0, 0.5)] },
    // Its stem in: a tube that the hand can shut, which moves the resonance.
    Mute { past: [0.25, 0.12], from: [2500.0, 3000.0], to: [9000.0, 5000.0],
        rings: [[(300.0, 0.8, 0.35), (260.0, 0.8, 0.2)], [(1900.0, 3.5, 1.4), (720.0, 5.0, 0.8)],
            [(3400.0, 4.0, 0.7), (2300.0, 5.0, 0.3)], [(5600.0, 4.0, 0.4), (4400.0, 5.0, 0.12)]] },
    // The rubber cup of a plunger, held away or pressed on.
    Mute { past: [0.8, 0.03], from: [10.0, 10.0], to: [9000.0, 600.0],
        rings: [[(1500.0, 1.5, 0.5), (440.0, 3.0, 0.6)], [(2600.0, 2.0, 0.3), (1250.0, 4.0, 0.25)],
            [(3800.0, 2.0, 0.1), (2500.0, 4.0, 0.1)], OFF] },
    // A hand in the bell of a horn: further in it takes the highs, and right in, stopped, it
    // leaves a buzz with little under it.
    Mute { past: [1.0, 0.16], from: [10.0, 500.0], to: [ALL, 1800.0],
        rings: [still(2600.0, 3.0, 0.7), still(4700.0, 3.5, 0.9), still(7400.0, 3.5, 0.45), still(1150.0, 2.0, 0.12)] },
    // The mouth: its resonances are in `VOWELS`.
    Mute { past: [0.12, 0.12], from: [10.0; 2], to: [5000.0; 2], rings: [OFF; 4] },
];

/// The resonances of a mouth on its way from "ee" by "eh", "ah" and "oh" to "oo".
const VOWELS: [[f32; 3]; 5] = [
    [280.0, 2250.0, 2950.0],
    [530.0, 1800.0, 2500.0],
    [750.0, 1150.0, 2450.0],
    [520.0, 850.0, 2400.0],
    [310.0, 700.0, 2250.0],
];

/// What it is to be, by its settings.
#[derive(Clone, Copy, PartialEq)]
pub struct Front {
    pub mute: usize,
    /// How far in.
    pub closed: f32,
    pub bell: f32,
    pub brightness: f32,
    pub width: f32,
    pub hz: f32,
}

pub struct Bell {
    rate: f32,
    now: Option<Front>,
    /// Two state variable filters' worth of memory for each side and resonance.
    band: [f32x4; 2],
    low: [f32x4; 2],
    /// Their coefficients and how loud each is.
    a: [f32x4; 3],
    gain: f32x4,
    past: f32,
    from: f32,
    to: f32,
    under: [[f32; 2]; 2],
    over: [f32; 2],
    /// The air between the bell and the ear, for each side.
    tone: [f32; 2],
    dull: [[f32; 2]; 2],
}

const ZERO: f32x4 = f32x4::from_array([0.0; 4]);

fn between(a: f32, b: f32, x: f32) -> f32 {
    a + x * (b - a)
}

impl Bell {
    pub fn new(rate: f32) -> Bell {
        Bell {
            rate,
            now: None,
            band: [ZERO; 2],
            low: [ZERO; 2],
            a: [ZERO; 3],
            gain: ZERO,
            past: 1.0,
            from: 0.0,
            to: 1.0,
            under: [[0.0; 2]; 2],
            over: [0.0; 2],
            tone: [1.0; 2],
            dull: [[0.0; 2]; 2],
        }
    }

    pub fn silence(&mut self) {
        (self.band, self.low) = ([ZERO; 2], [ZERO; 2]);
        self.under = [[0.0; 2]; 2];
        self.over = [0.0; 2];
        self.dull = [[0.0; 2]; 2];
        self.now = None;
    }

    pub fn flush(&mut self) {
        for x in self.band.iter_mut().chain(&mut self.low) {
            kit::flush(x.as_mut_array());
        }
        for x in self.under.iter_mut().chain(&mut self.dull) {
            kit::flush(x);
        }
        kit::flush(&mut self.over);
    }

    /// Works out the filters.
    pub fn look(&mut self, front: Front) {
        if self.now == Some(front) {
            return;
        }
        self.now = Some(front);
        let rate = self.rate;
        let pole = |hz: f32| 1.0 - exp2(-9.064_72 * (hz / rate).min(0.45));
        // Off the axis of the bell the highs are lost; a brighter one points at the ear.
        let open = 3300.0 * exp2(5.0 * (front.brightness - 0.5)) / front.bell.sqrt();
        let open = open + 3.0 * front.hz;
        let lean = exp2(0.35 * front.width);
        self.tone = [pole(open * lean), pole(open / lean)];
        if front.mute == 0 {
            return;
        }
        let x = front.closed;
        let mute = &TABLE[front.mute.min(TABLE.len() - 1)];
        // (A mouth is as large as it is, whatever is in front of it.)
        let own = front.mute == MOUTH;
        let small = if own { 1.0 } else { 1.0 / front.bell };
        let way = |[a, b]: [f32; 2]| a * exp2(x * (b / a).log2());
        self.past = between(mute.past[0], mute.past[1], x);
        self.from = pole(way(mute.from) * small);
        self.to = pole((way(mute.to) * small).min(ALL));
        let at = 4.0 * x;
        let vowel = (at as usize).min(3);
        let part = at - vowel as f32;
        for k in 0..4 {
            let [(a, qa, ga), (b, qb, gb)] = mute.rings[k];
            let (mut hz, mut q, mut gain) = (way([a, b]), between(qa, qb, x), between(ga, gb, x));
            if own && k < 3 {
                hz = VOWELS[vowel][k]
                    * exp2(part * (VOWELS[vowel + 1][k] / VOWELS[vowel][k]).log2());
                (q, gain) = ([5.0, 8.0, 9.0][k], [1.0, 0.9, 0.5][k]);
            }
            let g = warp(hz * small / rate);
            let a1 = 1.0 / (1.0 + g * (g + 1.0 / q));
            self.a[0][k] = a1;
            self.a[1][k] = g * a1;
            self.a[2][k] = g * g * a1;
            self.gain[k] = gain / q;
        }
    }

    /// Both sides of what leaves the bell, in place.
    pub fn play(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.now.is_some_and(|f| f.mute > 0) {
            self.mute(0, left);
            self.mute(1, right);
        }
        for (side, x) in [left, right].into_iter().enumerate() {
            let c = self.tone[side];
            let [mut a, mut b] = self.dull[side];
            let half = 0.5 * c + 0.5;
            for x in x {
                a += c * (*x - a);
                b += half * (a - b);
                *x = b;
            }
            self.dull[side] = [a, b];
        }
    }

    fn mute(&mut self, side: usize, x: &mut [f32]) {
        let [a1, a2, a3] = self.a;
        let two = f32x4::splat(2.0);
        let (mut band, mut low) = (self.band[side], self.low[side]);
        let ([mut u, mut v], mut over) = (self.under[side], self.over[side]);
        for x in x {
            let rest = f32x4::splat(*x) - low;
            let one = a1 * band + a2 * rest;
            let other = low + a2 * band + a3 * rest;
            band = two * one - band;
            low = two * other - low;
            // Past the mute: from one pitch up to another.
            u += self.from * (*x - u);
            let high = *x - u;
            v += self.from * (high - v);
            over += self.to * (high - v - over);
            *x = self.past * over + (one * self.gain).reduce_sum();
        }
        (self.band[side], self.low[side]) = (band, low);
        (self.under[side], self.over[side]) = ([u, v], over);
    }
}
