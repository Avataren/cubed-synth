//! The parts modules share. Nothing here allocates after it is built.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use crate::catalog::{Curve, NodeSpec, ParamSpec};
use crate::graph::{ModulationSource, ModulationType};
use crate::traits::{Inputs, PortId};

use super::Context;

// ---------------------------------------------------------------------------
// Maths. These are built to vectorize on plain SSE2 and simd128: no library
// calls, no branches.

/// `2^x`, relative error under 2e-7. `x` is held within -126..126.
#[inline(always)]
pub fn exp2(x: f32) -> f32 {
    let x = x.max(-126.0).min(126.0);
    // SAFETY: 1..=253 fits an i32 (NaN became -126 in `max`). Truncating the
    // positive number is its floor.
    let i = unsafe { (x + 127.0).to_int_unchecked::<i32>() };
    let f = x - (i - 127) as f32;
    let p = 0.001_877_941_2_f32;
    let p = p * f + 0.008_993_916;
    let p = p * f + 0.055_816_72;
    let p = p * f + 0.240_159_69;
    let p = p * f + 0.693_151_7;
    let p = p * f + 1.0;
    p * f32::from_bits((i as u32) << 23)
}

/// The frequency ratio of `semitones`.
#[inline(always)]
pub fn semitones(semitones: f32) -> f32 {
    exp2(semitones * (1.0 / 12.0))
}

/// The gain of `db` decibels.
#[inline(always)]
pub fn db_gain(db: f32) -> f32 {
    exp2(db * 0.166_096_4)
}

/// `sin(2 pi phase)` for any phase within about +-1e6 cycles, error under 1e-6.
#[inline(always)]
pub fn sin_cycle(phase: f32) -> f32 {
    // To -0.5..0.5, then folded to -0.25..0.25. Adding 1.5 * 2^23 rounds to the
    // nearest integer in the low bits (scalar SSE2 has no rounding instruction).
    const ROUND: f32 = 12_582_912.0;
    let x = phase - ((phase + ROUND) - ROUND);
    let folded = 0.25 - (x.abs() - 0.25).abs();
    let x = folded.copysign(x);
    let x2 = x * x;
    let p = 39.537_05_f32;
    let p = p * x2 - 76.549_83;
    let p = p * x2 + 81.601_006;
    let p = p * x2 - 41.341_656;
    let p = p * x2 + std::f32::consts::TAU;
    p * x
}

/// `tanh(x)`, error under 1e-4, exactly +-1 beyond +-4.97.
#[inline(always)]
pub fn tanh(x: f32) -> f32 {
    let x = x.max(-4.97).min(4.97);
    let x2 = x * x;
    let num = x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2)));
    let den = 135_135.0 + x2 * (62_370.0 + x2 * (3_150.0 + x2 * 28.0));
    num / den
}

/// The coefficient of a one-pole low-pass (`y += c * (x - y)`) at `hz`: 0 for 0 Hz.
pub fn one_pole(hz: f32, sample_rate: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * hz.max(0.0) / sample_rate).exp()
}

/// The coefficient of a one-pole that covers 63 % of a step in `seconds`.
pub fn time_coef(seconds: f32, sample_rate: f32) -> f32 {
    if seconds <= 0.0 {
        1.0
    } else {
        1.0 - (-1.0 / (seconds * sample_rate)).exp()
    }
}

/// Leaves what is below `knee` alone and bends the rest under 1.6 times that: a rare pile-up
/// is louder, not a click.
#[inline(always)]
pub fn ceiling(x: f32, knee: f32) -> f32 {
    let over = (x.abs() - knee).max(0.0);
    let bent = over / (1.0 + over / (0.6 * knee));
    (x.abs().min(knee) + bent).copysign(x)
}

/// Zeroes state that has decayed to nothing (denormals cost a hundred times a
/// normal number) or that is no number. Call it once a block on what feeds back.
#[inline]
pub fn flush(state: &mut [f32]) {
    for s in state {
        // False for NaN, so a NaN goes too.
        let audible = s.abs() > 1e-15 && s.abs() < 1e15;
        if !audible {
            *s = 0.0;
        }
    }
}

// ---------------------------------------------------------------------------
// Inputs

