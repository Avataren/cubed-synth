//! MIDI: a sixteen-channel synth played by messages, and songs on it.
//!
//! ```text
//! .mid -> Sequence -> Sequencer -+                       +-> parts (engines) -> strip --+--> master
//!                                +-> MidiSynth: Receiver-+                       |      |
//! keyboard, game: messages ------+                       +-> parts ...           +-> reverb, chorus
//! ```
//!
//! * [`MidiBank`] says which patch plays what. It is a JSON document, and the
//!   patches in it are ordinary synth patches.
//! * [`MidiSynth`] is the module: it builds an engine for each sound that will be
//!   played, takes messages with the frame they are due at, and renders blocks
//!   of [`BLOCK`] frames.
//! * [`MidiSongPlayer`] plays a file on one, as a song like any other
//!   (`songs::open_song`, transport, levels, scopes).
//! * [`MidiSynthSource`] is one played live, by `SourceEvent::Midi`.
//!
//! # What a patch is given
//!
//! A patch in a bank makes one note at a time per voice and leaves the rest to
//! the synth, which is where a MIDI channel's settings are:
//!
//! | from | to the patch |
//! |---|---|
//! | key, transposition, tuning, pitch wheel, glides, vibrato | the frequency of the voice, per sample |
//! | velocity | the velocity node, for the **tone** only: the level follows the velocity outside |
//! | modulation wheel, aftertouch of the channel or the key | macro 0, 0 at rest; whichever is most |
//! | brightness (controller 74) | macro 1, 0.5 at rest |
//! | resonance (controller 71) | macro 2, 0.5 at rest |
//! | breath (controller 2) | macro 3, 0 at rest |
//!
//! Volume, expression, pan and the reverb and chorus sends are done after the
//! patch. The macros' values in the patch itself are for the editor: a synth
//! overrides them all.

mod bank;
mod desk;
mod live;
mod master;
mod part;
mod player;
mod sends;
mod strip;
mod synth;
mod voice;

pub use bank::{Drum, Kit, MidiBank, Playing, Program, Settings, Sound, Vibrato, MAX_POLYPHONY};
pub use live::{LiveSounds, MidiLivePlayer, MidiSynthSource};
pub use player::MidiSongPlayer;
pub use sends::SendSpec;
pub use synth::{Instrument, MidiSynth, MissingSounds, SynthOptions};

/// The frames a [`MidiSynth`] renders at a time.
pub const BLOCK: usize = 128;
