//! The last stage: a level that gives way when a song gets loud.
//!
//! Sixteen channels add up to anything between a flute and a fanfare over
//! drums. This rides the level down by a few dB when the sum is loud, slowly
//! enough not to be heard working, and rounds off the peaks that are left, so
//! that what comes out stays below full scale. A song that stays under the
//! threshold passes unchanged. It looks at nothing ahead, so it adds no delay.

use super::BLOCK;

/// Where the level starts to give way, and the power of the excess it takes
/// back: 0.75 is a ratio of 4 to 1.
const THRESHOLD: f32 = 0.5;
const REDUCTION: f32 = 0.75;
const ATTACK_SECONDS: f32 = 0.002;
const RELEASE_SECONDS: f32 = 0.25;
/// How long a change of the level takes, or of the limiter from off to on.
const GLIDE_SECONDS: f32 = 0.01;
/// Peaks above this are rounded towards 1.
const KNEE: f32 = 0.8;

pub(crate) struct Master {
    level: f32,
    envelope: f32,
    attack: f32,
    release: f32,
    /// Where [`set`](Self::set) sends the level and the limiter's share, by how much a frame
    /// each, and how many frames that takes.
    level_to: f32,
    level_step: f32,
    limited: f32,
    limited_to: f32,
    limited_step: f32,
    glide: f32,
}

/// How much of the limiter is in over a block.
pub(crate) struct Limited {
    share: [f32; BLOCK],
    /// All of it, and the level stands still.
    rides: bool,
}

impl Master {
    pub(crate) fn new(level: f32, rate: f32) -> Master {
        let pole = |seconds: f32| 1.0 - (-1.0 / (seconds * rate)).exp();
        Master {
            level,
            envelope: 0.0,
            attack: pole(ATTACK_SECONDS),
            release: pole(RELEASE_SECONDS),
            level_to: level,
            level_step: 0.0,
            limited: 1.0,
            limited_to: 1.0,
            limited_step: 0.0,
            glide: GLIDE_SECONDS * rate,
        }
    }

    /// Moves the level, and switches the giving way off or on, in 10 ms each, one after the
    /// other, so that a level that is too loud without it is never heard so. Without it the level is all this
    /// stage is.
    pub(crate) fn set(&mut self, level: f32, limiter: bool) {
        self.level_to = level;
        self.limited_to = limiter as u8 as f32;
        self.level_step = (self.level_to - self.level).abs() / self.glide;
        self.limited_step = (self.limited_to - self.limited).abs() / self.glide;
    }

    /// Takes over what was [`set`](Self::set) at once: nothing sounds yet.
    pub(crate) fn arrive(&mut self) {
        self.level = self.level_to;
        self.limited = self.limited_to;
    }

    /// Whether the sound passes as it is, now and until something is set.
    pub(crate) fn is_out(&self) -> bool {
        (self.level, self.level_to) == (1.0, 1.0) && (self.limited, self.limited_to) == (0.0, 0.0)
    }

    pub(crate) fn run(&mut self, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        if self.rides() {
            self.ride(left, right);
            return;
        }
        // The plain level beside the ridden one, and from one to the other.
        let limited = self.run_level(left, right);
        self.run_limiter(left, right, &limited);
    }

    /// The level alone: the first half of [`run`](Self::run), for a song that has effects
    /// between the two. How much of the limiter is in, frame by frame, for the second half.
    pub(crate) fn run_level(
        &mut self,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) -> Limited {
        let rides = self.rides();
        let mut limited = [0.0; BLOCK];
        for i in 0..BLOCK {
            if self.limited_to == 1.0 {
                self.move_limited();
                if self.limited == 1.0 {
                    self.move_level();
                }
            } else {
                self.move_level();
                if self.level == self.level_to {
                    self.move_limited();
                }
            }
            limited[i] = self.limited;
            left[i] *= self.level;
            right[i] *= self.level;
        }
        Limited {
            share: limited,
            rides,
        }
    }

    /// The limiter hears a sound that does not go through it, so that it is where it would be
    /// when one does.
    pub(crate) fn follow(&mut self, left: &[f32; BLOCK], right: &[f32; BLOCK]) {
        for (left, right) in left.iter().zip(right) {
            self.hear(left.abs().max(right.abs()));
        }
    }

    /// Goes on where the limiter of `other` is.
    pub(crate) fn begin_as(&mut self, other: &Master) {
        self.envelope = other.envelope;
    }

    fn hear(&mut self, peak: f32) {
        let speed = if peak > self.envelope {
            self.attack
        } else {
            self.release
        };
        self.envelope += (peak - self.envelope) * speed;
        // Silence would otherwise leave it at a denormal number, which is slow.
        if self.envelope < 1e-9 {
            self.envelope = 0.0;
        }
    }

    /// Whether the limiter is all in, and nothing is on its way.
    fn rides(&self) -> bool {
        (self.level, self.limited) == (self.level_to, 1.0) && self.limited_to == 1.0
    }