/// The sound at an audio input: its sources, each times its amount, added up.
/// Silence if nothing is connected.
pub fn mix_input(inputs: &Inputs<'_>, port: PortId, out: &mut [f32]) {
    out.fill(0.0);
    for source in inputs.get(&port).unwrap_or(&[]) {
        add_source(source, out);
    }
}

/// A sample as a processor takes it: what is no number, or louder than any sound, is
/// nothing. (Held at a limit instead it would be a bang.)
#[inline(always)]
pub fn sound(x: f32) -> f32 {
    if x.abs() < 100.0 {
        x
    } else {
        0.0
    }
}

/// Whether anything is connected to `port`.
#[inline]
pub fn connected(inputs: &Inputs<'_>, port: PortId) -> bool {
    inputs.get(&port).is_some_and(|sources| !sources.is_empty())
}

fn add_source(source: &ModulationSource<'_>, out: &mut [f32]) {
    let (amount, transform) = (source.amount, source.transformation);
    for (o, x) in out.iter_mut().zip(source.buffer) {
        *o += transform.apply(*x) * amount;
    }
}

/// What reaches a control input, as what it adds and what it multiplies by: the
/// engine's rule, `(setting + add) * mul`. False if nothing is connected.
pub fn modulation(inputs: &Inputs<'_>, port: PortId, add: &mut [f32], mul: &mut [f32]) -> bool {
    if !connected(inputs, port) {
        return false;
    }
    add.fill(0.0);
    mul.fill(1.0);
    for source in inputs.get(&port).unwrap_or(&[]) {
        let (amount, transform) = (source.amount, source.transformation);
        match source.mod_type {
            ModulationType::Additive => add_source(source, add),
            ModulationType::VCA => {
                for (m, x) in mul.iter_mut().zip(source.buffer) {
                    *m *= transform.apply(*x) * amount;
                }
            }
            ModulationType::Bipolar => {
                for (m, x) in mul.iter_mut().zip(source.buffer) {
                    *m *= 1.0 + transform.apply(*x) * amount;
                }
            }
        }
    }
    true
}

/// A parameter as the node hears it over a block: its setting, smoothed, moved by
/// what its input port (`modulated_by` in the spec) brings.
///
/// Modulation works on the parameter's *position* in its range, 0 to 1 along its
/// curve, so an additive amount of 1 is the whole range whatever the unit, and a
/// step on a logarithmic parameter (a cutoff) is the same interval everywhere.
/// The result stays within the range.
pub struct Lane {
    param: &'static ParamSpec,
    target: f32,
    current: f32,
    primed: bool,
    /// Per frame, how much of the way to the target is left.
    decay: f32,
    add: Vec<f32>,
    mul: Vec<f32>,
    values: Vec<f32>,
    constant: Option<f32>,
}

/// How long a setting takes to cover 63 % of a step.
const LANE_SECONDS: f32 = 0.005;

impl Lane {
    /// Parameter `index` of a module's spec.
    pub fn of(spec: &NodeSpec, index: usize, ctx: &Context) -> Lane {
        let param = &spec.params[index];
        let at = param.position(param.default as f32);
        Lane {
            param,
            target: at,
            current: at,
            primed: false,
            decay: 1.0 - time_coef(LANE_SECONDS, ctx.sample_rate),
            add: vec![0.0; ctx.block_size],
            mul: vec![1.0; ctx.block_size],
            values: vec![param.default as f32; ctx.block_size],
            constant: None,
        }
    }

    /// The setting changed (in the parameter's unit).
    pub fn set(&mut self, value: f32) {
        self.target = self.param.position(value);
        if !self.primed {
            self.current = self.target;
        }
    }

    /// The setting without modulation, in the parameter's unit.
    pub fn setting(&self) -> f32 {
        self.param.value_at(self.target)
    }

    /// Jumps to the setting, as do the ones that come before the next block: for a
    /// module's `reset`.
    pub fn snap(&mut self) {
        self.current = self.target;
        self.primed = false;
    }

