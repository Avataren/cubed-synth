//! The native song model: what a `.cmod` holds, kept as the file has it.
//!
//! One model for playback, for the document layer that edits it, and for the
//! file reader and writer. It is *lossless*: every key the DAW (or anyone) put
//! in the file survives a read and a write, at every level, and so do the
//! patches (kept as the text they were read as, never re-serialised, so a
//! megabyte of base64 audio is neither parsed nor copied twice).
//!
//! * Cells are TEXT (`"C-4"`, `"01"`, `"A40"`): the grammar is `native::cell`'s.
//! * Numbers the file may spell `120` or `120.0` (`bpm`, `stepSize`, slot
//!   `volume`, interpolation values, entry rows) are [`Number`]s, which keep
//!   the spelling: `serde_json` compares `Number(1)` and `Number(1.0)` as
//!   different values, and JavaScript cannot tell them apart.
//! * A key whose value has a type the model has no field for (a numeric
//!   `note`, a `null` row) is not an error: the value goes to `extras` as it
//!   is, and the typed field stays `None`. A file the DAW loads loads here.
//! * Entries, interpolations and patterns are kept in file order, duplicates
//!   and entries past the end of the pattern included. At playback the LAST
//!   entry of a row wins ([`NativeTrack::entry_at`]).
//! * `patterns` are `Arc`s, so a snapshot of a song for playback or undo is a
//!   handful of reference-count bumps, not a deep copy.
//!
//! The deserialisers are hand-written visitors: a derive would turn every
//! wrong-typed known key into an error and (with `flatten`) buffer every
//! unknown value through serde's `Content` tree. (RECONCILED C3 expected
//! `RawValue` to fail beside a `flatten` catch-all; the spike in
//! `tests/native_cmod.rs` shows a direct `RawValue` field reads fine there, so
//! that is not why: leniency and no buffering are.)

use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::value::RawValue;
use serde_json::Map;

pub use serde_json::{Number, Value};

use super::audio::SongAudio;
use super::audio_file::KeptAudio;
use super::clip::{self, Kept, KeptKeys, Lanes, Meter, NoteClip, Raw, Studio};
use super::tab::SongTab;
use crate::effects::js_round;

/// Instrument slots in a song (`1..=130`).
pub const SLOT_COUNT: usize = 130;
/// The file version this crate writes. It reads 1 to 5.
pub const FILE_VERSION: u32 = 5;
/// The fewest rows a pattern has.
pub const MIN_PATTERN_ROWS: u32 = 1;
/// The most rows a pattern has.
pub const MAX_PATTERN_ROWS: u32 = 256;
/// Rows of a pattern when a file does not say.
pub const DEFAULT_PATTERN_ROWS: u32 = 64;
/// The speed (ticks per row) a song starts at when the file does not say.
pub const DEFAULT_SPEED: u32 = 6;
/// The highest initial speed (the DAW clamps the header to 1..=31).
pub const MAX_INITIAL_SPEED: u32 = 31;
/// The colours of the first eight tracks of a new song (track `i` gets `i % 8`).
pub const DEFAULT_TRACK_COLORS: [&str; 8] = [
    "#4df2c5", "#9da6ff", "#ffde7b", "#70c2ff", "#ff9db5", "#8ef5c5", "#ffa95e", "#b08bff",
];

/// Keys the model does not know, at any level, as `serde_json` holds them
/// (sorted by name when written).
pub type Extras = Map<String, Value>;

/// The unknown keys of an object the editor never looks inside (the file, `data`,
/// `currentSong`, a slot): shared behind an `Arc`, so that a copy of the song (a snapshot for a
/// player or a writer) points at them instead of copying what may be a large value, and
/// copy-on-write when one copy changes them. It dereferences to the map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SharedExtras(Arc<Extras>);

impl SharedExtras {
    /// No unknown keys.
    pub fn new() -> SharedExtras {
        SharedExtras::default()
    }

