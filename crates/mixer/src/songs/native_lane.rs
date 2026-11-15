//! One automation lane: the Web Audio `AudioParam` timeline the DAW's song
//! bank writes, as plain data with no allocation.
//!
//! The DAW schedules a voice's gate, pitch, gain and macros as `AudioParam`
//! events (`setValueAtTime`, `linearRampToValueAtTime`,
//! `exponentialRampToValueAtTime`, `cancelScheduledValues`) and the browser
//! turns them into a value per sample. A [`Lane`] is the same timeline in
//! frames: events kept in time order, evaluated per sample into the block the
//! synth engine reads. The rules are the browser's (and `daw-harness`'s
//! `FakeParam`, which is checked against a real browser):
//!
//! * events sort by frame and an event inserted at the frame of earlier ones
//!   goes after them;
//! * an event of the same kind at the same frame as the event just before its
//!   place **replaces** it (so `set` after `set` at one frame keeps the last);
//! * a ramp starts at the event before it (the one already played, or the
//!   one still waiting just ahead of it) and ends at its own frame; a lane
//!   has a first event, its initial value at frame 0 (the DAW's lanes are
//!   written when the song loads), so a ramp always has one before it;
//! * `cancel_from(frame)` drops every event at or after `frame`.
//!
//! The lane holds the events not yet played. A fixed number of them, never
//! more: in the bank a lane only ever waits for the sequencer's look-ahead
//! (about 20 ms of events). When a lane is full the new event does not push
//! an old one out of its turn: an earlier `set` that changes nothing is
//! dropped, else one whose loss only changes the level in between, else the new
//! event is lost; [`Lane::overflows`] counts every such time and the bank's
//! tests assert it stays 0 under the worst song.
//!
//! Values are `f32`, clamped to the lane's range when written. Exponential
//! ramps interpolate between the two values floored at `floor` (a ramp to 0 is
//! a ramp to the floor: the Web Audio rule).

/// What an event does at its frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seg {
    /// Jump to the value at the frame.
    Set,
    /// Reach the value at the frame on a straight line from the event before.
    Linear,
    /// Reach the value at the frame on an exponential from the event before.
    Exp,
}

/// An event waiting in a lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ev {
    pub frame: u64,
    pub value: f32,
    pub seg: Seg,
}

const BLANK: Ev = Ev {
    frame: 0,
    value: 0.0,
    seg: Seg::Set,
};

/// A timeline of at most `N` waiting events (see the module docs).
#[derive(Clone, Debug)]
pub struct Lane<const N: usize> {
    ev: [Ev; N],
    len: usize,
    /// The last event played: its frame and value (a ramp's own end).
    cur_frame: u64,
    cur_value: f32,
    /// The last sample [`fill`](Lane::fill) produced; the start value to begin with.
    last: f32,
    lo: f32,
    hi: f32,
    floor: f32,
    /// `fill` left the block as one constant, and nothing was written since.
    settled: bool,
    overflows: u32,
}

impl<const N: usize> Lane<N> {
    /// A lane that holds `initial` from frame 0, with values held to
    /// `lo..=hi` and exponential ramps floored at `floor`.
    pub fn new(initial: f32, lo: f32, hi: f32, floor: f32) -> Lane<N> {
        let mut lane = Lane {
            ev: [BLANK; N],
            len: 0,
            cur_frame: 0,
            cur_value: 0.0,
            last: 0.0,
            lo,
            hi,
            floor,
            settled: false,
            overflows: 0,
        };
        let v = lane.clamp(initial);
        lane.cur_value = v;
        lane.last = v;
        lane
    }

    fn clamp(&self, v: f32) -> f32 {
        // (NaN, which compares false either way, becomes the lowest value.)
        if v.is_nan() || v < self.lo {
            self.lo
        } else if v > self.hi {
            self.hi
        } else {
            v
        }
    }

    /// `setValueAtTime`.
    pub fn set(&mut self, frame: u64, value: f32) {
        let v = self.clamp(value);
        self.insert(frame, v, Seg::Set);
    }

    /// `linearRampToValueAtTime`.
    pub fn linear_to(&mut self, frame: u64, value: f32) {
        let v = self.clamp(value);
        self.insert(frame, v, Seg::Linear);
    }