    /// Works out the block and returns its values, one per frame.
    pub fn fill(&mut self, inputs: &Inputs<'_>, frames: usize) -> &[f32] {
        let frames = frames.min(self.values.len());
        self.primed = true;
        let from = self.current;
        let mut to = self.target;
        if (to - from).abs() > 1e-5 {
            to += (from - to) * self.decay.powi(frames as i32);
        }
        self.current = to;
        let (add, mul) = (&mut self.add[..frames], &mut self.mul[..frames]);
        let moved = match self.param.modulated_by {
            Some(port) => modulation(inputs, port, add, mul),
            None => false,
        };
        if !moved && from == to {
            let value = self.param.value_at(to);
            // Still the block's value from last time: nothing to write.
            if self.constant != Some(value) {
                self.values.fill(value);
                self.constant = Some(value);
            }
            return &self.values[..frames];
        }
        self.constant = None;
        let step = (to - from) / frames.max(1) as f32;
        let values = &mut self.values[..frames];
        if moved {
            for i in 0..frames {
                let at = from + step * (i + 1) as f32;
                // `max` first: a NaN becomes 0.
                values[i] = ((at + add[i]) * mul[i]).max(0.0).min(1.0);
            }
        } else {
            for i in 0..frames {
                values[i] = from + step * (i + 1) as f32;
            }
        }
        let (min, max) = (self.param.min as f32, self.param.max as f32);
        match self.param.curve {
            Curve::Linear => {
                for v in values.iter_mut() {
                    *v = min + *v * (max - min);
                }
            }
            Curve::Log => {
                let octaves = (max / min).log2();
                for v in values.iter_mut() {
                    *v = min * exp2(*v * octaves);
                }
            }
        }
        &self.values[..frames]
    }

    /// The value at `frame` of the block, after [`fill`](Lane::fill).
    #[inline]
    pub fn at(&self, frame: usize) -> f32 {
        self.values
            .get(frame)
            .copied()
            .unwrap_or(self.param.min as f32)
    }

    /// The block's one value if it does not move, after [`fill`](Lane::fill): a
    /// node may take a cheaper path then.
    #[inline]
    pub fn constant(&self) -> Option<f32> {
        self.constant
    }
}

/// The pitch a generator plays: the voice's (`GlobalFrequency`), times and plus
/// what `FrequencyMod` brings, moved by `DetuneMod` in semitones, all as the
/// built-in oscillators read them, and by a tuning of the node's own.
pub struct Pitch {
    ratio: f32,
    add: Vec<f32>,
    mul: Vec<f32>,
    hz: Vec<f32>,
    max_hz: f32,
    constant: Option<f32>,
}

impl Pitch {
    pub fn new(ctx: &Context) -> Pitch {
        Pitch {
            ratio: 1.0,
            add: vec![0.0; ctx.block_size],
            mul: vec![1.0; ctx.block_size],
            hz: vec![440.0; ctx.block_size],
            max_hz: 0.49 * ctx.sample_rate,
            constant: None,
        }
    }

    /// The node's own tuning, in semitones.
    pub fn tune(&mut self, semitones: f32) {
        self.ratio = (semitones / 12.0).exp2();
    }

    /// The block's frequencies in Hz, one per frame, within 1 Hz and just under
    /// half the sample rate.
    pub fn fill(&mut self, inputs: &Inputs<'_>, frames: usize) -> &[f32] {
        let frames = frames.min(self.hz.len());
        let (add, mul) = (&mut self.add[..frames], &mut self.mul[..frames]);
        let hz = &mut self.hz[..frames];
        let base: &[f32] = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) if !source.buffer.is_empty() => source.buffer,
            _ => &[440.0],
        };
        let last = base[base.len() - 1];
        let n = base.len().min(frames);
        hz[..n].copy_from_slice(&base[..n]);
        hz[n..].fill(last);
        let mut moved = hz.iter().any(|h| *h != hz[0]);
        for h in hz.iter_mut() {
            *h *= self.ratio;
        }
        if modulation(inputs, PortId::FrequencyMod, add, mul) {
            moved = true;
            for i in 0..frames {
                hz[i] = (hz[i] + add[i]) * mul[i];
            }
        }
        if modulation(inputs, PortId::DetuneMod, add, mul) {
            moved = true;
            for i in 0..frames {
                hz[i] *= semitones(add[i] * mul[i]);
            }
        }
        for h in hz.iter_mut() {
            *h = h.max(1.0).min(self.max_hz);
        }
        self.constant = (!moved && frames > 0).then(|| hz[0]);
        &self.hz[..frames]
    }

    /// The frequency at `frame` of the block, after `fill`.
    #[inline]
    pub fn at(&self, frame: usize) -> f32 {
        self.hz.get(frame).copied().unwrap_or(440.0)
    }

    /// The block's one frequency if it does not move, after `fill`.
    #[inline]
    pub fn constant(&self) -> Option<f32> {
        self.constant
    }
}

