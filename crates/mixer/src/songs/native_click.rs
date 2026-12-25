//! The metronome of a native song: a click on each beat, and beats counted in before it starts.
//! It is heard by whoever plays, behind the song's output: no level, scope or export has it.

use super::native_bank::BLOCK;

/// How high it clicks on the first beat of a bar, and on any other.
const FIRST_HZ: f32 = 1600.0;
const BEAT_HZ: f32 = 1100.0;
const CLICK_SECONDS: f32 = 0.03;
const ATTACK_SECONDS: f32 = 0.001;
/// How loud beats are counted in while the metronome is off.
const COUNT_IN_LEVEL: f32 = 0.5;

/// The clicks. See the module docs.
pub(super) struct Click {
    rate: f32,
    level: f32,
    /// The one that sounds: its frame, how loud, and what its phase goes on by.
    age: u32,
    loud: f32,
    step: f32,
}

impl Click {
    pub(super) fn new(rate: f32) -> Click {
        Click {
            rate,
            level: 0.0,
            age: u32::MAX,
            loud: 0.0,
            step: 0.0,
        }
    }

    /// 0 is off.
    pub(super) fn set_level(&mut self, level: f32) {
        self.level = if level.is_finite() {
            level.clamp(0.0, 2.0)
        } else {
            0.0
        };
    }

    pub(super) fn is_on(&self) -> bool {
        self.level > 0.0
    }

    fn frames(&self) -> u32 {
        (CLICK_SECONDS * self.rate) as u32
    }

    fn is_silent(&self) -> bool {
        self.age >= self.frames()
    }

    /// Adds the block's clicks. `beats`: their frames, and whether each is a bar's first.
    pub(super) fn run(
        &mut self,
        beats: &[Option<(usize, bool)>],
        counting: bool,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        let mut beats = beats.iter().flatten().peekable();
        if self.is_silent() && beats.peek().is_none() {
            return;
        }
        let (length, attack) = (self.frames(), ATTACK_SECONDS * self.rate);
        for i in 0..BLOCK {
            while let Some((_, first)) = beats.next_if(|(frame, _)| *frame <= i) {
                self.age = 0;
                self.step = if *first { FIRST_HZ } else { BEAT_HZ } / self.rate;
                self.loud = if counting && self.level == 0.0 {
                    COUNT_IN_LEVEL
                } else {
                    self.level
                };
            }
            if self.age >= length {
                continue;
            }
            let age = self.age as f32;
            let rest = 1.0 - age / length as f32;
            let shape = (age / attack).min(1.0) * rest * rest;
            let x = (age * self.step * std::f32::consts::TAU).sin() * shape * self.loud;
            left[i] += x;
            right[i] += x;
            self.age += 1;
        }
    }
}

/// Beats before the song starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct CountIn {
    /// The frame of the next beat, or of the song's start once there are none left.
    next: f64,
    beat: f64,
    left: u32,
    /// The beat is a bar's first when this many beats are left, every so many.
    bar: u32,
    offset: u32,
}

impl CountIn {
    /// `beat`: frames a beat. The song starts `beats` of them after `head`, on beat `place` of
    /// a bar of `bar` beats.
    pub(super) fn new(head: u64, beats: u32, beat: f64, place: u32, bar: u32) -> CountIn {
        CountIn {
            next: head as f64,
            beat: beat.max(1.0),
            left: beats,
            bar: bar.max(1),
            offset: place,
        }
    }

    /// The beats left, the one that sounds included.
    pub(super) fn left(&self) -> u32 {
        self.left
    }

    /// The frame the song starts on.
    pub(super) fn start(&self) -> u64 {
        (self.next + self.beat * self.left as f64 - 1e-6).ceil() as u64
    }

    /// The beats of the block from `head`.
    pub(super) fn beats(&mut self, head: u64) -> [Option<(usize, bool)>; 3] {
        let mut beats = [None; 3];
        for place in &mut beats {
            let frame = (self.next - 1e-6).ceil() as u64;
            if self.left == 0 || frame >= head + BLOCK as u64 {
                break;
            }
            // How many beats before the start this one is, as a place in the bar.
            let from_bar = (self.offset as i64 - self.left as i64).rem_euclid(self.bar as i64);
            *place = Some((frame.saturating_sub(head) as usize, from_bar == 0));
            self.next += self.beat;
            self.left -= 1;
        }
        beats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_beats_are_counted_and_the_accent_is_where_the_bar_starts() {
        // From the third beat of a bar of four.
        let mut count = CountIn::new(1000, 4, 200.0, 2, 4);
        assert_eq!(count.start(), 1800);
        let mut heard = Vec::new();
        for block in 0..10 {
            let head = 1000 + block * BLOCK as u64;
            for (frame, first) in count.beats(head).into_iter().flatten() {
                heard.push((head + frame as u64, first));
            }
            assert_eq!(count.start(), 1800);
        }
        assert_eq!(
            heard,
            [(1000, false), (1200, false), (1400, true), (1600, false)]
        );
        assert_eq!(count.left(), 0);
    }

    #[test]
    fn a_click_is_thirty_milliseconds_and_starts_without_a_step() {
        let mut click = Click::new(48_000.0);
        let mut sound = Vec::new();
        for block in 0..20 {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            let beats = [(block == 1).then_some((7, true))];
            click.run(&beats, true, &mut l, &mut r);
            sound.extend(l);
        }
        let first = sound.iter().position(|x| *x != 0.0).unwrap();
        let last = sound.iter().rposition(|x| *x != 0.0).unwrap();
        assert!((135..138).contains(&first), "{first}");
        assert!((last - first).abs_diff(1440) < 8, "{}", last - first);
        assert!(sound[first].abs() < 0.02);
    }
}
