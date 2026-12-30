//! State variable filters in a row, for a stereo sound (Andrew Simper's form): precise in
//! `f32` at any frequency, and calm while the coefficients move. [`equalizer`](super::equalizer)
//! and [`filter`](super::filter) are made of them.
//!
//! ```text
//! v3 = x - s2          s1 = 2 v1 - s1
//! v1 = a1 s1 + a2 v3   s2 = 2 v2 - s2
//! v2 = s2 + a2 s1 + a3 v3
//! y = m0 x + m1 v1 + m2 v2
//! ```

use cubed_simd::Simd;

use super::kit;

/// `[a1, a2, a3, m0, m1, m2]`.
pub(super) type Coefs = [f32; 6];

/// Passes everything on.
pub(super) const THROUGH: Coefs = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// The left and the right side, and two lanes that stay empty.
type Sides = Simd<f32, 4>;

/// One filter.
#[derive(Clone, Copy)]
pub(super) struct Section {
    pub coefs: Coefs,
    /// What each frame adds to them while they move.
    slope: Coefs,
    /// The two integrators, each of the left and the right side.
    state: [[f32; 2]; 2],
}

impl Default for Section {
    fn default() -> Section {
        Section {
            coefs: THROUGH,
            slope: [0.0; 6],
            state: [[0.0; 2]; 2],
        }
    }
}

impl Section {
    /// Stands at `coefs`.
    pub fn hold(&mut self, coefs: Coefs) {
        self.coefs = coefs;
        self.slope = [0.0; 6];
    }

    /// Goes to `coefs` in a straight line, over `frames` frames.
    pub fn head_for(&mut self, coefs: Coefs, frames: usize) {
        self.slope = std::array::from_fn(|i| (coefs[i] - self.coefs[i]) * (1.0 / frames as f32));
    }

    pub fn silence(&mut self) {
        self.state = [[0.0; 2]; 2];
    }

    /// See [`kit::flush`].
    pub fn flush(&mut self) {
        self.state.iter_mut().for_each(|s| kit::flush(s));
    }
}

/// The sound through at most `N` sections, one after the other. Only while they are `moving` do
/// the coefficients take their slopes.
pub(super) fn run<'a, const N: usize>(
    sections: impl Iterator<Item = &'a mut Section>,
    left: &mut [f32],
    right: &mut [f32],
    moving: bool,
) {
    // One frame through all the sections and then the next: a section waits for its last
    // frame, and while it does the others have work.
    let mut chain = [([Sides::splat(0.0); 6], [Sides::splat(0.0); 2]); N];
    let mut slopes = [[Sides::splat(0.0); 6]; N];
    let mut used: [Option<&mut Section>; N] = std::array::from_fn(|_| None);
    let mut count = 0;
    for (section, place) in sections.zip(&mut used) {
        let state = section
            .state
            .map(|[l, r]| Sides::from_array([l, r, 0.0, 0.0]));
        chain[count] = (section.coefs.map(Sides::splat), state);
        slopes[count] = section.slope.map(Sides::splat);
        *place = Some(section);
        count += 1;
    }
    let (chain, slopes) = (&mut chain[..count], &slopes[..count]);
    let two = Sides::splat(2.0);
    for (l, r) in left.iter_mut().zip(right) {
        let mut x = Sides::from_array([*l, *r, 0.0, 0.0]);
        if moving {
            for ((coefs, _), slopes) in chain.iter_mut().zip(slopes) {
                for (c, slope) in coefs.iter_mut().zip(slopes) {
                    *c += *slope;
                }
            }
        }
        for ([a1, a2, a3, m0, m1, m2], [s1, s2]) in chain.iter_mut() {
            let v3 = x - *s2;
            let v1 = *a1 * *s1 + *a2 * v3;
            let v2 = *s2 + *a2 * *s1 + *a3 * v3;
            *s1 = two * v1 - *s1;
            *s2 = two * v2 - *s2;
            x = *m0 * x + *m1 * v1 + *m2 * v2;
        }
        [*l, *r, ..] = x.to_array();
    }
    for (section, (coefs, state)) in used.into_iter().flatten().zip(chain) {
        section.coefs = coefs.map(|c| c.to_array()[0]);
        section.state = state.map(|s| [s.to_array()[0], s.to_array()[1]]);
    }
}

/// The gain in dB of a sine that turns `turn` times a sample (its frequency over the
/// rate).
pub(super) fn response(coefs: &Coefs, turn: f64) -> f64 {
    let [a1, a2, a3, m0, m1, m2] = coefs.map(|c| c as f64);
    // The filter as a state that a matrix moves on: s' = A s + B x, y = C s + D x.
    let a = [[2.0 * a1 - 1.0, -2.0 * a2], [2.0 * a2, 1.0 - 2.0 * a3]];
    let b = [2.0 * a2, 2.0 * a3];
    let c = [m1 * a1 + m2 * a2, m2 * (1.0 - a3) - m1 * a2];
    let d = m0 + m1 * a2 + m2 * a3;
    // H(z) = C (z - A)^-1 B + D, as one polynomial in z over another.
    let (trace, det) = (a[0][0] + a[1][1], a[0][0] * a[1][1] - a[0][1] * a[1][0]);
    let first = c[0] * b[0] + c[1] * b[1];
    let last = c[0] * (a[0][1] * b[1] - a[1][1] * b[0]) + c[1] * (a[1][0] * b[0] - a[0][0] * b[1]);
    let over = [d, first - d * trace, last + d * det];
    let under = [1.0, -trace, det];
    let (sin, cos) = (std::f64::consts::TAU * turn.max(0.0).min(0.5)).sin_cos();
    let (sin2, cos2) = (2.0 * sin * cos, cos * cos - sin * sin);
    let power =
        |[p, q, r]: [f64; 3]| (p * cos2 + q * cos + r).powi(2) + (p * sin2 + q * sin).powi(2);
    10.0 * (power(over) / power(under)).max(1e-30).log10()
}