/// The voice's gate (`GlobalGate` or `CombinedGate`, whichever the node has) as
/// edges.
#[derive(Default)]
pub struct Gate {
    level: f32,
}

/// What the gate does at a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The note starts here.
    On,
    /// The note is let go here.
    Off,
}

impl Gate {
    pub fn is_on(&self) -> bool {
        self.level > 0.0
    }

    pub fn reset(&mut self) {
        self.level = 0.0;
    }

    /// The first edge at frame `from` or later, and its frame. Render up to it,
    /// act on it, and ask again from the frame after it.
    pub fn next(
        &mut self,
        inputs: &Inputs<'_>,
        port: PortId,
        from: usize,
        frames: usize,
    ) -> Option<(usize, Edge)> {
        let sources = inputs.get(&port).unwrap_or(&[]);
        for i in from..frames {
            let level: f32 = sources
                .iter()
                .map(|s| s.buffer.get(i).copied().unwrap_or(0.0) * s.amount)
                .sum();
            let was = self.is_on();
            self.level = level;
            if self.is_on() != was {
                return Some((i, if was { Edge::Off } else { Edge::On }));
            }
        }
        None
    }
}

/// How hard the note is struck, 0 to 1, as the `GlobalVelocity` input has it at
/// `frame` (read it where the gate opens and keep it: the next note's comes
/// early for a voice that still rings). 1 if nothing is connected, and for a 0: a
/// host that plays no velocities sends that, and no note is struck with it.
pub fn velocity(inputs: &Inputs<'_>, frame: usize) -> f32 {
    told_velocity(inputs, frame).unwrap_or(1.0)
}

/// The same for a node that has something better to do than strike as hard as it can when
/// nobody says.
pub fn told_velocity(inputs: &Inputs<'_>, frame: usize) -> Option<f32> {
    let sources = inputs.get(&PortId::GlobalVelocity)?;
    let level: f32 = sources
        .iter()
        .map(|s| s.buffer.get(frame).copied().unwrap_or(0.0) * s.amount)
        .sum();
    (level > 0.0).then(|| level.min(1.0))
}

// ---------------------------------------------------------------------------
// Parts

/// Tables built from settings, one copy for all who need the same: every voice
/// of a synth, two synths playing one patch. A module has it as a `static`, asks
/// in `prepare` and keeps the `Arc`; a table nobody keeps is freed.
pub struct Shared<K, T>(Mutex<Vec<(K, Weak<T>)>>);

impl<K: PartialEq, T> Shared<K, T> {
    #[allow(clippy::new_without_default)] // for a `static`
    pub const fn new() -> Shared<K, T> {
        Shared(Mutex::new(Vec::new()))
    }

    /// The table for `key`, built if nobody has it. Not for the audio thread.
    pub fn get(&self, key: K, build: impl FnOnce() -> T) -> Arc<T> {
        // A build that panicked left the list as it was.
        let mut tables = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        tables.retain(|(_, table)| table.strong_count() > 0);
        let held = tables.iter().find(|(k, _)| *k == key);
        if let Some(table) = held.and_then(|(_, table)| table.upgrade()) {
            return table;
        }
        let table = Arc::new(build());
        tables.push((key, Arc::downgrade(&table)));
        table
    }
}

/// A setting that follows its target per sample, for effects.
#[derive(Clone, Copy, Debug)]
pub struct Glide {
    target: f32,
    value: f32,
    coef: f32,
    primed: bool,
}

impl Glide {
    pub fn new(value: f32, seconds: f32, sample_rate: f32) -> Glide {
        Glide {
            target: value,
            value,
            coef: time_coef(seconds, sample_rate),
            primed: false,
        }
    }

    /// The first `set`s, before any sample is made, jump.
    pub fn set(&mut self, target: f32) {
        self.target = target;
        if !self.primed {
            self.value = target;
        }
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn snap(&mut self) {
        self.value = self.target;
        self.primed = false;
    }

    #[allow(clippy::should_implement_trait)]
    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        self.primed = true;
        let step = self.coef * (self.target - self.value);
        let next = self.value + step;
        // Close enough is there: no endless creep through denormals, and none that
        // stops short because the step has got too small to add.
        self.value = if step.abs() < 1e-9 || next == self.value {
            self.target
        } else {
            next
        };
        self.value
    }
}

