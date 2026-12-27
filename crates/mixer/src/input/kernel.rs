//! Reads between the frames of what came in.

/// Zero crossings of the sinc to each side at least: 12 frames are a quarter of a millisecond.
const SIDE: f64 = 12.0;
/// Kaiser's beta: 70 dB down where the filter shuts.
const BETA: f64 = 6.8;
/// Places between two frames that have weights of their own; between those they are a straight
/// line.
const PLACES: usize = 256;

/// A windowed sinc for reading `rate_in` at `rate_out`: flat to four fifths of what both have
/// room for.
pub(super) struct Kernel {
    /// Weights to each side of a place; the number of all of them is a multiple of 4.
    side: usize,
    /// `PLACES + 1` rows of `2 * side`.
    weights: Vec<f32>,
}

/// The modified Bessel function of the first kind, order 0.
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..40 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

impl Kernel {
    pub fn new(rate_in: f64, rate_out: f64) -> Kernel {
        let shut = (rate_out / rate_in).min(1.0);
        let side = ((SIDE / shut).ceil() as usize).next_multiple_of(2);
        let window = |x: f64| {
            let inside = (1.0 - (x / side as f64).powi(2)).max(0.0);
            bessel(BETA * inside.sqrt()) / bessel(BETA)
        };
        let sinc = |x: f64| {
            let angle = std::f64::consts::PI * x * shut;
            if angle.abs() < 1e-9 {
                1.0
            } else {
                angle.sin() / angle
            }
        };
        let mut weights = Vec::with_capacity((PLACES + 1) * 2 * side);
        for place in 0..=PLACES {
            let part = place as f64 / PLACES as f64;
            let at = |k: usize| k as f64 - (side - 1) as f64 - part;
            let row: Vec<f64> = (0..2 * side).map(|k| sinc(at(k)) * window(at(k))).collect();
            // Every place is as loud as every other.
            let sum: f64 = row.iter().sum();
            weights.extend(row.iter().map(|w| (w / sum) as f32));
        }
        Kernel { side, weights }
    }

    /// How many frames after a place it has to know (and as many before).
    pub fn side(&self) -> usize {
        self.side
    }

    /// Each channel at `at`, a place in `frames` at least `side` from both ends.
    #[inline]
    pub fn read<const N: usize>(&self, frames: [&[f32]; N], at: f64) -> [f32; N] {
        let whole = at.floor();
        let place = (at - whole) * PLACES as f64;
        let row = place as usize;
        let part = (place - row as f64) as f32;
        let n = 2 * self.side;
        let (a, b) = self.weights[row * n..(row + 2) * n].split_at(n);
        let first = whole as usize + 1 - self.side;
        let mut out = [0.0; N];
        for (out, frames) in out.iter_mut().zip(frames) {
            let mut sums = [0.0f32; 4];
            let frames = frames[first..first + n].as_chunks::<4>().0;
            let weights = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
            for (x, (a, b)) in frames.iter().zip(weights) {
                for i in 0..4 {
                    sums[i] += x[i] * (a[i] + (b[i] - a[i]) * part);
                }
            }
            *out = sums.iter().sum();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How loud a tone comes out at every place between two frames: the least and the most, dB.
    fn through(rate_in: f64, rate_out: f64, hz: f64) -> (f64, f64) {
        let kernel = Kernel::new(rate_in, rate_out);
        let turn = std::f64::consts::TAU * hz / rate_in;
        let tone = |part: f64| -> Vec<f32> {
            (0..200)
                .map(|i| (turn * f64::from(i) + part).sin() as f32)
                .collect()
        };
        let (sin, cos) = (tone(0.0), tone(std::f64::consts::FRAC_PI_2));
        let loud = |i: usize| {
            let [s, c] = kernel.read([&sin, &cos], 90.0 + i as f64 * 0.0137);
            20.0 * f64::from(s.hypot(c)).log10()
        };
        let all = (0..1_000).map(loud);
        all.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)))
    }

    #[test]
    fn every_place_between_two_frames_is_as_bright() {
        for (rate_in, rate_out) in [
            (48_000.0, 48_000.0),
            (44_100.0, 48_000.0),
            (96_000.0, 48_000.0),
        ] {
            for hz in [50.0, 1_000.0, 10_000.0, 16_000.0] {
                let (least, most) = through(rate_in, rate_out, hz);
                assert!(
                    least > -0.1 && most < 0.05,
                    "{rate_in} {hz}: {least} to {most} dB"
                );
            }
        }
        // What the output has no room for does not come back as another tone.
        assert!(through(96_000.0, 48_000.0, 33_000.0).1 < -60.0);
    }
}
