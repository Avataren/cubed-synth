//! What stands between the chip and the socket: a converter that keeps nine digits and an
//! exponent, and a filter that takes a little from the top.

use super::laws::CHIP_RATE;

/// The digits of a number that the YM3012 converter keeps, behind the first.
const KEPT: u32 = !0 << 15;
const CUT: u32 = !KEPT;

/// The converter's output for a run of the chip's samples. `full` is one operator at full level;
/// below a sixteenth of it the steps get no smaller. What does not fit is cut off, downwards
/// on both sides of nothing. (The format is in the chip's data sheet; that the chip cuts and
/// does not round, and where its smallest step is, in the study of its die.)
pub fn convert(out: &mut [f32], full: f32) {
    /// A number in whose steps the smallest ones are: 8,192 for `full`.
    const STEPS: f32 = 1.5 * 1_024.0;
    /// A little less than half a step: what is a whole number of them stays one.
    const HALF: f32 = 0.49 / 8_192.0;
    let into = 1.0 / full;
    for x in out {
        let y = *x * into;
        let bits = y.to_bits();
        let below = ((bits as i32) >> 31) as u32 & CUT;
        let y = f32::from_bits((bits + below) & KEPT);
        *x = (y - HALF + STEPS - STEPS) * full;
    }
}

/// Takes from the top what the instrument's output does: nothing up to 3 kHz, 0.8 dB at 6 kHz,
/// 1.5 at 9 kHz, 4 at 13 kHz and 9 at 17 kHz. A second-order low pass has this within 0.2 dB
/// (rms) of the noise in two recordings of a TX81Z against the chip's own arithmetic.
#[derive(Clone, Copy)]
pub struct Darken {
    b: f32,
    a: [f32; 2],
    kept: [f32; 2],
}

impl Darken {
    pub fn new() -> Darken {
        const CORNER: f64 = 13_750.0;
        const Q: f64 = 0.6;
        let turn = 2.0 * std::f64::consts::PI * CORNER / CHIP_RATE;
        let wide = turn.sin() / (2.0 * Q);
        let all = 1.0 + wide;
        Darken {
            b: (0.5 * (1.0 - turn.cos()) / all) as f32,
            a: [
                (-2.0 * turn.cos() / all) as f32,
                ((1.0 - wide) / all) as f32,
            ],
            kept: [0.0; 2],
        }
    }

    pub fn clear(&mut self) {
        self.kept = [0.0; 2];
    }

    pub fn run(&mut self, out: &mut [f32]) {
        let (b, [a1, a2]) = (self.b, self.a);
        let [mut one, mut two] = self.kept;
        for x in out {
            let push = b * *x;
            let y = push + one;
            one = 2.0 * push - a1 * y + two;
            two = push - a2 * y;
            *x = y;
        }
        self.kept = [one, two];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_nine_digits_and_cuts_downwards() {
        let after = |x: f32| {
            let mut one = [0.45 * x];
            convert(&mut one, 0.45);
            one[0] / 0.45
        };
        for (from, to) in [
            (0.0, 0.0),
            // Steps of a 512th up to full, of a 256th above.
            (0.7, 358.0 / 512.0),
            (-0.7, -359.0 / 512.0),
            (1.5, 1.5),
            (1.501, 1.5),
            (-0.126, -65.0 / 512.0 + 2.0 / 4_096.0),
            // The smallest are an 8,192nd.
            (0.01, 81.0 / 8_192.0),
            (-0.01, -82.0 / 8_192.0),
            (0.000_1, 0.0),
        ] {
            assert!((after(from) - to).abs() < 1e-6, "{from}: {}", after(from));
        }
    }

    #[test]
    fn the_top_is_as_dark_as_in_the_recordings() {
        for (hz, down) in [
            (1_000.0, 0.0),
            (5_990.0, 0.6),
            (8_470.0, 1.3),
            (11_990.0, 3.0),
            (15_100.0, 5.5),
        ] {
            let mut filter = Darken::new();
            let turn = 2.0 * std::f64::consts::PI * hz / CHIP_RATE;
            let mut x: Vec<f32> = (0..20_000)
                .map(|i| (turn * i as f64).sin() as f32)
                .collect();
            filter.run(&mut x);
            let power = x[4_000..].iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / 16_000.0;
            let is = -10.0 * (2.0 * power).log10();
            assert!((is - down).abs() < 0.5, "{hz} Hz: {is:.2} dB");
        }
    }
}