/// A small random number generator (xoshiro128++), a few instructions a number.
#[derive(Clone, Debug)]
pub struct Rng([u32; 4]);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        // splitmix64, so near seeds give unrelated streams and never all zeros.
        let mut state = seed;
        let mut word = || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        let (a, b) = (word(), word());
        Rng([a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32 | 1])
    }

    #[inline(always)]
    pub fn next_u32(&mut self) -> u32 {
        let s = &mut self.0;
        let out = s[0].wrapping_add(s[3]).rotate_left(7).wrapping_add(s[0]);
        let t = s[1] << 9;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(11);
        out
    }

    /// Uniform in -1..1: white noise with an RMS of 0.577.
    #[inline(always)]
    pub fn bipolar(&mut self) -> f32 {
        self.next_u32() as i32 as f32 * (1.0 / 2_147_483_648.0)
    }

    /// Uniform in 0..1.
    #[inline(always)]
    pub fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

/// Takes out what does not move: a high-pass at a few Hz.
#[derive(Clone, Copy, Debug)]
pub struct DcBlocker {
    x: f32,
    y: f32,
    r: f32,
}

impl DcBlocker {
    pub fn new(hz: f32, sample_rate: f32) -> DcBlocker {
        DcBlocker {
            x: 0.0,
            y: 0.0,
            r: 1.0 - one_pole(hz, sample_rate),
        }
    }

    #[inline(always)]
    pub fn next(&mut self, x: f32) -> f32 {
        // The tiny offset keeps the feedback out of the denormals.
        self.y = x - self.x + self.r * self.y + 1e-20;
        self.x = x;
        self.y
    }

    pub fn reset(&mut self) {
        self.x = 0.0;
        self.y = 0.0;
    }
}

/// A delay line with fractional taps. Write a sample, then read `delay` samples
/// back: 0 is the sample just written.
#[derive(Clone, Debug)]
pub struct DelayLine {
    buffer: Vec<f32>,
    mask: usize,
    at: usize,
}

impl DelayLine {
    /// Room for delays up to `max_delay` samples.
    pub fn new(max_delay: usize) -> DelayLine {
        let size = (max_delay + 4).next_power_of_two();
        DelayLine {
            buffer: vec![0.0; size],
            mask: size - 1,
            at: 0,
        }
    }

    /// The longest delay it can read with [`cubic`](DelayLine::cubic).
    pub fn max_delay(&self) -> f32 {
        (self.buffer.len() - 4) as f32
    }

    #[inline(always)]
    pub fn write(&mut self, x: f32) {
        self.at = self.at.wrapping_add(1) & self.mask;
        // `mask` is the length less one, so the index is always inside.
        self.buffer[self.at & self.mask] = x;
    }

    /// `delay` whole samples back.
    #[inline(always)]
    pub fn tap(&self, delay: usize) -> f32 {
        self.buffer[self.at.wrapping_sub(delay) & self.mask]
    }

    /// Straight line between two samples: cheap, dulls the highs by up to
    /// 3 dB at a quarter of the sample rate. For delays that move slowly or sit
    /// behind a low-pass.
    #[inline(always)]
    pub fn linear(&self, delay: f32) -> f32 {
        let delay = delay.max(0.0).min(self.max_delay());
        let i = delay as usize;
        let f = delay - i as f32;
        let (a, b) = (self.tap(i), self.tap(i + 1));
        a + f * (b - a)
    }

    /// A cubic (Hermite) through four samples. `delay` is at least 1.
    #[inline(always)]
    pub fn cubic(&self, delay: f32) -> f32 {
        let delay = delay.max(1.0).min(self.max_delay());
        let i = delay as usize;
        let f = delay - i as f32;
        let (ym, y0, y1, y2) = (
            self.tap(i - 1),
            self.tap(i),
            self.tap(i + 1),
            self.tap(i + 2),
        );
        let c1 = 0.5 * (y1 - ym);
        let c2 = ym - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
        let c3 = 0.5 * (y2 - ym) + 1.5 * (y0 - y1);
        ((c3 * f + c2) * f + c1) * f + y0
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
    }
}

