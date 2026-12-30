//! Parts of the effects that run in chunks: delay lines read between samples, and
//! numbers that go from chunk to chunk in a line. Nothing here allocates after it
//! is built.
//!
//! An effect that takes its settings and its slow waves once a chunk, on a grid of
//! its own, sounds the same whatever the host's block size.

use std::sync::Arc;

use super::kit::Shared;

/// The frames of a chunk.
pub const CHUNK: usize = 64;
/// The longest run a [`Ring`] gives in one go: two chunks (for reading at twice
/// the speed), or a chunk and what an interpolation or a short filter needs.
pub const GUARD: usize = 2 * CHUNK;

/// 0, 1, 2 ...
pub const COUNT: [f32; CHUNK] = {
    let mut count = [0.0; CHUNK];
    let mut i = 0;
    while i < CHUNK {
        count[i] = i as f32;
        i += 1;
    }
    count
};

/// Below this nothing is heard.
pub const SILENCE: f32 = 1e-6;
/// Added where a filter feeds back, far below anything heard: what dies away
/// comes to rest there and not among the denormal numbers.
pub const TRACE: f32 = 1e-18;
/// More than any mix: what is beyond is an accident.
pub const LOUDEST: f32 = 16.0;

/// Makes the input of an effect safe to keep: a NaN is no sound, and what is over
/// `loudest` is held. Everything else stays as it is, bit for bit. The
/// result is whether there is anything to hear.
#[inline(always)]
pub fn clean(left: &mut [f32], right: &mut [f32], loudest: f32) -> bool {
    for x in [&mut *left, &mut *right] {
        for x in x.iter_mut() {
            let v = if x.is_nan() { 0.0 } else { *x };
            *x = v.max(-loudest).min(loudest);
        }
    }
    audible(left) | audible(right)
}

/// Whether there is anything to hear. (A flag, not the peak: a loop that looks
/// for the largest of floats does not become vectors.)
#[inline(always)]
pub fn audible(x: &[f32]) -> bool {
    let mut loud = 0u32;
    for x in x {
        loud |= (x.abs() > SILENCE) as u32;
    }
    loud != 0
}

/// The part of a cycle in `x`, 0 to 1.
pub fn frac(x: f32) -> f32 {
    x - x.floor()
}

/// A number that goes from chunk to chunk in a line, on its way to a setting.
#[derive(Clone, Copy, Default)]
pub struct Ramp {
    pub target: f32,
    pub from: f32,
    pub to: f32,
}

impl Ramp {
    pub fn advance(&mut self, coef: f32) {
        self.from = self.to;
        self.to += coef * (self.target - self.to);
        if (self.target - self.to).abs() < 1e-5 {
            self.to = self.target;
        }
    }

    pub fn snap(&mut self) {
        self.from = self.target;
        self.to = self.target;
    }

    /// The value at frame `at` of the chunk, and the step from frame to frame.
    #[inline(always)]
    pub fn at(&self, at: usize) -> (f32, f32) {
        let step = (self.to - self.from) * (1.0 / CHUNK as f32);
        (self.from + step * at as f32, step)
    }
}

/// Samples written and read in runs; the first few are kept again behind the
/// end, so that a run is one slice wherever it starts.
pub struct Ring {
    buffer: Vec<f32>,
    size: usize,
    /// Where the next run is written.
    at: usize,
}

impl Ring {
    /// For delays up to `longest` samples.
    pub fn new(longest: usize) -> Ring {
        let size = longest + 2 * GUARD;
        Ring {
            buffer: vec![0.0; size + GUARD],
            size,
            at: 0,
        }
    }

    /// Writes a run at the position; `advance` moves on.
    #[inline(always)]
    pub fn put(&mut self, x: &[f32]) {
        let first = x.len().min(self.size - self.at);
        self.buffer[self.at..self.at + first].copy_from_slice(&x[..first]);
        self.buffer[..x.len() - first].copy_from_slice(&x[first..]);
        if self.at < GUARD {
            let end = (self.at + x.len()).min(GUARD);
            self.buffer.copy_within(self.at..end, self.size + self.at);
        } else if first < x.len() {
            self.buffer.copy_within(0..x.len() - first, self.size);
        }
    }

    #[inline(always)]
    pub fn advance(&mut self, n: usize) {
        self.at += n;
        if self.at >= self.size {
            self.at -= self.size;
        }
    }

    /// `n` samples (at most `GUARD`), the first `delay` before the position.
    #[inline(always)]
    pub fn run(&self, delay: usize, n: usize) -> &[f32] {
        let at = if self.at >= delay {
            self.at - delay
        } else {
            self.at + self.size - delay
        };
        &self.buffer[at..at + n]
    }

