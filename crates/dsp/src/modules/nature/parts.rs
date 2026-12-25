//! What the models are made of: a bed of noise in twelve bands that each go their own way,
//! single small events, and the shocks of a thunderclap. Nothing here allocates.

use super::super::kit::{self, exp2, Rng};

pub const BANDS: usize = 12;
/// A band at the left, and twelve further on the same band at the right.
pub const LANES: usize = 2 * BANDS;
/// The models look after everything this often, in samples.
pub const TICK: usize = 64;
/// Events that sound at once.
pub const GRAINS: usize = 32;

/// The middles of the bands, three quarters of an octave apart.
pub const HZ: [f32; BANDS] = [
    45.0, 75.8, 127.7, 215.1, 362.3, 610.3, 1_028.0, 1_731.0, 2_916.0, 4_912.0, 8_274.0, 13_937.0,
];

type Lanes = [f32; LANES];
type Pool = [f32; GRAINS];

/// `e^-x`.
#[inline(always)]
pub fn neg_exp(x: f32) -> f32 {
    exp2(x * -std::f32::consts::LOG2_E)
}

#[inline(always)]
fn white(seed: &mut u32) -> f32 {
    let mut s = *seed;
    s ^= s << 13;
    s ^= s >> 17;
    s ^= s << 5;
    *seed = s;
    s as i32 as f32 * (1.0 / 2_147_483_648.0)
}

/// Noise in bands. One hiss whose level moves up and down is what a machine sounds like;
/// out of doors the low and the high, the left and the right move by themselves.
pub struct Bed {
    seeds: [u32; LANES],
    a1: Lanes,
    a2: Lanes,
    a3: Lanes,
    scale: Lanes,
    state: [Lanes; 4],
    gain: Lanes,
    step: Lanes,
    /// How much of a side is also the other's, and how much is not.
    both: f32,
    apart: f32,
}

impl Bed {
    pub fn new(rate: f32, rng: &mut Rng) -> Bed {
        const Q: f32 = 1.25;
        let mut bed = Bed {
            seeds: std::array::from_fn(|_| rng.next_u32() | 1),
            a1: [0.0; LANES],
            a2: [0.0; LANES],
            a3: [0.0; LANES],
            scale: [0.0; LANES],
            state: [[0.0; LANES]; 4],
            gain: [0.0; LANES],
            step: [0.0; LANES],
            both: 0.7,
            apart: 0.7,
        };
        for i in 0..LANES {
            // (A band there is no room for is left out.)
            let hz = HZ[i % BANDS];
            let fits = hz < 0.45 * rate;
            let g = (std::f32::consts::PI * hz.min(0.45 * rate) / rate).tan();
            let k = 1.0 / Q;
            bed.a1[i] = 1.0 / (1.0 + g * (g + k));
            bed.a2[i] = g * bed.a1[i];
            bed.a3[i] = g * bed.a2[i];
            // To an RMS of 1: what two of these filters in a row leave of white noise.
            let mut power = 0.0;
            const POINTS: usize = 400;
            for p in 0..POINTS {
                let x = (std::f32::consts::PI * (p as f32 + 0.5) / (2 * POINTS) as f32).tan() / g;
                let off = Q * (x - 1.0 / x);
                let through = 1.0 / (1.0 + off * off);
                power += through * through / POINTS as f32;
            }
            let rms = 0.577 * power.sqrt() / (k * k);
            bed.scale[i] = if fits { 1.0 / rms } else { 0.0 };
        }
        bed
    }

    /// 0: the same on both sides, 1: nothing in common.
    pub fn set_width(&mut self, width: f32) {
        self.apart = (0.5 * width).sqrt();
        self.both = (1.0 - 0.5 * width).sqrt();
    }

    /// Where the levels go within the next tick.
    pub fn aim(&mut self, target: &Lanes) {
        for i in 0..LANES {
            self.step[i] = (target[i] - self.gain[i]) * (1.0 / TICK as f32);
        }
    }

