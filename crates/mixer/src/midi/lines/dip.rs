//! How far the breath is down, block by block.

use super::{Join, Tie};
use crate::midi::voice::Pace;
use crate::midi::BLOCK;

/// How long the breath takes to give way before the next note, and to be there again, in
/// seconds, where there is time for all of it.
const FALL: f32 = 0.025;
const RISE: f32 = 0.045;
/// The same before a note that nobody knew of: the pitch waits for it.
const QUICK: f32 = 0.006;
/// The same around a stroke of the tongue, and how deep it is, in dB: the tongue shuts what the
/// breath leaves.
const TONGUE: (f32, f32) = (0.022, 0.022);
const TONGUE_DEPTH: f32 = 16.0;

/// One dip: down to the start of a note and up again.
#[derive(Clone, Copy, Debug, Default)]
struct Dip {
    /// How deep, in dB; 0 is none.
    depth: f32,
    /// Seconds from the start of the next block to its lowest point; below 0 it is past.
    /// Before it in the song's seconds, after it in the room's.
    until: f32,
    fall: f32,
    rise: f32,
}

impl Dip {
    /// How far down it is `t` seconds after its lowest point.
    fn at(&self, t: f32) -> f32 {
        let width = if t < 0.0 { self.fall } else { self.rise };
        let along = t.abs();
        if self.depth == 0.0 || along >= width {
            return 0.0;
        }
        0.5 * self.depth * (1.0 + (std::f32::consts::PI * along / width).cos())
    }
}

/// The breath of a voice: the dip it comes out of and the one it goes to.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Breathing {
    last: Dip,
    next: Dip,
    /// Where the last block ended, in dB.
    now: f32,
}

impl Breathing {
    /// The next note comes `seconds` of the song after `frame` of the block that is rendered
    /// next. `depth` is what the breath gives way under a long slur, in dB.
    pub fn expect(&mut self, frame: usize, seconds: f32, tie: &Tie, depth: f32, rate: f32) {
        let q = tie.weight;
        // (A short note loses less of its time than of the depth.)
        let long = 0.3 + 0.7 * q;
        let (depth, fall, rise) = match tie.join {
            Join::Slurred => (depth * q, FALL * long, RISE * long),
            Join::Tongued => (TONGUE_DEPTH * long, TONGUE.0 * long, TONGUE.1 * long),
        };
        self.next = Dip {
            depth,
            until: seconds + frame as f32 / rate,
            fall,
            rise,
        };
    }

    /// There is no next note after all.
    pub fn forget_next(&mut self) {
        self.next = Dip::default();
    }

    /// The next note is there, at `frame`. Where that was not known before, `live` says how deep
    /// a dip begins now, in dB, and how much of it there is time for. Returns the frames until
    /// the breath is at its lowest, when the pitch may move.
    pub fn arrive(&mut self, frame: usize, live: Option<(f32, f32)>, rate: f32) -> u32 {
        let here = frame as f32 / rate;
        let next = std::mem::take(&mut self.next);
        let Some((depth, q)) = live else {
            self.last = Dip {
                until: here,
                ..next
            };
            return 0;
        };
        self.last = Dip {
            depth: depth * q,
            until: here + QUICK,
            fall: QUICK,
            rise: RISE * (0.3 + 0.7 * q),
        };
        (QUICK * rate) as u32
    }

    /// The breath over the next block: where it begins and where it ends, in dB under the note.
    /// Once its key has come up and no note followed, what is left dies away as it is.
    pub fn block(&mut self, open: bool, pace: &Pace) -> (f32, f32) {
        let from = self.now;
        if !open || (self.last.depth == 0.0 && self.next.depth == 0.0) {
            return (from, from);
        }
        let seconds = BLOCK as f32 / pace.rate;
        self.last.until -= seconds;
        self.next.until -= seconds * pace.speed;
        let ahead = self.next.until / pace.speed;
        self.now = self.last.at(-self.last.until).max(self.next.at(-ahead));
        if -self.last.until > self.last.rise {
            self.last.depth = 0.0;
        }
        // (A note that did not come: the breath goes on.)
        if -self.next.until > self.next.rise {
            self.next.depth = 0.0;
        }
        (from, self.now)
    }
}
