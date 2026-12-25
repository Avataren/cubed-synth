//! Free reeds: a tongue of brass that swings through its frame.
//!
//! It touches nothing, so it never stops the air with a slap, and it is so heavy that a pipe
//! can hardly change its pitch: it sings its own note, and the air is chopped by it. While
//! the tongue is inside the frame next to nothing gets through; on either side of it the slot
//! opens, and soon it is as open as it gets. That makes two pulses a cycle that are not alike,
//! and which partials they add to and which they take away depends on how the tongue is set.
//! No two reeds of an instrument are set alike. (St. Hilaire, Wilson and Beavers, "Aerodynamic
//! excitation of the harmonium reed", 1971; Ricot, Caussé and Misdariis, "Aerodynamic
//! excitation and sound production of blown-closed free reeds without acoustic coupling",
//! 2005.)
//!
//! A big tongue takes long to get going, a small one is there at once. Pressed harder it
//! swings wider and a little slower. Up to four of them speak for one key, off each other's
//! pitch by a few beats, or octaves apart.

use std::f32::consts::LOG2_E;

use cubed_simd::f32x4;

use super::super::kit::{exp2, sin_cycle, Rng};
use super::bore::{log2, tangent, Ramp};
use super::level::{estimate, Term};
use super::pipe::smooth;

pub const RANKS: usize = 4;

/// How the ranks are tuned: octaves from the key for one to four of them.
pub const STOPS: [[f32; RANKS]; 5] = [
    [0.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 1.0],
    [0.0, -1.0, 0.0, 1.0],
    [0.0, -1.0, 1.0, 0.0],
    [0.0, 1.584_962_5, 1.0, 0.0],
];
/// Where each stands in the beating: one is always in tune.
const BEATS: [[f32; RANKS]; RANKS] = [
    [0.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 1.0, -0.9, 0.0],
    [0.0, 1.0, -0.9, 0.55],
];
/// Where they sit.
const SEATS: [f32; RANKS] = [-0.5, 0.6, 0.15, -0.8];

/// What the maker built.
#[derive(Clone, Copy)]
pub struct Block {
    pub ranks: usize,
    pub stops: usize,
    pub beating: f32,
    pub sink: f32,
    pub strength: f32,
    pub width: f32,
}

/// The next tick.
#[derive(Clone, Copy)]
pub struct Press {
    pub hz: f32,
    /// The pressure as it is, and whether the valve is open.
    pub breath: f32,
    pub lip: f32,
    /// How bright the box, the grille or the hand over it lets the sound out.
    pub holes: f32,
    pub air: f32,
    pub on: bool,
    /// How hard the start is: a tongue may be plucked by the air that rushes in.
    pub accent: f32,
}

/// What is known of a setting before it sounds: 1, the pitch in octaves from A4, how far the
/// box is open above it in octaves, the breath and its root, how stiff the tongues are, the lip.
type Known = [f32; 7];

/// Fitted to 4000 settings: how loud one tongue will be, in dB.
const LOUD: [Term; 12] = [
    (0, 0, -24.2),
    (2, 2, -0.702),
    (1, 2, -0.969),
    (1, 1, -0.49),
    (0, 2, -2.69),
    (5, 6, 0.837),
    (2, 4, 3.73),
    (2, 3, -2.5),
    (0, 1, -1.02),
    (4, 6, 1.91),
    (2, 5, 1.02),
    (1, 5, 1.31),
];

type Four = [f32; RANKS];

pub struct Free {
    rate: f32,
    tick: usize,
    rng: Rng,
    /// Each tongue's own: how it is set in its frame, how it is tuned, how loud.
    set: Four,
    deep: Four,
    strays: Four,
    parts: Four,
    /// Where it is in its cycle, and how wide it swings.
    round: [f32x4; 2],
    step: [f32x4; 2],
    swing: Four,
    wide: [f32x4; 2],
    rest: f32x4,
    slot: f32x4,
    soft: f32x4,
    load: f32,
    leak: Ramp,
    /// The box: two poles a tongue.
    g: f32x4,
    k: f32x4,
    a: [f32x4; 3],
    s: [f32x4; 2],
    side: [f32x4; 2],
    drive: Ramp,
    hiss: f32,
    /// How loud this setting is expected to be, in dB.
    pub gives: f32,
    /// How wide the laziest tongue swings already, of what it is going to.
    pub grown: f32,
    pub known: Known,
}

fn four(x: impl Fn(usize) -> f32) -> f32x4 {
    f32x4::from_array(std::array::from_fn(x))
}

