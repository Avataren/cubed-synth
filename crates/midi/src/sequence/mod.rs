//! A file made ready to play: its tracks as one list of events in time order,
//! with what is needed to find one's way in it (tempo, bars, loop points).
//!
//! [`Sequence`] is built once, off the audio thread, and never changes.
//! [`Sequencer`] is a playback position in one.

mod merge;
mod sequencer;
mod time;

pub use sequencer::{Beats, Event, Position, Sequencer};
pub use time::{BarMap, BarPosition, TempoMap};

use crate::channel::Channels;
use crate::file::{MidiFile, TextKind};
use crate::message::Message;

/// A song, ready for a [`Sequencer`].
///
/// All events a synth takes are in it, merged from the file's tracks (those of
/// a format 2 file one after another). Events of one tick stand in this order:
/// first the note-offs of notes from before, programs, banks, controllers, bends
/// and system exclusives, then the note-ons; within each of the two, track by
/// track in file order. So a note finds its program and volume set even when
/// they come later at the same tick, and a repeated note ends before it starts
/// again. Three things that are about the notes just struck keep their place
/// among them: key aftertouch, the sostenuto pedal and portamento control.
///
/// Two notes of one key can overlap when tracks share a channel, or when a
/// repeated note was played legato. The channel has one key for both, so the
/// first note's end is left out: it would cut the second one short.
///
/// A file for more than 16 channels names a port for each track. What plays on
/// a second port moves to a channel nothing else uses, if there is one;
/// otherwise the ports share the channel. Drums (channel 10) always stay.
#[derive(Clone, Debug)]
pub struct Sequence {
    pub(crate) events: Vec<SequenceEvent>,
    /// The system exclusives' bytes, one after another.
    pub(crate) sysex: Vec<u8>,
    tempo: TempoMap,
    bars: BarMap,
    end: u64,
    loop_points: Option<LoopRegion>,
    title: Option<String>,
    texts: Vec<SequenceText>,
    patches: Vec<PatchUse>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SequenceEvent {
    pub tick: u64,
    pub seconds: f64,
    pub kind: SequenceEventKind,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum SequenceEventKind {
    Message(Message),
    /// A stretch of [`Sequence::sysex`].
    SysEx {
        start: u32,
        length: u32,
    },
}

/// A text of the file, for a display.
#[derive(Clone, Debug, PartialEq)]
pub struct SequenceText {
    pub tick: u64,
    pub seconds: f64,
    /// The track it is in, from 0.
    pub track: usize,
    pub kind: TextKind,
    pub text: String,
}

/// A sound the song plays: what a player loads before it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatchUse {
    /// A drum kit; `program` is then the kit's number.
    pub drums: bool,
    pub bank_msb: u8,
    pub bank_lsb: u8,
    pub program: u8,
    /// The channels that play it, a bit each.
    pub channels: u16,
    /// The keys it is played on, a bit each.
    pub keys: u128,
}

/// A stretch of a song, in ticks: from `start` up to, not including, `end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopRegion {
    pub start: u64,
    pub end: u64,
}

impl Sequence {
    /// Merges a file's tracks.
    pub fn new(file: &MidiFile) -> Sequence {
        merge::merge(file, 0..file.tracks.len())
    }

    /// One track of a file alone: a piece of a format 2 file, for one. A track
    /// the file does not have is an empty song.
    pub fn of_track(file: &MidiFile, track: usize) -> Sequence {
        merge::merge(file, track..track.saturating_add(1).min(file.tracks.len()))
    }

    /// Every event with its tick, in the order they are played.
    pub fn events(&self) -> impl ExactSizeIterator<Item = (u64, Event<'_>)> {
        self.events
            .iter()
            .map(|event| (event.tick, self.event(event)))
    }

    pub(crate) fn event(&self, event: &SequenceEvent) -> Event<'_> {
        match event.kind {
            SequenceEventKind::Message(message) => Event::Message(message),
            SequenceEventKind::SysEx { start, length } => {
                Event::SysEx(&self.sysex[start as usize..][..length as usize])
            }
        }
    }

    /// How long the song is, in ticks: to the end of its longest track.
    pub fn end(&self) -> u64 {
        self.end
    }

    /// How long the song is, in seconds.
    pub fn duration(&self) -> f64 {
        self.tempo.seconds_at(self.end)
    }

    pub fn tempo(&self) -> &TempoMap {
        &self.tempo
    }

    pub fn bars(&self) -> &BarMap {
        &self.bars
    }

    /// Where the file says it loops: between texts "loopStart" and "loopEnd"
    /// (either may be missing: the song's own start or end), or else from the
    /// first controller 111, RPG Maker's mark, to the end. `None` when it does
    /// not say.
    pub fn loop_points(&self) -> Option<LoopRegion> {
        self.loop_points
    }

    /// The whole song as a loop.
    pub fn whole(&self) -> LoopRegion {
        LoopRegion {
            start: 0,
            end: self.end,
        }
    }

    /// The song's name: that of the first track. (In a format 1 file that is
    /// the conductor's track, where the name of the song goes.)
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Lyrics, markers, names and every other text, in time order.
    pub fn texts(&self) -> &[SequenceText] {
        &self.texts
    }

    /// The programs and drum kits the song's notes are played with.
    pub fn patches(&self) -> &[PatchUse] {
        &self.patches
    }

    /// The channels that have notes, a bit each.
    pub fn channels(&self) -> u16 {
        self.patches.iter().fold(0, |all, p| all | p.channels)
    }

    /// Puts `channels` in the state they are in when `events` events have been
    /// played, from the start.
    pub(crate) fn replay(&self, events: usize, channels: &mut Channels) {
        *channels = Channels::default();
        for event in &self.events[..events] {
            match self.event(event) {
                Event::Message(message) => channels.message(message),
                Event::SysEx(data) => {
                    channels.sysex(data);
                }
                _ => {}
            }
        }
    }
}
