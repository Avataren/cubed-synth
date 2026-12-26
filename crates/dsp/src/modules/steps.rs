//! Rows of steps that keep time with the song: what the nodes with a pattern share.
//!
//! A row counts from the key, or it stands on the song's beat: then a step is known by its number
//! from the start of the song, whichever voice plays it and however the song got there. The
//! number and how far in the step it is are worked out anew from the [`Beat`] each time, so that
//! nothing adds up.

use crate::beat::{beats_of, Beat};

/// How much of a step a key may come before the next one and is still meant for it. (Played by
/// hand, a key on the beat comes a little early as often as late, and would strike the end of the
/// step before. A quarter is my own choice: more than a hand is off, less than it takes to mean
/// the step before.)
pub const EARLY: f64 = 0.25;

/// A frame is on a step from this part of a frame before it: what is left over in the last digits
/// decides nothing.
pub const NEAR: f64 = 1e-3;

/// How many steps of a note value there are before a frame of the block, from the start of the
/// song.
#[inline]
pub fn steps_at(beat: &Beat, frame: usize, division: usize) -> f64 {
    beat.place(frame) / beats_of(division)
}

/// The part of a step of a note value that a frame lasts there.
#[inline]
pub fn pace_at(beat: &Beat, frame: usize, division: usize) -> f64 {
    beat.pace(frame) / beats_of(division)
}

/// A number for a step, as good as random and always the same.
pub fn chance(number: i64, salt: u32) -> u32 {
    let mut x = (number as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ salt as u64;
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (x ^ (x >> 31)) as u32
}

/// One of `count` places at random for a step, never the one of the step before: the same for all
/// who ask for the same step.
pub fn any_but_the_last(number: i64, count: usize) -> usize {
    if count <= 2 {
        return number.rem_euclid(count.max(1) as i64) as usize;
    }
    // Which place a step gets depends on the last, and so on back. Wherever one begins, after so
    // many steps it is the same but once in a thousand million times: two places are possible for
    // a step, and the next is the same for both unless it would be one of them.
    let back = match count {
        3 => 56,
        4 => 32,
        _ => 24,
    };
    let first = number.saturating_sub(back);
    (first..=number).fold(count, |last, number| {
        let dice = chance(number, 0) as usize;
        let place = dice % count;
        if place == last {
            // (Another throw, among the others.)
            (last + 1 + chance(number, 1) as usize % (count - 1)) % count
        } else {
            place
        }
    })
}

/// A song to test the nodes with that keep time.
#[cfg(test)]
pub mod song {
    use super::*;

    /// What it does from these frames on: beats a minute, and the place if it does not only go on
    /// from the one before.
    pub struct Song {
        pub rate: f32,
        pub turns: Vec<(usize, f64, Option<f64>)>,
        /// Whether it runs.
        pub runs: bool,
    }

    impl Song {
        pub fn new(rate: f32, bpm: f64) -> Song {
            Song {
                rate,
                turns: vec![(0, bpm, Some(0.0))],
                runs: true,
            }
        }

        pub fn then(mut self, frame: usize, bpm: f64, place: Option<f64>) -> Song {
            self.turns.push((frame, bpm, place));
            self
        }

        fn say(&self, bpm: f64, place: f64) -> Beat {
            let beat = Beat::running(bpm, place, self.rate);
            if self.runs {
                beat
            } else {
                Beat::standing(bpm, self.rate)
            }
        }

        /// The beat over the block that begins at `at`: each block works it out from the last turn.
        pub fn beat(&self, at: usize, frames: usize) -> Beat {
            let mut now: Option<(usize, Beat)> = None;
            for &(frame, bpm, place) in &self.turns {
                let goes_on = now.map_or(0.0, |(from, beat)| beat.place(frame - from));
                let next = self.say(bpm, place.unwrap_or(goes_on));
                match now {
                    Some((from, beat)) if frame > at => {
                        if frame < at + frames {
                            return beat.after(at - from).then(frame - at, next);
                        }
                    }
                    _ => now = Some((frame, next)),
                }
            }
            let (from, beat) = now.expect("a song has a tempo");
            beat.after(at - from)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_random_row_never_stays_and_reaches_every_place() {
        for count in 1..=8 {
            let mut seen = vec![0usize; count];
            let mut last = usize::MAX;
            for number in -200..20_000 {
                let place = any_but_the_last(number, count);
                assert!(place != last || count == 1, "{number} of {count}");
                seen[place] += 1;
                last = place;
            }
            let (least, most) = (*seen.iter().min().unwrap(), *seen.iter().max().unwrap());
            assert!(most * 10 <= least * 11, "{count}: {seen:?}");
        }
    }
}
