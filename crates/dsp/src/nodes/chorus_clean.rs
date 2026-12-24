//! The clean chorus: one moving echo a side whose highs stay, mixed with the sound
//! itself, not with a filtered copy of it.
//!
//! The delay line is written at twice the sample rate (the samples in between come
//! from a 24-tap half-sample interpolator) and read at the sample rate through a
//! fifth-order Lagrange polynomial. Reading a moving point of an oversampled line
//! with a short polynomial is flat to 18 kHz and leaves its errors 60 to 100 dB
//! down, for a fraction of what oversampling the whole effect costs.

use super::effect_kit::{held, Ramp};
use crate::modules::kit::{one_pole, sin_cycle, time_coef};

/// Taps of the half-sample interpolator.
const TAPS: usize = 24;
/// An echo of this many samples is in the line's newest sample but one: what the
/// interpolator needs from the future.
const LATENCY: usize = TAPS / 2;
/// The most samples handled in one go, and how often the LFO is worked out; the
/// delay moves in straight lines between.
const STEP: usize = 16;
/// The line's end is repeated after it, so a read never wraps.
const GUARD: usize = 8;
/// The shortest echo, in samples: the interpolator's reach and the polynomial's.
const SHORTEST: f32 = LATENCY as f32 + 2.0;
/// How long the delay and the depth take to follow their settings (63 %). They bend
/// the pitch on their way, so slowly.
const GLIDE_SECONDS: f32 = 0.08;
/// The feedback leaves out what is below this, or an offset would pile up.
const LOW_CUT_HZ: f32 = 10.0;

/// The interpolator: a sinc in a Kaiser window (beta 6.5), for the point half way
/// between the two samples in its middle.
fn half_sample() -> [f32; TAPS] {
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..30 {
            term *= (x / 2.0 / k as f64).powi(2);
            sum += term;
        }
        sum
    };
    let half = TAPS as f64 / 2.0;
    let raw: [f64; TAPS] = std::array::from_fn(|k| {
        let x = k as f64 - half + 0.5;
        let window = bessel(6.5 * (1.0 - (x / half).powi(2)).sqrt()) / bessel(6.5);
        window * (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
    });
    let sum: f64 = raw.iter().sum();
    raw.map(|h| (h / sum) as f32)
}

/// One side: the line and what goes round in it.
struct Side {
    line: Vec<f32>,
    /// The last inputs, then the run's.
    recent: [f32; TAPS - 1 + STEP],
    /// The echo's length now, in samples, and how much it grows with each.
    delay: f32,
    slope: f32,
    /// The feedback's low-pass, and its offset.
    low: f32,
    offset: f32,
}

impl Side {
    fn new(len: usize) -> Side {
        Side {
            line: vec![0.0; len + GUARD],
            recent: [0.0; TAPS - 1 + STEP],
            delay: 0.0,
            slope: 0.0,
            low: 0.0,
            offset: 0.0,
        }
    }

    /// The echo at each sample of a run that starts where the line's `write` is.
    #[inline(always)]
    fn read(&mut self, write: usize, echo: &mut [f32]) {
        let len = self.line.len() - GUARD;
        // First the points, then the polynomial for all samples at once.
        let mut points = [[0.0f32; STEP]; 6];
        let mut parts = [0.0f32; STEP];
        for i in 0..echo.len() {
            let back = 2.0 * (self.delay + self.slope * i as f32 - LATENCY as f32);
            let whole = back as i32 as usize;
            parts[i] = back - whole as i32 as f32;
            // `write` is the place of the sample `LATENCY` ago; three points on the
            // far side of the wanted one, two on this side.
            let mut at = write + 2 * i + len - whole - 3;
            if at >= len {
                at -= len;
            }
            let six: &[f32; 6] = self.line[at..at + 6].try_into().expect("six");
            for (row, y) in points.iter_mut().zip(six) {
                row[i] = *y;
            }
        }
        let [y3, y2, y1, y0, z1, z2] = &points;
        let mut out = [0.0f32; STEP];
        for i in 0..STEP {
            let (y3, y2, y1, y0, z1, z2) = (y3[i], y2[i], y1[i], y0[i], z1[i], z2[i]);
            let t = parts[i];
            let c1 = 0.05 * z2 - 0.5 * z1 - (1.0 / 3.0) * y0 + y1 - 0.25 * y2 + (1.0 / 30.0) * y3;
            let c2 = (2.0 / 3.0) * (z1 + y1) - 1.25 * y0 - (1.0 / 24.0) * (z2 + y2);
            let c3 = (5.0 / 12.0) * y0 - (7.0 / 12.0) * y1 + (7.0 / 24.0) * y2
                - (1.0 / 24.0) * (z2 + z1 + y3);
            let c4 = 0.25 * y0 - (1.0 / 6.0) * (z1 + y1) + (1.0 / 24.0) * (z2 + y2);
            let c5 =
                (1.0 / 120.0) * (y3 - z2) + (1.0 / 24.0) * (z1 - y2) + (1.0 / 12.0) * (y1 - y0);
            out[i] = ((((c5 * t + c4) * t + c3) * t + c2) * t + c1) * t + y0;
        }
        echo.copy_from_slice(&out[..echo.len()]);
        self.delay += self.slope * echo.len() as f32;
    }

