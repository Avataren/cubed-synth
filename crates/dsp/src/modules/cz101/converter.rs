//! From the chip's rate to the host's, through what comes after the chip.
//!
//! The instrument holds each sample for 25 µs, which takes 0.9 dB away at 10 kHz and 2 at 15, and
//! has a low-pass module at 17 kHz behind that (service manual, "S/H" and "LPF17K"). Both are in
//! the kernel that finds the values between the samples: 40 of them count for one of the host's.

use std::sync::Arc;

use cubed_simd::f32x4;

use super::steps::CHIP;
use super::waves::{Span, SPAN};
use crate::modules::kit::{DcBlocker, Shared};

const TAPS: usize = 40;
/// More places between two samples than this are not told apart.
const MOST_PLACES: usize = 512;
type Kernel = Vec<[f32; TAPS]>;

/// How often the wave is worked out in a sample of the chip: once, or twice for a wave whose
/// overtones do not come back as tones that are out of tune.
fn often(grain: bool) -> usize {
    if grain {
        1
    } else {
        2
    }
}

/// A host's rate in the samples of the waves.
#[derive(Clone)]
struct Rates {
    kernel: Arc<Kernel>,
    /// A sample of the host is `step / places` of the waves' samples.
    step: usize,
    places: usize,
}

/// By the host's rate, and how often the waves are worked out.
static KERNELS: Shared<(u32, usize), Kernel> = Shared::new();

impl Rates {
    /// Not for the audio thread.
    fn new(sample_rate: f32, grain: bool) -> Rates {
        let host = (sample_rate.round() as u32).max(1);
        let inner = CHIP as u32 * often(grain) as u32;
        let common = gcd(host, inner);
        let places = (host / common) as usize;
        Rates {
            kernel: KERNELS.get((host, often(grain)), || {
                kernel(places.min(MOST_PLACES), host as f64, inner as f64)
            }),
            step: (inner / common) as usize,
            places,
        }
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// The weights of the samples around a place between two of them, for `places` places.
fn kernel(places: usize, host: f64, inner: f64) -> Kernel {
    use std::f64::consts::PI;
    /// The window's bend: what the kernel stops is 70 dB down.
    const BETA: f64 = 7.0;
    /// Points of the 25 µs over which a sample is held.
    const POINTS: usize = 16;
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..30 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    };
    // Half of it is gone here. A host too slow for 17 kHz has less.
    let edge = if inner > 60_000.0 { 20_000.0 } else { 18_600.0 };
    let edge = 2.0 * f64::min(edge, 0.42 * host) / inner;
    let held = inner / CHIP as f64;
    let weight = |x: f64| {
        let window = 1.0 - (x / (TAPS as f64 / 2.0)).powi(2);
        if window <= 0.0 {
            return 0.0;
        }
        let low_pass = |x: f64| {
            let x = PI * edge * x;
            if x.abs() < 1e-9 {
                edge
            } else {
                edge * x.sin() / x
            }
        };
        let hold = (0..POINTS).map(|i| ((i as f64 + 0.5) / POINTS as f64 - 0.5) * held);
        let sum: f64 = hold.map(|d| low_pass(x - d)).sum();
        sum * bessel(BETA * window.sqrt())
    };
    let row = |place: usize| {
        let between = place as f64 / places as f64;
        let at = |tap: usize| weight(tap as f64 - (TAPS / 2 - 1) as f64 - between);
        let row: [f64; TAPS] = std::array::from_fn(at);
        let sum: f64 = row.iter().sum();
        row.map(|w| (w / sum) as f32)
    };
    (0..places).map(row).collect()
}

/// The last samples of a side, and where among them the host is.
#[derive(Clone)]
struct Side {
    past: [f32; TAPS + SPAN],
}

impl Side {
    const SILENT: Side = Side {
        past: [0.0; TAPS + SPAN],
    };

