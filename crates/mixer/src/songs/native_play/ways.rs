//! How long the notes of a clip sound that say how they are played
//! ([`Play`](cubed_tracker::native::tab::Play)), and where their strings go from there.
//!
//! A tab writes how long a note counts, not how long it sounds: a string that rings goes on until
//! it is played again, a staccato note is half as long, a finger that hammers or slides on to the
//! next note does not let go before it. Which note comes next on a string is looked up here, when
//! the clip is made ready, and not while it plays.

use cubed_tracker::native::clip::MAX_NOTE_LEN;
use cubed_tracker::native::tab::{Reach, SlideOut, MAX_STRINGS};
use cubed_tracker::native::Note;

/// Between a note and the one that is hammered or slid to from it, the finger does not let go for
/// a gap of so many ticks: a sixteenth's quarter, 30 ms at 125 beats a minute.
pub(in crate::songs) const GAP: u32 = 60;

/// How a note of a clip goes on. The ticks count from its place in the clip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::songs) struct Way {
    /// It is over after so many. (Where its string rings on, after two bars at most.)
    pub end: u32,
    /// The ticks its bend is spread over.
    pub long: u16,
    /// Nothing of the clip ends it: its string rings.
    pub rings: bool,
    /// It is the last of the clip on its string.
    pub last: bool,
    /// The finger slides so many semitones, to be there when it is over; 0: it stays.
    pub on: i8,
}

impl Way {
    /// A note that says nothing.
    pub fn plain(note: &Note) -> Way {
        Way {
            end: note.len as u32,
            long: note.len,
            rings: false,
            last: false,
            on: 0,
        }
    }
}

/// Whether a note goes on with the one before it on its string.
pub(in crate::songs) fn goes_on(note: &Note) -> bool {
    matches!(note.play.reach, Reach::Hammer | Reach::Slide)
}

/// Whether the finger comes to it along the string.
pub(in crate::songs) fn slides_there(note: &Note) -> bool {
    matches!(note.play.reach, Reach::Slide | Reach::Shift)
}

/// How far from one note to the next a finger slides.
pub(in crate::songs) fn far(from: &Note, to: &Note) -> i8 {
    to.pitch as i8 - from.pitch as i8
}

/// The way of each note, in their order; nothing if none of them says how it is played.
pub(super) fn of(notes: &[Note]) -> Box<[Way]> {
    if notes.iter().all(|n| n.play.is_plain()) {
        return Box::default();
    }
    let mut ways: Vec<Way> = notes.iter().map(alone).collect();
    link(notes.iter().map(|n| (n.tick as u64, n)), &mut ways);
    ways.into()
}

/// The way of a note that no other follows.
pub(in crate::songs) fn alone(note: &Note) -> Way {
    let long = match note.play.staccato {
        true => (note.len / 2).max(1),
        false => note.len,
    };
    let rings = note.play.ring;
    Way {
        end: match rings {
            true => MAX_NOTE_LEN as u32,
            false => note.play.late as u32 + long as u32,
        },
        long,
        rings,
        last: true,
        on: 0,
    }
}

/// Ends the notes where their strings are played again. `notes`: each with its place, in order.
pub(in crate::songs) fn link<'a>(notes: impl Iterator<Item = (u64, &'a Note)>, ways: &mut [Way]) {
    // The note before on each string; the place 0 is for those that name none.
    let mut before = [None::<(usize, u64, &Note)>; MAX_STRINGS + 1];
    for (i, (tick, note)) in notes.enumerate().filter(|(_, n)| !n.1.mute) {
        let string = note.play.string as usize;
        let Some(place) = before.get_mut(string) else {
            continue;
        };
        let at = tick + note.play.late as u64;
        if let Some((b, was, old)) = place.replace((i, tick, note)) {
            let way = &mut ways[b];
            way.last = false;
            let since = at.saturating_sub(was).clamp(1, u32::MAX as u64) as u32;
            let comes = note.play.reach != Reach::Struck && since <= way.end + GAP;
            if comes {
                way.end = since;
                way.rings = false;
                if slides_there(note) && old.play.slide_out == SlideOut::None {
                    way.on = far(old, note);
                }
            } else if string != 0 && since < way.end {
                // (Its string is played again.)
                way.end = since;
                way.rings = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubed_tracker::native::tab::Play;

    fn note(tick: u16, len: u16, pitch: u8, play: Play) -> Note {
        Note {
            tick,
            len,
            pitch,
            vel: 100,
            play,
            ..Note::default()
        }
    }

    fn on(string: u8) -> Play {
        Play {
            string,
            ..Play::default()
        }
    }

    #[test]
    fn notes_that_say_nothing_have_no_ways() {
        let notes = [note(0, 100, 60, Play::default())];
        assert!(of(&notes).is_empty());
    }

    #[test]
    fn a_string_that_rings_ends_with_its_next_note_and_a_staccato_one_halfway() {
        let ring = Play {
            ring: true,
            ..on(2)
        };
        let short = Play {
            staccato: true,
            ..on(1)
        };
        let ways = of(&[
            note(0, 240, 60, ring),
            note(0, 240, 64, short),
            note(960, 240, 62, ring),
            note(960, 240, 64, on(3)),
        ]);
        assert_eq!(
            (ways[0].end, ways[0].rings, ways[0].last),
            (960, false, false)
        );
        assert_eq!((ways[1].end, ways[1].long), (120, 120));
        assert!(ways[2].rings && ways[2].last && ways[2].end == MAX_NOTE_LEN as u32);
        assert_eq!(ways[3].end, 240);
    }

    #[test]
    fn a_finger_that_goes_on_does_not_let_go_before() {
        let with = |reach| Play { reach, ..on(1) };
        let ways = of(&[
            note(0, 200, 60, on(1)),
            note(240, 240, 62, with(Reach::Hammer)),
            note(480, 100, 65, with(Reach::Slide)),
            note(720, 240, 60, with(Reach::Shift)),
            note(960, 500, 60, on(1)),
            note(1200, 240, 60, on(1)),
        ]);
        // (A short gap is bridged, a long one is not, and a new stroke cuts what is too long.)
        assert_eq!(
            ways[0],
            Way {
                end: 240,
                long: 200,
                ..Way::default()
            }
        );
        assert_eq!((ways[1].end, ways[1].on), (240, 3));
        assert_eq!((ways[2].end, ways[2].on), (100, 0));
        assert_eq!((ways[3].end, ways[3].on), (240, 0));
        assert_eq!(ways[4].end, 240);
    }
}