    /// Whether both are the very same allocation (a copy that was not changed).
    pub fn ptr_eq(&self, other: &SharedExtras) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Deref for SharedExtras {
    type Target = Extras;

    fn deref(&self) -> &Extras {
        &self.0
    }
}

impl DerefMut for SharedExtras {
    /// Copies the map first when another song shares it.
    fn deref_mut(&mut self) -> &mut Extras {
        Arc::make_mut(&mut self.0)
    }
}

impl From<Extras> for SharedExtras {
    fn from(map: Extras) -> SharedExtras {
        SharedExtras(Arc::new(map))
    }
}

impl<'a> IntoIterator for &'a SharedExtras {
    type Item = (&'a String, &'a Value);
    type IntoIter = serde_json::map::Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// A native synth song.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeSong {
    /// The file version this song was read as (1..=5; 5 for a new song). The
    /// writer always writes [`FILE_VERSION`].
    pub version: u32,
    /// `currentSong.title` (`"Untitled song"` when the file has none).
    pub title: String,
    /// `currentSong.author` (`"Unknown"`).
    pub author: String,
    /// `currentSong.bpm`, as the file spells it (120). Not clamped here: the
    /// player clamps to 32..=255.
    pub bpm: Number,
    /// Ticks per row at the start, 1..=31 (the DAW clamps on load; default 6).
    pub initial_speed: u32,
    /// `linearFrequency`: unused by native playback, kept (default `true`).
    pub linear_frequency: bool,
    /// The song's default pattern length, 1..=256 (default 64).
    pub pattern_rows: u32,
    /// The editor's cursor step after an entry, as the file spells it (1).
    pub step_size: Number,
    /// At least one. Shared: clone a song and the patterns are not copied.
    pub patterns: Vec<Arc<NativePattern>>,
    /// Pattern ids in play order (repeats allowed). Ids that name no pattern
    /// are dropped on load; never empty.
    pub sequence: Vec<String>,
    /// The pattern the editor shows; unknown ids fall back to `sequence[0]`.
    pub current_pattern_id: Option<String>,
    /// Exactly [`SLOT_COUNT`] slots, in file order. A slot is addressed by its
    /// own number ([`NativeSlot::slot`]), which is `index + 1` in every file the
    /// DAW writes; see [`NativeSong::slot_index`].
    pub slots: Vec<NativeSlot>,
    /// The editor's selected instrument (`"01"`).
    pub active_instrument_id: Option<String>,
    /// The editor's instrument page, as the file spells it (0).
    pub current_instrument_page: Number,
    /// `songPatches` in file order: the patch id (its key) and its JSON text,
    /// verbatim. Patches no slot names (orphans) are kept; the DAW drops them
    /// on its next save, [`WriteMode::DawCanonical`](super::WriteMode) too.
    pub patches: Vec<(String, Arc<str>)>,
    /// `data.studio`: the faders, the output, the meter and the editor's state. See
    /// [`clip`](super::clip).
    pub studio: Option<Arc<Studio>>,
    /// The file's studio when it cannot be read: it is written back in its place, and what
    /// `studio` holds beside it is not.
    pub(crate) studio_kept: Option<Kept>,
    /// `data.audio`: what was recorded into the song. See [`audio`](super::audio).
    pub audio: Option<Arc<SongAudio>>,
    /// The file's audio when it cannot be read, as with the studio.
    pub(crate) audio_kept: Option<KeptAudio>,
    /// `data.tab`: the tracks that have a fretboard. See [`tab`](super::tab).
    pub tab: Option<Arc<SongTab>>,
    /// The file's fretboards when they cannot be read, likewise.
    pub(crate) tab_kept: Option<Kept>,
    /// Unknown keys of the file object (beside `version` and `data`).
    pub file_extras: SharedExtras,
    /// Unknown keys of `data` (the DAW drops these on re-save).
    pub data_extras: SharedExtras,
    /// Unknown keys of `data.currentSong` (the DAW drops these too).
    pub song_extras: SharedExtras,
}

/// A pattern: tracks of entries.
#[derive(Clone, Debug, PartialEq)]
pub struct NativePattern {
    pub id: String,
    pub name: String,
    /// Rows, 1..=256. (0 only while a file is being read: "the song's".)
    pub rows: u32,
    /// Tracks. Patterns of one song may have different counts; the player
    /// indexes tracks by position (and plays at most 32).
    pub tracks: Vec<NativeTrack>,
    /// The pattern's own meter, where it differs from the song's.
    pub meter: Option<Meter>,
    /// The file's meter when it cannot be read.
    pub(crate) meter_kept: Option<Kept>,
    pub extras: Extras,
}

/// A track: a column of a pattern.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeTrack {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    /// In file order, duplicates and out-of-range rows included.
    pub entries: Vec<NativeEntry>,
    /// `None`: the file has no `interpolations` key (v1 files, and the DAW does
    /// not add one). `Some(vec![])`: it holds `[]` (what the DAW writes for a
    /// track it made).
    pub interpolations: Option<Vec<Interpolation>>,
    /// Notes beside the cells, played by one instrument.
    pub clip: Option<Arc<NoteClip>>,
    /// The automation of the track in this pattern.
    pub lanes: Option<Arc<Lanes>>,
    /// The file's `clip` and `lanes` when they cannot be read.
    pub(crate) kept: Option<Box<KeptKeys>>,
    pub extras: Extras,
}

/// One cell of a track: a row and up to five text columns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NativeEntry {
    /// The row as the file spells it. An entry only plays when this is an
    /// integer-valued number inside the pattern ([`NativeEntry::row_index`]);
    /// `1.5`, `-1`, a string, `null` or no key keep the entry in the file and
    /// match no row (the DAW's rule).
    pub row: Option<Number>,
    /// `"C-4"`, `"F#3"`, `"###"` (note off).
    pub note: Option<String>,
    /// A decimal slot number, `"01"`..`"130"`.
    pub instrument: Option<String>,
    /// Two hex digits.
    pub volume: Option<String>,
    /// Effect column 1 (`"A40"`, `"M80"`, `"F06"`): JSON key `macro`.
    pub macro_: Option<String>,
    /// Effect column 2: JSON key `macro2`.
    pub macro2: Option<String>,
    /// `volumeCommand`, `effectCommand`, `modCell`, `xmCell` ... importers' fields.
    pub extras: Extras,
}

/// How a macro ramp runs between its two values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InterpKind {
    #[default]
    Linear,
    Exponential,
}

/// A macro ramp over a span of rows of one track (a "range").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Interpolation {
    pub start_row: Option<Number>,
    pub end_row: Option<Number>,
    /// The macro, 0..=3.
    pub macro_index: Option<Number>,
    /// 0..=1.
    pub start_value: Option<Number>,
    pub end_value: Option<Number>,
    /// `None`: the key is absent, which the DAW reads as linear.
    pub interpolation: Option<InterpKind>,
    pub extras: Extras,
}

/// One of the 130 instrument slots.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeSlot {
    /// The slot's own number, the one a cell's instrument column names (`"03"`
    /// is the slot numbered 3). `index + 1` in every file the DAW writes. If
    /// two slots carry the same number the FIRST addresses it and the other is
    /// unreachable (the DAW's song bank builds from the first too; both numbers
    /// are written back as they were).
    pub slot: u32,
    pub bank_id: Option<String>,
    pub bank_name: String,
    /// The key into [`NativeSong::patches`]; absent or empty: the slot is empty.
    pub patch_id: Option<String>,
    pub patch_name: String,
    pub instrument_name: String,
    pub source: Option<String>,
    /// `"synth"` for every slot this crate plays. A file without the tag gets it
    /// from [`NativeSong::normalize`] (a v1 slot with a patch is a synth).
    pub instrument_type: Option<String>,
    pub instrument_format: Option<String>,
    /// The slot's mixer volume, 0..=2, as the file spells it; absent = 1.
    pub volume: Option<Number>,
    /// `oplData`, `ahxData`, `xmInstrument`, `modVolume`, anything else.
    pub extras: SharedExtras,
}

// ----------------------------------------------------------------- helpers

/// The DAW's `clampPatternRows`: not finite -> 64, else rounded and held to 1..=256.
pub(crate) fn clamp_pattern_rows(x: f64) -> u32 {
    if !x.is_finite() {
        return DEFAULT_PATTERN_ROWS;
    }
    js_round(x).clamp(MIN_PATTERN_ROWS as f64, MAX_PATTERN_ROWS as f64) as u32
}