    /// The limiter alone, with as much of it as [`run_level`](Self::run_level) said.
    pub(crate) fn run_limiter(
        &mut self,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
        limited: &Limited,
    ) {
        let share = &limited.share;
        if share[0] == 0.0 && share[BLOCK - 1] == 0.0 {
            self.envelope = 0.0;
            return;
        }
        let (plain_left, plain_right) = (*left, *right);
        let level = std::mem::replace(&mut self.level, 1.0);
        self.ride(left, right);
        self.level = level;
        if limited.rides {
            return;
        }
        for i in 0..BLOCK {
            left[i] = plain_left[i] + (left[i] - plain_left[i]) * share[i];
            right[i] = plain_right[i] + (right[i] - plain_right[i]) * share[i];
        }
    }

    fn move_level(&mut self) {
        self.level += (self.level_to - self.level).clamp(-self.level_step, self.level_step);
    }

    fn move_limited(&mut self) {
        let way = self.limited_to - self.limited;
        self.limited += way.clamp(-self.limited_step, self.limited_step);
    }

    fn ride(&mut self, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        for (left, right) in left.iter_mut().zip(right) {
            let (l, r) = (*left * self.level, *right * self.level);
            self.hear(l.abs().max(r.abs()));
            let gain = if self.envelope > THRESHOLD {
                (THRESHOLD / self.envelope).powf(REDUCTION)
            } else {
                1.0
            };
            *left = round_off(l * gain);
            *right = round_off(r * gain);
        }
    }
}

/// Leaves what is below the knee alone and bends the rest to stay below 1.
fn round_off(x: f32) -> f32 {
    let over = x.abs() - KNEE;
    if over <= 0.0 {
        return x;
    }
    let room = 1.0 - KNEE;
    (KNEE + room * (over / room).tanh() * 0.999).copysign(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(level: f32) -> f32 {
        let mut master = Master::new(1.0, 48_000.0);
        let mut top = 0.0f32;
        for block in 0..400 {
            let mut left: [f32; BLOCK] =
                std::array::from_fn(|i| level * ((block * BLOCK + i) as f32 * 0.05).sin());
            let mut right = left;
            master.run(&mut left, &mut right);
            if block > 200 {
                top = left.iter().fold(top, |a, x| a.max(x.abs()));
            } else {
                assert!(left.iter().all(|x| x.abs() < 1.0), "over full scale");
            }
        }
        top
    }

    #[test]
    fn the_two_halves_are_the_whole() {
        let mut whole = Master::new(1.0, 48_000.0);
        let mut halves = Master::new(1.0, 48_000.0);
        for block in 0..600 {
            for master in [&mut whole, &mut halves] {
                match block {
                    100 => master.set(1.7, true),
                    200 => master.set(0.6, false),
                    300 => master.set(2.5, true),
                    _ => {}
                }
            }
            let left = std::array::from_fn(|i| ((block * BLOCK + i) as f32 * 0.05).sin());
            let right = left.map(|x: f32| 0.7 * x);
            let (mut a, mut b) = ((left, right), (left, right));
            whole.run(&mut a.0, &mut a.1);
            let limited = halves.run_level(&mut b.0, &mut b.1);
            halves.run_limiter(&mut b.0, &mut b.1, &limited);
            assert_eq!(a, b, "block {block}");
        }
    }

    #[test]
    fn quiet_passes_and_loud_stays_below_full_scale() {
        let quiet = run(0.45);
        assert!((quiet - 0.45).abs() < 1e-3, "{quiet}");
        let loud = [run(1.0), run(4.0), run(30.0)];
        assert!(loud[0] > 0.55 && loud[0] < 0.65, "{loud:?}");
        assert!(loud.is_sorted() && loud[2] < 1.0, "{loud:?}");
    }

    #[test]
    fn a_level_and_a_limiter_that_are_set_get_there_without_a_step() {
        let mut master = Master::new(1.0, 48_000.0);
        master.set(1.0, false);
        assert!(!master.is_out());
        master.arrive();
        assert!(master.is_out());
        let mut x = (0, 0.0f32);
        let mut largest = |master: &mut Master, blocks: usize| {
            let (mut step, mut top) = (0.0f32, 0.0f32);
            for _ in 0..blocks {
                let mut left: [f32; BLOCK] =
                    std::array::from_fn(|i| 0.9 * ((x.0 + i) as f32 * 0.01).sin());
                let mut right = left;
                master.run(&mut left, &mut right);
                x.0 += BLOCK;
                for now in left {
                    step = step.max((now - x.1).abs());
                    top = top.max(now.abs());
                    x.1 = now;
                }
            }
            (step, top)
        };
        let (still, top) = largest(&mut master, 20);
        assert!((top - 0.9).abs() < 1e-3);
        for (level, limiter, expected) in [(0.5, false, 0.45), (1.0, true, 0.58), (1.0, false, 0.9)]
        {
            master.set(level, limiter);
            let (step, _) = largest(&mut master, 40);
            assert!(
                step < 1.6 * still,
                "{level}, {limiter}: {step}, not {still}"
            );
            let (_, top) = largest(&mut master, 400);
            assert!((top - expected).abs() < 0.03, "{level}, {limiter}: {top}");
        }
    }

    #[test]
    fn silence_leaves_no_denormal_number_behind() {
        let mut master = Master::new(1.0, 8_000.0);
        master.run(&mut [1.0; BLOCK], &mut [1.0; BLOCK]);
        for _ in 0..40 * 8_000 / BLOCK {
            master.run(&mut [0.0; BLOCK], &mut [0.0; BLOCK]);
        }
        assert_eq!(master.envelope, 0.0);
    }
}