    #[inline(always)]
    pub fn frame(&mut self) -> (f32, f32) {
        let mut noise = [0.0f32; LANES];
        for i in 0..LANES {
            noise[i] = white(&mut self.seeds[i]) * self.scale[i];
        }
        let mut out = [0.0f32; LANES];
        for i in 0..BANDS {
            let (mid, side) = (noise[i] * self.both, noise[i + BANDS] * self.apart);
            out[i] = mid + side;
            out[i + BANDS] = mid - side;
        }
        let [s1, s2, s3, s4] = &mut self.state;
        for i in 0..LANES {
            let v3 = out[i] - s2[i];
            let v1 = self.a1[i] * s1[i] + self.a2[i] * v3;
            let v2 = s2[i] + self.a2[i] * s1[i] + self.a3[i] * v3;
            s1[i] = 2.0 * v1 - s1[i];
            s2[i] = 2.0 * v2 - s2[i];
            let v3 = v1 - s4[i];
            let w1 = self.a1[i] * s3[i] + self.a2[i] * v3;
            let w2 = s4[i] + self.a2[i] * s3[i] + self.a3[i] * v3;
            s3[i] = 2.0 * w1 - s3[i];
            s4[i] = 2.0 * w2 - s4[i];
            self.gain[i] += self.step[i];
            out[i] = w1 * self.gain[i];
        }
        let (left, right) = out.split_at(BANDS);
        (left.iter().sum(), right.iter().sum())
    }

    pub fn silence(&mut self) {
        self.state = [[0.0; LANES]; 4];
        self.gain = [0.0; LANES];
        self.step = [0.0; LANES];
    }

    pub fn flush(&mut self) {
        self.state.iter_mut().for_each(|s| kit::flush(s));
    }
}

/// Slow chance for every band and side: noise of unit variance that has nothing faster in it
/// than `hz`.
pub struct Wander {
    seeds: [u32; LANES],
    first: Lanes,
    pub value: Lanes,
    coef: f32,
    scale: f32,
    raw: Lanes,
}

impl Wander {
    pub fn new(hz: f32, tick_rate: f32, rng: &mut Rng) -> Wander {
        let coef = kit::one_pole(hz, tick_rate);
        // Two poles in a row leave this much of white noise's variance of 1/3.
        let left = 1.0 - coef;
        let variance = coef.powi(4) * (1.0 + left * left) / (1.0 - left * left).powi(3) / 3.0;
        let mut wander = Wander {
            seeds: std::array::from_fn(|_| rng.next_u32() | 1),
            first: [0.0; LANES],
            value: [0.0; LANES],
            coef,
            scale: 1.0 / variance.sqrt(),
            raw: [0.0; LANES],
        };
        // Somewhere already, not at rest.
        for i in 0..LANES {
            wander.raw[i] = rng.bipolar() * 1.5 / wander.scale;
            wander.first[i] = wander.raw[i];
        }
        wander
    }

    pub fn tick(&mut self) {
        for i in 0..LANES {
            let x = white(&mut self.seeds[i]);
            self.first[i] += self.coef * (x - self.first[i]);
            self.raw[i] += self.coef * (self.first[i] - self.raw[i]);
            self.value[i] = self.raw[i] * self.scale;
        }
    }
}

/// One of them, for what moves everything at once.
pub struct Drift {
    first: f32,
    raw: f32,
    coef: f32,
    scale: f32,
}

impl Drift {
    pub fn new(hz: f32, tick_rate: f32, rng: &mut Rng) -> Drift {
        let coef = kit::one_pole(hz, tick_rate);
        let left = 1.0 - coef;
        let variance = coef.powi(4) * (1.0 + left * left) / (1.0 - left * left).powi(3) / 3.0;
        let scale = 1.0 / variance.sqrt();
        let raw = rng.bipolar() * 1.2 / scale;
        Drift {
            first: raw,
            raw,
            coef,
            scale,
        }
    }

    pub fn tick(&mut self, rng: &mut Rng) -> f32 {
        self.first += self.coef * (rng.bipolar() - self.first);
        self.raw += self.coef * (self.first - self.raw);
        self.raw * self.scale
    }
}

/// One small event.
#[derive(Clone, Copy, Debug)]
pub struct Grain {
    /// What rings: its pitch, how long until 37 %, how loud, and how many octaves a second it
    /// rises (a bubble's air shrinks).
    pub hz: f32,
    pub ring: f32,
    pub tone: f32,
    pub rise: f32,
    /// What rattles: noise for so long (37 %), how loud through the resonance and how loud
    /// past it, with nothing over `top` hertz.
    pub burst: f32,
    pub rough: f32,
    pub bare: f32,
    pub top: f32,
    /// -1 left, 1 right.
    pub place: f32,
}

