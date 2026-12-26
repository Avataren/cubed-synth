//! The oscillator: a saw that falls, and the square that one transistor makes of it.
//!
//! The saw runs from 12 V down to 5.5 V and jumps back. A PNP transistor sees it at its base; its
//! emitter hangs on a capacitor of 1 uF. As soon as the saw has fallen 0.6 V under the emitter the
//! transistor conducts and the output jumps up, to just under the emitter, and follows it: the
//! capacitor empties through the output's 10k, and that is the droop on the top of the square. When
//! the saw jumps back it closes, sharply, and the capacitor fills through 22k. So the square's width is
//! nowhere set: it is where what flows in and what flows out come even, a little more than half of the
//! period for low notes, half at 110 Hz and a third for high ones; and its rise is as slow as the saw's
//! fall through the few hundredths of a volt in which a transistor opens, dull for a low note, while its
//! fall is always sharp.
//!
//! The parts are those of Roland's service notes (R34-36, R45, C10, C11 round Q8), and a simulation of
//! them gives the height and the droop. The width of that simulation is a twentieth of a period too
//! small, beside the oscilloscope picture in the same notes and beside a recording: what sets it here
//! ([`OPENS`], [`RISE`]) was fitted to the recording.

use cubed_simd::fast;

/// Volts of the saw from top to bottom, and the top.
const FALL: f32 = 6.5;
const TOP: f32 = 12.0;
/// The transistor opens with the saw at this many volts under its emitter, and its collector stands
/// this far under the emitter when it is open. A transistor needs 0.6 V: so the saw of the instrument
/// that was recorded stands half a volt lower than the 12 and 5.5 V at Roland's picture say. Measured:
/// 0.11 V, give or take 0.02, fits ten of twelve stretches of notes from 65 to 215 Hz, 0.14 and 0.16 the
/// other two.
const OPENS: f32 = 0.11;
const DROP: f32 = 0.16;
/// The output's rest.
const REST: f32 = 5.333;
/// Seconds: 1 uF through 22k, and through 22k and 10k.
const FILL: f32 = 0.022;
const EMPTY: f32 = 0.006_875;
/// The 0.01 uF at the base keeps what the open transistor held it above the saw by, and loses it over
/// 110k: at high notes it opens later for that.
const KEEPS: f32 = 0.0011;
/// Half the width of the rise, in periods: the saw falls 85 mV from a tenth to nine tenths of it (the
/// middle of what fits the recorded notes, 75 to 110; 57 by the simulation). Under 50 Hz the base's
/// current grows too slowly to carry the output along, and it takes longer.
const RISE: f32 = 0.0142;
const SLOW: f32 = 50.0;
/// 2VT, and what is left of a volt between the oscillator and the ladder: 2.2k of 222.2k.
const UNIT: f32 = 0.0517;
const LEFT: f32 = 2.2 / 222.2;
/// The coupling's high-pass: 1 uF into 222k.
const COUPLING: f32 = 4.5;

pub struct Wave {
    /// Seconds of one step.
    step: f32,
    /// 0 at the top of the saw.
    phase: f32,
    /// Volts on the capacitor at the emitter.
    emitter: f32,
    /// Where in this period the square rises.
    rise: f32,
    width: f32,
    /// What a step leaves of the way to where the capacitor goes: closed and open.
    fill: f32,
    empty: f32,
    /// What the coupling holds: the square's middle.
    middle: f32,
    ease: f32,
}

/// A step that is spread over -1 to 1.
#[inline(always)]
fn spread(t: f32) -> f32 {
    let t = fast::min(fast::max(t, -1.0), 1.0);
    0.5 + t * (1.0 - 0.5 * t.abs())
}

impl Wave {
    /// For `rate` steps a second, starting somewhere in the period.
    pub fn new(rate: f32, phase: f32) -> Wave {
        Wave {
            step: 1.0 / rate,
            phase,
            emitter: 8.9,
            rise: 0.55,
            width: RISE,
            fill: 1.0 - (-1.0 / (FILL * rate)).exp(),
            empty: 1.0 - (-1.0 / (EMPTY * rate)).exp(),
            middle: 1.6,
            ease: COUPLING / rate,
        }
    }

    /// Where the emitter goes to while the transistor is open, for a period at `hz` that began to
    /// conduct with the saw at `saw` volts: its base takes some of it.
    fn low(&self, hz: f32) -> f32 {
        // (The base's 100k to a saw that is on average 1.5 V further down, and its 0.01 uF.)
        let base = 1.0 / 100_000.0 + 1e-8 * FALL * hz;
        let into = TOP / 22_000.0 + (REST + DROP) / 10_000.0 - base;
        into / (1.0 / 22_000.0 + 1.0 / 10_000.0)
    }

    /// Works out where the transistor opens in a period at `hz` that starts now.
    fn period(&mut self, hz: f32) {
        self.width = fast::min(RISE * (1.0 + (SLOW / hz).powi(4)), 0.06);
        // The capacitors go on meanwhile: a few steps to where the lines cross.
        let kept = fast::max(self.emitter - OPENS - (TOP - FALL), 0.0);
        let mut at = self.rise;
        for _ in 0..3 {
            let emitter = TOP - (TOP - self.emitter) * (-at / (hz * FILL)).exp();
            let base = kept * (-at / (hz * KEEPS)).exp();
            at = fast::min(fast::max((TOP + base - emitter + OPENS) / FALL, 0.05), 0.95);
        }
        self.rise = at;
    }

