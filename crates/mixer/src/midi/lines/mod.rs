//! One player for a line.
//!
//! A program with `line` in the bank is an instrument that somebody blows. Notes that follow each
//! other on it are not begun one by one, each on a voice of its own beside the end of the last:
//! the voice goes on, and between two notes the breath gives way for a moment while the pitch
//! moves. How far and for how long is by Strawn, "Modeling Musical Transitions" (1985): 8 to 15 dB
//! for some 30 to 60 ms under a slur, less in fast notes, and more where the tongue strikes again.
//!
//! What is joined and what is not: see [`Lines`]. A song is looked through before it is played,
//! so that the breath can give way before the next note and the pitch be on time. Somebody who
//! plays live has no next note yet: there only a key that is struck while the last is still down
//! goes on in its breath, and the breath gives way as the key comes.
//!
//! Chords, second voices and what a pedal holds are left as they are.

mod dip;
mod live;
mod plan;

pub(crate) use dip::Breathing;
pub(crate) use live::{Hand, Live};
pub(crate) use plan::{Lines, Step};

/// How a note goes on from the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Join {
    /// Under one breath: only the fingers or the lips move.
    Slurred,
    /// The breath goes on and the tongue strikes: a key again, a small gap, an accent.
    Tongued,
}

/// A note that is joined to the one before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tie {
    pub join: Join,
    /// The key of the note before.
    pub from: u8,
    /// How much of the dip there is time for.
    pub weight: f32,
}

/// A note, as far as it says whether the next goes on from it. In seconds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sung {
    pub key: u8,
    pub velocity: u8,
    pub start: f64,
    pub end: f64,
}

/// Notes that begin closer than this belong to a chord, in seconds.
const CHORD: f64 = 0.03;
/// The widest leap that is taken in one breath, in semitones.
const LEAP: u8 = 12;
/// How long two notes of a line may sound together, as fingers do: seconds, or part of the first.
const OVERLAP: (f64, f64) = (0.06, 0.3);
/// The longest gap under a slur: seconds, and part of the time from one note to the next. What is
/// shorter than that is played detached, and stays so.
const SLUR_GAP: (f64, f64) = (0.03, 0.15);
/// The longest gap after which the tongue finds the last note still there where that is no slur,
/// in seconds. After a longer one a new voice sounds no worse, and what is played detached keeps
/// its bounce.
const TONGUE_GAP: f64 = 0.02;
/// A note that is struck so much harder is tongued.
const ACCENT: u8 = 24;
/// A note with less time than that until the next is a grace note, in seconds.
const GRACE: f64 = 0.09;

/// How `y` goes on from `x`, the note before it. `after`: when the one after `y` begins; `before`:
/// until when anything sounds that is older than the two.
pub(crate) fn tie(x: &Sung, y: &Sung, after: Option<f64>, before: f64) -> Option<Tie> {
    let (first, step) = (x.end - x.start, y.start - x.start);
    let gap = y.start - x.end;
    let together = step < CHORD || after.is_some_and(|z| z - y.start < CHORD);
    let second_voice = -gap > OVERLAP.0.max(OVERLAP.1 * first) || (gap < 0.0 && y.end <= x.end);
    if together || second_voice || before > y.start {
        return None;
    }
    let touches = gap <= SLUR_GAP.0.min(SLUR_GAP.1 * step);
    if x.key.abs_diff(y.key) > LEAP || !(touches || gap <= TONGUE_GAP) {
        return None;
    }
    // (A grace note goes over into the one it is for, however soft it is.)
    let accent = step > GRACE && y.velocity >= x.velocity.saturating_add(ACCENT);
    let slurred = touches && x.key != y.key && !accent;
    let join = match slurred {
        true => Join::Slurred,
        false => Join::Tongued,
    };
    Some(join.of(x, y))
}

impl Join {
    fn of(self, x: &Sung, y: &Sung) -> Tie {
        let shorter = (x.end - x.start).min(y.end - y.start);
        Tie {
            join: self,
            from: x.key,
            weight: weight(shorter.min(y.start - x.start)),
        }
    }
}

/// How much of a dip there is time for between notes the shorter of which has `seconds`: all of
/// it from 0.6 s on, less than half at 0.15 s.
fn weight(seconds: f64) -> f32 {
    (0.42 + 0.58 * (seconds - 0.15) / 0.45).clamp(0.42, 1.0) as f32
}
