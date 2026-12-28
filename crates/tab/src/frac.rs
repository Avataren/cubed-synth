//! Time as a fraction: a seventh of a quarter note has no whole number of ticks, and seven of
//! them are one exactly.

use std::cmp::Ordering;
use std::ops::{Add, Div, Mul, Sub};

/// The largest denominator. A damaged file can ask for a tuplet of 251 in one of 241; what goes
/// further is rounded to [`COARSE`] parts, so that no sum ever runs over.
const MOST: i128 = 1 << 32;
/// 2^10 * 3^3 * 5 * 7 * 11 * 13: every tuplet people write, down to 256ths.
const COARSE: i128 = 1024 * 27 * 5 * 7 * 11 * 13;
/// Longer than any music, in either direction.
const FAR: i128 = 1 << 30;

/// A fraction in its lowest terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Frac {
    n: i64,
    d: i64,
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs().max(1)
}

impl Frac {
    pub const ZERO: Frac = Frac { n: 0, d: 1 };

    /// `n / d`; something over nothing is nothing.
    pub fn new(n: i64, d: i64) -> Frac {
        Frac::of(n as i128, d as i128)
    }

    pub fn whole(n: i64) -> Frac {
        Frac::new(n, 1)
    }

    fn of(n: i128, d: i128) -> Frac {
        if d == 0 {
            return Frac::ZERO;
        }
        let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
        let by = gcd(n, d);
        let (mut n, mut d) = (n / by, d / by);
        if d > MOST {
            n = (n as f64 / d as f64 * COARSE as f64).round() as i128;
            let by = gcd(n, COARSE);
            (n, d) = (n / by, COARSE / by);
        }
        if n.abs() / d >= FAR {
            (n, d) = (FAR * n.signum(), 1);
        }
        Frac {
            n: n as i64,
            d: d as i64,
        }
    }

    pub fn numerator(self) -> i64 {
        self.n
    }

    pub fn denominator(self) -> i64 {
        self.d
    }

    pub fn is_zero(self) -> bool {
        self.n == 0
    }

    /// The nearest whole number, halves up.
    pub fn round(self) -> i64 {
        let (n, d) = (self.n as i128, self.d as i128);
        (2 * n + d).div_euclid(2 * d) as i64
    }

    pub fn to_f64(self) -> f64 {
        self.n as f64 / self.d as f64
    }
}

impl From<i64> for Frac {
    fn from(n: i64) -> Frac {
        Frac::whole(n)
    }
}

impl Add for Frac {
    type Output = Frac;
    fn add(self, o: Frac) -> Frac {
        let (a, b) = (self.n as i128, o.n as i128);
        let (c, d) = (self.d as i128, o.d as i128);
        Frac::of(a * d + b * c, c * d)
    }
}

impl Sub for Frac {
    type Output = Frac;
    fn sub(self, o: Frac) -> Frac {
        self + Frac { n: -o.n, d: o.d }
    }
}

impl Mul for Frac {
    type Output = Frac;
    fn mul(self, o: Frac) -> Frac {
        Frac::of(self.n as i128 * o.n as i128, self.d as i128 * o.d as i128)
    }
}

impl Div for Frac {
    type Output = Frac;
    fn div(self, o: Frac) -> Frac {
        Frac::of(self.n as i128 * o.d as i128, self.d as i128 * o.n as i128)
    }
}

impl PartialOrd for Frac {
    fn partial_cmp(&self, o: &Frac) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Frac {
    fn cmp(&self, o: &Frac) -> Ordering {
        (self.n as i128 * o.d as i128).cmp(&(o.n as i128 * self.d as i128))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_sevenths_are_one() {
        let one = Frac::new(4, 28);
        let sum = (0..7).fold(Frac::ZERO, |sum, _| sum + one);
        assert_eq!(sum, Frac::whole(1));
        assert_eq!((Frac::new(1, 2) * Frac::whole(3)).round(), 2);
        assert_eq!(Frac::new(-1, 2).round(), 0);
        assert_eq!(Frac::new(-7, 5).round(), -1);
        assert!(Frac::new(1, 3) < Frac::new(3, 8));
    }

    #[test]
    fn strange_tuplets_do_not_run_over() {
        let mut sum = Frac::ZERO;
        for d in (3..255).step_by(2) {
            for _ in 0..50 {
                sum = sum + Frac::new(1, d);
            }
        }
        let exact: f64 = (3..255).step_by(2).map(|d| 50.0 / d as f64).sum();
        assert!((sum.to_f64() - exact).abs() < 1e-3, "{sum:?} {exact}");
        let mut big = Frac::new(i64::MAX, 3);
        for _ in 0..100 {
            big = (big + big) * big;
        }
        assert!(big > Frac::ZERO);
    }
}
