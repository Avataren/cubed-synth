//! How loud a sound is, by the standards that broadcasters and music services use: loudness
//! (ITU-R BS.1770-5, EBU R 128 with Tech 3341 and Tech 3342) and true peak; and the gain
//! that brings a song to a wanted loudness under a ceiling.
//!
//! The work is split at a [`Hop`], 10 ms of sound in six numbers:
//!
//! - [`HopSums`] makes them. It is all that runs on the audio thread: two filters, sums,
//!   and a look between the samples where they come near the highest peak so far. No
//!   allocation after `new`.
//! - [`LoudnessMeter`] makes the figures of a meter from them, off the audio thread. Its
//!   memory does not grow with the song.
//! - [`LoudnessTable`] keeps the hops of a whole song, two numbers each. From these it tells
//!   how loud the song is, and in a few milliseconds which gain into the limiter of the
//!   effect `loudness` reaches a target.

use cubed_dsp::nodes::TruePeak;

mod gates;
mod meter;
mod table;
#[cfg(test)]
mod tests;

pub use meter::{LoudnessMeter, MasterMeter};
pub use table::{LoudnessTable, Measured, Solved, Target};

/// Hops in a second.
pub const HOPS_PER_SECOND: usize = 100;

/// What 10 ms of a stereo sound come to. A tone of 0.4 s that falls between hops of 100 ms
/// would read 0.6 dB low, which Tech 3341 (case 14) does not allow; with 10 ms it is 0.06.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hop {
    /// The K-weighted power: the mean square of each side, added.
    pub power: f32,
    /// The peak of each side, linear: the true one wherever it may be the highest so far,
    /// else that of the samples.
    pub peak: [f32; 2],
    /// The mean of left times left, right times right and left times right.
    pub products: [f32; 3],
}

impl Hop {
    /// How many numbers a hop is on its way out of an audio thread.
    pub const FIELDS: usize = 6;

    pub fn to_array(self) -> [f32; Hop::FIELDS] {
        let Hop {
            power,
            peak,
            products: [ll, rr, lr],
        } = self;
        [power, peak[0], peak[1], ll, rr, lr]
    }

    pub fn from_array([power, left, right, ll, rr, lr]: [f32; Hop::FIELDS]) -> Hop {
        Hop {
            power,
            peak: [left, right],
            products: [ll, rr, lr],
        }
    }
}

/// The loudness of a K-weighted power, in LUFS.
pub fn lufs(power: f64) -> f64 {
    -0.691 + 10.0 * power.log10()
}

/// The K-weighted power of a loudness.
fn power_of(lufs: f64) -> f64 {
    10f64.powf((lufs + 0.691) / 10.0)
}

fn db(amplitude: f64) -> f64 {
    20.0 * amplitude.log10()
}

fn gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// The standard's two filters, a shelf for the head and a high-pass, on both sides.
///
/// The standard gives coefficients for 48 kHz and asks for the same response at other rates.
/// These are the analogue filters behind its numbers, put through the bilinear transform at
/// the rate in use. Double precision, because 38 Hz at 192 kHz is out of reach of single in
/// this form.
#[derive(Clone, Debug)]
struct Weighting {
    stages: [Biquad; 2],
}

#[derive(Clone, Debug)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    /// The two delays, each for both sides.
    held: [[f64; 2]; 2],
}

const SHELF_HZ: f64 = 1_681.974_450_955_533;
const SHELF_DB: f64 = 3.999_843_853_973_347;
const SHELF_Q: f64 = 0.707_175_236_955_419_6;
/// How much of the shelf's gain its middle has.
const SHELF_BEND: f64 = 0.499_666_774_154_541_6;
const HIGH_PASS_HZ: f64 = 38.135_470_876_024_44;
const HIGH_PASS_Q: f64 = 0.500_327_037_323_877_3;

impl Weighting {
    fn new(rate: f64) -> Weighting {
        // The tangent of the frequency, and the first pole coefficient, by which all others
        // are divided.
        let warp = |hz: f64, q: f64, rate: f64| {
            let k = (std::f64::consts::PI * (hz / rate).min(0.499)).tan();
            (k, 1.0 + k / q + k * k)
        };
        let poles =
            |k: f64, q: f64, a0: f64| [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];

        let (k, a0) = warp(SHELF_HZ, SHELF_Q, rate);
        let high = gain(SHELF_DB);
        let middle = high.powf(SHELF_BEND) * k / SHELF_Q;
        let shelf = Biquad {
            b: [
                (high + middle + k * k) / a0,
                2.0 * (k * k - high) / a0,
                (high - middle + k * k) / a0,
            ],
            a: poles(k, SHELF_Q, a0),
            held: [[0.0; 2]; 2],
        };

        let (k, a0) = warp(HIGH_PASS_HZ, HIGH_PASS_Q, rate);
        // At 48 kHz the standard writes 1, -2, 1 above the poles, which is a gain of `a0`
        // there: 0.04 dB. The same gain at every rate.
        let (_, standard) = warp(HIGH_PASS_HZ, HIGH_PASS_Q, 48_000.0);
        let b = standard / a0;
        let high_pass = Biquad {
            b: [b, -2.0 * b, b],
            a: poles(k, HIGH_PASS_Q, a0),
            held: [[0.0; 2]; 2],
        };
        Weighting {
            stages: [shelf, high_pass],
        }
    }

