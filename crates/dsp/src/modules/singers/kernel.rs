//! The singers' sound, four at a time: cords, breath and throat, frame by frame.
//!
//! What the cords let through is a pulse of air that swells, turns and is cut off when they
//! close: `x (2 - 3 x)` over the open part of the cycle, the slope of the flow. That corner
//! is where the brightness of a voice comes from, so it is the one place that is rounded
//! to what the sample rate can carry. The breath blows through the same gap and pulses
//! with it. Both go through the formants one after the other, as in a throat, so that two
//! that come close lift each other.

use cubed_simd::f32x4;

use super::super::kit;
use super::throat::FORMANTS;
use super::{MAX, STEP, TICK};

/// How many sing in one go.
pub const LANES: usize = 4;

/// A value for every singer.
pub type All = [f32; MAX];

/// What the singers follow, a straight line from tick to tick.
#[derive(Clone, Copy)]
pub struct Course {
    /// Cycles a frame.
    pub step: All,
    /// One over the open part of the cycle.
    pub open: All,
    /// The one-pole that makes the slope of the cords' sound.
    pub tilt: All,
    pub breath: All,
    /// What is above the bend, a one-pole's part, is lifted by this much.
    pub bend: All,
    pub lift: All,
    /// What is above the lowest two formants is lifted by this much more, and a one-pole's
    /// part for where that begins.
    pub shine: All,
    pub bright: All,
    /// Where the air above the formants begins, a one-pole's part, and how much of it
    /// comes through.
    pub top: All,
    pub air: All,
    /// On the left and on the right.
    pub gain: [All; 2],
    /// See [`super::throat::resonance`].
    pub ring: [[All; 2]; FORMANTS],
}

impl Course {
    pub const REST: Course = Course {
        step: [0.005; MAX],
        open: [1.5; MAX],
        tilt: [0.1; MAX],
        breath: [0.0; MAX],
        bend: [0.2; MAX],
        lift: [0.0; MAX],
        shine: [0.0; MAX],
        bright: [0.3; MAX],
        top: [0.5; MAX],
        air: [0.0; MAX],
        gain: [[0.0; MAX]; 2],
        ring: [[[0.0; MAX]; 2]; FORMANTS],
    };
}

/// What the cords and throats remember from frame to frame.
#[derive(Clone)]
pub struct Memory {
    pub phase: All,
    slope: All,
    lows: [All; 3],
    ring: [[All; 2]; FORMANTS],
    noise: [u32; MAX],
}

impl Memory {
    pub fn new(mut seed: impl FnMut() -> u32) -> Memory {
        Memory {
            phase: [0.0; MAX],
            slope: [0.0; MAX],
            lows: [[0.0; MAX]; 3],
            ring: [[[0.0; MAX]; 2]; FORMANTS],
            // (Zero would stay zero.)
            noise: std::array::from_fn(|_| seed() | 1),
        }
    }

    pub fn silence(&mut self) {
        self.slope = [0.0; MAX];
        self.lows = [[0.0; MAX]; 3];
        self.ring = [[[0.0; MAX]; 2]; FORMANTS];
    }

    pub fn flush(&mut self) {
        kit::flush(&mut self.phase);
        kit::flush(&mut self.slope);
        for state in self.lows.iter_mut().chain(self.ring.iter_mut().flatten()) {
            kit::flush(state);
        }
    }
}

#[inline(always)]
fn load(from: &All, group: usize) -> f32x4 {
    let at = group * LANES;
    f32x4::from_array([from[at], from[at + 1], from[at + 2], from[at + 3]])
}

#[inline(always)]
fn store(value: f32x4, to: &mut All, group: usize) {
    let at = group * LANES;
    to[at..at + LANES].copy_from_slice(value.as_array());
}

/// The larger of `x` and nothing.
#[inline(always)]
fn rest(x: f32x4) -> f32x4 {
    f32x4::from_array(x.to_array().map(|x| if x > 0.0 { x } else { 0.0 }))
}