    /// `exponentialRampToValueAtTime` (the value is floored first).
    pub fn exp_to(&mut self, frame: u64, value: f32) {
        let v = self.clamp(value.max(self.floor));
        self.insert(frame, v, Seg::Exp);
    }

    /// `cancelScheduledValues`: drops every waiting event at or after `frame`.
    pub fn cancel_from(&mut self, frame: u64) {
        let before = self.len;
        while self.len > 0 && self.ev[self.len - 1].frame >= frame {
            self.len -= 1;
        }
        if self.len != before {
            self.settled = false;
        }
    }

    /// The value at `frame`, as [`fill`](Self::fill) would write it, counting every
    /// waiting event (`frame` may be ahead of the events played so far).
    pub fn value_at(&self, frame: u64) -> f32 {
        let (mut cf, mut cv) = (self.cur_frame, self.cur_value);
        let mut i = 0;
        while i < self.len && self.ev[i].frame <= frame {
            cf = self.ev[i].frame;
            cv = self.ev[i].value;
            i += 1;
        }
        if i < self.len && self.ev[i].seg != Seg::Set {
            ramp_value(cf, cv, &self.ev[i], frame, self.floor)
        } else {
            cv
        }
    }

    /// An event waits at exactly `frame`.
    pub fn has_event_at(&self, frame: u64) -> bool {
        self.pending().iter().any(|e| e.frame == frame)
    }

    /// The frame of the last event written at or before the latest one now
    /// scheduled: the newest waiting event, else the last one played. After a
    /// [`cancel_from`](Self::cancel_from) this is the "previous event" a ramp
    /// would start from.
    pub fn last_event_frame(&self) -> u64 {
        if self.len > 0 {
            self.ev[self.len - 1].frame
        } else {
            self.cur_frame
        }
    }

    /// Writes the lane's values for frames `start..start + out.len()` into
    /// `out` and plays the events those frames pass. Returns `false`, writing
    /// nothing, when the lane is settled: no event waits and the last call
    /// wrote the whole block as the lane's one value. That is only right when
    /// `out` is the same buffer every time and nobody else writes it, which is
    /// how the bank uses it; [`fill_always`](Self::fill_always) writes
    /// regardless.
    pub fn fill(&mut self, start: u64, out: &mut [f32]) -> bool {
        if self.settled && self.len == 0 {
            return false;
        }
        self.fill_always(start, out);
        true
    }

    /// [`fill`](Self::fill) without the shortcut.
    pub fn fill_always(&mut self, start: u64, out: &mut [f32]) {
        let n = out.len();
        let mut pos = 0usize;
        while pos < n {
            let f = start + pos as u64;
            while self.len > 0 && self.ev[0].frame <= f {
                self.cur_frame = self.ev[0].frame;
                self.cur_value = self.ev[0].value;
                self.ev.copy_within(1..self.len, 0);
                self.len -= 1;
            }
            if self.len == 0 {
                out[pos..].fill(self.cur_value);
                break;
            }
            let next = self.ev[0];
            let span = ((next.frame - f).min((n - pos) as u64)) as usize;
            match next.seg {
                Seg::Set => out[pos..pos + span].fill(self.cur_value),
                Seg::Linear | Seg::Exp => {
                    for (k, slot) in out[pos..pos + span].iter_mut().enumerate() {
                        *slot = ramp_value(
                            self.cur_frame,
                            self.cur_value,
                            &next,
                            f + k as u64,
                            self.floor,
                        );
                    }
                }
            }
            pos += span;
        }
        if n > 0 {
            self.last = out[n - 1];
        }
        self.settled = self.len == 0 && self.cur_frame <= start;
    }

    /// Plays the events of frames `start..start + len` without writing any
    /// block: the lane is where [`fill`](Self::fill) would have left it, and
    /// not settled (a buffer it was filling is not what it holds now).
    pub fn skip(&mut self, start: u64, len: usize) {
        if len == 0 {
            return;
        }
        let end = start.saturating_add(len as u64);
        while self.len > 0 && self.ev[0].frame < end {
            self.cur_frame = self.ev[0].frame;
            self.cur_value = self.ev[0].value;
            self.ev.copy_within(1..self.len, 0);
            self.len -= 1;
        }
        self.last = self.value_at(end - 1);
        self.settled = false;
    }