    fn reset(&mut self) {
        for stage in &mut self.stages {
            stage.held = [[0.0; 2]; 2];
        }
    }

    /// The sum of the squares of both sides, weighted.
    #[inline]
    fn energy(&mut self, left: &[f32], right: &[f32]) -> f64 {
        let mut energy = [0.0f64; 2];
        let [mut shelf, mut high_pass] = self.stages.clone();
        for (l, r) in left.iter().zip(right) {
            let x = high_pass.next(shelf.next([*l as f64, *r as f64]));
            for (energy, x) in energy.iter_mut().zip(x) {
                *energy += x * x;
            }
        }
        // What has died away must not go on as denormal numbers.
        for held in [&mut shelf.held, &mut high_pass.held] {
            for x in held.as_flattened_mut() {
                if x.abs() < 1e-30 {
                    *x = 0.0;
                }
            }
        }
        self.stages = [shelf, high_pass];
        energy[0] + energy[1]
    }
}

impl Biquad {
    #[inline(always)]
    fn next(&mut self, x: [f64; 2]) -> [f64; 2] {
        let mut out = [0.0; 2];
        for side in 0..2 {
            let y = self.b[0] * x[side] + self.held[0][side];
            self.held[0][side] = self.b[1] * x[side] - self.a[0] * y + self.held[1][side];
            self.held[1][side] = self.b[2] * x[side] - self.a[1] * y;
            out[side] = y;
        }
        out
    }
}

/// Makes the [`Hop`]s of a sound that comes in blocks of any size.
#[derive(Clone, Debug)]
pub struct HopSums {
    rate: f64,
    weighting: Weighting,
    true_peak: TruePeak,
    /// The highest peak since the last reset, or 0 to look between all samples.
    known: f32,
    everywhere: bool,
    /// The hop under way: its number, its frames so far, and those left.
    hop: u64,
    frames: usize,
    left: usize,
    energy: f64,
    peak: [f32; 2],
    products: [f64; 3],
}

impl HopSums {
    pub fn new(sample_rate: f32) -> HopSums {
        let rate = (sample_rate as f64).max(1_000.0);
        let mut sums = HopSums {
            rate,
            weighting: Weighting::new(rate),
            true_peak: TruePeak::new(),
            known: 0.0,
            everywhere: false,
            hop: 0,
            frames: 0,
            left: 0,
            energy: 0.0,
            peak: [0.0; 2],
            products: [0.0; 3],
        };
        sums.left = sums.length();
        sums
    }

    /// The true peak of every hop, not only of those that may hold the highest.
    fn everywhere(sample_rate: f32) -> HopSums {
        HopSums {
            everywhere: true,
            ..HopSums::new(sample_rate)
        }
    }

    /// The frames of the hop under way. Each hop ends at the frame nearest to its time, so
    /// that a rate that is no multiple of 100 does not drift.
    fn length(&self) -> usize {
        let end = |hop: u64| (hop as f64 * self.rate / HOPS_PER_SECOND as f64).round() as u64;
        (end(self.hop + 1) - end(self.hop)) as usize
    }

    /// Starts again, as after `new`.
    pub fn reset(&mut self) {
        self.weighting.reset();
        self.true_peak.reset();
        self.known = 0.0;
        self.hop = 0;
        self.start();
    }

    fn start(&mut self) {
        self.frames = 0;
        self.left = self.length();
        self.energy = 0.0;
        self.peak = [0.0; 2];
        self.products = [0.0; 3];
    }

    /// Takes a block, and gives `each` the hops that end in it.
    pub fn run(&mut self, left: &[f32], right: &[f32], mut each: impl FnMut(Hop)) {
        let frames = left.len().min(right.len());
        let mut at = 0;
        while at < frames {
            let n = self.left.min(frames - at);
            self.sum(&left[at..at + n], &right[at..at + n]);
            at += n;
            self.left -= n;
            if self.left == 0 {
                each(self.finish());
            }
        }
    }

    fn sum(&mut self, left: &[f32], right: &[f32]) {
        self.frames += left.len();
        self.energy += self.weighting.energy(left, right);
        let known = if self.everywhere { 0.0 } else { self.known };
        let peak = self.true_peak.run(left, right, known);
        for (most, peak) in self.peak.iter_mut().zip(peak) {
            *most = most.max(peak);
        }
        self.known = self.known.max(peak[0]).max(peak[1]);
        let mut products = [0.0f32; 3];
        for (l, r) in left.iter().zip(right) {
            for (sum, product) in products.iter_mut().zip([l * l, r * r, l * r]) {
                *sum += product;
            }
        }
        for (sum, product) in self.products.iter_mut().zip(products) {
            *sum += product as f64;
        }
    }

    fn finish(&mut self) -> Hop {
        let mean = |sum: f64| (sum / self.frames as f64) as f32;
        let mut hop = Hop {
            power: mean(self.energy),
            peak: self.peak,
            products: self.products.map(mean),
        };
        if !hop.to_array().iter().all(|x| x.is_finite()) {
            // Something broken came in. It must not stay in the filters.
            hop = Hop::default();
            self.weighting.reset();
            self.known = 0.0;
        }
        self.hop += 1;
        self.start();
        hop
    }
}