pub const NO_GRAIN: Grain = Grain {
    hz: 1_000.0,
    ring: 0.005,
    tone: 0.0,
    rise: 0.0,
    burst: 0.002,
    rough: 0.0,
    bare: 0.0,
    top: 12_000.0,
    place: 0.0,
};

/// The events that sound.
pub struct Grains {
    rate: f32,
    seeds: [u32; GRAINS],
    /// Samples until it begins (events do not wait for a tick: at a tick each they would hum).
    wait: Pool,
    strike: Pool,
    puff_strike: Pool,
    re: Pool,
    im: Pool,
    a: Pool,
    b: Pool,
    turn: Pool,
    decay: Pool,
    bend: Pool,
    puff: Pool,
    puff_decay: Pool,
    rough: Pool,
    bare: Pool,
    low: Pool,
    low_coef: Pool,
    left: Pool,
    right: Pool,
    /// Ticks until all have died away.
    alive: u32,
}

impl Grains {
    pub fn new(rate: f32, rng: &mut Rng) -> Grains {
        let zero = [0.0; GRAINS];
        Grains {
            rate,
            seeds: std::array::from_fn(|_| rng.next_u32() | 1),
            wait: [-1.0; GRAINS],
            strike: zero,
            puff_strike: zero,
            re: zero,
            im: zero,
            a: zero,
            b: zero,
            turn: zero,
            decay: zero,
            bend: zero,
            puff: zero,
            puff_decay: zero,
            rough: zero,
            bare: zero,
            low: zero,
            low_coef: zero,
            left: zero,
            right: zero,
            alive: 0,
        }
    }

    /// `grain` begins in `wait` samples.
    pub fn add(&mut self, grain: &Grain, wait: usize) {
        // The lane that is heard least.
        let mut best = (0, f32::INFINITY);
        for i in 0..GRAINS {
            let coming = if self.wait[i] >= 0.0 { 1e6 } else { 0.0 };
            let loud = self.re[i] * self.re[i]
                + self.im[i] * self.im[i]
                + self.puff[i] * self.puff[i]
                + coming;
            if loud < best.1 {
                best = (i, loud);
            }
        }
        let (i, rate) = (best.0, self.rate);
        let hz = grain.hz.max(20.0).min(0.42 * rate);
        self.turn[i] = hz / rate;
        self.decay[i] = neg_exp(1.0 / (grain.ring * rate).max(2.0));
        self.a[i] = self.decay[i] * kit::sin_cycle(self.turn[i] + 0.25);
        self.b[i] = self.decay[i] * kit::sin_cycle(self.turn[i]);
        self.bend[i] = exp2(grain.rise * TICK as f32 / rate);
        self.wait[i] = wait as f32;
        self.strike[i] = grain.tone;
        self.puff_strike[i] = 1.0;
        self.puff_decay[i] = neg_exp(1.0 / (grain.burst * rate).max(1.0));
        // (Noise builds a resonance up by the root of how long it rings.)
        self.rough[i] = grain.rough * (4.0 / (grain.ring * rate).max(4.0)).sqrt();
        self.bare[i] = grain.bare;
        self.low_coef[i] = kit::one_pole(grain.top.min(0.45 * rate), rate);
        // As loud in the middle as at the side.
        let turn = 0.125 * (grain.place.max(-1.0).min(1.0) + 1.0);
        self.left[i] = kit::sin_cycle(turn + 0.25);
        self.right[i] = kit::sin_cycle(turn);
        self.puff[i] = 0.0;
        let lasts = grain.ring.max(grain.burst) * 12.0 * rate / TICK as f32;
        self.alive = self.alive.max(lasts as u32 + 4);
    }

    pub fn tick(&mut self) {
        self.alive = self.alive.saturating_sub(1);
        for i in 0..GRAINS {
            self.turn[i] = (self.turn[i] * self.bend[i]).min(0.45);
            self.a[i] = self.decay[i] * kit::sin_cycle(self.turn[i] + 0.25);
            self.b[i] = self.decay[i] * kit::sin_cycle(self.turn[i]);
        }
    }

