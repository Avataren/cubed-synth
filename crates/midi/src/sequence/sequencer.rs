//! The playback cursor.

mod beats;

pub use beats::Beats;

use std::sync::Arc;

use super::{BarPosition, LoopRegion, Sequence};
use crate::channel::{Channels, CHANNELS};
use crate::message::Message;

/// What a [`Sequencer`] hands out, for a [`Receiver`](crate::Receiver) to act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event<'a> {
    Message(Message),
    /// A system exclusive, without its `F0` and `F7`.
    SysEx(&'a [u8]),
    /// Every note on these channels (a bit each) ends now, whatever the pedals
    /// say: the song was stopped or is over, or the channel was muted.
    Release {
        channels: u16,
    },
    /// The song goes on from somewhere else, and `state` is what the channels
    /// are set to there. The notes that sound do not belong there and end:
    /// `cut` at once (a seek), or let go to die away (the song looped).
    Jump {
        state: &'a Channels,
        cut: bool,
    },
}

/// Where a [`Sequencer`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub playing: bool,
    pub tick: u64,
    /// Seconds into the song at its own tempo, whatever the tempo scale.
    pub seconds: f64,
    pub bar: BarPosition,
    /// Quarter notes per minute as heard, the tempo scale included.
    pub bpm: f64,
    /// How often the song has jumped back to its loop's start.
    pub loops: u32,
}

/// The shortest loop: a file can put its marks anywhere, and a loop of nothing
/// would never let go of the block it is in.
const SHORTEST_LOOP: f64 = 0.01;

const SLOWEST: f64 = 0.05;
const FASTEST: f64 = 20.0;

/// Plays a [`Sequence`]: hands out the events that fall in each block of
/// audio, with the frame they fall on.
///
/// Nothing here allocates, locks or waits after [`new`](Self::new), so all of
/// it can be called on the audio thread. Seeking and setting a loop go through
/// the song's events from the start, to find out what the channels are set to
/// there: some nanoseconds an event, so well under a millisecond for all but
/// enormous files.
///
/// An event is on the frame nearest to its time. That is worked out from the
/// last seek or loop and not from block to block, so how the time is cut into
/// blocks makes no difference to any event.
///
/// **Notes across a jump.** A seek cuts the notes that sound. The notes the
/// song is holding at the new place are not struck again (that would put an
/// attack where the music has none); they are heard the next time they start.
/// Everything else is as if the song had been played up to there. When the song
/// loops, notes are let go instead, so their tails ring over the seam, and the
/// channels go back to what they were set to at the loop's start: the second
/// time round sounds like the first.
///
/// A `Jump` or `Release` that a call here gives rise to is handed out at the
/// start of the next [`advance`](Self::advance), also while stopped. A new
/// sequencer begins with a jump to the start, which clears the receiver of
/// whatever it played before.
#[derive(Clone, Debug)]
pub struct Sequencer {
    sequence: Arc<Sequence>,
    rate: f64,
    /// How much faster than written the song plays.
    scale: f64,
    playing: bool,
    /// The song has reached its end, or its loop's, since the last seek.
    ended: bool,
    loops: u32,
    /// The next event to hand out.
    next: usize,

    /// The place in the song, in seconds, that `frame` counts from.
    origin: f64,
    /// How far after the start of frame 0 `origin` is, in frames (0 to 1): a
    /// loop does not end on a whole frame.
    offset: f64,
    /// Frames played since `origin`.
    frame: i64,

    looping: Option<Loop>,
    /// The song is past the loop's end (it was set or sought from behind), and
    /// comes back to it from its own end.
    past_loop: bool,

    /// Channels muted and soloed, a bit each.
    mutes: u16,
    solos: u16,

    /// The channels' state at the place last sought to.
    state: Channels,
    /// `state` is still to be handed out.
    jumped: bool,
    /// Channels whose notes are still to be let go.
    release: u16,
}

/// The loop that is on.
#[derive(Clone, Debug)]
struct Loop {
    region: LoopRegion,
    start: f64,
    end: f64,
    /// The first event of the loop, and the first after it.
    first: usize,
    after: usize,
    /// The channels' state at the start.
    state: Channels,
}

impl Sequencer {
    /// A stopped sequencer at the start of the song. `rate` is the sample
    /// rate, 1000 at least.
    pub fn new(sequence: Arc<Sequence>, rate: f64) -> Sequencer {
        Sequencer {
            sequence,
            rate: if rate.is_finite() {
                rate.max(1000.0)
            } else {
                48_000.0
            },
            scale: 1.0,
            playing: false,
            ended: false,
            loops: 0,
            next: 0,
            origin: 0.0,
            offset: 0.0,
            frame: 0,
            looping: None,
            past_loop: false,
            mutes: 0,
            solos: 0,
            state: Channels::default(),
            jumped: true,
            release: 0,
        }
    }

