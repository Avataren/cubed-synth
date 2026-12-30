//! What a converter draws between two samples can be louder than both. This reads it: a
//! short interpolation filter for each of the places in between.

use super::effect_kit::CHUNK;

/// The filter that gives the sound `part` of a sample (0 to 1) past the middle of its
/// taps: a sinc in a Kaiser window (beta 6). With `TAPS` taps it looks at as many samples,
/// and what it gives lies between number `TAPS / 2 - 1` and the one after it.
pub(super) fn between<const TAPS: usize>(part: f64) -> [f32; TAPS] {
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..30 {
            term *= (x / 2.0 / k as f64).powi(2);
            sum += term;
        }
        sum
    };
    let half = (TAPS / 2) as f64;
    let row: [f64; TAPS] = std::array::from_fn(|k| {
        let x = k as f64 - (half - 1.0) - part;
        let window = 1.0 - (x / half).powi(2);
        let window = bessel(6.0 * window.max(0.0).sqrt()) / bessel(6.0);
        let x = std::f64::consts::PI * x;
        window * x.sin() / x
    });
    let sum: f64 = row.iter().sum();
    row.map(|h| (h / sum) as f32)
}

/// Samples each filter of the reader sees.
const TAPS: usize = 24;
/// Places it looks at between two samples: it reads at eight times the rate.
const PLACES: usize = 7;
/// Filter outputs worked out together.
const LANES: usize = 8;

/// Reads the true peak of a stereo sound (ITU-R BS.1770-5, annex 2, which asks for four
/// times the rate). Eight times and 24 taps read a tone at most 0.12 dB low up to 20 kHz
/// at 48 kHz.
#[derive(Clone, Debug)]
pub struct TruePeak {
    taps: [[f32; TAPS]; PLACES],
    /// The latest samples of each side, and room for a chunk after them.
    recent: [[f32; TAPS - 1 + CHUNK]; 2],
    /// No sum over the taps is more than this times the loudest sample.
    reach: f32,
}

impl Default for TruePeak {
    fn default() -> Self {
        TruePeak::new()
    }
}

impl TruePeak {
    pub fn new() -> TruePeak {
        let taps: [[f32; TAPS]; PLACES] =
            std::array::from_fn(|place| between((place + 1) as f64 / (PLACES + 1) as f64));
        let sums = taps.iter().map(|t| t.iter().map(|h| h.abs()).sum::<f32>());
        TruePeak {
            reach: sums.fold(1.0, f32::max),
            taps,
            recent: [[0.0; TAPS - 1 + CHUNK]; 2],
        }
    }

    pub fn reset(&mut self) {
        self.recent = [[0.0; TAPS - 1 + CHUNK]; 2];
    }

    /// The peak of each side over these samples. What cannot be over `known` is not looked
    /// at between the samples: for one who only wants the highest of all, the filters rest
    /// while the sound is under what it has reached already.
    pub fn run(&mut self, left: &[f32], right: &[f32], known: f32) -> [f32; 2] {
        let mut peaks = [0.0f32; 2];
        for ((recent, side), peak) in self.recent.iter_mut().zip([left, right]).zip(&mut peaks) {
            for x in side.chunks(CHUNK) {
                let n = x.len();
                recent[TAPS - 1..TAPS - 1 + n].copy_from_slice(x);
                let window = &recent[..TAPS - 1 + n];
                *peak = peak.max(loudest(x));
                if loudest(window) * self.reach > known {
                    for taps in &self.taps {
                        *peak = peak.max(highest(window, taps));
                    }
                }
                recent.copy_within(n..n + TAPS - 1, 0);
            }
        }
        peaks
    }
}

/// The largest magnitude; what is no number does not count.
#[inline]
fn loudest(x: &[f32]) -> f32 {
    let mut most = [0.0f32; LANES];
    let (eights, rest) = x.as_chunks::<LANES>();
    for eight in eights {
        for (most, x) in most.iter_mut().zip(eight) {
            *most = if x.abs() > *most { x.abs() } else { *most };
        }
    }
    let rest = rest.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    most.into_iter().fold(rest, f32::max)
}

/// The largest magnitude `taps` see along `window`.
#[inline]
fn highest(window: &[f32], taps: &[f32; TAPS]) -> f32 {
    let mut most = [0.0f32; LANES];
    along(window, taps, |_, found| {
        for (most, x) in most.iter_mut().zip(found) {
            *most = if *x > *most { *x } else { *most };
        }
    });
    most.into_iter().fold(0.0, f32::max)
}

