//! A recording read at another rate than it was made at: [`Resampler`].
//!
//! What a recording has between two of its frames is what a band-limited sound has there: a
//! windowed sinc. When it is read faster than it was made the sinc is stretched, so that nothing
//! above half the output's rate folds. Read at its own rate it comes out as it is, frame by frame.

use std::f64::consts::PI;
use std::sync::Arc;

use cubed_simd::f32x8;
use cubed_simd::num::SimdFloat;

use crate::modules::kit::Shared;

/// Frames the narrowest kernel covers. With the window below it is flat to 0.45 of the rate
/// (20 kHz of 44.1).
const TAPS: usize = 64;
/// The kernel's window (Kaiser): what it should not let through is 90 dB down.
const BETA: f64 = 9.0;
/// Places between two frames the kernel is worked out for. What is between them is a line.
const PHASES: usize = 512;
/// A recording may be read this much too fast without a stretched kernel: two sound cards that
/// nearly agree are no reason to lose brightness.
const SLACK: f64 = 1.02;
/// The most a kernel is stretched (384 kHz to 48). Beyond it sound may fold.
const MOST_STRETCH: f64 = 8.0;
/// Rates that differ by less are the same: a frame in five hours.
const SAME: f64 = 1e-9;
/// Frames of a recording that are taken in hand at a time.
const WINDOW: usize = 2048;

/// The sinc for one speed.
struct Kernel {
    taps: usize,
    /// `PHASES + 1` rows of `taps` weights.
    rows: Box<[f32]>,
}

impl Kernel {
    fn new(stretch: f64) -> Kernel {
        // Eight at a time, and as many before a place as after it.
        let taps = (TAPS as f64 * stretch / 8.0).ceil() as usize * 8;
        let half = taps as f64 / 2.0;
        let level = bessel_i0(BETA);
        let mut rows = Vec::with_capacity((PHASES + 1) * taps);
        for phase in 0..=PHASES {
            let at = phase as f64 / PHASES as f64;
            let row: Vec<f64> = (0..taps)
                .map(|tap| {
                    let x = tap as f64 - (half - 1.0) - at;
                    let edge = (x / half).clamp(-1.0, 1.0);
                    let window = bessel_i0(BETA * (1.0 - edge * edge).sqrt()) / level;
                    let turn = PI * x / stretch;
                    let sinc = if turn.abs() < 1e-9 {
                        1.0
                    } else {
                        turn.sin() / turn
                    };
                    window * sinc
                })
                .collect();
            // Exactly as loud as the recording, wherever between two frames.
            let sum: f64 = row.iter().sum();
            rows.extend(row.iter().map(|w| (w / sum) as f32));
        }
        Kernel {
            taps,
            rows: rows.into(),
        }
    }

    /// The kernel for a stretch, shared by all who need it.
    fn shared(stretch: f64) -> Arc<Kernel> {
        static KERNELS: Shared<u64, Kernel> = Shared::new();
        KERNELS.get(stretch.to_bits(), || Kernel::new(stretch))
    }
}

/// The modified Bessel function of order 0.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

/// Reads recordings of one rate at another. Building one may work out a table (a few
/// milliseconds, once for each pair of rates): not on the audio thread. Reading allocates nothing.
#[derive(Clone)]
pub struct Resampler {
    /// Frames of the recording to a frame of the output.
    step: f64,
    /// `None`: the rates are equal.
    kernel: Option<Arc<Kernel>>,
}

impl std::fmt::Debug for Resampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Resampler({} to 1)", self.step)
    }
}

impl Resampler {
    /// From the frames a second a recording has to those of the output. Rates that are no rates
    /// count as equal.
    pub fn new(from: f64, to: f64) -> Resampler {
        let step = from / to;
        // (Within these no place in a recording is past what an `i64` counts.)
        let step = match (1e-6..=1e6).contains(&step) {
            true => step,
            false => 1.0,
        };
        if (step - 1.0).abs() < SAME {
            return Resampler {
                step: 1.0,
                kernel: None,
            };
        }
        let stretch = if step <= SLACK { 1.0 } else { step };
        Resampler {
            step,
            kernel: Some(Kernel::shared(stretch.min(MOST_STRETCH))),
        }
    }

    /// Frames of the recording to a frame of the output.
    pub fn step(&self) -> f64 {
        self.step
    }

    /// Whether what is read are the recording's own frames.
    pub fn is_plain(&self) -> bool {
        self.kernel.is_none()
    }