impl Free {
    pub fn new(rate: f32, tick: usize, seed: u64) -> Free {
        let zero = f32x4::splat(0.0);
        Free {
            rate,
            tick,
            rng: Rng::new(seed ^ 0x5eed),
            set: [0.0; RANKS],
            deep: [0.5; RANKS],
            strays: [0.0; RANKS],
            parts: [0.0; RANKS],
            round: [zero; 2],
            step: [zero; 2],
            swing: [0.0; RANKS],
            wide: [zero; 2],
            rest: zero,
            slot: zero,
            soft: f32x4::splat(1.0),
            load: 2.0,
            leak: Ramp::default(),
            g: zero,
            k: zero,
            a: [zero; 3],
            s: [zero; 2],
            side: [zero; 2],
            drive: Ramp::default(),
            hiss: 0.0,
            gives: 0.0,
            grown: 0.0,
            known: [0.0; 7],
        }
    }

    pub fn clear(&mut self) {
        let zero = f32x4::splat(0.0);
        self.s = [zero; 2];
        self.swing = [0.0; RANKS];
        self.wide = [zero; 2];
        self.drive = Ramp::default();
        self.hiss = 0.0;
    }

    /// A key is pressed: which tongues it opens. The same key always finds the same ones.
    pub fn choose(&mut self, hz: f32, block: &Block, fresh: bool) {
        let key = (12.0 * (hz * (1.0 / 440.0)).log2()).round() as i32;
        for k in 0..RANKS {
            let mut own = Rng::new((key as i64 as u64).wrapping_mul(0x9e37) ^ ((k as u64) << 40));
            self.set[k] = own.bipolar();
            self.deep[k] = own.bipolar();
            self.strays[k] = 1.6 * own.bipolar();
            self.parts[k] = if k < block.ranks {
                1.0 - 0.15 * own.unit()
            } else {
                0.0
            };
            let at = self.rng.unit();
            if fresh {
                self.swing[k] = 0.0;
                let mut round = self.round.map(|r| r.to_array());
                round[0][k] = sin_cycle(at + 0.25);
                round[1][k] = sin_cycle(at);
                self.round = round.map(f32x4::from_array);
            }
        }
    }