    /// A run read `delay` samples back and `slope` samples more with every
    /// sample, through a cubic (Catmull-Rom: its gain between samples is at most
    /// 1 at every frequency, so it cannot make a loop grow). The delay is at
    /// least a chunk all the way: the run it reads was there before this one.
    #[inline(always)]
    pub fn glide(&self, delay: f32, slope: f32, out: &mut [f32]) {
        let n = out.len().min(CHUNK);
        let whole = delay as i32;
        if slope == 0.0 && whole as f32 == delay {
            out[..n].copy_from_slice(self.run(whole as usize, n));
            return;
        }
        let mut i = 0;
        while i < n {
            let whole = (delay + slope * i as f32) as i32;
            // The run over which the whole part stays the same.
            let mut end = n;
            if slope != 0.0 {
                let edge = if slope > 0.0 { whole + 1 } else { whole } as f32;
                end = ((edge - delay) / slope) as usize + 1;
                end = end.max(i + 1).min(n);
            }
            let m = end - i;
            let x = self.run(whole as usize + 2 - i, m + 3);
            let (x3, x2, x1, x0) = (&x[..m], &x[1..m + 1], &x[2..m + 2], &x[3..m + 3]);
            let from = delay - whole as f32;
            let (out, count) = (&mut out[i..end], &COUNT[i..end]);
            for j in 0..m {
                let t = from + slope * count[j];
                let rise = x2[j] - x1[j];
                let c1 = 0.5 * (x2[j] - x0[j]);
                let c3 = c1 + 0.5 * (x3[j] - x1[j]) - 2.0 * rise;
                let c2 = rise - c1 - c3;
                out[j] = ((c3 * t + c2) * t + c1) * t + x1[j];
            }
            i = end;
        }
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
    }
}

pub fn sinc(x: f64) -> f64 {
    let x = std::f64::consts::PI * x;
    if x.abs() < 1e-9 {
        1.0
    } else {
        x.sin() / x
    }
}

/// The Kaiser window at `x`, -1 to 1.
pub fn kaiser(x: f64, beta: f64) -> f64 {
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..30 {
            term *= (0.5 * x / k as f64).powi(2);
            sum += term;
        }
        sum
    };
    bessel(beta * (1.0 - x * x).max(0.0).sqrt()) / bessel(beta)
}

/// The samples a [`SincLine`] reads for one between them, half on either side.
const SINC_TAPS: usize = 16;
const SINC_STEPS: usize = 128;
type SincTable = Vec<[f32; SINC_TAPS]>;
static SINC: Shared<(), SincTable> = Shared::new();

/// The weights for every place between two samples, a row a place.
fn sinc_table() -> SincTable {
    let half = SINC_TAPS as f64 / 2.0;
    let row = |step: usize| {
        let place = step as f64 / SINC_STEPS as f64;
        let row: [f64; SINC_TAPS] = std::array::from_fn(|k| {
            let x = k as f64 - half + place;
            sinc(x) * kaiser(x / half, 6.0)
        });
        let sum: f64 = row.iter().sum();
        row.map(|weight| (weight / sum) as f32)
    };
    (0..=SINC_STEPS).map(row).collect()
}

/// A delay line for loops shorter than a chunk: written and read a sample at a
/// time, through a windowed sinc that is flat to 16 kHz however often the sound
/// comes round.
pub struct SincLine {
    buffer: Vec<f32>,
    size: usize,
    /// Where the last sample is.
    at: usize,
    table: Arc<SincTable>,
}

impl SincLine {
    /// The shortest delay it can read, in samples.
    pub const NEAREST: f32 = (SINC_TAPS / 2) as f32;

    /// Room for delays up to `longest` samples.
    pub fn new(longest: usize) -> SincLine {
        let size = longest + 2 * SINC_TAPS;
        SincLine {
            // The first few samples are there again behind the end, so that the
            // ones a read takes are always in a row.
            buffer: vec![0.0; size + SINC_TAPS],
            size,
            at: 0,
            table: SINC.get((), sinc_table),
        }
    }

    /// The longest delay it can read.
    pub fn longest(&self) -> f32 {
        (self.size - 2 * SINC_TAPS) as f32
    }

    #[inline(always)]
    pub fn write(&mut self, x: f32) {
        self.at += 1;
        if self.at >= self.size {
            self.at = 0;
        }
        self.buffer[self.at] = x;
        if self.at < SINC_TAPS {
            self.buffer[self.size + self.at] = x;
        }
    }

