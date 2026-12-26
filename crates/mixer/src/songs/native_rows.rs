//! The rows of a native song in time, for what plays between them.
//!
//! The sequencer runs a little ahead of the sound and says when each row starts
//! ([`RowInfo`]). Cells need no more than that; the notes and the points of a clip lie
//! anywhere in a row, so a player of clips asks which rows a block falls in
//! ([`RowSpans::within`]) and on which frame a tick of one is ([`RowSpan::frame_of`]). A
//! note on a row starts on the frame a cell of that row does.

use cubed_dsp::Beat;
use cubed_tracker::native::{RowInfo, TICKS_PER_BEAT};

/// Ticks of a row, whatever the song's speed (`cubed_tracker::native::TICKS_PER_ROW`).
pub const TICKS_PER_ROW: u32 = cubed_tracker::native::TICKS_PER_ROW;

/// Rows remembered. The shortest is 9.8 ms long (speed 1 at 255 beats a minute), so the
/// sequencer is at most four ahead.
const ROWS: usize = 16;

/// A row that starts, or started, at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowSpan {
    /// Song seconds of its start.
    pub time: f64,
    pub sec_per_row: f64,
    /// Clip ticks played before it: a row adds [`TICKS_PER_ROW`], a held one none. It goes on
    /// over stops and seeks, so it never goes back.
    pub clock: u64,
    pub order: u16,
    /// The pattern's index in the program.
    pub pattern: u16,
    pub row: u16,
    /// The row before is held by a pattern delay (`EEx`): time passes and the clip stands
    /// still, at the end of that row.
    pub held: bool,
    /// A loop came back to it: what sounded is let go, and what covers the row starts anew.
    pub wrap: bool,
    /// The song's tempo, and its ticks before the row (`RowInfo::ticks`).
    pub bpm: f64,
    pub ticks: u64,
}

impl RowSpan {
    /// The frame a tick of the row (0 to 240) falls on, by the rounding of the sequencer's
    /// own events.
    pub fn frame_of(&self, tick: f64, rate: f64) -> u64 {
        let time = self.time + tick / TICKS_PER_ROW as f64 * self.sec_per_row;
        (time * rate - 1e-6).ceil().max(0.0) as u64
    }

    /// The first frame, and the first after it.
    pub fn frames(&self, rate: f64) -> (u64, u64) {
        (
            self.frame_of(0.0, rate),
            self.frame_of(TICKS_PER_ROW as f64, rate),
        )
    }

    /// The tick of the row at a frame of it, with its fraction; a held row stands at its end.
    pub fn tick_at(&self, frame: u64, rate: f64) -> f64 {
        let whole = TICKS_PER_ROW as f64;
        if self.held {
            return whole;
        }
        let since = frame as f64 / rate - self.time;
        (since / self.sec_per_row * whole).clamp(0.0, whole)
    }

    /// The song's beat from a frame of the row on. The row's first frame is as far past the
    /// beat as it is past the row's time.
    fn beat_at(&self, frame: u64, rate: f64) -> Beat {
        let since = frame as f64 / rate - self.time;
        let place = self.ticks as f64 / TICKS_PER_BEAT as f64 + since * self.bpm / 60.0;
        Beat::running(self.bpm, place, rate as f32)
    }
}

/// The last rows the sequencer started, oldest first in every answer. It never allocates.
#[derive(Clone, Debug)]
pub struct RowSpans {
    spans: [RowSpan; ROWS],
    /// Where the next goes, and how many there are.
    next: usize,
    len: usize,
    clock: u64,
    rate: f64,
}

impl RowSpans {
    pub fn new(rate: f32) -> RowSpans {
        RowSpans {
            spans: [RowSpan::default(); ROWS],
            next: 0,
            len: 0,
            clock: 0,
            rate: rate as f64,
        }
    }

    /// Adds the row the sequencer has just started.
    pub fn push(&mut self, info: &RowInfo) {
        let place = |n: usize| n.min(u16::MAX as usize) as u16;
        self.spans[self.next] = RowSpan {
            time: info.time,
            sec_per_row: info.sec_per_row,
            clock: self.clock,
            order: place(info.order),
            pattern: place(info.pattern),
            row: place(info.row),
            held: info.repeat,
            wrap: info.wrap,
            bpm: info.bpm,
            ticks: info.ticks,
        };
        if !info.repeat {
            self.clock += TICKS_PER_ROW as u64;
        }
        self.next = (self.next + 1) % ROWS;
        self.len = (self.len + 1).min(ROWS);
    }

    /// Forgets every row: the song was stopped or sought.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Forgets the rows that start at or after a frame: the song ends there, whatever the
    /// sequencer had started since.
    pub fn cut(&mut self, frame: u64) {
        while self.len > 0 {
            let last = (self.next + ROWS - 1) % ROWS;
            if self.spans[last].frame_of(0.0, self.rate) < frame {
                break;
            }
            self.clock = self.spans[last].clock;
            self.next = last;
            self.len -= 1;
        }
    }

