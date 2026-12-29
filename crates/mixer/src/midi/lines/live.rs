//! What is joined when somebody plays live: nothing is known of the next note, and little of what
//! the hands are at.
//!
//! So a key that comes while another is down is only taken for the next note of a line once the
//! hands have shown that they play one: keys alone, and the old one up soon after the new one is
//! down. If it then stays down after all, it was a second voice, and it is given back.

use super::{weight, Join, Tie, CHORD, LEAP, OVERLAP, TONGUE_GAP};
use crate::midi::voice::NoteStart;

/// How many notes in a row were those of a line, the first included, before keys that overlap are
/// joined.
const SURE: u8 = 3;

/// What becomes of a note that is struck, or of the one a key coming up leaves behind.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Hand {
    /// It goes on from another.
    pub joins: Option<Tie>,
    /// A note that had given its voice away, and is to sound again.
    pub back: Option<NoteStart>,
}

#[derive(Clone, Copy, Debug)]
struct Struck {
    note: NoteStart,
    at: u64,
}

/// The hands on a channel. Times are in frames.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Live {
    down: u128,
    last: Option<Struck>,
    /// When a key came up last.
    lifted: u64,
    /// Notes in a row that were those of a line.
    line: u8,
    /// The note before the last, while its key is still down, and whether its voice went on to
    /// the last.
    under: Option<(Struck, bool)>,
}

impl Live {
    /// A key is struck.
    pub fn strike(&mut self, note: &NoteStart, now: u64, rate: f32, pedal: bool) -> Hand {
        let bit = 1u128 << (note.key & 0x7F);
        let others = (self.down & !bit).count_ones();
        self.down |= bit;
        let last = self.last.replace(Struck {
            note: *note,
            at: now,
        });
        let since = |then: u64| now.saturating_sub(then) as f64 / rate as f64;
        let mut hand = Hand::default();
        if let Some((under, true)) = self.under.take() {
            // Three keys at once are no line.
            if others > 1 {
                hand.back = Some(under.note);
            }
        }
        let Some(last) = last else {
            self.line = 1;
            return hand;
        };
        let apart = since(last.at) >= CHORD;
        if others > 1 || !apart || pedal {
            self.line = 0;
            return hand;
        }
        let near = last.note.key.abs_diff(note.key) <= LEAP;
        let tie = |join| Tie {
            join,
            from: last.note.key,
            weight: weight(since(last.at)),
        };
        if others == 0 {
            let goes_on = near && since(self.lifted) <= TONGUE_GAP;
            hand.joins = (goes_on && self.line > 0).then(|| tie(Join::Tongued));
            self.line = if goes_on {
                (self.line + 1).min(SURE)
            } else {
                1
            };
        } else if self.down & 1 << (last.note.key & 0x7F) != 0 {
            let sure = near && self.line >= SURE;
            hand.joins = sure.then(|| tie(Join::Slurred));
            self.under = Some((last, sure));
        }
        hand
    }

    /// A key comes up. What it says is of the note under it, if that goes on.
    pub fn lift(&mut self, key: u8, now: u64, rate: f32) -> Hand {
        self.down &= !(1 << (key & 0x7F));
        self.lifted = now;
        let mut hand = Hand::default();
        let Some((under, joined)) = self.under else {
            return hand;
        };
        let top = self.last.map(|last| (last.note.key, last.at));
        if under.note.key == key {
            // The finger was a little late: so it is in a line.
            let late = top.map_or(0, |(_, at)| now.saturating_sub(at)) as f64 / rate as f64;
            self.line = if late <= OVERLAP.0 {
                (self.line + 1).min(SURE)
            } else {
                0
            };
            self.under = None;
        } else if top.is_some_and(|(top, _)| top == key) {
            // The key before is still down: a trill goes back to it.
            self.under = None;
            if joined {
                self.last = Some(Struck { at: now, ..under });
                hand.joins = Some(Tie {
                    join: Join::Slurred,
                    from: key,
                    weight: weight(0.0),
                });
                hand.back = Some(under.note);
            } else {
                self.line = 0;
            }
        }
        hand
    }

    /// The channel itself, in mono mode, carried a note on: that is no matter of the hands.
    pub fn carry(&mut self, from: u8, to: &NoteStart, now: u64) {
        self.down &= !(1 << (from & 0x7F));
        self.down |= 1 << (to.key & 0x7F);
        self.last = Some(Struck { note: *to, at: now });
        self.under = None;
    }

    /// Time goes on: a key that has been down under another for too long is a voice of its own.
    pub fn wait(&mut self, now: u64, rate: f32) -> Option<NoteStart> {
        let (under, joined) = self.under?;
        let since = now.saturating_sub(self.last?.at) as f64 / rate as f64;
        if since <= 1.5 * OVERLAP.0 {
            return None;
        }
        (self.under, self.line) = (None, 0);
        joined.then_some(under.note)
    }

    /// Everything fell silent.
    pub fn stop(&mut self) {
        *self = Live::default();
    }
}
