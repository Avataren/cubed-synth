//! The curves of the equaliser as digital filters. See the module's docs.

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    LowCut,
    LowShelf,
    Bell,
    HighShelf,
    HighCut,
}

/// A second order digital filter: `b` over `1, a1, a2`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

/// An analogue one, highest power first, with 1 as its frequency.
struct Analogue {
    num: [f64; 3],
    den: [f64; 3],
}

impl Analogue {
    /// The squared magnitude at `w`.
    fn power(&self, w: f64) -> f64 {
        let part = |[a, b, c]: [f64; 3]| (c - a * w * w).powi(2) + (b * w).powi(2);
        part(self.num) / part(self.den)
    }

    /// The same filter at `hz` for sound at `rate`.
    fn sampled(&self, hz: f64, rate: f64) -> Biquad {
        use std::f64::consts::{FRAC_PI_2, PI};
        let w0 = 2.0 * PI * hz / rate;
        // e^(pole): the poles where a sampled decay has them.
        let [a, b, c] = self.den;
        let natural = w0 * (c / a).sqrt();
        let damping = b / (2.0 * (a * c).sqrt());
        let r = (-damping * natural).exp();
        let turn = (1.0 - damping * damping).abs().sqrt() * natural;
        let turn = if damping < 1.0 {
            turn.cos()
        } else {
            turn.cosh()
        };
        let (a1, a2) = (-2.0 * r * turn, r * r);
        // |H|^2 is a line in these three over the same in the b's, so three points
        // of the analogue response give the three numbers there.
        let den = [(1.0 + a1 + a2).powi(2), (1.0 - a1 + a2).powi(2), -4.0 * a2];
        let w = w0.min(FRAC_PI_2);
        let s = (0.5 * w).sin().powi(2);
        let c = 1.0 - s;
        let n0 = den[0] * self.power(0.0);
        let n1 = den[1] * self.power(PI / w0);
        let at = (den[0] * c + den[1] * s + den[2] * 4.0 * c * s) * self.power(w / w0);
        let n2 = (at - n0 * c - n1 * s) / (4.0 * c * s);
        // Back to a numerator, the one with its zeros inside the unit circle.
        let (n0, n1) = (n0.max(0.0).sqrt(), n1.max(0.0).sqrt());
        let half = 0.5 * (n0 + n1);
        let b0 = 0.5 * (half + (half * half + n2).max(0.0).sqrt());
        Biquad {
            b: [b0, 0.5 * (n0 - n1), -n2 / (4.0 * b0)],
            a: [a1, a2],
        }
    }
}

impl Biquad {
    /// `q` is a bell's Q. A shelf and a cut have it against the Q that bends without
    /// a hump: 1 is `sqrt(1/2)`.
    pub fn design(kind: Kind, hz: f64, db: f64, q: f64, rate: f64) -> Biquad {
        const FLAT: f64 = std::f64::consts::SQRT_2;
        // The square root of the gain, of a boost: a cut is its inverse.
        let a = 10f64.powf(db.abs() / 40.0);
        let shelf = |hz: f64| {
            let b = a.sqrt() * FLAT / q;
            Analogue {
                num: [a, a * b, a * a],
                den: [a, b, 1.0],
            }
            .sampled(hz, rate)
        };
        match kind {
            Kind::Bell => {
                let bell = Analogue {
                    num: [1.0, a / q, 1.0],
                    den: [1.0, 1.0 / (a * q), 1.0],
                }
                .sampled(hz, rate);
                bell.inverse_if(db < 0.0)
            }
            Kind::LowShelf => shelf(hz).inverse_if(db < 0.0),
            // A boost above is a boost everywhere and a cut below.
            Kind::HighShelf => {
                let gain = if db < 0.0 { 1.0 / (a * a) } else { a * a };
                let mut high = shelf(hz).inverse_if(db > 0.0);
                high.b.iter_mut().for_each(|b| *b *= gain);
                high
            }
            Kind::HighCut => Analogue {
                num: [0.0, 0.0, 1.0],
                den: [1.0, FLAT / q, 1.0],
            }
            .sampled(hz, rate),
            // So far down that the two designs are one.
            Kind::LowCut => {
                let g = (std::f64::consts::PI * hz / rate).tan();
                let k = FLAT / q;
                let a0 = 1.0 + g * (g + k);
                Biquad {
                    b: [1.0 / a0, -2.0 / a0, 1.0 / a0],
                    a: [2.0 * (g * g - 1.0) / a0, (1.0 + g * (g - k)) / a0],
                }
            }
        }
    }

    fn inverse_if(self, inverse: bool) -> Biquad {
        if !inverse {
            return self;
        }
        let [b0, b1, b2] = self.b;
        let [a1, a2] = self.a;
        Biquad {
            b: [1.0 / b0, a1 / b0, a2 / b0],
            a: [b1 / b0, b2 / b0],
        }
    }

    /// The same filter as a state variable filter (Andrew Simper's), which keeps
    /// its precision in `f32` at any frequency and stays calm while its
    /// coefficients move: `[a1, a2, a3, m0, m1, m2]`.
    pub fn state_variable(&self) -> [f64; 6] {
        let [b0, b1, b2] = self.b;
        let [a1, a2] = self.a;
        let scale = 4.0 / (1.0 - a1 + a2);
        let g = ((1.0 + a1 + a2) / (1.0 - a1 + a2)).max(1e-18).sqrt();
        let k = (1.0 - a2) * scale / (2.0 * g);
        // The numerator as so much of the input, the band-pass and the low-pass:
        // compared at half the sample rate, between its ends, and at 0 Hz.
        let m0 = (b0 - b1 + b2) * scale / 4.0;
        let m1 = (b0 - b2) * scale / (2.0 * g) - m0 * k;
        let m2 = (b0 + b1 + b2) * scale / (4.0 * g * g) - m0;
        let c1 = 1.0 / (1.0 + g * (g + k));
        [c1, g * c1, g * g * c1, m0, m1, m2]
    }
}

/// The most sections a cut has: 48 dB an octave.
pub(super) const SECTIONS: usize = 4;
/// How many of them each choice of the slope takes.
pub(super) const SLOPES: [usize; 3] = [1, 2, SECTIONS];

/// The Q of section `index` of a Butterworth cut of `count` sections, as
/// [`Biquad::design`] takes it.
pub(super) fn butterworth(count: usize, index: usize) -> f64 {
    if count < 2 {
        return 1.0;
    }
    let turn = (2 * (count - index) - 1) as f64 / (4 * count) as f64;
    std::f64::consts::FRAC_1_SQRT_2 / (std::f64::consts::PI * turn).sin()
}