/// An integer-valued, non-negative number as a `u32` (`2.0` is 2; `1.5`, `-1`
/// and 2^32 are none).
pub(crate) fn number_as_index(n: &Number) -> Option<u32> {
    if let Some(u) = n.as_u64() {
        return u32::try_from(u).ok();
    }
    let f = n.as_f64()?;
    (f >= 0.0 && f.fract() == 0.0 && f <= u32::MAX as f64).then_some(f as u32)
}

fn take_string(value: Value, key: &str, slot: &mut Option<String>, extras: &mut Extras) {
    match value {
        Value::String(s) => {
            *slot = Some(s);
            extras.remove(key);
        }
        other => {
            *slot = None;
            extras.insert(key.to_owned(), other);
        }
    }
}

fn take_number(value: Value, key: &str, slot: &mut Option<Number>, extras: &mut Extras) {
    match value {
        Value::Number(n) => {
            *slot = Some(n);
            extras.remove(key);
        }
        other => {
            *slot = None;
            extras.insert(key.to_owned(), other);
        }
    }
}

fn custom<E: de::Error, T: fmt::Display>(msg: T) -> E {
    E::custom(msg)
}

/// The JSON a model value writes, keys it does not own appended after its own.
struct Fields<'a> {
    extras: &'a Extras,
    owned: &'a [(&'static str, bool)],
}

impl Fields<'_> {
    /// Whether `key` of the extras would repeat a key the model writes itself.
    fn shadowed(&self, key: &str) -> bool {
        self.owned.iter().any(|(k, set)| *set && *k == key)
    }

    fn write<M: SerializeMap>(&self, map: &mut M) -> Result<(), M::Error> {
        for (k, v) in self.extras {
            if !self.shadowed(k) {
                map.serialize_entry(k, v)?;
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ entries

impl NativeEntry {
    /// An empty entry on `row`.
    pub fn new(row: u32) -> NativeEntry {
        NativeEntry {
            row: Some(Number::from(row)),
            ..NativeEntry::default()
        }
    }

    /// The row this entry plays on: its `row` when that is a non-negative
    /// integer-valued number (`2.0` counts), else `None`.
    pub fn row_index(&self) -> Option<u32> {
        number_as_index(self.row.as_ref()?)
    }

    /// Whether no column holds text and no extra key is set.
    pub fn is_blank(&self) -> bool {
        self.note.is_none()
            && self.instrument.is_none()
            && self.volume.is_none()
            && self.macro_.is_none()
            && self.macro2.is_none()
            && self.extras.is_empty()
    }
}

impl<'de> Deserialize<'de> for NativeEntry {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NativeEntry;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an entry object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<NativeEntry, A::Error> {
                let mut e = NativeEntry::default();
                while let Some(key) = map.next_key::<String>()? {
                    let value = map.next_value::<Value>()?;
                    match key.as_str() {
                        "row" => take_number(value, &key, &mut e.row, &mut e.extras),
                        "note" => take_string(value, &key, &mut e.note, &mut e.extras),
                        "instrument" => take_string(value, &key, &mut e.instrument, &mut e.extras),
                        "volume" => take_string(value, &key, &mut e.volume, &mut e.extras),
                        "macro" => take_string(value, &key, &mut e.macro_, &mut e.extras),
                        "macro2" => take_string(value, &key, &mut e.macro2, &mut e.extras),
                        _ => {
                            e.extras.insert(key, value);
                        }
                    }
                }
                Ok(e)
            }
        }
        d.deserialize_map(V)
    }
}

impl Serialize for NativeEntry {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        if let Some(row) = &self.row {
            map.serialize_entry("row", row)?;
        }
        if let Some(v) = &self.note {
            map.serialize_entry("note", v)?;
        }
        if let Some(v) = &self.instrument {
            map.serialize_entry("instrument", v)?;
        }
        if let Some(v) = &self.volume {
            map.serialize_entry("volume", v)?;
        }
        if let Some(v) = &self.macro_ {
            map.serialize_entry("macro", v)?;
        }
        if let Some(v) = &self.macro2 {
            map.serialize_entry("macro2", v)?;
        }
        Fields {
            extras: &self.extras,
            owned: &[
                ("row", self.row.is_some()),
                ("note", self.note.is_some()),
                ("instrument", self.instrument.is_some()),
                ("volume", self.volume.is_some()),
                ("macro", self.macro_.is_some()),
                ("macro2", self.macro2.is_some()),
            ],
        }
        .write(&mut map)?;
        map.end()
    }
}

// ----------------------------------------------------------- interpolations

impl InterpKind {
    fn name(self) -> &'static str {
        match self {
            InterpKind::Linear => "linear",
            InterpKind::Exponential => "exponential",
        }
    }
}

impl Interpolation {
    /// A range of `macro_index` from `start_row` to `end_row`, ramping from
    /// `start_value` to `end_value` (0..=1). Values that are not finite are 0.
    pub fn new(
        start_row: u32,
        end_row: u32,
        macro_index: u8,
        start_value: f64,
        end_value: f64,
        kind: InterpKind,
    ) -> Interpolation {
        let value = |v: f64| Number::from_f64(v).unwrap_or_else(|| Number::from(0));
        Interpolation {
            start_row: Some(Number::from(start_row)),
            end_row: Some(Number::from(end_row)),
            macro_index: Some(Number::from(macro_index)),
            start_value: Some(value(start_value)),
            end_value: Some(value(end_value)),
            interpolation: Some(kind),
            extras: Extras::new(),
        }
    }

    /// `startRow` when it is a non-negative integer-valued number.
    pub fn start_row_index(&self) -> Option<u32> {
        number_as_index(self.start_row.as_ref()?)
    }

    /// `endRow` when it is a non-negative integer-valued number.
    pub fn end_row_index(&self) -> Option<u32> {
        number_as_index(self.end_row.as_ref()?)
    }

    /// The macro (0..=3) when `macroIndex` is an integer in that range.
    pub fn macro_slot(&self) -> Option<u8> {
        number_as_index(self.macro_index.as_ref()?)
            .filter(|&m| m < 4)
            .map(|m| m as u8)
    }