    /// The last value [`fill`](Self::fill) produced (the initial value until then).
    pub fn value(&self) -> f32 {
        self.last
    }

    /// No event waits.
    pub fn is_idle(&self) -> bool {
        self.len == 0
    }

    /// The events not yet played, in order.
    pub fn pending(&self) -> &[Ev] {
        &self.ev[..self.len]
    }

    /// The last event played: its frame and value.
    pub fn played(&self) -> (u64, f32) {
        (self.cur_frame, self.cur_value)
    }

    /// How many times an event arrived at a full lane.
    pub fn overflows(&self) -> u32 {
        self.overflows
    }

    fn insert(&mut self, frame: u64, value: f32, seg: Seg) {
        // After every waiting event at or before `frame`.
        let mut pos = self.len;
        while pos > 0 && self.ev[pos - 1].frame > frame {
            pos -= 1;
        }
        // The event just before, of the same kind at the same frame: replaced.
        if pos > 0 && self.ev[pos - 1].frame == frame && self.ev[pos - 1].seg == seg {
            self.ev[pos - 1].value = value;
            self.settled = false;
            return;
        }
        if self.len == N {
            self.overflows = self.overflows.saturating_add(1);
            match self.room_for_one() {
                // The event dropped was before the place: the place moved up.
                Some(dropped) => {
                    if dropped < pos {
                        pos -= 1;
                    }
                }
                None => return,
            }
        }
        self.ev.copy_within(pos..self.len, pos + 1);
        self.ev[pos] = Ev { frame, value, seg };
        self.len += 1;
        self.settled = false;
    }

    /// Drops one waiting event to make room, and says which: first a `set`
    /// that changes nothing (the value is the one in force already and no ramp
    /// starts from it), then any `set` no ramp starts from. `None` when there
    /// is no such event: the caller loses the new one.
    fn room_for_one(&mut self) -> Option<usize> {
        let starts_ramp =
            |lane: &Self, i: usize| i + 1 < lane.len && lane.ev[i + 1].seg != Seg::Set;
        let mut lossy = None;
        for i in 0..self.len {
            if self.ev[i].seg != Seg::Set || starts_ramp(self, i) {
                continue;
            }
            let before = if i == 0 {
                self.cur_value
            } else {
                self.ev[i - 1].value
            };
            if self.ev[i].value == before {
                self.remove(i);
                return Some(i);
            }
            lossy.get_or_insert(i);
        }
        let i = lossy?;
        self.remove(i);
        Some(i)
    }

    fn remove(&mut self, i: usize) {
        self.ev.copy_within(i + 1..self.len, i);
        self.len -= 1;
    }
}