    /// Writes a run of samples.
    #[inline(always)]
    pub fn record(&mut self, x: &[f32]) {
        for x in x {
            self.write(*x);
        }
    }

    /// The place `delay` samples before the last.
    #[inline(always)]
    fn behind(&self, delay: usize) -> usize {
        if self.at >= delay {
            self.at - delay
        } else {
            self.at + self.size - delay
        }
    }

    /// The sample written `delay` whole samples before the last, as it was.
    #[inline(always)]
    pub fn tap(&self, delay: usize) -> f32 {
        self.buffer[self.behind(delay.min(self.size - 1))]
    }

    /// What was written `delay` samples before the last.
    #[inline(always)]
    pub fn read(&self, delay: f32) -> f32 {
        // `max` first: a NaN is the nearest.
        let delay = delay.max(Self::NEAREST).min(self.longest());
        let whole = delay as usize;
        let place = (delay - whole as f32) * SINC_STEPS as f32;
        let step = place as usize;
        let part = place - step as f32;
        let first = self.behind(whole + SINC_TAPS / 2);
        let x: &[f32; SINC_TAPS] = match self.buffer[first..].first_chunk() {
            Some(x) => x,
            None => return 0.0,
        };
        let step = step.min(SINC_STEPS - 1);
        let (a, b) = (&self.table[step], &self.table[step + 1]);
        let mut y = [0.0f32; SINC_TAPS];
        for k in 0..SINC_TAPS {
            y[k] = x[k] * (a[k] + part * (b[k] - a[k]));
        }
        // Added up in halves, as vectors like it.
        let mut half = [0.0f32; SINC_TAPS / 2];
        for k in 0..SINC_TAPS / 2 {
            half[k] = y[k] + y[k + SINC_TAPS / 2];
        }
        let mut quarter = [0.0f32; SINC_TAPS / 4];
        for k in 0..SINC_TAPS / 4 {
            quarter[k] = half[k] + half[k + SINC_TAPS / 4];
        }
        (quarter[0] + quarter[2]) + (quarter[1] + quarter[3])
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
    }
}

/// What the tests of the effects measure with.
#[cfg(test)]
pub mod measure {
    use rustfft::{num_complex::Complex, FftPlanner};

    use super::super::{Context, EffectModule};

    pub type Stereo = [Vec<f32>; 2];

    pub fn set<T: EffectModule>(effect: &mut T, key: &str, value: f32) {
        let index = T::SPEC.params.iter().position(|p| p.key == key);
        effect.set_param(index.expect("a parameter"), value);
    }

    pub fn build<T: EffectModule>(rate: f32, settings: &[(&str, f32)]) -> T {
        let mut effect = T::new(&Context::new(rate, 128));
        for (key, value) in settings {
            set(&mut effect, key, *value);
        }
        effect
    }

    /// Runs a sound through an effect that is already playing.
    pub fn run<T: EffectModule>(effect: &mut T, input: &Stereo) -> Stereo {
        let mut out = input.clone();
        let [left, right] = &mut out;
        for (l, r) in left.chunks_mut(128).zip(right.chunks_mut(128)) {
            effect.render(l, r);
        }
        out
    }

    pub fn play<T: EffectModule>(rate: f32, settings: &[(&str, f32)], input: &Stereo) -> Stereo {
        run(&mut build::<T>(rate, settings), input)
    }

    /// Whether an effect that is reset in the middle of a chunk and of a change
    /// from one set of settings to another is as good as new.
    pub fn resets<T: EffectModule>(before: &[(&str, f32)], after: &[(&str, f32)]) {
        let rate = 48_000.0;
        let x = [noise(24_000, 1, 0.5), noise(24_000, 2, 0.5)];
        let mut used = build::<T>(rate, before);
        run(&mut used, &x);
        for (key, value) in after {
            set(&mut used, key, *value);
        }
        run(&mut used, &[x[0][..333].to_vec(), x[1][..333].to_vec()]);
        used.reset();
        let mut settings = before.to_vec();
        settings.extend(after);
        let new = play::<T>(rate, &settings, &x);
        assert!(run(&mut used, &x) == new, "{before:?}, then {after:?}");
    }

    pub fn both(x: Vec<f32>) -> Stereo {
        [x.clone(), x]
    }

    pub fn silent(frames: usize) -> Vec<f32> {
        vec![0.0; frames]
    }

    pub fn click(rate: f32, seconds: f32) -> Vec<f32> {
        let mut x = silent((rate * seconds) as usize);
        x[0] = 1.0;
        x
    }

