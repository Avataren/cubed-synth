//! From the chip's rate, 49 716 Hz, to the host's.
//!
//! A windowed sinc of 24 of the chip's samples for one of the host's. The host's rate is taken as
//! so many parts of the chip's, 28 for 29 at 48 kHz, so that there are few places between two
//! samples, each with a row of weights of its own and nothing to work out. What that is off by
//! (under 0.2 cents) the pitch makes good: [`Rates::native`].
//!
//! At 48 kHz it is flat to 20 kHz within 0.1 dB, and what would come back as a tone below that is
//! 70 dB down (the tests measure it). Between 20 kHz and the 24.9 that the chip's rate ends at it
//! falls, and what is there is folded to 19 kHz and above.

use std::sync::Arc;

use cubed_opl::NATIVE_RATE;
use cubed_simd::f32x4;

use crate::modules::kit::Shared;

/// How many samples count for one of a host whose rate is near the chip's or higher.
const TAPS: usize = 24;
/// The most frames of the host that are worked out at once.
pub const MOST: usize = 64;

/// A host's rate in the chip's samples: `step / places` of them are one of the host's.
#[derive(Clone)]
pub struct Rates {
    weights: Arc<Vec<f32>>,
    taps: usize,
    step: usize,
    places: usize,
    /// The chip's rate as it is played, in Hz.
    pub native: f64,
}

static WEIGHTS: Shared<u32, Vec<f32>> = Shared::new();

impl Rates {
    /// Not for the audio thread.
    pub fn new(sample_rate: f32) -> Rates {
        let host = (sample_rate as f64).round().clamp(4_000.0, 1e6);
        let (step, places) = parts(NATIVE_RATE / host);
        // A slower host needs a filter that is as much longer.
        let slower = (44_100.0 / host).max(1.0);
        let taps = ((TAPS as f64 * slower / 8.0).ceil() * 8.0) as usize;
        Rates {
            weights: WEIGHTS.get(host as u32, || weights(host, taps, places)),
            taps,
            step,
            places,
            native: host * step as f64 / places as f64,
        }
    }

    /// How many of its samples a chip makes in `frames` frames of the host.
    pub fn chips(&self, frames: u64) -> u64 {
        frames * self.step as u64 / self.places as u64
    }

    /// After so many silent samples nothing is left of what came before.
    pub fn memory(&self) -> usize {
        self.taps
    }

    /// The most samples of the chip that [`MOST`] frames of the host need.
    pub fn most(&self) -> usize {
        MOST * self.step / self.places + 2
    }
}

/// A ratio as `step / places`, near enough, with few places.
fn parts(ratio: f64) -> (usize, usize) {
    let mut best = (1, 1, f64::INFINITY);
    for places in 1..=512 {
        let step = (ratio * places as f64).round().max(1.0);
        let off = (step / places as f64 / ratio - 1.0).abs();
        if off < best.2 {
            best = (step as usize, places, off);
        }
        if off < 1e-4 {
            break;
        }
    }
    (best.0, best.1)
}

/// For each place between two samples the weights of those around it, the oldest first.
fn weights(host: f64, taps: usize, places: usize) -> Vec<f32> {
    use std::f64::consts::PI;
    /// The window's bend.
    const BETA: f64 = 6.5;
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..30 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    };
    // Half of it is gone here, in parts of the chip's rate.
    let edge = f64::min(24_500.0, 0.533 * host) / NATIVE_RATE;
    let half = taps as f64 / 2.0;
    let weight = |x: f64| {
        let inside = 1.0 - (x / half).powi(2);
        let at = 2.0 * PI * edge * x;
        let sinc = if at.abs() < 1e-9 { 1.0 } else { at.sin() / at };
        if inside > 0.0 {
            sinc * bessel(BETA * inside.sqrt())
        } else {
            0.0
        }
    };
    let mut all = Vec::with_capacity(taps * places);
    for place in 0..places {
        let between = place as f64 / places as f64;
        let row: Vec<f64> = (0..taps)
            .map(|tap| weight(tap as f64 - (half - 1.0) - between))
            .collect();
        // Every place is as loud as the others.
        let sum: f64 = row.iter().sum();
        all.extend(row.iter().map(|w| (w / sum) as f32));
    }
    all
}