    /// The square as it is after it has played this note for a while.
    pub fn settle(&mut self, hz: f32) {
        let hz = fast::max(hz, 5.0);
        let low = self.low(hz);
        let mut middle = 0.0;
        for _ in 0..24 {
            self.period(hz);
            let open = (1.0 - self.rise) / hz;
            let top = TOP - (TOP - self.emitter) * (-self.rise / (hz * FILL)).exp();
            self.emitter = low + (top - low) * (-open / EMPTY).exp();
            let mean = low + (top - self.emitter) * EMPTY / open;
            middle = (mean - DROP - REST) * (1.0 - self.rise);
        }
        self.middle = middle;
    }

    /// One step at `hz`: from the saw (`square` 0) to the square (1), in the ladder's units. `corner` is
    /// how many steps a jump is spread over to either side, one and more: what is louder than the
    /// ladder can take loses the ends of the jump there, and what is left of it has to be as wide as a
    /// step still.
    #[inline(always)]
    pub fn next(&mut self, hz: f32, square: f32, corner: f32) -> f32 {
        let dt = hz * self.step;
        self.phase += dt;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
            self.period(hz);
        }
        // The corners of the jump, before and after it.
        let wide = fast::min(corner * dt, 0.2);
        let after = self.phase < wide;
        let before = self.phase > 1.0 - wide;
        let corner = if after {
            let t = 1.0 - self.phase / wide;
            -0.5 * t * t
        } else if before {
            let t = 1.0 - (1.0 - self.phase) / wide;
            0.5 * t * t
        } else {
            0.0
        };
        let saw = 0.5 - self.phase + corner;
        if square <= 0.0 {
            return saw * (FALL * LEFT / UNIT);
        }
        // Open from the rise to the jump.
        let open = self.phase >= self.rise;
        let (to, by) = if open {
            (self.low(hz), self.empty)
        } else {
            (TOP, self.fill)
        };
        self.emitter += by * (to - self.emitter);
        let height = self.emitter - DROP - REST;
        let up = spread((self.phase - self.rise) / fast::max(self.width, wide));
        let volts = height * (up - corner);
        self.middle += self.ease * (volts - self.middle);
        let pulse = volts - self.middle;
        (saw * FALL + square * (pulse - saw * FALL)) * (LEFT / UNIT)
    }

    /// Time that passed without a sound.
    pub fn rest(&mut self, seconds: f32, hz: f32) {
        self.phase = (self.phase + seconds * hz).fract();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The square's top, the width of its open part and its droop, in volts and periods.
    fn square(hz: f32) -> (f32, f32, f32) {
        let mut wave = Wave::new(192_000.0, 0.0);
        wave.settle(hz);
        let period = (192_000.0 / hz) as usize;
        let x: Vec<f32> = (0..20 * period)
            .map(|_| wave.next(hz, 1.0, 1.0) * UNIT / LEFT)
            .collect();
        let x = &x[18 * period..];
        let (low, high) = x
            .iter()
            .fold((9.0f32, -9.0f32), |(l, h), x| (l.min(*x), h.max(*x)));
        let open = x.iter().filter(|x| **x > 0.5 * (low + high)).count();
        // The level just before it closes.
        let end = (1..x.len()).find(|i| x[*i] < x[i - 1] - 0.3 * (high - low));
        let end = x[end.expect("it closes").saturating_sub(3)] - low;
        (high - low, open as f32 / x.len() as f32, end)
    }

    /// The width of a recorded TB-303's square ("The Sound of Roland TB-303 for Wikipedia", Wikimedia
    /// Commons, 2014): each from a fit of this wave, behind the filter, to the sizes and phases of 24
    /// partials of a steady stretch. Roland's picture in the service notes has 0.51 at 110 Hz.
    #[test]
    fn the_square_is_as_wide_as_the_instruments() {
        for (hz, width) in [
            (75.8, 0.521),
            (80.6, 0.514),
            (84.3, 0.518),
            (97.1, 0.516),
            (109.0, 0.503),
            (215.2, 0.449),
        ] {
            let is = square(hz).1;
            println!("{hz}: {is}, the instrument {width}");
            assert!((is - width).abs() < 0.012, "{hz}: {is}");
        }
    }

    /// Its height and its droop against the simulated circuit. (That is up to a twelfth higher: there
    /// the transistor opens later and finds its capacitor fuller.)
    #[test]
    fn the_square_droops_as_the_circuits() {
        for (hz, height, end) in [
            (65.4, 3.71, 2.65),
            (110.0, 3.59, 2.92),
            (220.0, 3.53, 3.19),
            (440.0, 3.62, 3.45),
            (880.0, 3.78, 3.71),
        ] {
            let is = square(hz);
            println!("{hz}: {is:?}, the circuit {height} {end}");
            assert!((is.0 / height - 0.96).abs() < 0.04, "{hz}: {is:?}");
            assert!((is.2 / is.0 - end / height).abs() < 0.06, "{hz}: {is:?}");
        }
    }

    #[test]
    fn it_starts_where_it_would_be_after_a_while() {
        for hz in [40.0, 110.0, 700.0] {
            let mut wave = Wave::new(96_000.0, 0.3);
            wave.settle(hz);
            let n = (96_000.0 / hz * 8.0) as usize;
            let mean = |w: &mut Wave| (0..n).map(|_| w.next(hz, 1.0, 1.0)).sum::<f32>() / n as f32;
            let first = mean(&mut wave);
            for _ in 0..60_000 {
                wave.next(hz, 1.0, 1.0);
            }
            let later = mean(&mut wave);
            assert!((first - later).abs() < 0.03, "{hz}: {first} {later}");
        }
    }
}