    /// Writes the frames of the output from `at` on over `left` and `right` (the same length),
    /// where the first frame of the recording is the output's frame 0: `sample / 32768`, and
    /// silence before the recording and after it. `samples` are interleaved for 2 `channels`; one
    /// channel goes to both sides.
    pub fn read(
        &self,
        samples: &[i16],
        channels: usize,
        at: i64,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let n = left.len().min(right.len());
        let (left, right) = (&mut left[..n], &mut right[..n]);
        let Some(kernel) = &self.kernel else {
            load(samples, channels, at, left, right);
            return;
        };
        let spare = (WINDOW - kernel.taps - 2) as f64;
        let most = ((spare / self.step) as usize).max(1);
        for (i, (left, right)) in left
            .chunks_mut(most)
            .zip(right.chunks_mut(most))
            .enumerate()
        {
            let at = at + (i * most) as i64;
            self.stretch(kernel, samples, channels, at, left, right);
        }
    }

    /// As [`read`](Self::read), for as many frames as fit the window.
    fn stretch(
        &self,
        kernel: &Kernel,
        samples: &[i16],
        channels: usize,
        at: i64,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let taps = kernel.taps;
        let place = |i: usize| (at + i as i64) as f64 * self.step;
        let before = taps as i64 / 2 - 1;
        let first = place(0).floor() as i64 - before;
        let last = place(left.len() - 1).floor() as i64 - before + taps as i64;
        let wide = ((last - first).max(0) as usize).min(WINDOW);
        let mut window = [[0.0f32; WINDOW]; 2];
        let [l, r] = &mut window;
        let (l, r) = (&mut l[..wide], &mut r[..wide]);
        if !load(samples, channels, first, l, r) {
            left.fill(0.0);
            right.fill(0.0);
            return;
        }
        for (i, (left, right)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            let place = place(i);
            let whole = place.floor();
            let phase = (place - whole) * PHASES as f64;
            let row = (phase as usize).min(PHASES - 1);
            let part = f32x8::splat((phase - row as f64) as f32);
            let from = (whole as i64 - before - first) as usize;
            let near = &kernel.rows[row * taps..(row + 1) * taps];
            let far = &kernel.rows[(row + 1) * taps..(row + 2) * taps];
            let weights = near.as_chunks::<8>().0.iter().zip(far.as_chunks::<8>().0);
            let mut sum_l = f32x8::splat(0.0);
            let mut sum_r = f32x8::splat(0.0);
            let sound_l = l[from..from + taps].as_chunks::<8>().0;
            if channels < 2 {
                for ((near, far), x) in weights.zip(sound_l) {
                    let near = f32x8::from_array(*near);
                    let weight = near + (f32x8::from_array(*far) - near) * part;
                    sum_l += weight * f32x8::from_array(*x);
                }
                *left = sum_l.reduce_sum();
                *right = *left;
                continue;
            }
            let sound_r = r[from..from + taps].as_chunks::<8>().0;
            for ((near, far), (x, y)) in weights.zip(sound_l.iter().zip(sound_r)) {
                let near = f32x8::from_array(*near);
                let weight = near + (f32x8::from_array(*far) - near) * part;
                sum_l += weight * f32x8::from_array(*x);
                sum_r += weight * f32x8::from_array(*y);
            }
            *left = sum_l.reduce_sum();
            *right = sum_r.reduce_sum();
        }
    }
}