    /// The rows are of another program now: `place` says where an order position and a pattern
    /// of the old one are in it.
    pub(super) fn relabel(&mut self, mut place: impl FnMut(u16, u16) -> (u16, u16)) {
        for i in 0..self.len {
            let span = &mut self.spans[(self.next + ROWS - self.len + i) % ROWS];
            (span.order, span.pattern) = place(span.order, span.pattern);
        }
    }

    /// The rows it has.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &RowSpan> + '_ {
        (0..self.len).map(|i| &self.spans[(self.next + ROWS - self.len + i) % ROWS])
    }

    /// The rows some frame of `from..to` is in.
    pub fn within(&self, from: u64, to: u64) -> impl Iterator<Item = &RowSpan> + '_ {
        self.iter().filter(move |span| {
            let (start, end) = span.frames(self.rate);
            start < to && end > from
        })
    }

    /// The song's beat over `frames` frames from `from` on; where there is no row, only the
    /// tempo: `bpm`.
    pub fn beat(&self, from: u64, frames: usize, bpm: f64) -> Beat {
        let stands = Beat::standing(bpm, self.rate as f32);
        let mut beat = None;
        for span in self.within(from, from + frames as u64) {
            let at = span.frame_of(0.0, self.rate).max(from);
            let here = span.beat_at(at, self.rate);
            let frame = (at - from) as usize;
            beat = Some(match beat {
                Some(before) => Beat::and_then(before, frame, here),
                None => stands.then(frame, here),
            });
        }
        beat.unwrap_or(stands)
    }

    /// The row a frame is in.
    pub fn at(&self, frame: u64) -> Option<&RowSpan> {
        self.iter()
            .rev()
            .find(|span| span.frame_of(0.0, self.rate) <= frame)
            .filter(|span| span.frames(self.rate).1 > frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn info(row: usize, time: f64, sec_per_row: f64, repeat: bool, wrap: bool) -> RowInfo {
        RowInfo {
            time,
            order: 1,
            pattern: 2,
            row,
            speed: 6,
            bpm: 125.0,
            repeat,
            wrap,
            sec_per_row,
            sec_per_tick: sec_per_row / 6.0,
            ticks: 6 * row as u64,
        }
    }

    #[test]
    fn a_held_row_adds_no_clip_time_and_the_ring_forgets_the_oldest() {
        let mut spans = RowSpans::new(RATE as f32);
        for i in 0..20 {
            let held = i == 17;
            spans.push(&info(i, i as f64 * 0.01, 0.01, held, i == 18));
        }
        let rows: Vec<_> = spans.iter().copied().collect();
        assert_eq!(rows.len(), ROWS);
        assert_eq!((rows[0].row, rows[15].row), (4, 19));
        let clocks: Vec<_> = rows[12..].iter().map(|r| r.clock / 240).collect();
        assert_eq!(clocks, [16, 17, 17, 18]);
        assert_eq!(
            rows[12..]
                .iter()
                .map(|r| (r.held, r.wrap))
                .collect::<Vec<_>>(),
            [(false, false), (true, false), (false, true), (false, false)]
        );
        assert_eq!((rows[3].order, rows[3].pattern), (1, 2));
    }

    #[test]
    fn a_block_finds_its_rows_and_a_row_its_ticks() {
        let mut spans = RowSpans::new(RATE as f32);
        // 480 frames, then 960.
        spans.push(&info(0, 1.0, 0.01, false, false));
        spans.push(&info(1, 1.01, 0.02, false, false));
        spans.push(&info(1, 1.03, 0.02, true, false));
        let rows = |from| {
            spans
                .within(from, from + 128)
                .map(|r| r.row)
                .collect::<Vec<_>>()
        };
        assert!(rows(47_800).is_empty());
        assert_eq!(rows(47_900), [0]);
        assert_eq!(rows(48_352), [0]);
        assert_eq!(rows(48_353), [0, 1]);
        assert_eq!(rows(48_480), [1]);
        let first = *spans.at(48_479).unwrap();
        assert_eq!(first.frames(RATE), (48_000, 48_480));
        assert_eq!(first.frame_of(120.0, RATE), 48_240);
        assert_eq!(first.tick_at(48_240, RATE).round(), 120.0);
        let held = spans.at(50_000).unwrap();
        assert!(held.held && held.tick_at(50_000, RATE) == 240.0);
        assert!(spans.at(47_999).is_none() && spans.at(50_400).is_none());
    }

    #[test]
    fn a_cut_takes_back_the_rows_and_their_time() {
        let mut spans = RowSpans::new(RATE as f32);
        for i in 0..6 {
            spans.push(&info(i, i as f64 * 0.01, 0.01, false, false));
        }
        spans.cut(480 * 4);
        assert_eq!(
            spans.iter().map(|r| r.row).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        spans.push(&info(9, 0.5, 0.01, false, false));
        assert_eq!(spans.iter().next_back().unwrap().clock, 4 * 240);
        spans.clear();
        assert_eq!(spans.iter().count(), 0);
        spans.push(&info(0, 0.6, 0.01, false, false));
        assert_eq!(spans.iter().next().unwrap().clock, 5 * 240);
    }
}