/// Doubles or halves the sample rate: a half-band filter of eight all-passes in
/// two branches (Valenzuela and Constantinides; the design is Laurent de Soras'
/// HIIR). Flat to 0.44 of the lower rate, more than 90 dB down from 0.56 of it,
/// a few samples of delay. A nonlinearity runs between
/// [`up`](Oversample2::up) and [`down`](Oversample2::down); two in a row make 4x.
#[derive(Clone, Debug)]
pub struct Oversample2 {
    up: Halfband,
    down: Halfband,
}

pub(crate) const HALFBAND_COEFS: usize = 8;
/// The width of the filter's transition, as a part of the higher rate.
pub(crate) const HALFBAND_TRANSITION: f64 = 0.03;

#[derive(Clone, Debug)]
struct Halfband {
    coef: [f32; HALFBAND_COEFS],
    x: [f32; HALFBAND_COEFS],
    y: [f32; HALFBAND_COEFS],
}

impl Halfband {
    fn new() -> Halfband {
        Halfband {
            coef: halfband_coefs(HALFBAND_TRANSITION).map(|c| c as f32),
            x: [0.0; HALFBAND_COEFS],
            y: [0.0; HALFBAND_COEFS],
        }
    }

    /// One sample through each branch: the even all-passes and the odd ones.
    #[inline(always)]
    fn step(&mut self, mut a: f32, mut b: f32) -> (f32, f32) {
        let mut k = 0;
        while k < HALFBAND_COEFS {
            let ya = (a - self.y[k]) * self.coef[k] + self.x[k];
            let yb = (b - self.y[k + 1]) * self.coef[k + 1] + self.x[k + 1];
            self.x[k] = a;
            self.x[k + 1] = b;
            self.y[k] = ya;
            self.y[k + 1] = yb;
            a = ya;
            b = yb;
            k += 2;
        }
        (a, b)
    }

    fn reset(&mut self) {
        self.x = [0.0; HALFBAND_COEFS];
        self.y = [0.0; HALFBAND_COEFS];
    }
}

impl Default for Oversample2 {
    fn default() -> Self {
        Oversample2::new()
    }
}

impl Oversample2 {
    pub fn new() -> Oversample2 {
        Oversample2 {
            up: Halfband::new(),
            down: Halfband::new(),
        }
    }

    /// One sample in, two at twice the rate out.
    #[inline(always)]
    pub fn up(&mut self, x: f32) -> [f32; 2] {
        let (a, b) = self.up.step(x, x);
        [a, b]
    }

    /// Two samples at twice the rate in, one out.
    #[inline(always)]
    pub fn down(&mut self, x: [f32; 2]) -> f32 {
        let (a, b) = self.down.step(x[1], x[0]);
        0.5 * (a + b)
    }

    /// Runs `shape` at twice the rate.
    #[inline(always)]
    pub fn run(&mut self, x: f32, mut shape: impl FnMut(f32) -> f32) -> f32 {
        let [a, b] = self.up(x);
        let a = shape(a);
        let b = shape(b);
        self.down([a, b])
    }

    pub fn reset(&mut self) {
        self.up.reset();
        self.down.reset();
    }

    /// Keeps decayed state out of the denormals; once a block.
    pub fn flush(&mut self) {
        for half in [&mut self.up, &mut self.down] {
            flush(&mut half.x);
            flush(&mut half.y);
        }
    }
}

