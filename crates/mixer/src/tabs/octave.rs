//! A bass that a file has an octave higher than it sounds in the song.

use cubed_tab::tab::{Fretboard, Harmonic};
use cubed_tab::TabNote;
use cubed_tracker::native::edit::finger_notes;
use cubed_tracker::native::Note;

use super::music::Part;

const OCTAVE: u8 = 12;

/// Fewer notes than this say nothing about a part.
const FEW: usize = 16;

/// How many notes before and after one are looked at for what sounds with it.
const NEAR: usize = 16;

/// How many ticks are looked at in one go: a [`Note`] counts to 61,439.
const STRETCH: u32 = 40_000;

fn lowest(board: &Fretboard) -> u8 {
    (1..=board.strings())
        .filter_map(|s| board.open(s))
        .min()
        .unwrap_or(0)
}

/// Whether it is a bass that hardly ever plays in its lowest octave.
pub(super) fn is_high(part: &Part) -> bool {
    let Some(board) = &part.board else {
        return false;
    };
    // (No string of a bass is as high as those of a guitar.)
    if board.strings() < 4 || board.tuning.iter().any(|key| *key > 48) || part.notes.len() < FEW {
        return false;
    }
    let from = lowest(board) + OCTAVE;
    let low = part.notes.iter().filter(|n| n.pitch < from).count();
    low * 10 < part.notes.len()
}

/// Every note an octave lower that the strings have there, and in a place for the hand; the
/// others stay as they are.
pub(super) fn down(part: &mut Part) {
    let Some(board) = &part.board else {
        for n in &mut part.notes {
            n.pitch = n.pitch.saturating_sub(OCTAVE);
        }
        return;
    };
    let from = lowest(board) + OCTAVE;
    let mut rest = &mut part.notes[..];
    while let Some(first) = rest.first().map(|n| n.tick) {
        let count = rest.partition_point(|n| n.tick < first + STRETCH);
        let (here, more) = rest.split_at_mut(count);
        rest = more;
        let mut free = Vec::with_capacity(count);
        let mut notes: Vec<Note> = Vec::with_capacity(count);
        for (i, n) in here.iter().enumerate() {
            // (An octave that is played as two notes stays one: the lower of them is there.)
            let near = &here[i.saturating_sub(NEAR)..(i + NEAR).min(count)];
            let there = |m: &TabNote| {
                m.pitch < from
                    && m.pitch + OCTAVE == n.pitch
                    && m.tick < n.end()
                    && n.tick < m.end()
            };
            let has = n.pitch >= from && n.play.harmonic == Harmonic::None;
            let lower = has && !near.iter().any(there);
            let mut note = Note {
                tick: (n.tick - first) as u16,
                len: n.len.clamp(1, u16::MAX as u32) as u16,
                pitch: n.pitch,
                vel: n.vel,
                mute: n.mute,
                play: n.play,
                ..Note::default()
            };
            if lower {
                note.pitch -= OCTAVE;
                note.play.string = 0;
            }
            free.push(lower);
            notes.push(note);
        }
        finger_notes(board, &mut notes, &free);
        for (n, note) in here.iter_mut().zip(notes) {
            (n.pitch, n.play) = (note.pitch, note.play);
        }
    }
}
