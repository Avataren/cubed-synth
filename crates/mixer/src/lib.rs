//! A game audio mixer that runs the same code natively and in a browser
//! AudioWorklet.
//!
//! [`Mixer`] is a block renderer. The host [`apply`](Mixer::apply)s
//! [`Command`]s between blocks and calls [`process`](Mixer::process) for each
//! block of output. Sounds play as voices on named buses (the host maps its
//! names to [`BusId`] slots); each bus has a fader, balance, mute and solo,
//! an insert chain ([`effects`] has built-in ones whose parameters change
//! live), sends and ducking under another bus, and feeds another bus, ending
//! at master. A voice plays a [`Clip`] (decoded PCM) or a [`Source`], which
//! renders as it plays: a chip-music or MIDI song (the `songs` feature) or a
//! stream (`native`). Voices can be placed in 2D or 3D and fade over any length.
//! The mixer reports [`Event`]s and per-bus [`BusMeter`]s back.
//!
//! Everything is allocated in [`Mixer::new`]: applying commands and
//! rendering never allocate or free. Clips, inserts and recordings the mixer
//! lets go of come back through [`Mixer::take_returned`] to be freed by the
//! host off the audio thread.
//!
//! The `native` feature adds [`native::NativeHost`], which runs a mixer in a
//! cpal output callback with lock-free rings to and from the game thread, and [`input`],
//! live sound from another sound card for it.
//! [`loudness`] measures by the broadcasters' standards. [`wire`] encodes
//! commands and events as bytes for hosts that cross a message port (the
//! `cubed-worklet` AudioWorklet).

pub mod analysis;
mod clip;
mod command;
mod ear;
pub mod effects;
pub mod engine;
pub mod eq;
#[cfg(feature = "native")]
pub mod input;
mod insert;
pub mod loudness;
#[cfg(feature = "songs")]
pub mod midi;
mod mixer;
pub mod probe;
pub mod sfx;
mod smooth;
mod song;
mod song_meters;
mod source;
mod spatial;
mod synth;
pub mod tap;
pub mod wire;

#[cfg(feature = "native")]
pub mod native;
#[cfg(feature = "songs")]
pub mod songs;
#[cfg(feature = "native")]
pub mod stream;
#[cfg(feature = "songs")]
pub mod tabs;

pub use analysis::{smooth_bins, Analysis, Spectrum, WebAnalysis, METER_FIELDS};
pub use clip::Clip;
pub use command::{
    BusId, BusSettings, Capture, ClipId, Command, Duck, Event, Play, PlayEngine, PlaySfx,
    PlaySource, Returned, SendSettings, SourceId, Start, VoiceId,
};
pub use effects::{Effect, EffectKind};
pub use engine::{EngineControls, EngineSound, MAX_CYLINDERS};
pub use insert::{DspInsert, Insert};
pub use loudness::MasterMeter;
pub use mixer::{BusMeter, Mixer, MixerConfig, Stats, MAX_INSERTS, MAX_SENDS};
pub use probe::SongProbe;
pub use sfx::{Sfx, SfxPreset, SfxWave};
pub use smooth::MIN_DB;
pub use song::{
    sid_revision_code, SongCell, SongControl, SongInstrument, SongLoop, SongReader, SongStatus,
    VoicePos, WebSong, WebSongs, SID_CHIP_6581, SID_CHIP_8580, SID_CHIP_OWN, SID_REVISIONS,
    SONG_LEVEL_SLOTS, SONG_MAX_CHANNELS, SONG_MAX_VOICES, SONG_SCOPE_FRAMES, SONG_STATUS_WORDS,
    SONG_VOICE_WORDS, SONG_VOICE_WORD_STRIDE,
};
pub use song_meters::{
    EffectMeter, MeterCells, SongMeters, SONG_CHAIN_EFFECTS, SONG_METER_WORDS, SONG_WATCHED_FRAMES,
};
pub use source::{Source, SourceEvent};
pub use spatial::{Listener, Rolloff, Spatial, SpatialMode};
pub use synth::{swap_commands, HeldNote, SynthBuild, SynthSource, EFFECT_TAIL_BLOCKS};
pub use tap::{Tap, TapSet, TAP_FRAMES};
