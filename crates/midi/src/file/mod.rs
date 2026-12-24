//! Standard MIDI Files: the model, the reader ([`MidiFile::parse`]) and the
//! writer ([`MidiFile::write`]).
//!
//! The model keeps every event a track has, with its time in ticks from the
//! start of the track. What it does not keep is how the file spelled things:
//! running status, a system exclusive sent in several packets (it is one event
//! here, at the time of the last packet) and the end-of-track event (it is
//! [`Track::end`]). So `parse(write(x))` is `x`, while `write(parse(bytes))`
//! says the same as `bytes` in other words.

mod parse;
mod write;

use std::fmt;

use crate::message::Message;

/// A MIDI file.
#[derive(Clone, Debug, PartialEq)]
pub struct MidiFile {
    pub format: Format,
    pub division: Division,
    pub tracks: Vec<Track>,
}

/// How a file's tracks belong together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Format 0: one track with everything in it.
    Single,
    /// Format 1: tracks that play at the same time.
    Parallel,
    /// Format 2: tracks that are pieces of their own, one after another.
    Sequential,
}

/// What a tick is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Division {
    /// A fraction of a quarter note, so its length follows the tempo.
    TicksPerQuarter(u16),
    /// A fraction of a film or video frame (24, 25, 29 for 29.97, or 30 to the
    /// second): a fixed time, whatever the tempo events say.
    Smpte {
        frames_per_second: u8,
        ticks_per_frame: u8,
    },
}

/// The ticks per quarter note taken when a file does not say, or says 0.
pub const DEFAULT_TICKS_PER_QUARTER: u16 = 120;

/// The tempo (microseconds per quarter note) before a file sets one: 120 bpm.
pub const DEFAULT_TEMPO: u32 = 500_000;

/// One track: its events in time order, and where it ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub events: Vec<TrackEvent>,
    /// The tick of the end-of-track event: at or after the last event, and what
    /// a file that loops uses to fill its last bar.
    pub end: u64,
}

/// An event and when it happens, in ticks from the start of its track.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackEvent {
    pub tick: u64,
    pub kind: EventKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    /// A channel message. (A file cannot hold a realtime message as one; the
    /// writer puts those in an [`Escape`](EventKind::Escape).)
    Message(Message),
    /// A system exclusive, without its `F0` and its `F7`.
    SysEx(Vec<u8>),
    /// An "escape" (`F7` event): bytes to send as they are.
    Escape(Vec<u8>),
    Meta(Meta),
}

/// What a file says about itself, and does not send to a synth.
#[derive(Clone, Debug, PartialEq)]
pub enum Meta {
    SequenceNumber(u16),
    /// Text, by what it is. The bytes are the file's (nothing says which
    /// encoding); [`decode_text`] makes a string of them.
    Text(TextKind, Vec<u8>),
    /// The channel the meta events after it are about.
    ChannelPrefix(u8),
    /// Which MIDI output the track plays on, for files of more than 16 channels.
    Port(u8),
    /// Microseconds per quarter note (24 bits).
    Tempo(u32),
    /// Where on a film the track starts: hours (with the frame rate in the
    /// high bits), minutes, seconds, frames, hundredths of a frame.
    SmpteOffset([u8; 5]),
    TimeSignature {
        numerator: u8,
        /// The denominator as a power of two: 2 is quarter notes, 3 eighths.
        denominator_power: u8,
        /// MIDI clocks (24 to the quarter) between metronome clicks.
        clocks_per_click: u8,
        /// Notated 32nd notes in a MIDI quarter note: 8, normally.
        thirty_seconds_per_quarter: u8,
    },
    KeySignature {
        /// Sharps, or flats when negative: -7 to 7.
        sharps: i8,
        minor: bool,
    },
    /// Any other meta event, or one of the above whose data is too short to
    /// mean anything: its type byte and its data.
    Other(u8, Vec<u8>),
}