/// Adds the singers of `group` to both sides, up to the end of a [`STEP`] at most; `done`
/// frames of the way from `from` to `to` lie behind.
#[inline(never)]
pub fn sing(
    memory: &mut Memory,
    group: usize,
    [from, to]: [&Course; 2],
    done: usize,
    out: &mut [[f32x4; 2]],
) {
    let splat = f32x4::splat;
    // Pitch and throat stand still for these few frames, a third of a millisecond; only
    // the level goes on, frame by frame.
    let end = (done / STEP + 1) * STEP;
    let [part, next] = [done, end].map(|n| splat(n as f32 / TICK as f32));
    let way = |from: &All, to: &All, part: f32x4| {
        let from = load(from, group);
        from + (load(to, group) - from) * part
    };
    let step = way(&from.step, &to.step, next);
    let open = way(&from.open, &to.open, next);
    let tilt = way(&from.tilt, &to.tilt, next);
    let breath = way(&from.breath, &to.breath, next);
    let bend = way(&from.bend, &to.bend, next);
    let lift = way(&from.lift, &to.lift, next);
    let shine = way(&from.shine, &to.shine, next);
    let bright = way(&from.bright, &to.bright, next);
    let top = way(&from.top, &to.top, next);
    let air = way(&from.air, &to.air, next);
    let mut gains = [0, 1].map(|side| way(&from.gain[side], &to.gain[side], part));
    let climbs = [0, 1].map(|side| {
        let (from, to) = (&from.gain[side], &to.gain[side]);
        (load(to, group) - load(from, group)) * splat(1.0 / TICK as f32)
    });
    let (one, two, three, half) = (splat(1.0), splat(2.0), splat(3.0), splat(0.5));
    let rings: [[f32x4; 3]; FORMANTS] = std::array::from_fn(|k| {
        let [b, c] = std::array::from_fn(|i| way(&from.ring[k][i], &to.ring[k][i], next));
        [one - b - c, b, c]
    });
    let near = one / step;
    let corner = open * step * splat(2.0 / 3.0);

    let mut phase = load(&memory.phase, group);
    let mut slope = load(&memory.slope, group);
    let mut lows = [0, 1, 2].map(|i| load(&memory.lows[i], group));
    let mut held: [[f32x4; 2]; FORMANTS] =
        std::array::from_fn(|k| std::array::from_fn(|i| load(&memory.ring[k][i], group)));
    let at = group * LANES;
    let mut noise: [u32; LANES] = std::array::from_fn(|i| memory.noise[at + i]);

    for out in out {
        phase += step;
        // To 0..1: adding 1.5 * 2^23 rounds to the nearest whole number.
        const ROUND: f32 = 12_582_912.0;
        phase -= (phase - half + splat(ROUND)) - splat(ROUND);
        // The cords open in the end of the cycle and close with it.
        let x = rest((phase - one) * open + one);
        // The two frames around the corner: the jump up by one, and the bend.
        let before = rest(one - (one - phase) * near);
        let after = rest(one - phase * near);
        let (b2, a2) = (before * before, after * after);
        let turn = (b2 * before + a2 * after) * corner;
        let pulse = x * (two - three * x) + (b2 - a2) * half + turn;
        slope += tilt * (pulse - slope);

        for n in &mut noise {
            *n ^= *n << 13;
            *n ^= *n >> 17;
            *n ^= *n << 5;
        }
        let hiss = f32x4::from_array(noise.map(|n| n as i32 as f32));
        let sound = slope + hiss * breath * (x + splat(0.3));
        lows[0] += bend * (sound - lows[0]);
        let high = sound - lows[0];
        lows[2] += bright * (high - lows[2]);
        let source = sound + high * lift + (high - lows[2]) * shine;
        // Each resonance takes what the one before it gave a frame ago: a delay of four
        // frames in all, and none has to wait for another.
        for k in (0..FORMANTS).rev() {
            let x = if k == 0 { source } else { held[k - 1][0] };
            let [a, b, c] = rings[k];
            held[k] = [x * a + b * held[k][0] + c * held[k][1], held[k][0]];
        }
        let mut y = held[FORMANTS - 1][0];
        // What the crowd of higher resonances passes, none of them to be told apart.
        lows[1] += top * (high - lows[1]);
        y += (high - lows[1]) * air;
        for side in 0..2 {
            gains[side] += climbs[side];
            out[side] += y * gains[side];
        }
    }

    store(phase, &mut memory.phase, group);
    store(slope, &mut memory.slope, group);
    for (memory, low) in memory.lows.iter_mut().zip(lows) {
        store(low, memory, group);
    }
    for (ring, held) in memory.ring.iter_mut().zip(held) {
        store(held[0], &mut ring[0], group);
        store(held[1], &mut ring[1], group);
    }
    memory.noise[at..at + LANES].copy_from_slice(&noise);
}

/// The four of each side added up.
#[inline(always)]
pub fn total(x: f32x4) -> f32 {
    let [a, b, c, d] = x.to_array();
    (a + b) + (c + d)
}
