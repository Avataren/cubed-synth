//! What an instrument played just before a note: for a node that plays one note after another
//! differently from one alone, as a bow that turns between them.
//!
//! An engine sees the gates of all its voices, and that is enough: a note follows another when
//! that one ends as it begins and nothing else sounds. No host has to say it, and it is the same
//! in a song and under the fingers. A chord follows nothing, a note beside a held one does not
//! either, and what is not known is how long the note itself will be.

use crate::AutomationFrame;

/// The longest rest within a phrase, in seconds.
const REST: f32 = 0.12;
/// Notes that end this near to each other were one chord.
const TOGETHER: f32 = 0.03;
/// How far a note may run into the next one and still have ended with it: what fingers do on
/// keys, and songs that were played by hand.
const OVERLAP: f32 = 0.015;

/// The note before one, if the two are neighbours in a line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Before {
    /// Seconds from its end to the start of this one; less than 0 if they overlapped.
    pub rest: f32,
    /// How long it was, in seconds, but at most half as long again as the note before it: the
    /// short notes between long ones, in a dotted rhythm, are no slow line.
    pub length: f32,
    /// How much harder than it this one is struck, of 1.
    pub harder: f32,
}

/// Where a note stands among its instrument's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Phrase {
    /// What it follows. (Up to [`OVERLAP`] into a note this may still come.)
    pub before: Option<Before>,
    /// It is over, and this is what it is to the note that follows it.
    pub passed: Option<Before>,
}

/// The last note of a voice.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    count: Option<u32>,
    open: bool,
    /// Frames of the engine.
    began: u64,
    ended: u64,
    velocity: f32,
    phrase: Phrase,
    /// How long the note before it was.
    after: Option<f32>,
}

/// Watches the notes of an engine's voices.
#[derive(Clone, Debug, Default)]
pub(crate) struct Phrases {
    voices: Vec<Seen>,
    now: u64,
    /// The frame until which a note may still turn out to follow another.
    open_until: u64,
}

impl Phrases {
    pub(crate) fn new(voices: usize) -> Phrases {
        Phrases {
            voices: vec![Seen::default(); voices],
            ..Phrases::default()
        }
    }

    pub(crate) fn of(&self, voice: usize) -> Phrase {
        self.voices
            .get(voice)
            .map_or(Phrase::default(), |v| v.phrase)
    }

    /// Looks at a block before it is played.
    pub(crate) fn watch(&mut self, frame: &AutomationFrame, sample_rate: f32) {
        let len = frame.gate_buffer_len();
        let lanes = frame.gates().chunks_exact(len);
        for (v, ((seen, struck), lane)) in
            (self.voices.iter_mut().zip(frame.struck()).zip(lanes)).enumerate()
        {
            let open = lane[len - 1] > 0.0;
            let count = struck.0.map(|_| struck.1);
            if count != seen.count {
                let first = lane.iter().position(|gate| *gate > 0.0).unwrap_or(0);
                let began = self.now + first as u64;
                *seen = Seen {
                    count,
                    open: true,
                    began,
                    ended: 0,
                    velocity: frame.velocities()[v],
                    phrase: Phrase::default(),
                    after: None,
                };
                self.open_until = began + (OVERLAP * sample_rate) as u64;
            }
            if seen.open && !open {
                let last = lane.iter().rposition(|gate| *gate > 0.0);
                (seen.open, seen.ended) = (false, self.now + last.map_or(0, |i| i as u64 + 1));
            }
        }
        if self.now <= self.open_until && self.voices.len() > 1 {
            for v in 0..self.voices.len() {
                self.follow(v, sample_rate);
            }
        }
        self.now += len as u64;
    }