/// The magnitudes `taps` see along `window`, up to eight at a time: `each` gets the place of
/// the first and all of them.
#[inline(always)]
pub(super) fn along<const TAPS: usize>(
    window: &[f32],
    taps: &[f32; TAPS],
    mut each: impl FnMut(usize, &[f32]),
) {
    let places = window.len() + 1 - TAPS;
    let mut at = 0;
    while at < places {
        let lanes = (places - at).min(LANES);
        let mut y = [0.0f32; LANES];
        if lanes == LANES {
            for (k, h) in taps.iter().enumerate() {
                let x: &[f32; LANES] = window[at + k..at + k + LANES].try_into().expect("8 long");
                for (y, x) in y.iter_mut().zip(x) {
                    *y += x * h;
                }
            }
        } else {
            for (lane, y) in y[..lanes].iter_mut().enumerate() {
                let x = &window[at + lane..at + lane + TAPS];
                *y = x.iter().zip(taps).map(|(x, h)| x * h).sum();
            }
        }
        each(at, &y.map(f32::abs)[..lanes]);
        at += lanes;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(x: f32) -> f64 {
        20.0 * (x as f64).log10()
    }

    /// The reading of a sine of amplitude 1 in the middle of a long stretch, over all
    /// phases it can have against the samples.
    fn reading(hz: f64, rate: f64) -> (f64, f64) {
        let mut range = (f64::MAX, f64::MIN);
        for step in 0..50 {
            let cycles = |i: usize| hz / rate * i as f64 + step as f64 / 50.0;
            let x: Vec<f32> = (0..400)
                .map(|i| (std::f64::consts::TAU * cycles(i)).sin() as f32)
                .collect();
            let mut reader = TruePeak::new();
            reader.run(&x[..200], &x[..200], 0.0);
            let got = db(reader.run(&x[200..], &x[200..], 0.0)[0]);
            range = (range.0.min(got), range.1.max(got));
        }
        range
    }

    #[test]
    fn a_tone_reads_its_own_height_wherever_the_samples_fall() {
        for (hz, rate, low) in [
            (997.0, 48_000.0, 0.02),
            (10_000.0, 48_000.0, 0.05),
            (15_000.0, 48_000.0, 0.09),
            (20_000.0, 48_000.0, 0.15),
            (12_000.0, 44_100.0, 0.06),
            (20_000.0, 96_000.0, 0.05),
        ] {
            let (least, most) = reading(hz, rate);
            assert!(
                least > -low && most < 0.03,
                "{hz} Hz at {rate}: {least:.3} to {most:.3} dB"
            );
        }
    }

    #[test]
    fn the_blocks_make_no_difference_and_neither_does_what_is_known() {
        let mut seed = 1u32;
        let x: Vec<f32> = (0..5_000)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
                    + (i as f32 * 0.7).sin() * (i as f32 / 5_000.0)
            })
            .collect();
        let whole = TruePeak::new().run(&x, &x[..], 0.0);
        let (mut pieces, mut resting) = ([0.0f32; 2], [0.0f32; 2]);
        let (mut a, mut b) = (TruePeak::new(), TruePeak::new());
        let mut at = 0;
        for size in [128, 97, 128, 31, 3].into_iter().cycle() {
            if at >= x.len() {
                break;
            }
            let piece = &x[at..(at + size).min(x.len())];
            for (most, got) in pieces.iter_mut().zip(a.run(piece, piece, 0.0)) {
                *most = most.max(got);
            }
            let known = resting[0];
            for (most, got) in resting.iter_mut().zip(b.run(piece, piece, known)) {
                *most = most.max(got);
            }
            at += size;
        }
        for got in [pieces, resting] {
            assert!(
                (db(got[0]) - db(whole[0])).abs() < 1e-4,
                "{got:?} {whole:?}"
            );
        }
    }

    #[test]
    fn garbage_is_over_after_a_moment() {
        let mut reader = TruePeak::new();
        reader.run(&[f32::NAN, f32::INFINITY, 0.1], &[0.0; 3], 0.0);
        reader.run(&[0.0; 32], &[0.0; 32], 0.0);
        assert_eq!(reader.run(&[0.0; 32], &[0.0; 32], 0.0), [0.0; 2]);
    }
}