    /// `startValue` as a float (0 when absent).
    pub fn start_f64(&self) -> f64 {
        self.start_value
            .as_ref()
            .and_then(Number::as_f64)
            .unwrap_or(0.0)
    }

    /// `endValue` as a float (0 when absent).
    pub fn end_f64(&self) -> f64 {
        self.end_value
            .as_ref()
            .and_then(Number::as_f64)
            .unwrap_or(0.0)
    }

    /// How it ramps: linear unless the file says exponential.
    pub fn kind(&self) -> InterpKind {
        self.interpolation.unwrap_or_default()
    }
}

impl<'de> Deserialize<'de> for Interpolation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Interpolation;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an interpolation range object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Interpolation, A::Error> {
                let mut r = Interpolation::default();
                while let Some(key) = map.next_key::<String>()? {
                    let value = map.next_value::<Value>()?;
                    match key.as_str() {
                        "startRow" => take_number(value, &key, &mut r.start_row, &mut r.extras),
                        "endRow" => take_number(value, &key, &mut r.end_row, &mut r.extras),
                        "macroIndex" => take_number(value, &key, &mut r.macro_index, &mut r.extras),
                        "startValue" => take_number(value, &key, &mut r.start_value, &mut r.extras),
                        "endValue" => take_number(value, &key, &mut r.end_value, &mut r.extras),
                        "interpolation" => match value.as_str() {
                            Some("linear") => {
                                r.interpolation = Some(InterpKind::Linear);
                                r.extras.remove(&key);
                            }
                            Some("exponential") => {
                                r.interpolation = Some(InterpKind::Exponential);
                                r.extras.remove(&key);
                            }
                            _ => {
                                r.interpolation = None;
                                r.extras.insert(key, value);
                            }
                        },
                        _ => {
                            r.extras.insert(key, value);
                        }
                    }
                }
                Ok(r)
            }
        }
        d.deserialize_map(V)
    }
}

impl Serialize for Interpolation {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        if let Some(v) = &self.start_row {
            map.serialize_entry("startRow", v)?;
        }
        if let Some(v) = &self.end_row {
            map.serialize_entry("endRow", v)?;
        }
        if let Some(v) = &self.macro_index {
            map.serialize_entry("macroIndex", v)?;
        }
        if let Some(v) = &self.start_value {
            map.serialize_entry("startValue", v)?;
        }
        if let Some(v) = &self.end_value {
            map.serialize_entry("endValue", v)?;
        }
        if let Some(kind) = self.interpolation {
            map.serialize_entry("interpolation", kind.name())?;
        }
        Fields {
            extras: &self.extras,
            owned: &[
                ("startRow", self.start_row.is_some()),
                ("endRow", self.end_row.is_some()),
                ("macroIndex", self.macro_index.is_some()),
                ("startValue", self.start_value.is_some()),
                ("endValue", self.end_value.is_some()),
                ("interpolation", self.interpolation.is_some()),
            ],
        }
        .write(&mut map)?;
        map.end()
    }
}

// ------------------------------------------------------------------- tracks

impl NativeTrack {
    /// An empty track numbered `index` (0-based): `T01` / `Track 1`, coloured
    /// from the DAW's palette, with an empty `interpolations` list (what the DAW
    /// writes for a track it made).
    pub fn new(index: usize) -> NativeTrack {
        NativeTrack {
            id: format!("T{:02}", index + 1),
            name: format!("Track {}", index + 1),
            color: Some(DEFAULT_TRACK_COLORS[index % DEFAULT_TRACK_COLORS.len()].to_owned()),
            entries: Vec::new(),
            interpolations: Some(Vec::new()),
            clip: None,
            lanes: None,
            kept: None,
            extras: Extras::new(),
        }
    }

    /// The JSON the file has for the track's clip when it cannot be read.
    pub fn kept_clip(&self) -> Option<&Kept> {
        self.kept.as_ref()?.clip.as_ref()
    }

    /// The JSON the file has for the track's lanes when the list as a whole cannot be read
    /// (a single lane that cannot is in [`Lanes::kept`]).
    pub fn kept_lanes(&self) -> Option<&Kept> {
        self.kept.as_ref()?.lanes.as_ref()
    }

    /// The entry that plays on `row`: the LAST one in the file whose row is
    /// that number (the DAW keeps the last of duplicates).
    pub fn entry_at(&self, row: u32) -> Option<&NativeEntry> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.row_index() == Some(row))
    }
}

impl<'de> Deserialize<'de> for NativeTrack {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NativeTrack;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a track object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<NativeTrack, A::Error> {
                let mut id = None;
                let mut name = None;
                let mut color = None;
                let mut entries: Option<Vec<NativeEntry>> = None;
                let mut interpolations = None;
                let (mut clip, mut lanes) = (None, None);
                let mut kept = KeptKeys::default();
                let mut extras = Extras::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "id" => take_string(map.next_value()?, &key, &mut id, &mut extras),
                        "name" => take_string(map.next_value()?, &key, &mut name, &mut extras),
                        "color" => take_string(map.next_value()?, &key, &mut color, &mut extras),
                        "entries" => {
                            entries = Some(map.next_value::<Vec<NativeEntry>>().map_err(|e| {
                                custom::<A::Error, _>(format!("a track's entries: {e}"))
                            })?)
                        }
                        "interpolations" => match map.next_value::<Value>()? {
                            Value::Array(items) => {
                                let mut list = Vec::with_capacity(items.len());
                                for item in items {
                                    list.push(Interpolation::deserialize(item).map_err(|e| {
                                        custom::<A::Error, _>(format!(
                                            "a track's interpolations: {e}"
                                        ))
                                    })?);
                                }
                                interpolations = Some(list);
                                extras.remove(&key);
                            }
                            // `null` is what the DAW reads as "none"; keep it as it is.
                            Value::Null => {
                                interpolations = None;
                                extras.insert(key, Value::Null);
                            }
                            _ => {
                                return Err(custom(
                                    "a track's interpolations are not a list (an array of ranges)",
                                ))
                            }
                        },
                        "clip" => {
                            (clip, kept.clip) =
                                read_or_keep(&map.next_value::<Box<RawValue>>()?, clip::read_clip)
                        }
                        "lanes" => {
                            (lanes, kept.lanes) =
                                read_or_keep(&map.next_value::<Box<RawValue>>()?, clip::read_lanes)
                        }
                        _ => {
                            extras.insert(key, map.next_value::<Value>()?);
                        }
                    }
                }
                let Some(entries) = entries else {
                    return Err(custom(format!(
                        "track {} has no entries list (\"entries\": [])",
                        id.as_deref().unwrap_or("?")
                    )));
                };
                Ok(NativeTrack {
                    id: id.unwrap_or_default(),
                    name: name.unwrap_or_default(),
                    color,
                    entries,
                    interpolations,
                    clip: clip.map(Arc::new),
                    lanes: lanes.map(Arc::new),
                    kept: (kept != KeptKeys::default()).then(|| Box::new(kept)),
                    extras,
                })
            }
        }
        d.deserialize_map(V)
    }
}