    pub fn sine(rate: f32, hz: f64, seconds: f32, level: f64) -> Vec<f32> {
        let turn = std::f64::consts::TAU * hz / rate as f64;
        let frames = 0..(rate * seconds) as usize;
        frames
            .map(|i| (level * (turn * i as f64).sin()) as f32)
            .collect()
    }

    /// A tone of a hundredth of a second or so that starts and ends at nothing,
    /// in silence.
    pub fn blip(rate: f32, hz: f64, length: f32, seconds: f32) -> Vec<f32> {
        let mut x = silent((rate * seconds) as usize);
        let tone = sine(rate, hz, length, 0.5);
        let n = tone.len() as f64;
        for (i, (x, tone)) in x.iter_mut().zip(tone).enumerate() {
            let window = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
            *x = tone * window as f32;
        }
        x
    }

    /// White noise, of a level of about 0.3 for `peak` 0.5.
    pub fn noise(frames: usize, seed: u64, peak: f32) -> Vec<f32> {
        let mut rng = super::super::kit::Rng::new(seed);
        (0..frames).map(|_| peak * rng.bipolar()).collect()
    }

    pub fn power(x: &[f32]) -> f64 {
        x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64
    }

    pub fn db(ratio: f64) -> f64 {
        10.0 * (ratio + 1e-30).log10()
    }