    #[inline(always)]
    pub fn frame(&mut self) -> (f32, f32) {
        if self.alive == 0 {
            return (0.0, 0.0);
        }
        let mut out = [0.0f32; GRAINS];
        for i in 0..GRAINS {
            let now = if self.wait[i] == 0.0 { 1.0 } else { 0.0 };
            self.wait[i] -= 1.0;
            self.puff[i] = self.puff[i] * self.puff_decay[i] + self.puff_strike[i] * now;
            let noise = white(&mut self.seeds[i]) * self.puff[i];
            let re = self.re[i] + self.strike[i] * now + noise * self.rough[i];
            let im = self.im[i];
            self.re[i] = re * self.a[i] - im * self.b[i];
            self.im[i] = re * self.b[i] + im * self.a[i];
            self.low[i] += self.low_coef[i] * (noise * self.bare[i] - self.low[i]);
            out[i] = self.im[i] + self.low[i];
        }
        let (mut l, mut r) = ([0.0f32; 4], [0.0f32; 4]);
        for i in 0..GRAINS {
            l[i % 4] += out[i] * self.left[i];
            r[i % 4] += out[i] * self.right[i];
        }
        (l.iter().sum(), r.iter().sum())
    }

    pub fn silence(&mut self) {
        self.wait = [-1.0; GRAINS];
        for lane in [&mut self.re, &mut self.im, &mut self.puff, &mut self.low] {
            lane.fill(0.0);
        }
        self.alive = 0;
    }

    pub fn flush(&mut self) {
        for lane in [&mut self.re, &mut self.im, &mut self.puff, &mut self.low] {
            kit::flush(lane);
        }
        // (A lane that waits for nothing counts down no further than it has to.)
        self.wait.iter_mut().for_each(|w| *w = w.max(-1e6));
    }
}

/// Shocks that sound at once.
const SHOCKS: usize = 24;
type Claps = [f32; SHOCKS];

/// A thunderclap's shocks: each an N, a steep front, a fall through nothing and a steep end,
/// rounded by the air on its way.
pub struct Shocks {
    rate: f32,
    level: Claps,
    at: Claps,
    step: Claps,
    coef: Claps,
    low: [Claps; 3],
    left: Claps,
    right: Claps,
    next: usize,
}

impl Shocks {
    pub fn new(rate: f32) -> Shocks {
        let zero = [0.0; SHOCKS];
        Shocks {
            rate,
            level: zero,
            at: [2.0; SHOCKS],
            step: zero,
            coef: zero,
            low: [zero; 3],
            left: zero,
            right: zero,
            next: 0,
        }
    }

    /// One of `seconds`, with nothing over `top` hertz left of it.
    pub fn add(&mut self, level: f32, seconds: f32, top: f32, place: f32) {
        // In turn: each is over long before the last of them has been.
        let i = self.next;
        self.next = (i + 1) % SHOCKS;
        self.level[i] = level;
        self.at[i] = 0.0;
        self.step[i] = 1.0 / (seconds * self.rate).max(2.0);
        self.coef[i] = kit::one_pole(top.min(0.4 * self.rate), self.rate);
        let turn = 0.125 * (place.max(-1.0).min(1.0) + 1.0);
        self.left[i] = kit::sin_cycle(turn + 0.25);
        self.right[i] = kit::sin_cycle(turn);
    }

    #[inline(always)]
    pub fn frame(&mut self) -> (f32, f32) {
        let mut out = [0.0f32; SHOCKS];
        let [first, second, third] = &mut self.low;
        for i in 0..SHOCKS {
            let on = if self.at[i] < 1.0 { self.level[i] } else { 0.0 };
            let x = on * (1.0 - 2.0 * self.at[i]);
            self.at[i] = (self.at[i] + self.step[i]).min(2.0);
            first[i] += self.coef[i] * (x - first[i]);
            second[i] += self.coef[i] * (first[i] - second[i]);
            third[i] += self.coef[i] * (second[i] - third[i]);
            out[i] = third[i];
        }
        let (mut l, mut r) = ([0.0f32; 4], [0.0f32; 4]);
        for i in 0..SHOCKS {
            l[i % 4] += out[i] * self.left[i];
            r[i % 4] += out[i] * self.right[i];
        }
        (l.iter().sum(), r.iter().sum())
    }

    pub fn silence(&mut self) {
        self.at = [2.0; SHOCKS];
        self.low = [[0.0; SHOCKS]; 3];
    }

    pub fn flush(&mut self) {
        self.low.iter_mut().for_each(|low| kit::flush(low));
    }
}