    /// Puts a run's input, which is in `recent`, into the line at `write`.
    #[inline(always)]
    fn write(&mut self, write: usize, n: usize, taps: &[f32; TAPS]) {
        let len = self.line.len() - GUARD;
        // The taps are the same from both ends, so each meets two samples.
        let x: [&[f32; STEP]; TAPS] =
            std::array::from_fn(|k| self.recent[k..k + STEP].try_into().expect("a step"));
        let mut half = [0.0f32; STEP];
        for i in 0..STEP {
            let pair = |k: usize| (x[k][i] + x[TAPS - 1 - k][i]) * taps[k];
            let four = |k: usize| (pair(k) + pair(k + 1)) + (pair(k + 2) + pair(k + 3));
            half[i] = four(0) + four(4) + four(8);
        }
        let mut pairs = [0.0f32; 2 * STEP];
        for i in 0..STEP {
            pairs[2 * i] = x[TAPS / 2 - 1][i];
            pairs[2 * i + 1] = half[i];
        }
        self.recent.copy_within(n..n + TAPS - 1, 0);
        let first = (2 * n).min(len - write);
        self.line[write..write + first].copy_from_slice(&pairs[..first]);
        self.line[..2 * n - first].copy_from_slice(&pairs[first..2 * n]);
        if write < GUARD || first < 2 * n {
            self.line.copy_within(..GUARD, len);
        }
    }
}

/// Where the clean chorus is to go.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Settings {
    /// Samples, the depth being the sweep to each side.
    pub delay: f32,
    pub depth: f32,
    pub rate_hz: f32,
    pub feedback: f32,
    pub cutoff_hz: f32,
    /// The right side's LFO against the left's, in cycles.
    pub spread: f32,
}

pub(crate) struct Clean {
    sample_rate: f32,
    taps: [f32; TAPS],
    sides: [Side; 2],
    write: usize,
    phase: f32,
    /// Samples until the LFO is looked at again.
    left: usize,
    to: Settings,
    now: Settings,
    glide: f32,
    /// The feedback low-pass's coefficient.
    open: f32,
    feedback: Ramp,
    offset_coef: f32,
    longest: f32,
    /// It has sounded since it was reset.
    running: bool,
}

impl Clean {
    pub fn new(sample_rate: f32, longest_ms: f32, to: Settings) -> Clean {
        let longest = longest_ms * 0.001 * sample_rate;
        // Twice the samples, and what is read and written around them.
        let len = 2 * (longest.ceil() as usize + STEP) + GUARD;
        Clean {
            sample_rate,
            taps: half_sample(),
            sides: [Side::new(len), Side::new(len)],
            write: 0,
            phase: 0.0,
            left: 0,
            to,
            now: to,
            glide: time_coef(GLIDE_SECONDS, sample_rate / STEP as f32),
            open: one_pole(to.cutoff_hz, sample_rate),
            feedback: Ramp::new(to.feedback),
            offset_coef: one_pole(LOW_CUT_HZ, sample_rate),
            longest,
            running: false,
        }
    }

    /// New settings: the sound glides there.
    pub fn set(&mut self, to: Settings, frames: u32) {
        if to.cutoff_hz != self.to.cutoff_hz {
            self.open = one_pole(to.cutoff_hz, self.sample_rate);
        }
        self.to = to;
        self.feedback.set(to.feedback, frames);
        if !self.running {
            self.now = to;
            self.feedback.snap();
        }
    }