/// A value that is read whole or kept as its text: a `null` says nothing and is kept without
/// a word.
pub(crate) fn read_or_keep<T>(
    raw: &RawValue,
    read: impl FnOnce(&str) -> Result<T, String>,
) -> (Option<T>, Option<Kept>) {
    match raw.get() {
        "null" => (None, Some(Kept::new("null", None))),
        text => match read(text) {
            Ok(value) => (Some(value), None),
            Err(why) => (None, Some(Kept::new(text, why))),
        },
    }
}

impl Serialize for NativeTrack {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.write(s, false)
    }
}

impl NativeTrack {
    /// Writes the track; `ids` puts the notes' ids into its clip (a snapshot for a player).
    fn write<S: Serializer>(&self, s: S, ids: bool) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        map.serialize_entry("name", &self.name)?;
        if let Some(c) = &self.color {
            map.serialize_entry("color", c)?;
        }
        map.serialize_entry("entries", &self.entries)?;
        if let Some(list) = &self.interpolations {
            map.serialize_entry("interpolations", list)?;
        }
        if let Some(clip) = &self.clip {
            map.serialize_entry("clip", &Raw(clip.text(ids)))?;
        } else if let Some(kept) = self.kept_clip() {
            map.serialize_entry("clip", kept)?;
        }
        if let Some(lanes) = &self.lanes {
            map.serialize_entry("lanes", &Raw(lanes.text()))?;
        } else if let Some(kept) = self.kept_lanes() {
            map.serialize_entry("lanes", kept)?;
        }
        Fields {
            extras: &self.extras,
            owned: &[
                ("id", true),
                ("name", true),
                ("color", self.color.is_some()),
                ("entries", true),
                ("interpolations", self.interpolations.is_some()),
                ("clip", self.clip.is_some() || self.kept_clip().is_some()),
                ("lanes", self.lanes.is_some() || self.kept_lanes().is_some()),
            ],
        }
        .write(&mut map)?;
        map.end()
    }
}

// ----------------------------------------------------------------- patterns

impl NativePattern {
    /// An empty pattern of `rows` rows (1..=256) with `tracks` tracks.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        rows: u32,
        tracks: usize,
    ) -> NativePattern {
        NativePattern {
            id: id.into(),
            name: name.into(),
            rows: rows.clamp(MIN_PATTERN_ROWS, MAX_PATTERN_ROWS),
            tracks: (0..tracks).map(NativeTrack::new).collect(),
            meter: None,
            meter_kept: None,
            extras: Extras::new(),
        }
    }
}

impl<'de> Deserialize<'de> for NativePattern {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NativePattern;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a pattern object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<NativePattern, A::Error> {
                let mut id = None;
                let mut name = None;
                let mut rows = 0u32;
                let mut tracks: Option<Vec<NativeTrack>> = None;
                let (mut meter, mut meter_kept) = (None, None);
                let mut extras = Extras::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "id" => take_string(map.next_value()?, &key, &mut id, &mut extras),
                        "name" => take_string(map.next_value()?, &key, &mut name, &mut extras),
                        // The DAW's `clampPatternRows(rows ?? song rows)`: a number is
                        // rounded and held to 1..=256, null or no key is "the song's"
                        // (0 here, filled in by `normalize`), anything else is 64.
                        "rows" => {
                            rows = match map.next_value::<Value>()? {
                                Value::Number(n) => {
                                    clamp_pattern_rows(n.as_f64().unwrap_or(f64::NAN))
                                }
                                Value::Null => 0,
                                _ => DEFAULT_PATTERN_ROWS,
                            }
                        }
                        "tracks" => {
                            tracks = Some(map.next_value::<Vec<NativeTrack>>().map_err(|e| {
                                custom::<A::Error, _>(format!("a pattern's tracks: {e}"))
                            })?)
                        }
                        "meter" => {
                            (meter, meter_kept) =
                                read_or_keep(&map.next_value::<Box<RawValue>>()?, clip::read_meter)
                        }
                        _ => {
                            extras.insert(key, map.next_value::<Value>()?);
                        }
                    }
                }
                let Some(id) = id else {
                    return Err(custom("a pattern has no id"));
                };
                let Some(tracks) = tracks else {
                    return Err(custom(format!(
                        "pattern {id} has no tracks list (\"tracks\": [])"
                    )));
                };
                Ok(NativePattern {
                    id,
                    name: name.unwrap_or_default(),
                    rows,
                    tracks,
                    meter,
                    meter_kept,
                    extras,
                })
            }
        }
        d.deserialize_map(V)
    }
}

impl Serialize for NativePattern {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.write(s, false)
    }
}

/// The tracks of a pattern, with the ids of their notes.
struct TracksWithIds<'a>(&'a [NativeTrack]);

impl Serialize for TracksWithIds<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        struct One<'a>(&'a NativeTrack);
        impl Serialize for One<'_> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                self.0.write(s, true)
            }
        }
        let mut seq = s.serialize_seq(Some(self.0.len()))?;
        for track in self.0 {
            seq.serialize_element(&One(track))?;
        }
        seq.end()
    }
}