    fn push(&mut self, new: &[f32]) {
        let n = new.len().min(SPAN);
        self.past.copy_within(n.., 0);
        self.past[TAPS + SPAN - n..].copy_from_slice(&new[..n]);
    }
}

/// The products of the two in four sums. Not inlined, so that the sums stay in one register: next
/// to what is done with them the compiler takes them apart and adds one after another.
#[inline(never)]
fn weighed(taps: &[f32; TAPS], past: &[f32; TAPS], sums: &mut f32x4) {
    let mut sum = f32x4::splat(0.0);
    for i in (0..TAPS).step_by(4) {
        sum += f32x4::from_slice(&taps[i..]) * f32x4::from_slice(&past[i..]);
    }
    *sums = sum;
}

/// Where the host is among the samples of the waves.
#[derive(Clone, Copy, Debug)]
struct Place {
    /// The first sample that still counts, in a [`Side`].
    at: usize,
    /// In parts of a sample, of which a [`Rates`] has `places`.
    between: usize,
}

impl Place {
    /// All that is there has been heard.
    const START: Place = Place {
        at: SPAN + 1,
        between: 0,
    };

    /// Whether more samples have to come before the host's next.
    #[inline(always)]
    fn wants(&self) -> bool {
        self.at > SPAN
    }

    /// `n` samples have come.
    #[inline(always)]
    fn pushed(&mut self, n: usize) {
        self.at -= n.min(self.at);
    }

    #[inline(always)]
    fn next(&mut self, rates: &Rates) {
        self.between += rates.step;
        while self.between >= rates.places {
            self.between -= rates.places;
            self.at += 1;
        }
    }

    /// The host's sample.
    #[inline(always)]
    fn hear(&self, rates: &Rates, side: &Side) -> f32 {
        let rows = rates.kernel.len();
        let row = if rates.places == rows {
            self.between
        } else {
            self.between * rows / rates.places
        };
        let from = self.at.min(SPAN);
        let past = side.past[from..from + TAPS].try_into().expect("TAPS long");
        let mut sums = f32x4::splat(0.0);
        weighed(&rates.kernel[row], past, &mut sums);
        let [a, b, c, d] = sums.to_array();
        (a + c) + (b + d)
    }
}

/// High-passes that the thump of a windowed note goes through in a recording of a CZ-1, fitted to
/// it; the CZ-101 has two couplings of a few Hz.
const COUPLINGS: [f32; 3] = [6.0, 6.0, 12.0];

/// From the lines' samples to the host's, both sides.
pub struct Output {
    /// Clean, and with the chip's grain.
    rates: [Rates; 2],
    place: Place,
    sides: [Side; 2],
    /// The two sides run apart (and not one copied to the other).
    wide: bool,
    couplings: [[DcBlocker; 3]; 2],
}

impl Output {
    pub fn new(sample_rate: f32) -> Output {
        Output {
            rates: [false, true].map(|grain| Rates::new(sample_rate, grain)),
            place: Place::START,
            sides: [Side::SILENT; 2],
            wide: false,
            couplings: [COUPLINGS.map(|hz| DcBlocker::new(hz, sample_rate)); 2],
        }
    }

    /// Nothing sounds, and nothing is left of what did. The couplings are for [`Output::rest`].
    pub fn empty(&mut self) {
        self.place = Place::START;
        self.sides = [Side::SILENT; 2];
        self.wide = false;
    }

    /// The couplings are at rest too.
    pub fn rest(&mut self) {
        for coupling in self.couplings.iter_mut().flatten() {
            coupling.reset();
        }
    }

    /// Whether more samples have to come before the host's next.
    #[inline(always)]
    pub fn wants(&self) -> bool {
        self.place.wants()
    }

    /// The first `n` samples of a span, on both sides. Once they differ (`wide`) both are worked
    /// out, until there is silence.
    pub fn push(&mut self, made: &[Span; 2], n: usize, wide: bool) {
        if wide && !self.wide {
            self.sides[1] = self.sides[0].clone();
            self.wide = true;
        }
        self.sides[0].push(&made[0][..n]);
        if self.wide {
            self.sides[1].push(&made[1][..n]);
        }
        self.place.pushed(n);
    }

