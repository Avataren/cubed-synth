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
    }
}
