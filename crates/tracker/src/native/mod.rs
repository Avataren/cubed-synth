//! The native synth song: the another_synth DAW's `.cmod`.
//!
//! A `.cmod` is a ZIP archive with one entry, `song.json` (`{"version": 1..5,
//! "data": {...}}`, `moduleFormat` `native`): patterns of tracks whose cells are
//! text (`"C-4"`, `"01"`, `"A40"`), 130 instrument slots, and a full synth patch
//! (the DAW's patch JSON) behind each slot a cell uses.
//!
//! This module is the *file* side: [`NativeSong`] (the model, lossless: unknown
//! keys and patches survive a read and a write), [`read_cmod`] /
//! [`read_cmod_json`] / [`write_cmod`] / [`to_json`] / [`peek_cmod`] (the one
//! reader and the one writer), and [`PatchInfo`] (what a player needs from a
//! patch before building an engine).
//!
//! Beside it: `cell` (the text grammar of a cell: note, instrument, volume,
//! two effect columns, ports of the DAW's `note-utils.ts`), [`NativeProgram`]
//! (the step builder: every pattern as rows of [`NStep`]s, with live
//! [`NativeProgram::set_cell`] edits) and [`LiveCell`] (a cell as the numbers
//! a live edit carries on the mixer's wire), and [`NativePlayer`], the
//! sequencer: it walks a program row by row and tick by tick as the DAW's
//! engine does and says, with song-second times, what each track's voice is
//! told to do ([`NativeCommand`], to a [`NativeObserver`]).
//!
//! Beside its cells a track may hold a clip of notes and automation lanes, and a song a studio
//! (faders, sends, output, meter: [`clip`]; the effects of each track and of the song: [`chain`]).
//!
//! With the `native-edit` feature, `edit` adds `NativeDoc`: the song as a
//! document to edit (operations as JSON, undo and redo, the edits a playing
//! song takes live).

pub mod audio;
mod audio_file;
mod cell;
pub mod chain;
mod chain_file;
pub mod clip;
mod cmod;
#[cfg(feature = "native-edit")]
pub mod edit;
mod live;
mod model;
mod patch;
mod player;
mod playing;
mod program;
pub mod tab;
mod times;
mod zip;

pub use audio::{fade_level, AudioClip, AudioTrack, Recording, SongAudio, Take};
pub use cell::{
    format_effect, format_instrument, format_note, format_volume, js_number, parse_effect,
    parse_instrument, parse_note, parse_volume, NativeCell, NativeNote, ParsedEffect,
};
pub use chain::{Chain, ChainEffect, Chains, EffectWhat, Key, Place};
pub use clip::{
    Kept, Lane, Lanes, Meter, Note, NoteClip, Output, Point, Returns, Strip, Studio, Target,
    TICKS_PER_ROW,
};
pub use cmod::{
    peek_cmod, read_cmod, read_cmod_json, to_json, write_cmod, write_cmod_apart,
    write_cmod_snapshot, write_cmod_stored, write_cmod_with, CmodInfo, WriteMode,
};
pub use live::{pack, unpack, LiveCell, PackedCell};
pub use model::{
    Extras, InterpKind, Interpolation, NativeEntry, NativePattern, NativeSlot, NativeSong,
    NativeTrack, Number, SharedExtras, Value, DEFAULT_PATTERN_ROWS, DEFAULT_SPEED,
    DEFAULT_TRACK_COLORS, FILE_VERSION, MAX_INITIAL_SPEED, MAX_PATTERN_ROWS, MIN_PATTERN_ROWS,
    SLOT_COUNT,
};
pub use patch::PatchInfo;
pub use player::{
    MacroGlide, NativeCommand, NativeCtx, NativeObserver, NativeOptions, NativePlayer,
    NativeStatus, PitchEnd, RowInfo, VolumeEnd,
};
pub use playing::{Glides, GmProgram, Kit, KitKey, Playing, Vibrato, WheelSetting, MAX_POLYPHONY};
pub use program::{
    pattern_key, MacroRamp, MacroStep, NStep, NativeProgram, PatternSummary, PatternTicks,
    RampKind, MAX_CELLS, MAX_TRACKS, TICKS_PER_BEAT,
};
pub use tab::{Bend, BendPoint, Fretboard, Play, Reach, SongTab, TabTrack};
pub use times::{SongTimes, TimeSpan};

pub use crate::profile::{Effect, EffectType, ExtSub};

/// An entry of a ZIP archive by its name, if it has one of at most `max` bytes that is not
/// damaged. (Other files than songs are archives too.)
pub fn zip_entry(bytes: &[u8], name: &str, max: usize) -> Option<Vec<u8>> {
    zip::open(bytes).ok()?.entry(name, max)
}