impl NativePattern {
    /// Writes the pattern; `ids` as in a track.
    pub(crate) fn write<S: Serializer>(&self, s: S, ids: bool) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        map.serialize_entry("name", &self.name)?;
        map.serialize_entry("rows", &self.rows)?;
        if ids {
            map.serialize_entry("tracks", &TracksWithIds(&self.tracks))?;
        } else {
            map.serialize_entry("tracks", &self.tracks)?;
        }
        if let Some(meter) = &self.meter {
            map.serialize_entry("meter", meter)?;
        } else if let Some(kept) = &self.meter_kept {
            map.serialize_entry("meter", kept)?;
        }
        Fields {
            extras: &self.extras,
            owned: &[
                ("id", true),
                ("name", true),
                ("rows", true),
                ("tracks", true),
                ("meter", self.meter.is_some() || self.meter_kept.is_some()),
            ],
        }
        .write(&mut map)?;
        map.end()
    }
}

// -------------------------------------------------------------------- slots

impl NativeSlot {
    /// An empty slot numbered `number` (1-based), as the DAW makes them.
    pub fn empty(number: u32) -> NativeSlot {
        NativeSlot {
            slot: number,
            bank_id: None,
            bank_name: String::new(),
            patch_id: None,
            patch_name: String::new(),
            instrument_name: String::new(),
            source: None,
            instrument_type: None,
            instrument_format: None,
            volume: None,
            extras: SharedExtras::new(),
        }
    }

    /// Whether the slot names a patch.
    pub fn is_filled(&self) -> bool {
        self.patch_id.as_deref().is_some_and(|id| !id.is_empty())
    }

    /// The slot's mixer volume (0..=2; 1 when the file has none).
    pub fn volume_f64(&self) -> f64 {
        self.volume
            .as_ref()
            .and_then(Number::as_f64)
            .map(|v| v.clamp(0.0, 2.0))
            .unwrap_or(1.0)
    }

    /// A name for messages: the instrument's, else the patch's, else "unnamed".
    pub fn display_name(&self) -> &str {
        [&self.instrument_name, &self.patch_name]
            .into_iter()
            .find(|n| !n.is_empty())
            .map(String::as_str)
            .unwrap_or("unnamed")
    }

    /// Writes the slot; `extras` is false for the DAW's canonical form, which
    /// rebuilds a slot from a fixed list of keys and drops every other.
    pub(crate) fn write<S: Serializer>(&self, s: S, extras: bool) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("slot", &self.slot)?;
        if let Some(v) = &self.bank_id {
            map.serialize_entry("bankId", v)?;
        }
        map.serialize_entry("bankName", &self.bank_name)?;
        if let Some(v) = &self.patch_id {
            map.serialize_entry("patchId", v)?;
        }
        map.serialize_entry("patchName", &self.patch_name)?;
        map.serialize_entry("instrumentName", &self.instrument_name)?;
        if let Some(v) = &self.source {
            map.serialize_entry("source", v)?;
        }
        if let Some(v) = &self.instrument_type {
            map.serialize_entry("instrumentType", v)?;
        }
        if let Some(v) = &self.instrument_format {
            map.serialize_entry("instrumentFormat", v)?;
        }
        if let Some(v) = &self.volume {
            map.serialize_entry("volume", v)?;
        }
        if extras {
            Fields {
                extras: &self.extras,
                owned: &[
                    ("slot", true),
                    ("bankId", self.bank_id.is_some()),
                    ("bankName", true),
                    ("patchId", self.patch_id.is_some()),
                    ("patchName", true),
                    ("instrumentName", true),
                    ("source", self.source.is_some()),
                    ("instrumentType", self.instrument_type.is_some()),
                    ("instrumentFormat", self.instrument_format.is_some()),
                    ("volume", self.volume.is_some()),
                ],
            }
            .write(&mut map)?;
        }
        map.end()
    }
}

impl Serialize for NativeSlot {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.write(s, true)
    }
}

/// A slot element as read: `Slot(number, slot)`, or none for a `null` (or any
/// non-object) element, which the DAW turns into a default slot.
pub(crate) enum SlotElement {
    Slot(Option<u32>, Box<NativeSlot>),
    Missing,
}