    pub fn look(&mut self, block: &Block, now: &Press, jump: bool) {
        let rate = self.rate;
        let each = 1.0 / self.tick as f32;
        let dt = self.tick as f32 / rate;
        let ranks = block.ranks.max(1).min(RANKS);
        let stops = &STOPS[block.stops.min(STOPS.len() - 1)];
        let breath = now.breath.max(0.0);
        let mut to = [0.0; RANKS];
        let (mut cos, mut sin) = ([0.0; RANKS], [0.0; RANKS]);
        let (mut g, mut soft, mut rest) = ([0.1; RANKS], [1.0; RANKS], [0.0; RANKS]);
        self.grown = 1.0;
        for k in 0..ranks {
            let low = exp2(stops[k]) * now.hz;
            // Pressed hard it sinks, a big one more.
            let slow = (330.0 / low).max(0.25).min(4.0).sqrt();
            let sink = block.sink * 22.0 * slow * (breath * breath - 0.4);
            let cents = BEATS[ranks - 1][k] * block.beating + self.strays[k] - sink;
            let hz = (low * exp2(cents * (1.0 / 1200.0))).min(0.45 * rate);
            let turn = hz / rate;
            (cos[k], sin[k]) = (sin_cycle(turn + 0.25), sin_cycle(turn));

            // It grows by a part of itself every cycle, until the air cannot push it on.
            let wide = 0.25 + 0.95 * breath.sqrt();
            let cycles = (4.0 + 2.5 * block.strength) * (1.35 - 0.6 * breath - 0.35 * now.accent);
            let speed = (hz + 60.0) / cycles.max(2.0);
            let grown = self.swing[k];
            self.swing[k] = if now.on {
                let start = grown.max((0.08 + 0.35 * now.accent) * wide);
                let left = 1.0 - (start / wide) * (start / wide);
                let more = (speed * dt * left).max(-0.5).min(0.5);
                (start * (1.0 + more)).min(1.3)
            } else {
                grown * exp2(-LOG2_E * dt * (6.0 + 0.02 * hz))
            };
            to[k] = self.swing[k];
            self.grown = self.grown.min(to[k] / wide);
            // A small tongue is thick for its size: it hardly gets through its frame, stays on
            // one side, and the air follows it more evenly.
            let small = smooth(0.6 * log2(hz * (1.0 / 280.0))) * (1.0 - block.strength);
            // (Nor does one that hardly swings snap through its frame.)
            let round = 0.05 + 0.12 * (1.0 - block.strength) + 0.9 * (1.0 - to[k]).max(0.0);
            let round = round + 0.8 * small;
            // No edge may be steeper than the samples can follow.
            soft[k] = round.max(7.0 * to[k] * turn);
            rest[k] = -0.12 + 0.13 * self.set[k] - 0.75 * small;
            // The box is tuned above its reeds, a large one sits in a larger chamber: what gets
            // out falls on both sides of that.
            let chamber = exp2(0.4 * log2(hz * (1.0 / 440.0)) + 1.8 * (breath - 0.6));
            let holes = now.holes * chamber;
            let cutoff = (holes * holes + 0.6 * hz * hz).sqrt();
            g[k] = tangent((cutoff / rate).min(0.42));
        }
        let was = self.wide[0];
        let to = f32x4::from_array(to);
        let was = if jump { to } else { was };
        self.wide = [was, (to - was) * f32x4::splat(each)];
        self.step = [f32x4::from_array(cos), f32x4::from_array(sin)];
        self.soft = four(|k| 1.0 / soft[k]);
        self.rest = f32x4::from_array(rest);
        self.slot = four(|k| 0.62 + 0.35 * self.deep[k]);
        let k = 1.25 + 0.5 * (0.5 - now.lip);
        self.k = f32x4::splat(k);
        self.g = f32x4::from_array(g);
        let one = f32x4::splat(1.0);
        let a = one / (one + self.g * (self.g + self.k));
        self.a = [a, self.g * a, self.g * self.g * a];
        let pan = |side: f32| {
            let one = |k: usize| self.parts[k] * (1.0 + side * block.width * SEATS[k]).sqrt();
            // One alone sits in the middle.
            four(|k| if ranks == 1 { self.parts[k] } else { one(k) })
        };
        self.side = [pan(-1.0), pan(1.0)];
        self.leak.aim(0.05, each, jump);
        self.load = 2.2;
        self.drive.aim(if now.on { 1.0 } else { 0.0 }, each, jump);
        self.hiss = now.air;
        let whole = log2(now.holes * (1.0 / now.hz));
        self.known = [
            1.0,
            log2(now.hz * (1.0 / 440.0)),
            whole,
            breath,
            breath.sqrt(),
            block.strength,
            now.lip,
        ];
        let many = 1.0 / (1.0 + 0.8 * (ranks - 1) as f32);
        self.gives = estimate(&LOUD, &self.known) - 10.0 * many.log10();
        // Rounding must not let them grow or die.
        let [c, s] = self.round;
        let size = c * c + s * s;
        let fix = f32x4::splat(1.5) - f32x4::splat(0.5) * size;
        self.round = [c * fix, s * fix];
    }

    /// The next frames: the sound of the ranks on both sides, added.
    pub fn play(&mut self, left: &mut [f32], right: &mut [f32]) {
        let splat = f32x4::splat;
        let (one, two) = (splat(1.0), splat(2.0));
        let [mut c, mut s] = self.round;
        let [cos, sin] = self.step;
        let [mut wide, more] = self.wide;
        let [mut s0, mut s1] = self.s;
        let [a0, a1, a2] = self.a;
        let load = splat(self.load);
        for (left, right) in left.iter_mut().zip(right) {
            (c, s) = (c * cos - s * sin, c * sin + s * cos);
            wide += more;
            let x = self.rest + wide * c;
            let above = positive(x - self.slot) * self.soft;
            let below = positive(-x) * self.soft;
            let (above, below) = (above * above, below * below);
            let open = above / (one + above) + below / (one + below) * splat(0.85);
            let open = open + splat(self.leak.next());
            let hiss = one + splat(self.hiss * self.rng.bipolar());
            let flow = open / (one + load * open) * hiss * splat(self.drive.next());
            let v = flow - s1;
            let band = a0 * s0 + a1 * v;
            let low = s1 + a1 * s0 + a2 * v;
            s0 = two * band - s0;
            s1 = two * low - s1;
            *left += total(band * self.side[0]);
            *right += total(band * self.side[1]);
        }
        self.round = [c, s];
        self.wide[0] = wide;
        self.s = [s0, s1];
    }

    pub fn flush(&mut self) {
        for s in &mut self.s {
            let mut all = s.to_array();
            super::super::kit::flush(&mut all);
            *s = f32x4::from_array(all);
        }
    }
}

#[inline(always)]
fn positive(x: f32x4) -> f32x4 {
    f32x4::from_array(x.to_array().map(|x| if x > 0.0 { x } else { 0.0 }))
}

#[inline(always)]
fn total(x: f32x4) -> f32 {
    let x = x.to_array();
    (x[0] + x[2]) + (x[1] + x[3])
}
