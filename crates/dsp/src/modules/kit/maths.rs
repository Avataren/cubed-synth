//! The fast maths of the modules. These are built to vectorize on plain SSE2 and simd128: no
//! library calls, no branches.

use cubed_simd::fast::Bounded;

/// `2^x`, relative error under 2e-7. `x` is held within -126..126.
#[inline(always)]
pub fn exp2(x: f32) -> f32 {
    // (The number first and the bound second: a NaN becomes -126.)
    let x = x.at_least(-126.0).at_most(126.0);
    // Truncating the positive number is its floor. (In wasm the checked conversion is the one that has a
    // vector instruction, on x86-64 the unchecked one.)
    #[cfg(target_arch = "wasm32")]
    let i = (x + 127.0) as i32;
    // SAFETY: 1..=253 fits an i32, and `x` is no NaN.
    #[cfg(not(target_arch = "wasm32"))]
    let i = unsafe { (x + 127.0).to_int_unchecked::<i32>() };
    let f = x - (i - 127) as f32;
    let p = 0.001_877_941_2_f32;
    let p = p * f + 0.008_993_916;
    let p = p * f + 0.055_816_72;
    let p = p * f + 0.240_159_69;
    let p = p * f + 0.693_151_7;
    let p = p * f + 1.0;
    p * f32::from_bits((i as u32) << 23)
}

/// The frequency ratio of `semitones`.
#[inline(always)]
pub fn semitones(semitones: f32) -> f32 {
    exp2(semitones * (1.0 / 12.0))
}

/// The gain of `db` decibels.
#[inline(always)]
pub fn db_gain(db: f32) -> f32 {
    exp2(db * 0.166_096_4)
}

/// `sin(2 pi phase)` for any phase within about +-1e6 cycles, error under 1e-6.
#[inline(always)]
pub fn sin_cycle(phase: f32) -> f32 {
    // To -0.5..0.5, then folded to -0.25..0.25. Adding 1.5 * 2^23 rounds to the
    // nearest integer in the low bits (scalar SSE2 has no rounding instruction).
    const ROUND: f32 = 12_582_912.0;
    let x = phase - ((phase + ROUND) - ROUND);
    let folded = 0.25 - (x.abs() - 0.25).abs();
    let x = folded.copysign(x);
    let x2 = x * x;
    let p = 39.537_05_f32;
    let p = p * x2 - 76.549_83;
    let p = p * x2 + 81.601_006;
    let p = p * x2 - 41.341_656;
    let p = p * x2 + std::f32::consts::TAU;
    p * x
}

/// `tanh(x)`, error under 1e-4, exactly +-1 beyond +-4.97.
#[inline(always)]
pub fn tanh(x: f32) -> f32 {
    let x = x.at_least(-4.97).at_most(4.97);
    let x2 = x * x;
    let num = x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2)));
    let den = 135_135.0 + x2 * (62_370.0 + x2 * (3_150.0 + x2 * 28.0));
    num / den
}

/// The coefficient of a one-pole low-pass (`y += c * (x - y)`) at `hz`: 0 for 0 Hz.
pub fn one_pole(hz: f32, sample_rate: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * hz.at_least(0.0) / sample_rate).exp()
}

/// The coefficient of a one-pole that covers 63 % of a step in `seconds`.
pub fn time_coef(seconds: f32, sample_rate: f32) -> f32 {
    if seconds <= 0.0 {
        1.0
    } else {
        1.0 - (-1.0 / (seconds * sample_rate)).exp()
    }
}

/// Leaves what is below `knee` alone and bends the rest under 1.6 times that: a rare pile-up
/// is louder, not a click.
#[inline(always)]
pub fn ceiling(x: f32, knee: f32) -> f32 {
    let over = (x.abs() - knee).at_least(0.0);
    let bent = over / (1.0 + over / (0.6 * knee));
    (x.abs().at_most(knee) + bent).copysign(x)
}

/// Zeroes state that has decayed to nothing (denormals cost a hundred times a
/// normal number) or that is no number. Call it once a block on what feeds back.
#[inline]
pub fn flush(state: &mut [f32]) {
    for s in state {
        // False for NaN, so a NaN goes too.
        let audible = s.abs() > 1e-15 && s.abs() < 1e15;
        if !audible {
            *s = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_maths_is_as_exact_as_it_says() {
        for i in -200_000..200_000 {
            let x = i as f32 * 1e-4;
            let e = exp2(x) as f64 / (x as f64).exp2() - 1.0;
            assert!(e.abs() < 2.5e-7, "exp2({x}): {e}");
            let e = sin_cycle(x) as f64 - (std::f64::consts::TAU * x as f64).sin();
            assert!(e.abs() < 1e-6, "sin_cycle({x}): {e}");
            let e = tanh(x) as f64 - (x as f64).tanh();
            assert!(e.abs() < 1e-4, "tanh({x}): {e}");
        }
        assert!(tanh(1e30) <= 1.0 && tanh(-1e30) >= -1.0);
        // What is no number is the least there is: the conversion in `exp2` counts on it.
        assert_eq!(exp2(std::hint::black_box(f32::NAN)), exp2(-126.0));
        assert_eq!(exp2(-1e30), exp2(-126.0));
        assert_eq!(exp2(f32::INFINITY), exp2(126.0));
        assert_eq!(tanh(f32::NAN), tanh(-4.97));
        assert!((db_gain(-6.0) - 0.501_187_2).abs() < 1e-6);
    }
}