/// The value at `frame` of the ramp event `next` that starts from the event
/// `(from_frame, from_value)`.
fn ramp_value(from_frame: u64, from_value: f32, next: &Ev, frame: u64, floor: f32) -> f32 {
    let span = next.frame.saturating_sub(from_frame);
    if span == 0 || frame >= next.frame {
        return next.value;
    }
    let t = frame.saturating_sub(from_frame) as f64 / span as f64;
    match next.seg {
        Seg::Linear => (from_value as f64 + (next.value as f64 - from_value as f64) * t) as f32,
        _ => {
            let a = from_value.max(floor) as f64;
            let b = next.value.max(floor) as f64;
            (a * (b / a).powf(t)) as f32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lane() -> Lane<8> {
        Lane::new(0.0, 0.0, 1.0, 1e-4)
    }

    fn block(lane: &mut Lane<8>, start: u64, n: usize) -> Vec<f32> {
        let mut out = vec![-1.0; n];
        lane.fill_always(start, &mut out);
        out
    }

    #[test]
    fn a_lane_holds_its_initial_value_and_steps_at_its_events() {
        let mut l = Lane::<8>::new(0.25, 0.0, 1.0, 1e-4);
        assert_eq!(block(&mut l, 0, 4), [0.25; 4]);
        l.set(6, 1.0);
        l.set(9, 0.5);
        assert_eq!(
            block(&mut l, 4, 8),
            [0.25, 0.25, 1.0, 1.0, 1.0, 0.5, 0.5, 0.5]
        );
        assert!(l.is_idle());
        assert_eq!(l.played(), (9, 0.5));
        assert_eq!(l.value(), 0.5);
    }

    #[test]
    fn events_sort_by_frame_and_equal_frames_keep_their_order() {
        let mut l = lane();
        l.set(10, 0.3);
        l.set(4, 0.1);
        l.linear_to(10, 0.9);
        l.set(10, 0.7);
        let kinds: Vec<_> = l.pending().iter().map(|e| (e.frame, e.seg)).collect();
        assert_eq!(
            kinds,
            [
                (4, Seg::Set),
                (10, Seg::Set),
                (10, Seg::Linear),
                (10, Seg::Set)
            ],
            "a set after a ramp at the same frame is a new event (it replaces only its own kind)"
        );
        assert_eq!(
            l.value_at(10),
            0.7,
            "the last event at a frame is the value"
        );
    }

    #[test]
    fn the_same_kind_at_the_same_frame_replaces_the_event_before() {
        let mut l = lane();
        l.set(5, 0.2);
        l.set(5, 0.4);
        l.set(5, 0.6);
        assert_eq!(l.pending().len(), 1);
        assert_eq!(l.pending()[0].value, 0.6);
        l.linear_to(8, 0.1);
        l.linear_to(8, 0.9);
        assert_eq!(l.pending().len(), 2);
        assert_eq!(l.pending()[1].value, 0.9);
    }

    #[test]
    fn a_linear_ramp_runs_from_the_event_before_to_its_own_frame() {
        let mut l = lane();
        l.set(10, 0.0);
        l.linear_to(110, 1.0);
        let b = block(&mut l, 0, 130);
        assert_eq!(b[0], 0.0);
        assert_eq!(b[10], 0.0);
        assert!((b[60] - 0.5).abs() < 1e-6, "{}", b[60]);
        assert!((b[109] - 0.99).abs() < 1e-6);
        assert_eq!(b[110], 1.0);
        assert_eq!(b[129], 1.0);
    }

    #[test]
    fn a_ramp_after_a_long_hold_runs_from_that_old_event() {
        // The Web Audio rule: the DAW's unanchored glide. (The bank anchors its
        // own ramps with a `set` first; the lane itself is the browser's.)
        let mut l = lane();
        l.set(0, 0.0);
        block(&mut l, 0, 1000);
        l.linear_to(2000, 1.0);
        let b = block(&mut l, 1000, 1);
        assert!((b[0] - 0.5).abs() < 1e-6, "halfway from frame 0: {}", b[0]);
    }

    #[test]
    fn a_ramp_starts_from_the_event_waiting_before_it() {
        let mut l = lane();
        l.set(100, 0.2);
        l.linear_to(200, 0.4);
        // Before the `set`, the lane is at its initial value, unramped.
        assert_eq!(l.value_at(99), 0.0);
        assert!((l.value_at(150) - 0.3).abs() < 1e-6);
        assert_eq!(l.value_at(200), 0.4);
        assert_eq!(l.value_at(5000), 0.4);
    }

    #[test]
    fn a_ramp_starts_from_the_last_event_played_not_from_frame_zero() {
        let mut l = lane();
        l.set(100, 0.2);
        block(&mut l, 0, 150);
        l.linear_to(200, 0.6);
        assert_eq!(l.played(), (100, 0.2));
        assert!((l.value_at(150) - 0.4).abs() < 1e-6, "{}", l.value_at(150));
        let b = block(&mut l, 150, 60);
        assert!((b[0] - 0.4).abs() < 1e-6 && (b[50] - 0.6).abs() < 1e-6);
    }

    #[test]
    fn a_ramp_with_nothing_before_it_still_starts_at_the_initial_value() {
        // The lane always has a first value (the start-up state), so the ramp
        // glides from it, like the DAW's lane that was written at load.
        let mut l = Lane::<8>::new(1.0, 0.0, 1.0, 1e-4);
        l.linear_to(100, 0.0);
        assert!((l.value_at(50) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn an_exponential_ramp_is_geometric_and_floored() {
        let mut l = Lane::<8>::new(440.0, 20.0, 20000.0, 0.01);
        l.set(0, 440.0);
        l.exp_to(100, 880.0);
        assert!((l.value_at(50) - 440.0 * 2.0f32.sqrt()).abs() < 0.01);
        assert_eq!(l.value_at(100), 880.0);

        let mut m = Lane::<8>::new(0.0, 0.0, 1.0, 1e-4);
        m.set(0, 1.0);
        m.exp_to(100, 0.0);
        // A ramp to 0 is a ramp to the floor.
        assert_eq!(m.value_at(100), 1e-4);
        assert!((m.value_at(50) - 1e-2).abs() < 1e-4, "{}", m.value_at(50));
    }

    #[test]
    fn cancel_from_drops_what_has_not_played_at_and_after_the_frame() {
        let mut l = lane();
        l.set(10, 0.1);
        l.set(20, 0.2);
        l.linear_to(30, 0.3);
        l.cancel_from(20);
        assert_eq!(l.pending().len(), 1);
        assert_eq!(l.value_at(100), 0.1);
        l.cancel_from(0);
        assert!(l.is_idle());
        l.cancel_from(0);
        assert!(l.is_idle());
    }

    #[test]
    fn played_events_cannot_be_cancelled() {
        let mut l = lane();
        l.set(5, 0.9);
        block(&mut l, 0, 10);
        l.cancel_from(0);
        assert_eq!(l.value_at(20), 0.9);
        assert_eq!(l.played(), (5, 0.9));
    }

    #[test]
    fn fill_agrees_with_value_at_for_random_timelines() {
        // A tiny xorshift: the lane against its own evaluation, sample by sample,
        // for a few hundred timelines of every event kind, in blocks of 7.
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..300 {
            let mut l = Lane::<16>::new(0.5, 0.0, 1.0, 1e-4);
            let mut reference = l.clone();
            for _ in 0..10 {
                let frame = next() % 200;
                let v = (next() % 1000) as f32 / 1000.0;
                match next() % 4 {
                    0 => {
                        l.set(frame, v);
                        reference.set(frame, v);
                    }
                    1 => {
                        l.linear_to(frame, v);
                        reference.linear_to(frame, v);
                    }
                    2 => {
                        l.exp_to(frame, v);
                        reference.exp_to(frame, v);
                    }
                    _ => {
                        l.cancel_from(frame);
                        reference.cancel_from(frame);
                    }
                }
            }
            assert_eq!(l.overflows(), 0);
            let expected: Vec<f32> = (0..210).map(|f| reference.value_at(f)).collect();
            let mut got = Vec::new();
            let mut start = 0u64;
            while start < 210 {
                let n = 7.min(210 - start as usize);
                got.extend(block_of(&mut l, start, n));
                start += n as u64;
            }
            for (f, (a, b)) in expected.iter().zip(&got).enumerate() {
                assert!(
                    (a - b).abs() <= 1e-6 * a.abs().max(1.0),
                    "frame {f}: value_at {a} but fill {b}"
                );
            }
        }
    }

    fn block_of(lane: &mut Lane<16>, start: u64, n: usize) -> Vec<f32> {
        let mut out = vec![-1.0; n];
        lane.fill_always(start, &mut out);
        out
    }

    #[test]
    fn values_are_held_to_the_lanes_range() {
        let mut gate = Lane::<8>::new(0.0, 0.0, 1.0, 1e-4);
        gate.set(0, 7.0);
        gate.set(5, -3.0);
        gate.set(9, f32::NAN);
        assert_eq!(gate.value_at(0), 1.0);
        assert_eq!(gate.value_at(5), 0.0);
        assert_eq!(gate.value_at(9), 0.0, "NaN is the lowest value");

        // A pitch is never below 20 Hz, a ramp's end included.
        let mut pitch = Lane::<8>::new(440.0, 20.0, 20000.0, 0.01);
        pitch.set(0, 0.0);
        assert_eq!(pitch.value_at(0), 20.0);
        pitch.exp_to(10, 1.0);
        assert_eq!(pitch.value_at(10), 20.0);
        pitch.set(20, 1e9);
        assert_eq!(pitch.value_at(20), 20000.0);
    }

    #[test]
    fn a_settled_lane_is_not_written_again_until_it_changes() {
        let mut l = lane();
        let mut out = [0.0; 4];
        assert!(l.fill(0, &mut out), "the first block is written");
        assert!(!l.fill(4, &mut out), "settled: nothing to do");
        l.set(5, 1.0);
        assert!(l.fill(4, &mut out), "an event arrived");
        assert_eq!(out, [0.0, 1.0, 1.0, 1.0]);
        assert!(
            l.fill(8, &mut out),
            "the block with the event was not constant: written again"
        );
        assert_eq!(out, [1.0; 4]);
        assert!(!l.fill(12, &mut out));
        l.cancel_from(1000);
        assert!(
            !l.fill(12, &mut out),
            "a cancel that drops nothing changes nothing"
        );
        l.set(1000, 0.5);
        l.cancel_from(1000);
        assert!(l.fill(12, &mut out), "a cancel that drops an event does");
    }

    #[test]
    fn a_full_lane_drops_a_redundant_set_not_a_future_event() {
        let mut l = Lane::<4>::new(0.0, 0.0, 1.0, 1e-4);
        // Three sets that change nothing and one that does, at 10, 20, 30, 40.
        l.set(10, 0.0);
        l.set(20, 0.0);
        l.set(30, 1.0);
        l.set(40, 0.0);
        assert_eq!(l.overflows(), 0);
        l.set(50, 0.5);
        assert_eq!(l.overflows(), 1);
        assert_eq!(l.pending().len(), 4);
        let frames: Vec<u64> = l.pending().iter().map(|e| e.frame).collect();
        assert_eq!(frames, [20, 30, 40, 50], "the first redundant set went");
        assert_eq!(l.value_at(35), 1.0, "nothing was applied early");
        assert_eq!(l.value_at(100), 0.5);
    }

    #[test]
    fn a_full_lane_never_plays_a_waiting_event_early() {
        let mut l = Lane::<3>::new(0.0, 0.0, 1.0, 1e-4);
        l.set(100, 1.0);
        l.set(200, 0.5);
        l.set(300, 0.25);
        l.set(400, 0.75); // full: one `set` goes, the new one stays
        assert_eq!(l.overflows(), 1);
        assert_eq!(l.value_at(99), 0.0, "the lane has not moved yet");
        assert_eq!(l.pending().last().unwrap().frame, 400);
    }

    #[test]
    fn a_full_lane_of_ramps_loses_the_new_event_not_the_old_ones() {
        let mut l = Lane::<3>::new(0.0, 0.0, 1.0, 1e-4);
        l.linear_to(100, 1.0);
        l.linear_to(200, 0.5);
        l.linear_to(300, 0.25);
        l.linear_to(400, 0.75);
        assert_eq!(l.overflows(), 1);
        assert_eq!(l.pending().len(), 3);
        assert_eq!(l.pending()[2].frame, 300);
    }

    #[test]
    fn last_event_frame_is_the_newest_waiting_or_played() {
        let mut l = lane();
        assert_eq!(l.last_event_frame(), 0);
        l.set(10, 1.0);
        l.set(50, 0.0);
        assert_eq!(l.last_event_frame(), 50);
        block(&mut l, 0, 100);
        assert_eq!(l.last_event_frame(), 50);
        l.set(70, 0.5);
        l.cancel_from(70);
        assert_eq!(l.last_event_frame(), 50);
    }

    #[test]
    fn skip_plays_the_events_of_a_block_without_a_buffer() {
        let mut a = lane();
        let mut b = lane();
        for l in [&mut a, &mut b] {
            l.set(10, 0.3);
            l.linear_to(50, 0.9);
            l.set(90, 0.1);
        }
        for start in [0u64, 32, 64, 96] {
            let _ = block(&mut a, start, 32);
            b.skip(start, 32);
            assert_eq!(a.played(), b.played());
            assert_eq!(a.pending(), b.pending());
            assert_eq!(a.value(), b.value(), "block at {start}");
        }
        // Not settled: a fill after a skip writes its buffer.
        let mut out = [0.0; 4];
        assert!(b.fill(128, &mut out));
        assert_eq!(out, [0.1; 4]);
    }

    #[test]
    fn a_stale_event_is_played_at_once() {
        let mut l = lane();
        l.set(3, 0.8);
        // The block starts after the event: the value is the event's from sample 0.
        assert_eq!(block(&mut l, 10, 2), [0.8, 0.8]);
    }
}
