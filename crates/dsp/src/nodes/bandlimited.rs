//! The waves of the oscillators' clean quality: a sine that is computed, and
//! tables of the other waveforms that hold what a note can play and nothing
//! that would fold back.
//!
//! The classic tables (`wavetable.rs`) halve the harmonics once an octave, keep
//! some that fold, and are read one sample too long a cycle. Those here step
//! three times an octave, so the highest harmonic is always in the top third
//! octave below Nyquist, and are eight times longer than their highest harmonic
//! needs, which puts what the interpolation adds 80 dB below the wave.

use super::Waveform;
use crate::modules::kit;
use rustfft::{num_complex::Complex, FftPlanner};
use std::sync::Arc;

/// The harmonics of the fullest table: all that fit below 24 kHz from 23 Hz up.
const MOST_HARMONICS: usize = 1024;
/// Table steps per octave.
const PER_OCTAVE: f32 = 3.0;
const SMALLEST_TABLE: usize = 512;
const LARGEST_TABLE: usize = 8192;

/// Positions a wave can be read at. Any other is brought to this range: it is not
/// a phase any more, and the answer only has to be finite.
const FARTHEST: f32 = 4.0e6;

/// The fraction of each position, 0 up to and not including 1; a NaN reads as
/// some finite position.
#[inline(always)]
pub(crate) fn cycle_fraction<const N: usize>(x: [f32; N]) -> [f32; N] {
    let mut out = [0.0; N];
    for k in 0..N {
        let v = x[k].max(-FARTHEST).min(FARTHEST);
        // SAFETY: clamped to what an i32 holds (`max` drops a NaN).
        let t = v - unsafe { v.to_int_unchecked::<i32>() } as f32;
        let t = if t < 0.0 { t + 1.0 } else { t };
        out[k] = if t >= 1.0 { 0.0 } else { t };
    }
    out
}

/// `sin(2 pi x)` of each position in cycles.
#[inline(always)]
pub(crate) fn sine_cycles<const N: usize>(x: [f32; N]) -> [f32; N] {
    x.map(|x| kit::sin_cycle(x.max(-FARTHEST).min(FARTHEST)))
}

/// Catmull-Rom interpolation of four neighbours, a lane each.
#[inline(always)]
pub(crate) fn cubic<const N: usize>(p: &[[f32; N]; 4], frac: [f32; N]) -> [f32; N] {
    let mut out = [0.0; N];
    for k in 0..N {
        let (p0, p1, p2, p3, f) = (p[0][k], p[1][k], p[2][k], p[3][k], frac[k]);
        let a = 1.5 * (p1 - p2) + 0.5 * (p3 - p0);
        let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let c = 0.5 * (p2 - p0);
        out[k] = ((a * f + b) * f + c) * f + p1;
    }
    out
}

/// One cycle, with the sample before it and the three after it at the ends, so
/// that four neighbours are always one read.
struct Table {
    samples: Box<[f32]>,
    size: usize,
}

/// A waveform's tables, fullest first.
pub(crate) struct Wave {
    tables: Vec<Table>,
    /// Half the sample rate over [`MOST_HARMONICS`]: how fast the fullest table may
    /// be read, in cycles per second.
    first_top: f32,
}

impl Wave {
    /// Harmonics of table `index`.
    fn harmonics(index: usize) -> usize {
        (MOST_HARMONICS as f32 * (-(index as f32) / PER_OCTAVE).exp2() + 1e-3) as usize
    }

    fn build(rate: f32, planner: &mut FftPlanner<f32>, amplitude: impl Fn(usize) -> f32) -> Wave {
        let mut tables = Vec::new();
        let mut index = 0;
        loop {
            let harmonics = Wave::harmonics(index);
            let size = (harmonics * 8)
                .next_power_of_two()
                .clamp(SMALLEST_TABLE, LARGEST_TABLE);
            let mut spectrum = vec![Complex { re: 0.0, im: 0.0 }; size];
            for n in 1..=harmonics {
                let half = amplitude(n) / 2.0;
                spectrum[n].im = -half;
                spectrum[size - n].im = half;
            }
            planner.plan_fft_inverse(size).process(&mut spectrum);
            let at = |i: usize| spectrum[i % size].re;
            let samples = (0..size + 4).map(|i| at(i + size - 1)).collect();
            tables.push(Table { samples, size });
            if harmonics == 1 {
                break;
            }
            index += 1;
        }
        Wave {
            tables,
            first_top: 0.5 * rate / MOST_HARMONICS as f32,
        }
    }

    /// The fullest table with nothing above Nyquist when it is read at `speed`
    /// cycles per second.
    #[inline]
    pub(crate) fn level(&self, speed: f32) -> usize {
        let steps = PER_OCTAVE * (speed / self.first_top).max(1.0).log2();
        // A hair of slack, so that a note exactly at a table's top is that table's.
        ((steps - 1e-3).ceil().max(0.0) as usize).min(self.tables.len() - 1)
    }

