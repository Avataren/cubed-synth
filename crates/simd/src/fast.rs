//! The larger and the smaller of two numbers by one comparison: an instruction on x86-64 and in a
//! browser alike. `f32::max` and `f32::min` have a rule for NaN that wasm has no instruction for, so
//! there they become two comparisons and keep a loop from becoming a vector loop.
//!
//! The results are std's, but for one case: if `bound` is NaN, so is the result, where std gives `x`.
//! A NaN in `x` gives `bound`, as in std. So the number that may be anything comes first, and the
//! limit it is held to second. (Of a zero and a negative zero either may come out, as in std.)

/// `x`, but not under `bound`.
#[inline(always)]
pub fn max(x: f32, bound: f32) -> f32 {
    if x > bound {
        x
    } else {
        bound
    }
}

/// `x`, but not over `bound`.
#[inline(always)]
pub fn min(x: f32, bound: f32) -> f32 {
    if x < bound {
        x
    } else {
        bound
    }
}

/// [`max`] and [`min`] behind the number they hold, as in `x.at_least(0.0).at_most(1.0)`.
pub trait Bounded: Copy {
    /// [`max`]: this, but not under `bound`.
    fn at_least(self, bound: Self) -> Self;
    /// [`min`]: this, but not over `bound`.
    fn at_most(self, bound: Self) -> Self;
}

macro_rules! bounded {
    ($($t:ty)*) => {$(
        impl Bounded for $t {
            #[inline(always)]
            fn at_least(self, bound: $t) -> $t {
                if self > bound { self } else { bound }
            }
            #[inline(always)]
            fn at_most(self, bound: $t) -> $t {
                if self < bound { self } else { bound }
            }
        }
    )*};
}
bounded!(f32 f64);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_stds_but_for_a_bound_that_is_no_number() {
        let numbers = [
            f32::NEG_INFINITY,
            -1e30,
            -1.0,
            -1e-40,
            -0.0,
            0.0,
            1e-40,
            0.5,
            1.0,
            1e30,
            f32::INFINITY,
        ];
        for bound in numbers {
            for x in numbers {
                assert_eq!(max(x, bound), x.max(bound), "{x} {bound}");
                assert_eq!(min(x, bound), x.min(bound), "{x} {bound}");
            }
            assert_eq!(max(f32::NAN, bound), bound);
            assert_eq!(min(f32::NAN, bound), bound);
        }
        assert!(max(1.0, f32::NAN).is_nan() && min(1.0, f32::NAN).is_nan());
        assert_eq!(f32::NAN.at_least(-1.0).at_most(1.0), -1.0);
        assert_eq!(3.0f64.at_least(-1.0).at_most(1.0), 1.0);
    }
}
