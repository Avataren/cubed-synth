//! Two clocks that nobody has set by each other: how many frames each had counted at a time.

/// How fast a [`Line`] turns to what it sees, in radians a second: over some three seconds. A
/// thread that is woken half a millisecond late moves it by a frame or two.
const TURN: f64 = 0.314;
/// The first counts after a new start: the line goes through the earliest of them, as a count
/// can come late but never early.
const FIRST: u32 = 8;
/// How far a clock may be from what it says.
const WRONG: f64 = 0.03;

/// A count of frames that grows with time, drawn as a straight line through what was seen of it:
/// it is seen in lumps, by threads that are woken a little late.
#[derive(Clone, Debug)]
pub(super) struct Line {
    at: f64,
    frames: f64,
    /// Frames a second, and what the device said it is.
    rate: f64,
    said: f64,
    seen: u32,
}

impl Line {
    pub fn new(rate: f64) -> Line {
        Line {
            at: 0.0,
            frames: 0.0,
            rate,
            said: rate,
            seen: 0,
        }
    }

    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// How many counts it goes through since it was started anew.
    pub fn seen(&self) -> u32 {
        self.seen
    }

    /// The count at a time, between those that were seen and after them.
    pub fn frames(&self, at: f64) -> f64 {
        self.frames + (at - self.at) * self.rate
    }

    /// The next count is a new start, as fast as before.
    pub fn begin_again(&mut self) {
        self.seen = 0;
    }

    /// Takes a count. One that is more than `slack` from the line starts it anew there (frames
    /// were lost, or a device stood still): false then.
    pub fn see(&mut self, at: f64, frames: f64, slack: f64) -> bool {
        let told = self.frames(at);
        let off = frames - told;
        let past = (at - self.at).max(0.0);
        self.at = at;
        if self.seen == 0 || off.abs() > slack {
            self.frames = frames;
            self.seen = 1;
            return false;
        }
        self.seen = self.seen.saturating_add(1);
        if self.seen <= FIRST {
            self.frames = told.max(frames);
            return true;
        }
        let turn = (TURN * past).min(0.2);
        let weight = (1.5 * turn).max(1.0 / f64::from(self.seen)).min(0.5);
        self.frames = told + weight * off;
        let least = self.said * (1.0 - WRONG);
        let most = self.said * (1.0 + WRONG);
        self.rate = (self.rate + turn * TURN * off).clamp(least, most);
        true
    }
}

/// The largest of what was seen lately: at least `hold` seconds back, an eighth more at most.
#[derive(Clone, Debug)]
pub(super) struct Most {
    parts: [f64; 9],
    now: usize,
    next: f64,
    pub hold: f64,
}

impl Most {
    pub fn new(hold: f64) -> Most {
        Most {
            parts: [f64::NEG_INFINITY; 9],
            now: 0,
            next: f64::NEG_INFINITY,
            hold,
        }
    }

    pub fn see(&mut self, at: f64, value: f64) {
        if at >= self.next {
            self.now = (self.now + 1) % self.parts.len();
            self.parts[self.now] = f64::NEG_INFINITY;
            self.next = at + self.hold / 8.0;
        }
        self.parts[self.now] = self.parts[self.now].max(value);
    }

    /// `None` before anything was seen.
    pub fn get(&self) -> Option<f64> {
        let most = self.parts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        most.is_finite().then_some(most)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_finds_the_rate_behind_lumps_and_late_threads() {
        let mut line = Line::new(48_000.0);
        let real = 48_004.3;
        let mut noise = 1u32;
        for i in 1..8_000u32 {
            noise = noise.wrapping_mul(48_271) % 0x7fff_ffff;
            let late = f64::from(noise) / f64::from(0x7fff_ffff) * 0.0006;
            let frames = f64::from(i * 256);
            line.see(frames / real + late, frames, 2_000.0);
        }
        assert!((line.rate() - real).abs() < 0.4, "{}", line.rate());
        let at = 8_000.0 * 256.0 / real;
        // (The threads are 0.3 ms late in the middle: 14 frames.)
        let off = line.frames(at) - 8_000.0 * 256.0;
        assert!((-20.0..-8.0).contains(&off), "{off}");
        // Frames that were lost: it goes on from there, as fast as before.
        assert!(!line.see(at + 0.5, 8_000.0 * 256.0, 2_000.0));
        assert_eq!(line.seen(), 1);
        assert!((line.rate() - real).abs() < 0.4);
    }

    #[test]
    fn the_most_is_kept_as_long_as_it_says() {
        let mut most = Most::new(4.0);
        assert_eq!(most.get(), None);
        most.see(0.0, 7.0);
        for i in 1..40 {
            most.see(f64::from(i) * 0.1, 1.0);
            assert_eq!(most.get(), Some(7.0));
        }
        for i in 40..60 {
            most.see(f64::from(i) * 0.1, 2.0);
        }
        assert_eq!(most.get(), Some(2.0));
    }
}