    /// The wave at `x` cycles, from the table of each lane.
    #[inline(always)]
    pub(crate) fn read<const N: usize>(&self, level: [usize; N], x: [f32; N]) -> [f32; N] {
        let t = cycle_fraction(x);
        let mut p = [[0.0; N]; 4];
        let mut frac = [0.0; N];
        for k in 0..N {
            let table = &self.tables[level[k]];
            let pos = t[k] * table.size as f32;
            // SAFETY: 0 to 1 times a table's size fits.
            let i = unsafe { pos.to_int_unchecked::<i32>() };
            frac[k] = pos - i as f32;
            let i = (i as usize).min(table.size);
            let w = &table.samples[i..i + 4];
            for j in 0..4 {
                p[j][k] = w[j];
            }
        }
        cubic(&p, frac)
    }
}

/// The waveforms that need tables, for one sample rate. Their phases and levels
/// are the classic tables'.
pub(crate) struct CleanWaves {
    pub(crate) triangle: Wave,
    pub(crate) saw: Wave,
    pub(crate) square: Wave,
}

impl CleanWaves {
    fn build(rate: f32) -> CleanWaves {
        let mut planner = FftPlanner::new();
        let odd = |n: usize| (n % 2) as f32;
        CleanWaves {
            triangle: Wave::build(rate, &mut planner, |n| {
                let sign = if n % 4 == 3 { -1.0 } else { 1.0 };
                sign * odd(n) / (n * n) as f32
            }),
            saw: Wave::build(rate, &mut planner, |n| 1.0 / n as f32),
            square: Wave::build(rate, &mut planner, |n| odd(n) / n as f32),
        }
    }

    /// The tables for `rate`, shared by every oscillator of the process that is
    /// alive. Building them takes about 2 ms, so ask where nodes are built.
    pub(crate) fn shared(rate: f32) -> Arc<CleanWaves> {
        static WAVES: kit::Shared<u32, CleanWaves> = kit::Shared::new();
        WAVES.get(rate.to_bits(), || CleanWaves::build(rate))
    }

    /// `None` for the waveform that needs no table and the one that has none.
    pub(crate) fn get(&self, waveform: Waveform) -> Option<&Wave> {
        match waveform {
            Waveform::Triangle => Some(&self.triangle),
            Waveform::Saw => Some(&self.saw),
            Waveform::Square => Some(&self.square),
            Waveform::Sine | Waveform::Custom => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sine_is_a_sine_everywhere() {
        let mut worst = 0.0f64;
        for i in -40_000..40_000 {
            let x = i as f32 * 1.234e-4;
            let exact = (std::f64::consts::TAU * x as f64).sin();
            worst = worst.max((sine_cycles([x])[0] as f64 - exact).abs());
        }
        assert!(worst < 2e-6, "off by {worst}");
        for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 3e38, -7e9] {
            assert!(sine_cycles([x])[0].abs() <= 1.0, "{x}");
            assert!((0.0..1.0).contains(&cycle_fraction([x])[0]), "{x}");
        }
    }

    #[test]
    fn a_table_is_as_full_as_its_speed_allows_and_never_folds() {
        let rate = 48_000.0;
        let waves = CleanWaves::shared(rate);
        for i in 0..1_000 {
            let speed = 10.0 * (i as f32 * 0.0112).exp2();
            let harmonics = Wave::harmonics(waves.saw.level(speed)) as f32;
            assert!(
                harmonics * speed <= 24_010.0 || harmonics == 1.0,
                "{harmonics} harmonics at {speed} Hz fold"
            );
            if speed > 24.0 && speed < 2_000.0 {
                assert!(
                    (harmonics + 1.0) * speed > 18_900.0,
                    "{harmonics} harmonics at {speed} Hz are dull"
                );
            }
        }
        assert!(Arc::ptr_eq(&waves, &CleanWaves::shared(rate)));
    }

    #[test]
    fn a_read_is_the_sum_of_its_harmonics() {
        let waves = CleanWaves::shared(48_000.0);
        // 19 harmonics.
        let level = waves.saw.level(1_200.0);
        let harmonics = Wave::harmonics(level);
        for i in 0..500 {
            let x = i as f32 * 0.017 - 3.0;
            let exact: f64 = (1..=harmonics)
                .map(|n| (std::f64::consts::TAU * n as f64 * x as f64).sin() / n as f64)
                .sum();
            let read = waves.saw.read([level], [x])[0] as f64;
            assert!((read - exact).abs() < 5e-5, "{read} for {exact} at {x}");
        }
    }
}