/// The all-pass coefficients of an elliptic half-band filter with a transition
/// of `transition` times the higher sample rate (HIIR's design, public domain).
pub(crate) fn halfband_coefs(transition: f64) -> [f64; HALFBAND_COEFS] {
    use std::f64::consts::PI;
    let k = ((1.0 - transition * 2.0) * PI / 4.0).tan().powi(2);
    let root = (1.0 - k * k).powf(0.25);
    let e = 0.5 * (1.0 - root) / (1.0 + root);
    let e4 = e.powi(4);
    let q = e * (1.0 + e4 * (2.0 + e4 * (15.0 + 150.0 * e4)));
    let order = (HALFBAND_COEFS * 2 + 1) as f64;
    std::array::from_fn(|index| {
        let c = (index + 1) as f64;
        let mut num = 0.0;
        let mut den = 0.5;
        for i in 0..12 {
            let n = i as f64;
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            num += sign * q.powf(n * (n + 1.0)) * ((2.0 * n + 1.0) * c * PI / order).sin();
            if i > 0 {
                den += sign * q.powf(n * n) * (2.0 * n * c * PI / order).cos();
            }
        }
        let ww = (num * q.powf(0.25) / den).powi(2);
        let x = ((1.0 - ww * k) * (1.0 - ww / k)).sqrt() / (1.0 + ww);
        (1.0 - x) / (1.0 + x)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ModulationTransformation;
    use crate::modules::ring_mod::RingMod;
    use crate::modules::VoiceModule;

    const RATE: f32 = 48_000.0;

    #[test]
    fn the_fast_maths_is_as_exact_as_it_says() {
        for i in -200_000..200_000 {
            let x = i as f32 * 1e-4;
            let e = exp2(x) as f64 / (x as f64).exp2() - 1.0;
            assert!(e.abs() < 2.5e-7, "exp2({x}): {e}");
            let e = sin_cycle(x) as f64 - (std::f64::consts::TAU * x as f64).sin();
            assert!(e.abs() < 1e-6, "sin_cycle({x}): {e}");
            let e = tanh(x) as f64 - (x as f64).tanh();
            assert!(e.abs() < 1e-4, "tanh({x}): {e}");
        }
        assert!(tanh(1e30) <= 1.0 && tanh(-1e30) >= -1.0);
        assert!(exp2(f32::NAN).is_finite() && exp2(1e9).is_finite());
        assert!((db_gain(-6.0) - 0.501_187_2).abs() < 1e-6);
    }

    /// The level of a sine at `hz` (of a rate of 1) after `f`, in dB.
    fn response(hz: f64, f: impl Fn(&[f32]) -> Vec<f32>, probe: f64) -> f64 {
        let n = 16_384;
        let x: Vec<f32> = (0..n)
            .map(|i| (std::f64::consts::TAU * hz * i as f64).sin() as f32)
            .collect();
        let y = f(&x);
        // A Hann window over the settled half, and one bin.
        let y = &y[y.len() / 2..];
        let (mut re, mut im, mut norm) = (0.0, 0.0, 0.0);
        for (i, v) in y.iter().enumerate() {
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / y.len() as f64).cos();
            let p = std::f64::consts::TAU * probe * i as f64;
            re += w * *v as f64 * p.cos();
            im += w * *v as f64 * p.sin();
            norm += w * 0.5;
        }
        20.0 * ((re * re + im * im).sqrt() / norm).max(1e-12).log10()
    }

    #[test]
    fn oversampling_is_flat_where_it_should_be_and_silent_where_not() {
        let up = |x: &[f32]| {
            let mut o = Oversample2::new();
            x.iter().flat_map(|s| o.up(*s)).collect::<Vec<_>>()
        };
        let down = |x: &[f32]| {
            let mut o = Oversample2::new();
            x.chunks_exact(2).map(|c| o.down([c[0], c[1]])).collect()
        };
        for hz in [0.01, 0.1, 0.3, 0.44] {
            let pass = response(hz, up, hz / 2.0);
            assert!(pass.abs() < 0.01, "up at {hz}: {pass} dB");
            let image = response(hz, up, 0.5 - hz / 2.0);
            assert!(image < -90.0, "up at {hz}: image {image} dB");
            let pass = response(hz / 2.0, down, hz);
            assert!(pass.abs() < 0.01, "down at {hz}: {pass} dB");
            let alias = response(0.5 - hz / 2.0, down, hz);
            assert!(alias < -90.0, "down at {hz}: alias {alias} dB");
        }
    }

    #[test]
    fn a_delay_line_reads_what_was_written_that_long_ago() {
        let mut line = DelayLine::new(100);
        for i in 0..1000 {
            line.write((i as f32 * 0.05).sin());
        }
        for delay in [1.0_f32, 1.5, 7.25, 99.9] {
            let want = ((999.0 - delay) * 0.05).sin();
            assert!((line.cubic(delay) - want).abs() < 1e-5, "{delay}");
            assert!((line.linear(delay) - want).abs() < 1e-3, "{delay}");
        }
        // Out of range is held in range, whatever comes.
        for delay in [-5.0, 1e9, f32::NAN] {
            assert!(line.cubic(delay).is_finite() && line.linear(delay).is_finite());
        }
    }

    fn source(buffer: &[f32], amount: f32, mod_type: ModulationType) -> ModulationSource<'_> {
        ModulationSource {
            buffer,
            amount,
            mod_type,
            transformation: ModulationTransformation::None,
        }
    }

    #[test]
    fn a_lane_glides_to_its_setting_and_takes_modulation() {
        let ctx = Context {
            sample_rate: RATE,
            block_size: 128,
            seed: 1,
        };
        // Depth, 0..1, modulated by ParamMod1.
        let mut lane = Lane::of(&RingMod::SPEC, 2, &ctx);
        let none = Inputs::new();
        lane.set(0.25);
        assert_eq!(
            lane.fill(&none, 128)[0],
            0.25,
            "a first setting is there at once"
        );
        assert_eq!(lane.constant(), Some(0.25));
        lane.set(0.75);
        let mut last = 0.25;
        for _ in 0..40 {
            for v in lane.fill(&none, 128) {
                assert!(*v >= last && *v - last < 0.01, "smooth: {last} to {v}");
                last = *v;
            }
        }
        assert_eq!(lane.constant(), Some(0.75));
        let half = [0.5; 128];
        let sources = [
            source(&half, 0.2, ModulationType::Additive),
            source(&half, 1.0, ModulationType::VCA),
        ];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::ParamMod1, &sources);
        assert!((lane.fill(&inputs, 128)[5] - 0.425).abs() < 1e-6);
        assert_eq!(lane.constant(), None);
        // A NaN from a source does not get through.
        let bad = [f32::NAN; 128];
        let sources = [source(&bad, 1.0, ModulationType::Additive)];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::ParamMod1, &sources);
        assert!(lane.fill(&inputs, 128).iter().all(|v| v.is_finite()));
    }

    #[test]
    fn the_gate_finds_every_edge() {
        let mut level = [0.0; 64];
        level[10..20].fill(1.0);
        level[40..].fill(0.8);
        let sources = [source(&level, 1.0, ModulationType::Additive)];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::GlobalGate, &sources);
        let mut gate = Gate::default();
        let mut edges = Vec::new();
        let mut at = 0;
        while let Some((i, edge)) = gate.next(&inputs, PortId::GlobalGate, at, 64) {
            edges.push((i, edge));
            at = i + 1;
        }
        assert_eq!(edges, [(10, Edge::On), (20, Edge::Off), (40, Edge::On)]);
        assert!(gate.is_on());
    }

    #[test]
    fn velocity_is_full_when_the_host_sends_none() {
        assert_eq!(velocity(&Inputs::new(), 3), 1.0);
        let mut level = [0.0; 8];
        level[4..].fill(0.4);
        let sources = [source(&level, 1.0, ModulationType::Additive)];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::GlobalVelocity, &sources);
        assert_eq!(velocity(&inputs, 0), 1.0);
        assert_eq!(velocity(&inputs, 4), 0.4);
    }

    #[test]
    fn a_table_is_shared_while_someone_keeps_it() {
        static TABLES: Shared<u32, Vec<f32>> = Shared::new();
        let a = TABLES.get(1, || vec![1.0]);
        let b = TABLES.get(1, || unreachable!("it is there"));
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(*TABLES.get(2, || vec![2.0]), [2.0]);
        drop((a, b));
        assert_eq!(*TABLES.get(1, || vec![3.0]), [3.0], "built again");
    }

    #[test]
    fn the_generator_is_white_and_centred() {
        let mut rng = Rng::new(7);
        let x: Vec<f64> = (0..200_000).map(|_| rng.bipolar() as f64).collect();
        let mean = x.iter().sum::<f64>() / x.len() as f64;
        let power = x.iter().map(|v| v * v).sum::<f64>() / x.len() as f64;
        let lag = x.windows(2).map(|w| w[0] * w[1]).sum::<f64>() / x.len() as f64;
        assert!(mean.abs() < 0.005 && (power - 1.0 / 3.0).abs() < 0.005 && lag.abs() < 0.005);
        assert!((0..10_000).all(|_| (0.0..1.0).contains(&rng.unit())));
    }
}