/// The recording's own frames from `at` on, silence where it has none. False if it has none at all
/// of them.
fn load(samples: &[i16], channels: usize, at: i64, left: &mut [f32], right: &mut [f32]) -> bool {
    const SCALE: f32 = 1.0 / 32768.0;
    let n = left.len();
    let channels = channels.clamp(1, 2);
    let frames = (samples.len() / channels) as i64;
    let from = (-at).clamp(0, n as i64) as usize;
    let to = (frames - at).clamp(from as i64, n as i64) as usize;
    for side in [&mut *left, &mut *right] {
        side[..from].fill(0.0);
        side[to..].fill(0.0);
    }
    if from == to {
        return false;
    }
    let first = (at + from as i64) as usize * channels;
    let sound = &samples[first..first + (to - from) * channels];
    let (left, right) = (&mut left[from..to], &mut right[from..to]);
    if channels == 1 {
        for (x, sample) in left.iter_mut().zip(sound) {
            *x = *sample as f32 * SCALE;
        }
        right.copy_from_slice(left);
    } else {
        for ((x, y), pair) in left.iter_mut().zip(right).zip(sound.as_chunks::<2>().0) {
            *x = pair[0] as f32 * SCALE;
            *y = pair[1] as f32 * SCALE;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(resampler: &Resampler, sound: &[i16], at: i64, n: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![9.0; n], vec![9.0; n]);
        resampler.read(sound, 1, at, &mut l, &mut r);
        assert_eq!(l, r);
        l
    }

    fn sine(hz: f64, rate: f64, frames: usize) -> Vec<i16> {
        (0..frames)
            .map(|i| ((i as f64 / rate * hz * 2.0 * PI).sin() * 30_000.0).round() as i16)
            .collect()
    }

    /// The most a sine read from `from` to `to` is off, frame by frame, away from the ends; in dB
    /// under full scale.
    fn error(hz: f64, from: f64, to: f64) -> f64 {
        let sound = sine(hz, from, 6000);
        let resampler = Resampler::new(from, to);
        let frames = (5000.0 * to / from) as usize;
        let out = read(&resampler, &sound, 0, frames);
        let exact = |i: usize| (i as f64 / to * hz * 2.0 * PI).sin() * 30_000.0 / 32_768.0;
        let edge = (600.0 * to / from) as usize;
        let off = (edge..frames).map(|i| (out[i] as f64 - exact(i)).abs());
        20.0 * off.fold(0.0, f64::max).max(1e-9).log10()
    }

    #[test]
    fn equal_rates_are_the_frames_themselves() {
        let sound: Vec<i16> = (0..1000)
            .map(|i| (i * 31 % 65_536 - 32_768) as i16)
            .collect();
        let plain = Resampler::new(48_000.0, 48_000.0);
        assert!(plain.is_plain());
        for (i, x) in read(&plain, &sound, -7, 1020).iter().enumerate() {
            let there = i.checked_sub(7).and_then(|i| sound.get(i));
            assert_eq!(*x, there.map_or(0.0, |s| *s as f32 / 32_768.0), "{i}");
        }
        let (mut l, mut r) = ([0.0; 100], [0.0; 100]);
        plain.read(&sound, 2, 450, &mut l, &mut r);
        assert_eq!(l[0] * 32_768.0, sound[900] as f32);
        assert_eq!(r[49] * 32_768.0, sound[999] as f32);
        assert_eq!((l[50], r[50]), (0.0, 0.0));
    }

    #[test]
    fn a_tone_is_the_same_tone_at_another_rate() {
        // (16 bits are 90 dB; the measured rates of a sound card are the hardest on the table.)
        for (from, to) in [
            (44_100.0, 48_000.0),
            (47_998.6, 48_000.0),
            (48_000.0, 44_100.0),
            (96_000.0, 48_000.0),
            (22_050.0, 48_000.0),
        ] {
            for hz in [55.0, 997.0, 6_000.0, 9_500.0] {
                let error = error(hz, from, to);
                assert!(error < -83.0, "{hz} Hz, {from} to {to}: {error:.1} dB");
            }
        }
        for (from, to) in [(44_100.0, 48_000.0), (47_998.6, 48_000.0)] {
            assert!(error(18_500.0, from, to) < -75.0, "{from}");
        }
    }

    #[test]
    fn what_the_output_cannot_have_is_not_folded_into_it() {
        // 30 kHz at 96: it would be 18 kHz at 48.
        let sound = sine(30_000.0, 96_000.0, 6000);
        let out = read(&Resampler::new(96_000.0, 48_000.0), &sound, 0, 2900);
        let most = out[200..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(most < 1e-4, "{most}");
    }

    #[test]
    fn it_does_not_matter_in_which_pieces_it_is_read() {
        let sound = sine(700.0, 44_100.0, 9000);
        for (from, to) in [(44_100.0, 48_000.0), (192_000.0, 44_100.0)] {
            let resampler = Resampler::new(from, to);
            let whole = read(&resampler, &sound, -50, 3000);
            let mut at = 0;
            for n in [1, 128, 7, 500, 128, 129, 1000].into_iter().cycle() {
                let n = n.min(3000 - at);
                assert_eq!(
                    read(&resampler, &sound, at as i64 - 50, n),
                    whole[at..at + n]
                );
                at += n;
                if at == 3000 {
                    break;
                }
            }
        }
    }

    #[test]
    fn odd_rates_do_no_harm() {
        let sound = sine(700.0, 44_100.0, 9000);
        for from in [f64::NAN, 0.0, -1.0, f64::INFINITY, 1e300, 1e-300] {
            assert!(Resampler::new(from, 48_000.0).is_plain());
        }
        for from in [100.0, 1e6, 1e9] {
            let out = read(&Resampler::new(from, 48_000.0), &sound, -100, 700);
            assert!(out.iter().all(|x| x.abs() < 1.5), "{from}");
        }
    }
}