/// The text meta events, numbered as the file numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TextKind {
    Text = 1,
    Copyright = 2,
    TrackName = 3,
    InstrumentName = 4,
    Lyric = 5,
    Marker = 6,
    CuePoint = 7,
    ProgramName = 8,
    DeviceName = 9,
}

impl TextKind {
    pub(crate) fn from_byte(byte: u8) -> Option<TextKind> {
        Some(match byte {
            1 => TextKind::Text,
            2 => TextKind::Copyright,
            3 => TextKind::TrackName,
            4 => TextKind::InstrumentName,
            5 => TextKind::Lyric,
            6 => TextKind::Marker,
            7 => TextKind::CuePoint,
            8 => TextKind::ProgramName,
            9 => TextKind::DeviceName,
            _ => return None,
        })
    }
}

/// A text event's bytes as a string: UTF-8 when they are that, otherwise
/// Latin-1, which most old files are and which cannot fail.
pub fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|b| *b as char).collect(),
    }
}

/// Why there is nothing to play in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    /// The file is another format, which this crate does not read.
    OtherFormat(&'static str),
    /// Neither a MIDI header nor a track anywhere in it.
    NotMidi,
    /// A MIDI header, and no track after it.
    NoTracks,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Empty => f.write_str("the file is empty"),
            ParseError::OtherFormat(name) => write!(f, "this is {name}, not a Standard MIDI File"),
            ParseError::NotMidi => f.write_str("not a MIDI file: it has no MThd header or track"),
            ParseError::NoTracks => f.write_str("the MIDI file has no tracks"),
        }
    }
}

impl std::error::Error for ParseError {}

impl From<Message> for EventKind {
    fn from(message: Message) -> EventKind {
        EventKind::Message(message)
    }
}

impl From<Meta> for EventKind {
    fn from(meta: Meta) -> EventKind {
        EventKind::Meta(meta)
    }
}

impl Meta {
    /// A text event from a string.
    pub fn text(kind: TextKind, text: &str) -> Meta {
        Meta::Text(kind, text.as_bytes().to_vec())
    }

    /// The tempo event for this many quarter notes a minute.
    pub fn bpm(bpm: f64) -> Meta {
        Meta::Tempo((60_000_000.0 / bpm).round().clamp(1.0, 0xFF_FFFF as f64) as u32)
    }
}

impl Track {
    pub fn new() -> Track {
        Track::default()
    }

    /// Adds an event after those already at its tick, and moves the end of the
    /// track there if it was earlier.
    pub fn add(&mut self, tick: u64, kind: impl Into<EventKind>) -> &mut Track {
        let at = self.events.partition_point(|event| event.tick <= tick);
        let kind = kind.into();
        self.events.insert(at, TrackEvent { tick, kind });
        self.end = self.end.max(tick);
        self
    }

    /// Adds a note: its note-on, and its note-off `length` ticks later.
    pub fn note(
        &mut self,
        tick: u64,
        length: u64,
        channel: u8,
        key: u8,
        velocity: u8,
    ) -> &mut Track {
        self.add(
            tick,
            Message::NoteOn {
                channel,
                key,
                velocity,
            },
        );
        self.add(
            tick + length,
            Message::NoteOff {
                channel,
                key,
                velocity: crate::message::DEFAULT_RELEASE,
            },
        )
    }
}

impl MidiFile {
    /// A format 0 file.
    pub fn single(ticks_per_quarter: u16, track: Track) -> MidiFile {
        MidiFile {
            format: Format::Single,
            division: Division::TicksPerQuarter(ticks_per_quarter),
            tracks: vec![track],
        }
    }

    /// A format 1 file. The first track holds the tempo and the time signatures
    /// by custom.
    pub fn parallel(ticks_per_quarter: u16, tracks: Vec<Track>) -> MidiFile {
        MidiFile {
            format: Format::Parallel,
            division: Division::TicksPerQuarter(ticks_per_quarter),
            tracks,
        }
    }
}