    /// The host's next sample, before the couplings.
    #[inline(always)]
    pub fn next(&mut self, grain: bool) -> [f32; 2] {
        let rates = &self.rates[grain as usize];
        let left = self.place.hear(rates, &self.sides[0]);
        let right = if self.wide {
            self.place.hear(rates, &self.sides[1])
        } else {
            left
        };
        self.place.next(rates);
        [left, right]
    }

    /// A block of what `next` gave goes through the couplings.
    pub fn couple(&mut self, left: &mut [f32], right: &mut [f32]) {
        through(&mut self.couplings[0], left);
        if self.wide {
            through(&mut self.couplings[1], right);
        } else {
            right.copy_from_slice(left);
            self.couplings[1] = self.couplings[0];
        }
    }
}

fn through(couplings: &mut [DcBlocker; 3], block: &mut [f32]) {
    let [mut a, mut b, mut c] = *couplings;
    for x in block {
        *x = c.next(b.next(a.next(*x)));
    }
    *couplings = [a, b, c];
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How much of a sine is left, in dB.
    fn left(hz: f64, host: f32, grain: bool) -> f64 {
        let rates = Rates::new(host, grain);
        let inner = CHIP as f64 * often(grain) as f64;
        let (mut side, mut place) = (Side::SILENT, Place::START);
        let mut made = 0;
        let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
        const ALL: usize = 8000;
        for i in 0..ALL {
            while place.wants() {
                let new: [f32; SPAN] = std::array::from_fn(|k| {
                    let t = (made + k) as f64 / inner;
                    (std::f64::consts::TAU * hz * t).sin() as f32
                });
                side.push(&new);
                place.pushed(SPAN);
                made += SPAN;
            }
            let y = place.hear(&rates, &side) as f64;
            place.next(&rates);
            let w = (std::f64::consts::PI * i as f64 / ALL as f64).sin().powi(2);
            let at = std::f64::consts::TAU * hz * i as f64 / host as f64;
            re += w * y * at.cos();
            im += w * y * at.sin();
            sum += w;
        }
        20.0 * (2.0 * re.hypot(im) / sum).log10()
    }

    #[test]
    fn it_is_the_hold_of_the_converter_and_a_low_pass() {
        for host in [44_100.0, 48_000.0, 96_000.0, 47_999.0] {
            for grain in [false, true] {
                for hz in [100.0, 1000.0, 5000.0, 10_000.0, 14_000.0] {
                    let x = std::f64::consts::PI * hz / CHIP as f64;
                    let hold = 20.0 * (x.sin() / x).log10();
                    let left = left(hz, host, grain);
                    assert!((left - hold).abs() < 0.15, "{host} {grain} {hz}: {left}");
                }
            }
        }
    }

    #[test]
    fn what_is_above_does_not_come_back() {
        // At 48 kHz a sine of 34 kHz would be heard at 14.
        let rates = Rates::new(48_000.0, false);
        for hz in [31_500.0, 34_000.0, 39_000.0] {
            let (mut side, mut place) = (Side::SILENT, Place::START);
            let (mut made, mut loudest) = (0, 0.0f32);
            for i in 0..4000 {
                while place.wants() {
                    let wave = |k: usize| {
                        let t = (made + k) as f64 / 80_000.0;
                        (std::f64::consts::TAU * hz * t).sin() as f32
                    };
                    side.push(&std::array::from_fn::<f32, SPAN, _>(wave));
                    place.pushed(SPAN);
                    made += SPAN;
                }
                if i > 100 {
                    loudest = loudest.max(place.hear(&rates, &side).abs());
                }
                place.next(&rates);
            }
            assert!(loudest < 1e-3, "{hz}: {loudest}");
        }
    }
}
