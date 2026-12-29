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
//!   With [`Recordings`] on it plays notes that come again from memory.
//! * [`MidiSynthSource`] is one played live, by `SourceEvent::Midi`.
//! * [`presets`](fn@presets) lists the sounds of the bank and the game sounds for a browser,
//!   and [`preset_json`] gives the patch of one.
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
mod bank_part;
mod classics;
mod desk;
mod dx7;
mod ending;
mod general;
pub(crate) mod lines;
mod live;
pub(crate) mod master;
pub(crate) mod part;
mod player;
mod presets;
mod presets_table;
mod recordings;
pub(crate) mod sends;
pub(crate) mod strip;
mod synth;
pub(crate) mod voice;

pub(crate) use bank::{kit_name, MACROS_AT_REST};
pub use bank::{
    Drum, Kit, Manner, MidiBank, Playing, Program, Settings, Sound, Vibrato, MAX_POLYPHONY,
};
pub use classics::{classic_bank, voice_bank, FileSound, VoiceFile};
pub use desk::SongSounds;
pub use dx7::{dx7_bank, Dx7Voice};
pub use general::MidiSet;
pub use live::{LiveSounds, MidiLivePlayer, MidiSynthSource};
pub use player::MidiSongPlayer;
pub use presets::{preset_json, presets, Preset, PresetKind, PresetSource};
pub use recordings::{Recordings, RecordingsStatus};
pub use sends::SendSpec;
pub use strip::StripValues;
pub use synth::{Instrument, MidiSynth, MissingSounds, SynthBuild, SynthOptions};

/// The frames a [`MidiSynth`] renders at a time.
pub const BLOCK: usize = 128;