/// Where the host is among the chip's samples.
#[derive(Clone, Copy, Default)]
pub struct Place(usize);

impl Place {
    /// How many samples of the chip the next `frames` frames of the host need.
    #[inline]
    pub fn needs(&self, rates: &Rates, frames: usize) -> usize {
        (self.0 + frames * rates.step) / rates.places
    }

    /// `frames` frames were heard.
    #[inline]
    pub fn pass(&mut self, rates: &Rates, frames: usize) {
        self.0 = (self.0 + frames * rates.step) % rates.places;
    }
}

/// One of the chip's outputs on its way to the host.
pub struct Line {
    /// The last samples that still count, and room for new ones.
    past: Vec<f32>,
}

impl Line {
    pub fn new(rates: &Rates) -> Line {
        Line {
            past: vec![0.0; rates.taps + rates.most()],
        }
    }

    pub fn clear(&mut self) {
        self.past.fill(0.0);
    }

    /// The host's next frames, from `place` on, for which the chip made `new`: 1 is a swing of 32768.
    pub fn hear(&mut self, rates: &Rates, place: Place, new: &[i16], out: &mut [f32]) {
        for (past, new) in self.past[rates.taps..].iter_mut().zip(new) {
            *past = *new as f32 * (1.0 / 32_768.0);
        }
        // (With a length that the compiler knows it is one long sum without a question in it.)
        if rates.taps == TAPS {
            self.weigh(rates, place, out, |weights, past, sums| {
                let weights: &[f32; TAPS] = weights.try_into().expect("a whole row");
                weighed_by_known(weights, past.try_into().expect("as long"), sums);
            });
        } else {
            self.weigh(rates, place, out, weighed);
        }
        self.past.copy_within(new.len()..new.len() + rates.taps, 0);
    }

    #[inline(always)]
    fn weigh(
        &self,
        rates: &Rates,
        place: Place,
        out: &mut [f32],
        weighed: impl Fn(&[f32], &[f32], &mut f32x4),
    ) {
        let (whole, rest) = (rates.step / rates.places, rates.step % rates.places);
        let (mut at, mut between) = (0, place.0);
        for out in out {
            at += whole;
            between += rest;
            if between >= rates.places {
                between -= rates.places;
                at += 1;
            }
            let row = &rates.weights[between * rates.taps..][..rates.taps];
            let mut sums = f32x4::splat(0.0);
            weighed(row, &self.past[at..][..rates.taps], &mut sums);
            let [a, b, c, d] = sums.to_array();
            *out = (a + c) + (b + d);
        }
    }
}

/// The products of the two in four sums.
#[inline(always)]
fn weighed(weights: &[f32], past: &[f32], sums: &mut f32x4) {
    let mut sum = f32x4::splat(0.0);
    for (weights, past) in weights
        .as_chunks::<4>()
        .0
        .iter()
        .zip(past.as_chunks::<4>().0)
    {
        sum += f32x4::from_slice(weights) * f32x4::from_slice(past);
    }
    *sums = sum;
}

