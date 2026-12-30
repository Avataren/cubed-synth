//! The parts modules share. Nothing here allocates after it is built.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use cubed_simd::fast;

mod inputs;
mod maths;
pub use inputs::*;
pub use maths::*;

/// A sample as a processor takes it: what is no number, or louder than any sound, is
/// nothing. (Held at a limit instead it would be a bang.)
#[inline(always)]
pub fn sound(x: f32) -> f32 {
    sound_under(x, GARBAGE)
}

/// What is louder than this is no sound.
pub const GARBAGE: f32 = 100.0;

/// How much louder a sound may be in a chain than anywhere else, as a factor: the input of a
/// chain lifts by up to 36 dB, and its end takes it back. See
/// [`EffectModule::lift`](super::EffectModule::lift).
pub const LIFT: f32 = 64.0;

/// As [`sound`], with a limit of one's own.
#[inline(always)]
pub fn sound_under(x: f32, most: f32) -> f32 {
    if x.abs() < most {
        x
    } else {
        0.0
    }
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

    /// Where it is on its way.
    pub fn value(&self) -> f32 {
        self.value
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
        let delay = fast::min(fast::max(delay, 0.0), self.max_delay());
        let i = delay as usize;
        let f = delay - i as f32;
        let (a, b) = (self.tap(i), self.tap(i + 1));
        a + f * (b - a)
    }

    /// A cubic (Hermite) through four samples. `delay` is at least 1.
    #[inline(always)]
    pub fn cubic(&self, delay: f32) -> f32 {
        let delay = fast::min(fast::max(delay, 1.0), self.max_delay());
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