    /// Finds the note before a young one.
    fn follow(&mut self, v: usize, sample_rate: f32) {
        let this = self.voices[v];
        let frames = |seconds: f32| (seconds * sample_rate) as u64;
        let young = this.count.is_some() && self.now <= this.began + frames(OVERLAP);
        if !young || !this.open || this.phrase.before.is_some() {
            return;
        }
        let mut last: Option<usize> = None;
        for (u, other) in self.voices.iter().enumerate() {
            if other.count.is_none() || other.began >= this.began {
                continue;
            }
            if other.open {
                return;
            }
            if last.is_none_or(|last| other.ended > self.voices[last].ended) {
                last = Some(u);
            }
        }
        let Some(last) = last.map(|last| &self.voices[last]) else {
            return;
        };
        let chord = |other: &&Seen| {
            other.count.is_some()
                && other.began < this.began
                && other.ended + frames(TOGETHER) > last.ended
        };
        let rest = (this.began as i64 - last.ended as i64) as f32 / sample_rate;
        if rest > REST || self.voices.iter().filter(chord).count() > 1 {
            return;
        }
        let length = (last.ended - last.began.min(last.ended)) as f32 / sample_rate;
        let before = Before {
            rest,
            length: last.after.map_or(length, |after| length.min(1.5 * after)),
            harder: this.velocity - last.velocity,
        };
        let count = last.count;
        self.voices[v].phrase.before = Some(before);
        self.voices[v].after = Some(length);
        for other in self.voices.iter_mut().filter(|other| other.count == count) {
            other.phrase.passed = Some(before);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;

    /// What each of some notes `(start, end, velocity)` follows, by itself and as the engine is
    /// told it at the note's end and 0.1 s later.
    fn play(notes: &[(f32, f32, f32)]) -> Vec<Phrase> {
        let mut frame = AutomationFrame::with_dimensions(notes.len(), 1, BLOCK);
        let mut phrases = Phrases::new(notes.len());
        let at = |seconds: f32| (seconds * RATE).round() as usize;
        let last = notes.iter().fold(0.0f32, |last, note| last.max(note.1)) + 0.1;
        for start in (0..at(last)).step_by(BLOCK) {
            for (v, (from, to, velocity)) in notes.iter().enumerate() {
                if (start..start + BLOCK).contains(&at(*from)) {
                    frame.strike(v, 60.0);
                    frame.velocities_mut()[v] = *velocity;
                }
                let gates = &mut frame.gates_mut()[v * BLOCK..][..BLOCK];
                for (i, gate) in gates.iter_mut().enumerate() {
                    *gate = (at(*from)..at(*to)).contains(&(start + i)) as u32 as f32;
                }
            }
            phrases.watch(&frame, RATE);
        }
        (0..notes.len()).map(|v| phrases.of(v)).collect()
    }

    #[test]
    fn a_note_follows_the_one_that_ends_as_it_begins() {
        let of = play(&[
            (0.1, 0.9, 0.5),
            (0.9, 1.5, 0.7),
            (1.55, 2.0, 0.7),
            (2.4, 3.0, 0.7),
        ]);
        assert_eq!(of[0].before, None);
        let first = of[1].before.unwrap();
        assert!(first.rest.abs() < 1e-3 && (first.length - 0.8).abs() < 1e-3);
        assert!((first.harder - 0.2).abs() < 1e-6);
        assert_eq!(of[0].passed, Some(first));
        assert!((of[2].before.unwrap().rest - 0.05).abs() < 1e-3);
        // That was a rest.
        assert_eq!(of[3], Phrase::default());
        assert_eq!(of[2].passed, None);
    }

    #[test]
    fn chords_and_held_notes_are_no_line() {
        let chords = play(&[
            (0.1, 1.0, 0.7),
            (0.1, 1.0, 0.7),
            (1.0, 2.0, 0.7),
            (1.01, 2.0, 0.7),
        ]);
        assert!(
            chords.iter().all(|of| *of == Phrase::default()),
            "{chords:?}"
        );
        let over = play(&[
            (0.1, 3.0, 0.7),
            (0.1, 1.0, 0.7),
            (1.0, 2.0, 0.7),
            (1.96, 2.5, 0.7),
        ]);
        assert!(over.iter().all(|of| *of == Phrase::default()), "{over:?}");
    }

    #[test]
    fn fingers_may_overlap_a_little() {
        let of = play(&[(0.1, 1.01, 0.7), (1.0, 2.05, 0.7), (2.0, 3.0, 0.7)]);
        let rest = of[1].before.unwrap().rest;
        assert!((rest + 0.01).abs() < 1e-3, "{rest}");
        assert_eq!(of[2].before, None);
    }

    /// Long, short, long, short: what follows a long note there is not slow.
    #[test]
    fn a_dotted_rhythm_is_quick() {
        let of = play(&[
            (0.1, 0.85, 0.7),
            (0.85, 1.1, 0.7),
            (1.1, 1.85, 0.7),
            (1.85, 2.1, 0.7),
        ]);
        let lengths: Vec<f32> = of.iter().filter_map(|of| Some(of.before?.length)).collect();
        assert!((lengths[0] - 0.75).abs() < 1e-3, "{lengths:?}");
        assert!((lengths[1] - 0.25).abs() < 1e-3, "{lengths:?}");
        assert!((lengths[2] - 0.375).abs() < 1e-3, "{lengths:?}");
    }
}
