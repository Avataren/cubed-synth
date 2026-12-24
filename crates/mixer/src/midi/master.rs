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
/// Peaks above this are rounded towards 1.
const KNEE: f32 = 0.8;

pub(super) struct Master {
    level: f32,
    envelope: f32,
    attack: f32,
    release: f32,
}

impl Master {
    pub(super) fn new(level: f32, rate: f32) -> Master {
        let pole = |seconds: f32| 1.0 - (-1.0 / (seconds * rate)).exp();
        Master {
            level,
            envelope: 0.0,
            attack: pole(ATTACK_SECONDS),
            release: pole(RELEASE_SECONDS),
        }
    }

    pub(super) fn run(&mut self, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        for (left, right) in left.iter_mut().zip(right) {
            let (l, r) = (*left * self.level, *right * self.level);
            let peak = l.abs().max(r.abs());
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
    fn quiet_passes_and_loud_stays_below_full_scale() {
        let quiet = run(0.45);
        assert!((quiet - 0.45).abs() < 1e-3, "{quiet}");
        let loud = [run(1.0), run(4.0), run(30.0)];
        assert!(loud[0] > 0.55 && loud[0] < 0.65, "{loud:?}");
        assert!(loud.is_sorted() && loud[2] < 1.0, "{loud:?}");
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
