//! MIDI for a synth: files, live messages, playback and channel state. No
//! audio is made here and nothing is depended on; a player puts a synth
//! behind it.
//!
//! * [`message`]: one MIDI message, and [`StreamParser`], which finds the
//!   messages in the bytes a MIDI port delivers.
//! * [`mod@file`]: Standard MIDI Files. [`MidiFile::parse`] reads what is out
//!   there, broken files included, and [`MidiFile::write`] writes one.
//! * [`sequence`]: a file made ready to play. A [`Sequence`] is its tracks as
//!   one list in time order with the tempo map; a [`Sequencer`] walks it and
//!   hands out the events of each audio block with their frame.
//! * [`channel`]: what a General MIDI module keeps. [`Channels`] is the state
//!   of its sixteen channels (volume, bend, bank, tuning, which are drums);
//!   [`Receiver`] adds the keys and pedals and says which notes start and stop.
//! * [`gm`]: the standard's names for programs and drums.
//!
//! A file is played by passing the sequencer's events to a receiver, and the
//! receiver's [`KeyEvent`]s to whatever allocates voices:
//!
//! ```
//! use cubed_midi::{KeyEvent, Message, MidiFile, Receiver, Sequence, Sequencer, Track};
//! use std::sync::Arc;
//!
//! let mut track = Track::new();
//! track.add(0, Message::ProgramChange { channel: 0, program: 4 });
//! track.note(0, 480, 0, 60, 100);
//! let file = MidiFile::single(480, track);
//!
//! // Off the audio thread: these allocate.
//! let mut sequencer = Sequencer::new(Arc::new(Sequence::new(&file)), 48_000.0);
//! let mut receiver = Receiver::new();
//! sequencer.play();
//!
//! // On it: these do not.
//! let mut started = Vec::new();
//! sequencer.advance(128, |frame, event| {
//!     receiver.event(event, |key| {
//!         if let KeyEvent::On { channel, key, .. } = key {
//!             started.push((frame, channel, key));
//!         }
//!     });
//! });
//! assert_eq!(started, [(0, 0, 60)]);
//! assert_eq!(receiver.channels[0].program, 4);
//! ```
//!
//! Live input takes the same road: [`StreamParser::push`] gives messages and
//! system exclusives, [`Receiver::message`] and [`Receiver::sysex`] take them.
//!
//! Channels, programs and controllers count from 0 throughout: channel 10, the
//! drums, is 9 here.

pub mod channel;
pub mod file;
pub mod gm;
pub mod message;
pub mod sequence;

pub use channel::{Channel, Channels, KeyEvent, Keys, Receiver, System, CHANNELS, DRUM_CHANNEL};
pub use file::{Division, EventKind, Format, Meta, MidiFile, ParseError, TextKind, Track};
pub use message::{Message, Parsed, StreamParser};
pub use sequence::{Beats, Event, LoopRegion, Sequence, Sequencer, TempoMap};