/// Not inlined, so that the sums stay in one register: next to what is done with them the compiler
/// takes them apart and adds one after another.
#[inline(never)]
fn weighed_by_known(weights: &[f32; TAPS], past: &[f32; TAPS], sums: &mut f32x4) {
    weighed(weights, past, sums);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How loud a sine of `hz` is at `heard` Hz of the host, in dB.
    fn left(host: f32, hz: f64, heard: f64) -> f64 {
        let rates = Rates::new(host);
        let (mut line, mut place) = (Line::new(&rates), Place::default());
        let (mut made, mut out) = (0, Vec::new());
        let mut block = [0.0; MOST];
        while out.len() < 16_384 {
            let count = place.needs(&rates, MOST);
            let mut sine = || {
                let turns = hz * made as f64 / rates.native;
                made += 1;
                (30_000.0 * (std::f64::consts::TAU * turns).sin()).round() as i16
            };
            let new: Vec<i16> = (0..count).map(|_| sine()).collect();
            line.hear(&rates, place, &new, &mut block);
            place.pass(&rates, MOST);
            out.extend_from_slice(&block);
        }
        let n = out.len() as f64;
        let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
        for (i, x) in out.iter().enumerate() {
            let at = std::f64::consts::TAU * i as f64 / n;
            let window = 0.36 - 0.49 * at.cos() + 0.14 * (2.0 * at).cos() - 0.01 * (3.0 * at).cos();
            let turn = std::f64::consts::TAU * heard * i as f64 / host as f64;
            re += window * *x as f64 * turn.cos();
            im += window * *x as f64 * turn.sin();
            sum += window * 0.5;
        }
        20.0 * (re.hypot(im) / sum * 32_768.0 / 30_000.0).max(1e-9).log10()
    }

    #[test]
    fn it_neither_dulls_nor_folds() {
        for (host, at_20) in [(48_000.0, 0.1), (44_100.0, 0.15), (96_000.0, 0.1)] {
            for hz in [
                50.0, 1_000.0, 5_000.0, 10_000.0, 15_000.0, 18_000.0, 20_000.0,
            ] {
                let off = left(host, hz, hz);
                println!("{host}: {hz} Hz {off:.3} dB");
                assert!(
                    off.abs() < if hz < 19_000.0 { 0.03 } else { at_20 },
                    "{host} {hz}: {off}"
                );
                // The image that the chip's own rate has of it, as the host hears it.
                let image = NATIVE_RATE - hz;
                let image = (image - host as f64 * (image / host as f64).round()).abs();
                let back = left(host, hz, image);
                println!("{host}: {hz} Hz at {image:.0} Hz {back:.1} dB");
                assert!(back < -68.0, "{host}: {hz} is heard at {image}: {back}");
            }
        }
    }

    /// What the chip has above 20 kHz, which is little: where it comes back in what one can hear, by
    /// its image or by folding over the host's half, and how far down.
    #[test]
    fn what_lies_above_hearing_comes_back_high_up() {
        for (host, hz, heard, most) in [
            (48_000.0, 22_000.0, 20_284.0, -34.0),
            (48_000.0, 24_000.0, 22_284.0, -13.0),
            (44_100.0, 22_000.0, 16_384.0, -60.0),
            (44_100.0, 24_000.0, 18_384.0, -25.0),
            (44_100.0, 23_000.0, 21_100.0, -4.0),
            (44_100.0, 24_000.0, 20_100.0, -8.0),
        ] {
            let back = left(host, hz, heard);
            println!("{host}: {hz} Hz at {heard} Hz {back:.1} dB");
            assert!(back < most, "{host}: {hz} is heard at {heard}: {back}");
        }
    }

    #[test]
    fn any_rate_will_do() {
        for host in [
            8_000.0, 11_025.0, 22_050.0, 32_000.0, 47_999.0, 88_200.0, 192_000.0,
        ] {
            let rates = Rates::new(host);
            assert!((rates.native / NATIVE_RATE - 1.0).abs() < 2e-4, "{host}");
            let (heard, stop) = (f64::min(0.3 * host as f64, 20_000.0), 0.72 * host as f64);
            let pass = left(host, heard, heard);
            assert!(pass.abs() < 0.1, "{host}: {pass}");
            if stop < 20_000.0 {
                let folded = left(host, stop, host as f64 - stop);
                assert!(folded < -50.0, "{host}: {folded}");
            }
        }
    }
}