    pub fn sequence(&self) -> &Arc<Sequence> {
        &self.sequence
    }

    /// Plays on from where the song is, or from the top when it is at its end.
    pub fn play(&mut self) {
        if !self.playing && self.at_end() {
            self.seek_tick(0);
        }
        self.playing = true;
    }

    /// Stops where it is and lets go of the notes. [`play`](Self::play) goes on
    /// from there.
    pub fn stop(&mut self) {
        if self.playing {
            self.playing = false;
            self.release = u16::MAX;
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Whether the song has come to its end, or gone round once, since it was
    /// opened or sought in. A song that does not loop stops there by itself.
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Moves to a tick: its events are the next to be played, and the channels
    /// are set to what all events before it make of them. Past the end is the
    /// end.
    pub fn seek_tick(&mut self, tick: u64) {
        let tick = tick.min(self.sequence.end);
        let next = self.sequence.events.partition_point(|e| e.tick < tick);
        self.move_to(self.sequence.tempo.seconds_at(tick), next);
    }

    /// Moves to a time in the song, in seconds at the song's own tempo.
    pub fn seek_seconds(&mut self, seconds: f64) {
        // `max` first: it also turns NaN into 0.
        let seconds = seconds.max(0.0).min(self.sequence.duration());
        let next = self
            .sequence
            .events
            .partition_point(|e| e.seconds < seconds);
        self.move_to(seconds, next);
    }

    fn move_to(&mut self, seconds: f64, next: usize) {
        self.next = next;
        self.origin = seconds;
        self.offset = 0.0;
        self.frame = 0;
        self.ended = false;
        self.past_loop = self.looping.as_ref().is_some_and(|l| seconds >= l.end);
        self.sequence.replay(next, &mut self.state);
        self.jumped = true;
        self.release = 0;
    }

    /// Repeats a stretch of the song, or stops repeating with `None`. It does
    /// not move the song: that runs into the loop, and from behind the loop to
    /// the end of the song and then into it. Returns whether the loop was
    /// taken; one shorter than a hundredth of a second is not, and leaves the
    /// song without.
    pub fn set_loop(&mut self, region: Option<LoopRegion>) -> bool {
        self.looping = None;
        self.past_loop = false;
        let Some(region) = region else {
            return true;
        };
        let sequence = &self.sequence;
        let region = LoopRegion {
            start: region.start,
            end: region.end.min(sequence.end),
        };
        let start = sequence.tempo.seconds_at(region.start);
        let end = sequence.tempo.seconds_at(region.end);
        if region.start >= region.end || end - start < SHORTEST_LOOP {
            return false;
        }
        let first = sequence.events.partition_point(|e| e.tick < region.start);
        // What stands on the end belongs to what comes after the loop. At the
        // end of the song nothing does, so there it is the loop's.
        let after = if region.end == sequence.end {
            sequence.events.len()
        } else {
            sequence.events.partition_point(|e| e.tick < region.end)
        };
        let mut state = Channels::default();
        sequence.replay(first, &mut state);
        self.past_loop = self.seconds() >= end;
        self.looping = Some(Loop {
            region,
            start,
            end,
            first,
            after,
            state,
        });
        true
    }

    /// Goes round, or not: with the file's own loop points if it has any, or
    /// else the whole song.
    pub fn set_looped(&mut self, on: bool) {
        let points = self.sequence.loop_points();
        let looped = on && points.is_some() && self.set_loop(points);
        if !looped {
            let whole = self.sequence.whole();
            self.set_loop(on.then_some(whole));
        }
    }

    /// The loop that is on.
    pub fn looped(&self) -> Option<LoopRegion> {
        self.looping.as_ref().map(|l| l.region)
    }

    /// Plays the song this much faster than written (0.05 to 20; 1 is as
    /// written), from where it is.
    pub fn set_tempo_scale(&mut self, scale: f64) {
        if scale.is_nan() {
            return;
        }
        let now = self.seconds();
        self.origin = now;
        self.offset = 0.0;
        self.frame = 0;
        self.scale = scale.clamp(SLOWEST, FASTEST);
    }

    pub fn tempo_scale(&self) -> f64 {
        self.scale
    }

    /// Mutes a channel (0-15) or lets it be heard again. Its sounding notes are
    /// let go and new ones held back; its controllers and programs still
    /// arrive, so it comes back as the song has it.
    pub fn set_mute(&mut self, channel: u8, on: bool) {
        self.set_masks(with_bit(self.mutes, channel, on), self.solos);
    }

    /// Solos a channel (0-15). While any is soloed only those are heard, muted
    /// or not.
    pub fn set_solo(&mut self, channel: u8, on: bool) {
        self.set_masks(self.mutes, with_bit(self.solos, channel, on));
    }

    /// All mutes and all solos at once, a bit a channel.
    pub fn set_masks(&mut self, mutes: u16, solos: u16) {
        let before = self.heard();
        self.mutes = mutes;
        self.solos = solos;
        self.release |= before & !self.heard();
    }

    pub fn mutes(&self) -> u16 {
        self.mutes
    }

    pub fn solos(&self) -> u16 {
        self.solos
    }

    /// The channels whose notes are played, a bit each.
    pub fn heard(&self) -> u16 {
        if self.solos != 0 {
            self.solos
        } else {
            !self.mutes
        }
    }

    pub fn position(&self) -> Position {
        let seconds = self.seconds();
        let sequence = &self.sequence;
        let tick = sequence.tempo.tick_at(seconds).min(sequence.end);
        Position {
            playing: self.playing,
            tick,
            seconds,
            bar: sequence.bars.position_of(tick),
            bpm: sequence.tempo.bpm_at(tick) * self.scale,
            loops: self.loops,
        }
    }

    /// Plays the next `frames` frames: hands every event in them to `sink`, in
    /// order, with its frame in the block (less than `frames`; 0 for what is
    /// due even in a block of none).
    pub fn advance(&mut self, frames: usize, mut sink: impl FnMut(usize, Event<'_>)) {
        self.advance_numbered(frames, |frame, _, event| sink(frame, event));
    }

    /// As [`advance`](Self::advance), and `sink` is told which event of the song each one is: its
    /// place in [`Sequence::events`], for a host that has worked something out for every event
    /// beforehand. `None` is what the sequencer itself hands out, a jump or a release.
    pub fn advance_numbered(
        &mut self,
        frames: usize,
        mut sink: impl FnMut(usize, Option<u32>, Event<'_>),
    ) {
        if std::mem::take(&mut self.jumped) {
            self.release = 0;
            sink(
                0,
                None,
                Event::Jump {
                    state: &self.state,
                    cut: true,
                },
            );
        }
        let channels = std::mem::take(&mut self.release);
        if channels != 0 {
            sink(0, None, Event::Release { channels });
        }
        if !self.playing {
            return;
        }

        let heard = self.heard();
        // Both count like `frame`. A loop moves them back with it, so the
        // block's start can be negative.
        let mut start = self.frame;
        let mut stop = start.saturating_add(i64::try_from(frames).unwrap_or(i64::MAX));
        loop {
            let ahead = self.looping.as_ref().filter(|_| !self.past_loop);
            let (last, end) = match ahead {
                Some(l) => (l.after, l.end),
                None => (self.sequence.events.len(), self.sequence.duration()),
            };
            while self.next < last {
                let event = &self.sequence.events[self.next];
                let frame = self.frame_of(event.seconds);
                if frame >= stop {
                    self.frame = stop;
                    return;
                }
                let number = u32::try_from(self.next).ok();
                self.next += 1;
                let event = self.sequence.event(event);
                if let Event::Message(Message::NoteOn { channel, .. }) = event {
                    if heard & (1 << (channel & 0x0F)) == 0 {
                        continue;
                    }
                }
                sink(frame.max(start).abs_diff(start) as usize, number, event);
            }

            let frame = self.frame_of(end);
            if frame >= stop {
                self.frame = stop;
                return;
            }
            let at = frame.max(start).abs_diff(start) as usize;
            self.ended = true;
            let Some(l) = &self.looping else {
                self.playing = false;
                self.origin = end;
                self.offset = 0.0;
                self.frame = 0;
                sink(at, None, Event::Release { channels: u16::MAX });
                return;
            };
            self.loops = self.loops.wrapping_add(1);
            self.past_loop = false;
            self.next = l.first;
            // The loop ended somewhere in a frame, and starts there again.
            let ended = self.offset + (end - self.origin) * self.rate / self.scale;
            let whole = ended.floor();
            self.origin = l.start;
            self.offset = ended - whole;
            start -= whole as i64;
            stop -= whole as i64;
            sink(
                at,
                None,
                Event::Jump {
                    state: &l.state,
                    cut: false,
                },
            );
        }
    }

    /// The frame nearest to a time in the song.
    fn frame_of(&self, seconds: f64) -> i64 {
        (self.offset + (seconds - self.origin) * self.rate / self.scale + 0.5).floor() as i64
    }

    /// Where the song is, in seconds.
    fn seconds(&self) -> f64 {
        let since = (self.frame as f64 - self.offset).max(0.0);
        let end = match &self.looping {
            Some(l) if !self.past_loop => l.end,
            _ => self.sequence.duration(),
        };
        (self.origin + since * self.scale / self.rate).min(end)
    }

    fn at_end(&self) -> bool {
        self.next == self.sequence.events.len() && self.seconds() >= self.sequence.duration()
    }
}

fn with_bit(mask: u16, channel: u8, on: bool) -> u16 {
    let bit = if (channel as usize) < CHANNELS {
        1 << channel
    } else {
        0
    };
    if on {
        mask | bit
    } else {
        mask & !bit
    }
}