    pub fn reset(&mut self) {
        if self.running {
            for side in &mut self.sides {
                side.line.fill(0.0);
                side.recent.fill(0.0);
                (side.low, side.offset) = (0.0, 0.0);
            }
        }
        self.running = false;
        self.phase = 0.0;
        self.left = 0;
        self.now = self.to;
        self.feedback.snap();
    }

    /// Time that passes in silence.
    pub fn skip(&mut self, samples: usize) {
        let mut left = samples;
        while left > 0 {
            self.start_step();
            let run = left.min(self.left);
            for side in &mut self.sides {
                side.delay += side.slope * run as f32;
            }
            let len = self.sides[0].line.len() - GUARD;
            self.write = (self.write + 2 * run) % len;
            self.left -= run;
            left -= run;
        }
    }

    /// Looks at the LFO if it is time to.
    #[inline(always)]
    fn start_step(&mut self) {
        if self.left == 0 {
            self.advance();
            let delays = self.delays();
            for (side, delay) in self.sides.iter_mut().zip(delays) {
                side.slope = (delay - side.delay) / STEP as f32;
            }
            self.left = STEP;
        }
    }

    /// The next step's settings and phase.
    fn advance(&mut self) {
        let (now, to) = (&mut self.now, &self.to);
        now.delay += (to.delay - now.delay) * self.glide;
        now.depth += (to.depth - now.depth) * self.glide;
        now.spread += (to.spread - now.spread) * self.glide;
        let phase = self.phase + to.rate_hz * STEP as f32 / self.sample_rate;
        self.phase = phase - phase.floor();
    }

    /// How long the echoes are now.
    fn delays(&self) -> [f32; 2] {
        let base = self.now.delay.max(SHORTEST + self.now.depth);
        [self.phase, self.phase + self.now.spread]
            .map(|phase| (base + self.now.depth * sin_cycle(phase)).clamp(SHORTEST, self.longest))
    }

    /// Adds the echoes to the sound: `mix` of them, `1 - mix` of it.
    pub fn run(&mut self, left: &mut [f32], right: &mut [f32], mix: &mut Ramp) {
        if !self.running {
            self.running = true;
            let delays = self.delays();
            for (side, delay) in self.sides.iter_mut().zip(delays) {
                side.delay = delay;
            }
        }
        let len = self.sides[0].line.len() - GUARD;
        let n = left.len();
        let mut at = 0;
        while at < n {
            self.start_step();
            // Short echoes are made of samples this run is still to write.
            let shortest = self
                .sides
                .iter()
                .map(|s| s.delay.min(s.delay + s.slope * self.left as f32))
                .fold(f32::MAX, f32::min);
            let reach = ((shortest - SHORTEST) as usize + 1).min(self.left);
            let run = reach.min(n - at);
            let mut echo = [[0.0f32; STEP]; 2];
            let mut lanes = [[0.0f32; STEP]; 2];
            let [feedbacks, mixes] = &mut lanes;
            self.feedback.fill(&mut feedbacks[..run]);
            mix.fill(&mut mixes[..run]);
            let io = [&mut left[at..at + run], &mut right[at..at + run]];
            for ((side, io), echo) in self.sides.iter_mut().zip(io).zip(&mut echo) {
                let echo = &mut echo[..run];
                side.read(self.write, echo);
                for (i, (io, echo)) in io.iter_mut().zip(echo.iter()).enumerate() {
                    let (dry, echo) = (*io, *echo);
                    side.low += self.open * (echo - side.low);
                    side.offset += self.offset_coef * (side.low - side.offset);
                    let back = feedbacks[i] * (side.low - side.offset);
                    side.recent[TAPS - 1 + i] = held(dry + back);
                    *io = dry * (1.0 - mixes[i]) + echo * mixes[i];
                }
                side.write(self.write, run, &self.taps);
            }
            self.write += 2 * run;
            if self.write >= len {
                self.write -= len;
            }
            self.left -= run;
            at += run;
        }
        for side in &mut self.sides {
            crate::modules::kit::flush(std::slice::from_mut(&mut side.low));
            crate::modules::kit::flush(std::slice::from_mut(&mut side.offset));
        }
    }
}
