//! The end of the tube that is open: a row of tone holes, or a bell.

use super::super::kit::{self, sin_cycle};

/// `tan(pi x)` for `x` from 0 to 0.49.
#[inline]
pub fn tangent(x: f32) -> f32 {
    sin_cycle(0.5 * x) / sin_cycle(0.5 * x + 0.25)
}

/// A value that moves in a straight line from tick to tick.
#[derive(Clone, Copy, Default)]
pub struct Ramp {
    pub value: f32,
    step: f32,
}

impl Ramp {
    /// Will be at `target` after `1 / each` frames; at once if it is to `jump`.
    pub fn aim(&mut self, target: f32, each: f32, jump: bool) {
        if jump {
            self.value = target;
        }
        self.step = (target - self.value) * each;
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        self.value += self.step;
        self.value
    }
}

/// The logarithm to the base 2 of a number above 0, exact to 0.000001. (Every tick asks for nine
/// of them.)
#[inline]
pub fn log2(x: f32) -> f32 {
    let bits = x.max(f32::MIN_POSITIVE).to_bits();
    // Between the roots of 1/2 and 2, and the power of two that was taken off.
    let whole = (bits.wrapping_sub(0x3f35_04f3) as i32) >> 23;
    let m = f32::from_bits(bits.wrapping_sub((whole as u32) << 23));
    let t = (m - 1.0) / (m + 1.0);
    let s = t * t;
    let row = 1.0 + s * (0.333_333_33 + s * (0.2 + s * 0.142_857_14));
    whole as f32 + 2.0 * std::f32::consts::LOG2_E * t * row
}

/// Two poles in the form that stays stable however fast they are moved (Zavalishin, "The Art
/// of VA Filter Design").
#[derive(Clone, Copy, Default)]
pub struct Poles {
    g: f32,
    k: f32,
    a: [f32; 3],
    s: [f32; 2],
}

impl Poles {
    pub fn set(&mut self, hz: f32, q: f32, rate: f32) {
        self.g = tangent((hz / rate).max(1e-5).min(0.45));
        self.k = 1.0 / q;
        let one = 1.0 / (1.0 + self.g * (self.g + self.k));
        self.a = [one, self.g * one, self.g * self.g * one];
    }

    /// What is below the poles, about them (times `1/Q`), and above.
    #[inline(always)]
    pub fn run(&mut self, x: f32) -> (f32, f32, f32) {
        let v = x - self.s[1];
        let band = self.a[0] * self.s[0] + self.a[1] * v;
        let low = self.s[1] + self.a[1] * self.s[0] + self.a[2] * v;
        self.s = [2.0 * band - self.s[0], 2.0 * low - self.s[1]];
        let band = self.k * band;
        (low, band, x - band - low)
    }

    /// The same in two halves, for a loop that has to go fast: what is below the poles is this
    /// and `now() * x`, and `take` the state after it.
    #[inline(always)]
    pub fn before(&self) -> f32 {
        self.s[1] + self.a[1] * self.s[0] - self.a[2] * self.s[1]
    }

    pub fn now(&self) -> f32 {
        self.a[2]
    }

    #[inline(always)]
    pub fn take(&mut self, x: f32, low: f32) {
        let band = self.a[0] * self.s[0] + self.a[1] * (x - self.s[1]);
        self.s = [2.0 * band - self.s[0], 2.0 * low - self.s[1]];
    }

    pub fn clear(&mut self) {
        self.s = [0.0; 2];
    }

    pub fn flush(&mut self) {
        kit::flush(&mut self.s);
    }
}

/// The row of open holes: waves below its cutoff turn back, those above go out.
///
/// Every hole lets some of the wave out, and to a slow wave the first one is the end of the
/// tube; a wave that is quicker than the air in the holes can follow runs past all of them.
/// (Benade, "Fundamentals of Musical Acoustics", 1976.) Here it is three poles: what they
/// let through comes back, the rest is what is heard. A slow wave moves the air in the holes
/// less and less, so the sound falls towards the lows as well.
#[derive(Clone, Copy, Default)]
pub struct Holes {
    poles: Poles,
    third: f32,
    third_c: f32,
    third_g: f32,
    /// How much of the lows gets out: the bell.
    pub bell: f32,
}

impl Holes {
    /// `focus` is how sharp the cutoff is, from 0 (Butterworth's three poles) to 1
    /// (Chebyshev's with half a decibel of ripple). No wave comes back larger than it went.
    pub fn set(&mut self, hz: f32, focus: f32, bell: f32, rate: f32) {
        self.poles
            .set(hz * (1.0 - 0.084 * focus), 1.0 + 0.707 * focus, rate);
        let third = hz * (1.0 - focus * (0.763 - 0.3 * focus));
        self.third_g = tangent((third / rate).min(0.45));
        self.third_c = self.third_g / (1.0 + self.third_g);
        self.bell = bell;
    }

    /// What comes back and what goes out of `x`.
    #[inline(always)]
    pub fn run(&mut self, x: f32) -> (f32, f32) {
        let (low, band, high) = self.poles.run(x);
        let v = (low - self.third) * self.third_c;
        let back = self.third + v;
        self.third = back + v;
        (back, high + self.bell * (band + low - back))
    }

    /// What comes back of a wave at `hz`: its size and by how much of a turn it is late.
    pub fn back(&self, hz: f32, rate: f32) -> (f32, f32) {
        let (re, im) = self.below(tangent((hz / rate).min(0.49)));
        let one = re * re + im * im;
        (1.0 / one.sqrt(), im.atan2(re))
    }

    /// One over the low-pass at a warped frequency.
    fn below(&self, t: f32) -> (f32, f32) {
        let (x, y) = (t / self.poles.g, t / self.third_g);
        let (re, im) = (1.0 - x * x, self.poles.k * x);
        (re - im * y, im + re * y)
    }

    pub fn clear(&mut self) {
        self.poles.clear();
        self.third = 0.0;
    }

    pub fn flush(&mut self) {
        self.poles.flush();
        kit::flush(std::slice::from_mut(&mut self.third));
    }
}