impl<'de> Deserialize<'de> for SlotElement {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = SlotElement;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an instrument slot")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<SlotElement, A::Error> {
                let mut s = NativeSlot::empty(0);
                let mut number = None;
                let mut bank_name = None;
                let mut patch_name = None;
                let mut instrument_name = None;
                while let Some(key) = map.next_key::<String>()? {
                    let value = map.next_value::<Value>()?;
                    match key.as_str() {
                        "slot" => match value.as_u64().and_then(|u| u32::try_from(u).ok()) {
                            Some(n) => {
                                number = Some(n);
                                s.extras.remove(&key);
                            }
                            None => match value.as_f64() {
                                // `3.0`: the number 3.
                                Some(f) if f >= 0.0 && f.fract() == 0.0 && f <= u32::MAX as f64 => {
                                    number = Some(f as u32);
                                    s.extras.remove(&key);
                                }
                                _ => {
                                    number = None;
                                    s.extras.insert(key, value);
                                }
                            },
                        },
                        "bankId" => take_string(value, &key, &mut s.bank_id, &mut s.extras),
                        "bankName" => take_string(value, &key, &mut bank_name, &mut s.extras),
                        "patchId" => take_string(value, &key, &mut s.patch_id, &mut s.extras),
                        "patchName" => take_string(value, &key, &mut patch_name, &mut s.extras),
                        "instrumentName" => {
                            take_string(value, &key, &mut instrument_name, &mut s.extras)
                        }
                        "source" => take_string(value, &key, &mut s.source, &mut s.extras),
                        "instrumentType" => {
                            take_string(value, &key, &mut s.instrument_type, &mut s.extras)
                        }
                        "instrumentFormat" => {
                            take_string(value, &key, &mut s.instrument_format, &mut s.extras)
                        }
                        "volume" => take_number(value, &key, &mut s.volume, &mut s.extras),
                        _ => {
                            s.extras.insert(key, value);
                        }
                    }
                }
                s.bank_name = bank_name.unwrap_or_default();
                s.patch_name = patch_name.unwrap_or_default();
                s.instrument_name = instrument_name.unwrap_or_default();
                Ok(SlotElement::Slot(number, Box::new(s)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<SlotElement, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(SlotElement::Missing)
            }
            fn visit_unit<E: de::Error>(self) -> Result<SlotElement, E> {
                Ok(SlotElement::Missing)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<SlotElement, E> {
                Ok(SlotElement::Missing)
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<SlotElement, E> {
                Ok(SlotElement::Missing)
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<SlotElement, E> {
                Ok(SlotElement::Missing)
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<SlotElement, E> {
                Ok(SlotElement::Missing)
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<SlotElement, E> {
                Ok(SlotElement::Missing)
            }
        }
        d.deserialize_any(V)
    }
}

/// A list that is read when the JSON has an array there and skipped otherwise
/// (the DAW falls back to its default for a `null` or a non-array).
pub(crate) struct LenientList<T>(pub Option<Vec<T>>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for LenientList<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = LenientList<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a list")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<LenientList<T>, A::Error> {
                let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(4096));
                while let Some(item) = seq.next_element::<T>()? {
                    out.push(item);
                }
                Ok(LenientList(Some(out)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<LenientList<T>, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(LenientList(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<LenientList<T>, E> {
                Ok(LenientList(None))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<LenientList<T>, E> {
                Ok(LenientList(None))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<LenientList<T>, E> {
                Ok(LenientList(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<LenientList<T>, E> {
                Ok(LenientList(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<LenientList<T>, E> {
                Ok(LenientList(None))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<LenientList<T>, E> {
                Ok(LenientList(None))
            }
        }
        d.deserialize_any(V(std::marker::PhantomData))
    }
}

// --------------------------------------------------------------------- song

/// The DAW's instrument types: `normalizeInstrumentType` (legacy `mod` is `sampler`).
fn normalize_instrument_type(raw: Option<&str>) -> Option<&'static str> {
    match raw? {
        "synth" => Some("synth"),
        "sampler" | "mod" => Some("sampler"),
        "ahx" => Some("ahx"),
        "opl" => Some("opl"),
        _ => None,
    }
}

fn normalize_instrument_format(raw: Option<&str>) -> Option<&'static str> {
    match raw? {
        "native" => Some("native"),
        "protracker" => Some("protracker"),
        "xm" => Some("xm"),
        "s3m" => Some("s3m"),
        "ahx" => Some("ahx"),
        "sid" => Some("sid"),
        "a2m" => Some("a2m"),
        _ => None,
    }
}

/// JavaScript truthiness of a JSON value (the DAW tests `slot.oplData` as one).
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

impl NativeSong {
    /// The DAW's brand-new song: one pattern of 8 tracks `T01..T08` and 64 rows,
    /// bpm 120, speed 6, 130 empty slots, no patches.
    pub fn empty() -> NativeSong {
        let mut song = NativeSong {
            version: FILE_VERSION,
            title: "Untitled song".to_owned(),
            author: "Unknown".to_owned(),
            bpm: Number::from(120),
            initial_speed: DEFAULT_SPEED,
            linear_frequency: true,
            pattern_rows: DEFAULT_PATTERN_ROWS,
            step_size: Number::from(1),
            patterns: vec![Arc::new(NativePattern::new(
                "pattern-1",
                "Pattern 1",
                DEFAULT_PATTERN_ROWS,
                8,
            ))],
            sequence: vec!["pattern-1".to_owned()],
            current_pattern_id: Some("pattern-1".to_owned()),
            slots: Vec::new(),
            active_instrument_id: None,
            current_instrument_page: Number::from(0),
            patches: Vec::new(),
            studio: None,
            studio_kept: None,
            audio: None,
            audio_kept: None,
            tab: None,
            tab_kept: None,
            file_extras: SharedExtras::new(),
            data_extras: SharedExtras::new(),
            song_extras: SharedExtras::new(),
        };
        song.normalize();
        song
    }

    /// The JSON text of the patch `id` in `songPatches`.
    pub fn patch(&self, id: &str) -> Option<&Arc<str>> {
        self.patches.iter().find(|(k, _)| k == id).map(|(_, v)| v)
    }

    /// Index into [`slots`](Self::slots) of the slot numbered `number` (what a
    /// cell's instrument column names: `"03"` is 3). The first slot with that
    /// number; `None` when no slot has it.
    pub fn slot_index(&self, number: u32) -> Option<usize> {
        self.slots.iter().position(|s| s.slot == number)
    }

    /// The patch text of the slot numbered `number`: its `patchId` looked up in
    /// the song's patches. `None` for an empty slot, a missing number, or a
    /// `patchId` the song has no patch for.
    pub fn slot_patch(&self, number: u32) -> Option<&Arc<str>> {
        let slot = &self.slots[self.slot_index(number)?];
        self.patch(slot.patch_id.as_deref().filter(|id| !id.is_empty())?)
    }

    /// Index of the pattern with this id.
    pub fn pattern_index(&self, id: &str) -> Option<usize> {
        self.patterns.iter().position(|p| p.id == id)
    }

    /// The most tracks any pattern has (the player plays at most 32).
    pub fn track_count(&self) -> usize {
        self.patterns
            .iter()
            .map(|p| p.tracks.len())
            .max()
            .unwrap_or(0)
    }

    /// Slot numbers that more than one slot carries (only the first of each
    /// can be addressed), each listed once.
    pub fn duplicate_slot_numbers(&self) -> Vec<u32> {
        let mut seen = std::collections::HashSet::new();
        let mut dups = Vec::new();
        for slot in &self.slots {
            if !seen.insert(slot.slot) && !dups.contains(&slot.slot) {
                dups.push(slot.slot);
            }
        }
        dups
    }

    /// Ids of patches in the song that no slot names (the DAW drops them on its
    /// next save), in file order.
    pub fn orphan_patch_ids(&self) -> Vec<&str> {
        self.patches
            .iter()
            .map(|(id, _)| id.as_str())
            .filter(|id| {
                !self
                    .slots
                    .iter()
                    .any(|s| s.patch_id.as_deref() == Some(*id))
            })
            .collect()
    }

    /// The loader's rules (port of the DAW's `loadSongFile`), applied to a song
    /// in memory; applying them twice changes nothing.
    ///
    /// * the initial speed is held to 1..=31, the default pattern length to 1..=256;
    /// * a song with no pattern gets one empty pattern (8 tracks, the default
    ///   length); a pattern whose `rows` is 0 ("the song's") gets the default
    ///   length; every length is held to 1..=256;
    /// * the sequence keeps the ids that name a pattern, in order and with
    ///   repeats, and is `[first pattern]` when none is left;
    /// * the current pattern is the sequence's first when it names no pattern;
    /// * the slots are cut or padded with empty ones to exactly 130, keeping
    ///   each slot's own number;
    /// * a slot without `instrumentType`/`instrumentFormat` gets them inferred
    ///   (the DAW's `inferSlotTags`: a slot with a patch is `synth`/`native`);
    /// * clips and lanes over the limits of a whole song become text that is kept and not
    ///   played, and every note, point, clip, set of lanes and fretboard gets its id or `rev`;
    /// * the chains of effects go to the tracks they belong to, each effect with an id of its
    ///   own.
    pub fn normalize(&mut self) {
        self.initial_speed = self.initial_speed.clamp(1, MAX_INITIAL_SPEED);
        self.pattern_rows = self.pattern_rows.clamp(MIN_PATTERN_ROWS, MAX_PATTERN_ROWS);
        if self.patterns.is_empty() {
            self.patterns.push(Arc::new(NativePattern::new(
                "pattern-1",
                "Pattern 1",
                self.pattern_rows,
                8,
            )));
        }
        let default_rows = self.pattern_rows;
        for pattern in &mut self.patterns {
            let rows = pattern.rows;
            let want = if rows == 0 {
                default_rows
            } else {
                rows.clamp(MIN_PATTERN_ROWS, MAX_PATTERN_ROWS)
            };
            if want != rows {
                Arc::make_mut(pattern).rows = want;
            }
        }
        let patterns = &self.patterns;
        self.sequence
            .retain(|id| patterns.iter().any(|p| &p.id == id));
        if self.sequence.is_empty() {
            self.sequence.push(self.patterns[0].id.clone());
        }
        let current_ok = self
            .current_pattern_id
            .as_deref()
            .is_some_and(|id| self.patterns.iter().any(|p| p.id == id));
        if !current_ok {
            self.current_pattern_id = Some(self.sequence[0].clone());
        }

        self.slots.truncate(SLOT_COUNT);
        while self.slots.len() < SLOT_COUNT {
            let number = self.slots.len() as u32 + 1;
            self.slots.push(NativeSlot::empty(number));
        }
        for i in 0..self.slots.len() {
            self.infer_slot_tags(i);
        }
        self.hold_to_limits();
        self.number_notes();
    }

    /// The JSON the file has for `data.studio` when it cannot be read.
    pub fn kept_studio(&self) -> Option<&Kept> {
        self.studio_kept.as_ref()
    }

    /// The JSON the file has for `data.tab` when it cannot be read.
    pub fn kept_tab(&self) -> Option<&Kept> {
        self.tab_kept.as_ref()
    }

    /// The JSON the file has for `data.audio` when it cannot be read.
    pub fn kept_audio(&self) -> Option<&Kept> {
        self.audio_kept.as_ref().map(|k| &k.json)
    }

    /// The DAW's `inferSlotTags` for one slot (native song).
    fn infer_slot_tags(&mut self, index: usize) {
        let patch_type = {
            let slot = &self.slots[index];
            let kind = normalize_instrument_type(slot.instrument_type.as_deref());
            let format = normalize_instrument_format(slot.instrument_format.as_deref());
            if kind.is_some() && format.is_some() {
                None
            } else {
                slot.patch_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .and_then(|id| self.patch(id))
                    .and_then(|text| super::patch::peek_instrument_type(text))
            }
        };
        let slot = &mut self.slots[index];
        let kind = normalize_instrument_type(slot.instrument_type.as_deref());
        let format = normalize_instrument_format(slot.instrument_format.as_deref());
        let (kind, format) = match (kind, format) {
            (Some(k), Some(f)) => (Some(k), Some(f)),
            _ => {
                if slot.extras.get("oplData").is_some_and(truthy) {
                    (Some("opl"), Some(format.unwrap_or("s3m")))
                } else {
                    let filled = slot.is_filled();
                    let patch_resolved = if filled {
                        normalize_instrument_type(patch_type.as_deref())
                    } else {
                        None
                    };
                    let resolved = patch_resolved.or(kind).or(filled.then_some("synth"));
                    match resolved {
                        None => (None, None),
                        Some(resolved) => match format {
                            Some(f) => (Some(resolved), Some(f)),
                            None if resolved == "sampler" => {
                                let legacy = slot.instrument_type.as_deref() == Some("mod")
                                    || patch_type.as_deref() == Some("mod");
                                // The song is native, whose lineage is native unless
                                // the slot came from an importer (legacy `mod`).
                                (
                                    Some("sampler"),
                                    Some(if legacy { "protracker" } else { "native" }),
                                )
                            }
                            None if resolved == "ahx" => (Some("ahx"), Some("ahx")),
                            None => (Some(resolved), Some("native")),
                        },
                    }
                }
            }
        };
        slot.extras.remove("instrumentType");
        slot.extras.remove("instrumentFormat");
        slot.instrument_type = kind.map(str::to_owned);
        slot.instrument_format = format.map(str::to_owned);
    }

    /// Why this song cannot play here, or `Ok`: the first slot whose instrument
    /// is not a synth (a sampler, AdLib or AHX instrument).
    pub fn check_synth_only(&self) -> Result<(), String> {
        for slot in &self.slots {
            match slot.instrument_type.as_deref() {
                None | Some("synth") => {}
                Some(kind) => {
                    return Err(format!(
                        "This .cmod's instrument {:02} ({}) is a {} instrument; only synth instruments play here for now.",
                        slot.slot,
                        slot.display_name(),
                        kind
                    ));
                }
            }
        }
        Ok(())
    }
}