    pub fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |peak, x| peak.max(x.abs()))
    }

    fn transform(x: &[f32], window: impl Fn(f64) -> f64, size: usize) -> Vec<Complex<f64>> {
        let n = x.len() as f64;
        let mut bins: Vec<Complex<f64>> = (x.iter().enumerate())
            .map(|(i, x)| Complex::new(*x as f64 * window(i as f64 / n), 0.0))
            .collect();
        bins.resize(size, Complex::new(0.0, 0.0));
        FftPlanner::new().plan_fft_forward(size).process(&mut bins);
        bins
    }

    /// The power spectrum of a sound, and the width of a bin in hertz.
    pub fn spectrum(x: &[f32], rate: f32) -> (Vec<f64>, f64) {
        let size = x.len().next_power_of_two();
        // Blackman-Harris: what is 90 dB below a tone can be seen beside it.
        let window = |t: f64| {
            let c = |k: f64| (std::f64::consts::TAU * k * t).cos();
            0.358_75 - 0.488_29 * c(1.0) + 0.141_28 * c(2.0) - 0.011_68 * c(3.0)
        };
        let bins = transform(x, window, size);
        let bins = bins[..size / 2].iter().map(|c| c.norm_sqr()).collect();
        (bins, rate as f64 / size as f64)
    }

    /// The response to a click, as it is, and the width of a bin.
    pub fn response(x: &[f32], rate: f32) -> (Vec<f64>, f64) {
        let size = 2 * x.len().next_power_of_two();
        let bins = transform(x, |_| 1.0, size);
        let bins = bins[..size / 2].iter().map(|c| c.norm_sqr()).collect();
        (bins, rate as f64 / size as f64)
    }

    /// The power between two frequencies.
    pub fn between((bins, width): &(Vec<f64>, f64), low: f64, high: f64) -> f64 {
        let at = |hz: f64| ((hz / width).round() as usize).min(bins.len());
        bins[at(low)..at(high)].iter().sum()
    }

    /// The strongest frequency between two.
    pub fn tone(x: &[f32], rate: f32, low: f64, high: f64) -> f64 {
        let mut padded = x.to_vec();
        padded.resize(x.len().next_power_of_two(), 0.0);
        let size = 4 * padded.len();
        let hann = |t: f64| 0.5 - 0.5 * (std::f64::consts::TAU * t).cos();
        let bins = transform(x, hann, size);
        let width = rate as f64 / size as f64;
        let at = |hz: f64| (hz / width) as usize;
        let k = (at(low).max(1)..at(high))
            .max_by(|a, b| bins[*a].norm_sqr().total_cmp(&bins[*b].norm_sqr()))
            .expect("a range");
        let [a, b, c] = [k - 1, k, k + 1].map(|k| bins[k].norm_sqr().max(1e-300).ln());
        (k as f64 + 0.5 * (a - c) / (a - 2.0 * b + c)) * width
    }

    pub fn cents(hz: f64, of: f64) -> f64 {
        1200.0 * (hz / of).log2()
    }

    /// Only what is between two frequencies.
    pub fn band(x: &[f32], rate: f32, low: f64, high: f64) -> Vec<f32> {
        let size = 2 * x.len().next_power_of_two();
        let mut bins = transform(x, |_| 1.0, size);
        for (k, bin) in bins.iter_mut().enumerate() {
            let hz = k.min(size - k) as f64 * rate as f64 / size as f64;
            // Edges a sixth of an octave wide, so that they do not ring for long.
            let edge = |octaves: f64| {
                let t = (6.0 * octaves + 0.5).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            };
            *bin *= edge((hz.max(1e-3) / low).log2()) * edge((high / hz.max(1e-3)).log2());
        }
        FftPlanner::new().plan_fft_inverse(size).process(&mut bins);
        let scale = 1.0 / size as f64;
        bins[..x.len()]
            .iter()
            .map(|c| (c.re * scale) as f32)
            .collect()
    }

    /// The seconds a tail takes for 60 dB, from the slope between two levels
    /// below its start.
    pub fn decay(x: &[f32], rate: f32, from: f64, to: f64) -> f64 {
        let mut left: Vec<f64> = x.iter().map(|x| (*x as f64).powi(2)).collect();
        for i in (0..left.len() - 1).rev() {
            left[i] += left[i + 1];
        }
        let whole = left[0];
        let at = |level: f64| left.iter().position(|e| db(e / whole) < level);
        let (a, b) = (at(from).expect("a tail"), at(to).expect("a tail"));
        // A straight line through all of it.
        let n = (b - a) as f64;
        let (mut sy, mut sxy) = (0.0, 0.0);
        for (i, e) in left[a..b].iter().enumerate() {
            let y = db(e / whole);
            sy += y;
            sxy += y * i as f64;
        }
        let slope = (12.0 * sxy - 6.0 * (n - 1.0) * sy) / (n * (n * n - 1.0));
        -60.0 / (slope * rate as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::measure::*;
    use super::*;

    /// A ring gives back what was written, whatever the runs, all the way round.
    #[test]
    fn a_ring_remembers_across_its_seam() {
        let mut ring = Ring::new(100);
        let mut rng = super::super::kit::Rng::new(1);
        let mut written: Vec<f32> = Vec::new();
        for _ in 0..200 {
            let n = 1 + (rng.unit() * CHUNK as f32) as usize % CHUNK;
            let x: Vec<f32> = (0..n).map(|i| (written.len() + i) as f32).collect();
            ring.put(&x);
            written.extend(&x);
            let now = written.len() - n;
            for delay in [0, 1, 63, 100] {
                if delay <= now {
                    assert_eq!(ring.run(delay, n), &written[now - delay..][..n]);
                }
            }
            if now > 110 {
                // The numbers rise by one: any delay between is a straight line.
                let mut out = [0.0; CHUNK];
                ring.glide(70.25, 0.013, &mut out[..n]);
                for (i, y) in out[..n].iter().enumerate() {
                    let want = (now + i) as f32 - 70.25 - 0.013 * i as f32;
                    assert!((y - want).abs() < 0.01, "{y} for {want}");
                }
            }
            ring.advance(n);
        }
    }

    #[test]
    fn a_line_reads_between_samples_flat_to_16_khz() {
        let rate = 48_000.0;
        for hz in [100.0, 5000.0, 12_000.0, 16_000.0] {
            let x = sine(rate, hz, 0.1, 1.0);
            let mut line = SincLine::new(500);
            for (part, steps) in [(0.0, "whole"), (0.5, "half"), (0.317, "some")] {
                let delay = 100.0 + part;
                let mut error = 0.0f64;
                for (i, x) in x.iter().enumerate() {
                    line.write(*x);
                    if i > 1000 {
                        let turn = std::f64::consts::TAU * hz / rate as f64;
                        let want = (turn * (i as f64 - delay as f64)).sin();
                        error = error.max((line.read(delay) as f64 - want).abs());
                    }
                }
                assert!(error < 0.004, "{hz} Hz, {steps}: {error}");
                line.clear();
            }
        }
    }

    #[test]
    fn what_comes_in_is_made_safe_and_the_rest_is_untouched() {
        let mut left = [f32::NAN, 0.3, f32::INFINITY, -1.5];
        let mut right = [f32::NEG_INFINITY, 1e-30, 0.0, -0.0];
        assert!(clean(&mut left, &mut right, LOUDEST));
        assert!(!clean(&mut [1e-7, 0.0], &mut [-1e-7, f32::NAN], LOUDEST));
        assert_eq!(left, [0.0, 0.3, LOUDEST, -1.5]);
        assert_eq!(right, [-LOUDEST, 1e-30, 0.0, 0.0]);
    }
}
