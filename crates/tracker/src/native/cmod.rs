//! Reading and writing a `.cmod`: the container (ZIP or plain JSON) and the
//! JSON of a [`NativeSong`].
//!
//! One reader and one writer; the document layer and the hosts call these and
//! nothing else touches bytes.
//!
//! **Read** ([`read_cmod`]): a ZIP when the file starts with `PK` (the first
//! `.json` entry, any of the layouts the DAW's JSZip reads), else UTF-8 JSON
//! (the DAW's early v1 files and its autosave are plain JSON; a BOM is
//! skipped). Then the DAW's loader rules ([`NativeSong::normalize`]) and our
//! own refusals, each with a message that says what to do:
//!
//! * a `moduleFormat` other than `native`, and a slot whose instrument is not a
//!   synth, are refused (this crate plays native synth songs; the DAW loads
//!   those as other formats);
//! * a file `version` that is not an integer from 1 to 5 (the string `"5"`
//!   too), a missing `data`, JSON that is not a song, a ZIP that is damaged,
//!   encrypted, zip64 or unpacks to more than 128 MiB, and bytes that are
//!   neither ZIP nor JSON, are errors that start `Cannot read this .cmod:`.
//!
//! More than 32 tracks is NOT refused here: the document layer refuses at open
//! and the mixer plays the first 32.
//!
//! **Write** ([`write_cmod`], [`to_json`]): version 5, 130 slots, the keys in
//! the order the DAW writes them, 2-space JSON, the ZIP entry `song.json`
//! (DEFLATE level 6, constant timestamp: the same song gives the same bytes),
//! and behind it the sounds of the song's recordings, if it has any. JSON alone
//! ([`to_json`]) has no sound: its recordings are missing when it is read.
//! [`WriteMode::Lossless`] keeps everything the song holds, unknown keys and
//! orphan patches included; [`WriteMode::DawCanonical`] writes what the DAW
//! would write back after loading the song (for tests against the DAW, and for
//! a file that must contain nothing the DAW would drop).

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde::Deserialize;
use serde_json::ser::PrettyFormatter;
use serde_json::value::RawValue;
use serde_json::{Number, Value};

use super::audio::SongAudio;
use super::audio_file::{self, AudioOut, KeptAudio, Lines};
use super::clip::{self, Kept, Raw, Studio, StudioOut};
use super::model::{
    clamp_pattern_rows, read_or_keep, Extras, LenientList, NativePattern, NativeSlot, NativeSong,
    SlotElement, DEFAULT_PATTERN_ROWS, DEFAULT_SPEED, FILE_VERSION, MAX_INITIAL_SPEED, SLOT_COUNT,
};
use super::tab::{self, SongTab};
use super::zip::{self, Archive};
use crate::effects::js_round;

/// What a write keeps of the song (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriteMode {
    /// Everything: unknown keys at every level, orphan patches.
    #[default]
    Lossless,
    /// What the DAW writes back: no unknown keys at the file, `data`,
    /// `currentSong` or slot level, nor a studio, recorded sound or fretboards (it keeps what it does not know in patterns,
    /// tracks, entries and patches: clips, lanes, playing settings and kits), no patch that
    /// no slot names.
    DawCanonical,
}

/// What [`peek_cmod`] reads without parsing a song's patterns or patches.
#[derive(Clone, Debug, PartialEq)]
pub struct CmodInfo {
    /// The file version (1..=5).
    pub version: u32,
    /// `data.moduleFormat` as the file says; `native` when absent.
    pub module_format: String,
    /// `data.currentSong.title` (`"Untitled song"` when absent).
    pub title: String,
    /// `data.currentSong.author` (`"Unknown"` when absent).
    pub author: String,
    /// The song's JSON text in bytes (unpacked).
    pub size: usize,
}

const NEITHER: &str = "Cannot read this .cmod: it is neither a ZIP archive nor JSON text.";

fn foreign_format(format: &str) -> String {
    format!(
        "This .cmod holds a {format} song (moduleFormat '{format}'); only native synth songs play here for now."
    )
}

// ------------------------------------------------------------------- reading

/// Reads a `.cmod` from its bytes: a ZIP archive or plain JSON. See the module docs.
pub fn read_cmod(bytes: &[u8]) -> Result<NativeSong, String> {
    let (text, archive) = container_text(bytes)?;
    let mut song = parse_text(&text, archive.is_some())?;
    if let Some(archive) = &archive {
        audio_file::unpack_sounds(&mut song, archive);
    }
    Ok(song)
}

/// Reads a song from JSON text (a v1 file saved as plain JSON, the DAW's
/// autosave). A leading BOM is skipped.
pub fn read_cmod_json(text: &str) -> Result<NativeSong, String> {
    parse_text(text, false)
}

/// What a `.cmod` says about itself, without parsing patterns or patches
/// (the container is unpacked, the JSON scanned). Refuses the same containers
/// and versions as [`read_cmod`] but not a foreign `moduleFormat`: the
/// answer says which format it is.
pub fn peek_cmod(bytes: &[u8]) -> Result<CmodInfo, String> {
    #[derive(Deserialize)]
    struct File {
        #[serde(default)]
        version: Option<Value>,
        #[serde(default)]
        data: Option<Data>,
    }
    #[derive(Deserialize)]
    struct Data {
        #[serde(
            default,
            rename = "moduleFormat",
            deserialize_with = "super::patch::lenient"
        )]
        module_format: Option<String>,
        #[serde(
            default,
            rename = "currentSong",
            deserialize_with = "super::patch::lenient"
        )]
        current_song: Option<Song>,
    }
    #[derive(Deserialize)]
    struct Song {
        #[serde(default, deserialize_with = "super::patch::lenient")]
        title: Option<String>,
        #[serde(default, deserialize_with = "super::patch::lenient")]
        author: Option<String>,
    }

    let (text, archive) = container_text(bytes)?;
    let body = song_json(&text, archive.is_some())?;
    let file: File =
        serde_json::from_str(body).map_err(|e| format!("Cannot read this .cmod: {e}"))?;
    let version = check_version(file.version.as_ref())?;
    let data = file
        .data
        .ok_or_else(|| "Cannot read this .cmod: it has no \"data\" (a .cmod holds {\"version\": 1-5, \"data\": {...}}).".to_owned())?;
    let song = data.current_song;
    Ok(CmodInfo {
        version,
        module_format: data.module_format.unwrap_or_else(|| "native".to_owned()),
        title: song
            .as_ref()
            .and_then(|s| s.title.clone())
            .unwrap_or_else(|| "Untitled song".to_owned()),
        author: song
            .as_ref()
            .and_then(|s| s.author.clone())
            .unwrap_or_else(|| "Unknown".to_owned()),
        size: body.len(),
    })
}

/// The JSON text of a `.cmod` file, and the ZIP archive it came out of if there is one.
fn container_text(bytes: &[u8]) -> Result<(Cow<'_, str>, Option<Archive<'_>>), String> {
    if bytes.is_empty() {
        return Err("Cannot read this .cmod: the file is empty.".into());
    }
    if bytes.starts_with(b"PK") {
        let archive = zip::open(bytes)?;
        let text = String::from_utf8(archive.song()?).map_err(|_| {
            "Cannot read this .cmod: the song in the ZIP archive is not UTF-8 text.".to_owned()
        })?;
        Ok((Cow::Owned(text), Some(archive)))
    } else {
        let text = std::str::from_utf8(bytes).map_err(|_| NEITHER.to_owned())?;
        Ok((Cow::Borrowed(text), None))
    }
}

/// The text without a BOM, checked to be a JSON object.
fn song_json(text: &str, from_zip: bool) -> Result<&str, String> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    match body.trim_start().chars().next() {
        Some('{') => Ok(body),
        _ if from_zip => {
            Err("Cannot read this .cmod: the song in the ZIP archive is not JSON text.".into())
        }
        _ => Err(NEITHER.into()),
    }
}

fn parse_text(text: &str, from_zip: bool) -> Result<NativeSong, String> {
    let body = song_json(text, from_zip)?;
    match serde_json::from_str::<RawFile>(body) {
        Ok(file) => finish(file),
        Err(e) => {
            // A song of another format may well not fit our shapes: say what it is.
            if let Some(format) = foreign_format_of(body) {
                return Err(foreign_format(&format));
            }
            Err(format!("Cannot read this .cmod: {e}"))
        }
    }
}

/// The `moduleFormat` of a file that failed to parse, when it names another format.
fn foreign_format_of(body: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct File {
        data: Option<Data>,
    }
    #[derive(Deserialize)]
    struct Data {
        #[serde(
            default,
            rename = "moduleFormat",
            deserialize_with = "super::patch::lenient"
        )]
        module_format: Option<String>,
    }
    let format = serde_json::from_str::<File>(body)
        .ok()?
        .data?
        .module_format?;
    (format != "native").then_some(format)
}

/// The file version, or why it is refused.
fn check_version(version: Option<&Value>) -> Result<u32, String> {
    let Some(v) = version else {
        return Err("Cannot read this .cmod: it has no \"version\" (a .cmod holds {\"version\": 1-5, \"data\": {...}}).".into());
    };
    if let Value::Number(n) = v {
        if let Some(f) = n.as_f64() {
            if f.fract() == 0.0 && (1.0..=FILE_VERSION as f64).contains(&f) {
                return Ok(f as u32);
            }
        }
    }
    Err(format!(
        "Cannot read this .cmod: its file version is {v}, but this reader knows versions 1 to {FILE_VERSION} (a whole number); it was probably saved by a newer program or is not a .cmod."
    ))
}

/// The file object as read: the parts that need no judgement yet.
struct RawFile {
    version: Option<Value>,
    data: Option<RawData>,
    extras: Extras,
}

/// `data` as read: small fields as JSON values (the loader's rules decide what
/// to make of a wrong type), the big ones typed.
#[derive(Default)]
struct RawData {
    current_song: Value,
    module_format: Value,
    initial_speed: Value,
    linear_frequency: Value,
    pattern_rows: Value,
    step_size: Value,
    patterns: Option<Vec<NativePattern>>,
    sequence: Value,
    current_pattern_id: Value,
    slots: Option<Vec<SlotElement>>,
    active_instrument_id: Value,
    current_instrument_page: Value,
    patches: Vec<(String, Arc<str>)>,
    studio: Option<Studio>,
    studio_kept: Option<Kept>,
    audio: Option<SongAudio>,
    audio_kept: Option<Kept>,
    tab: Option<SongTab>,
    tab_kept: Option<Kept>,
    extras: Extras,
}

fn ctx<E: de::Error>(what: &str, e: impl fmt::Display) -> E {
    E::custom(format!("{what}: {e}"))
}

impl<'de> Deserialize<'de> for RawFile {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = RawFile;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a song file object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawFile, A::Error> {
                let mut file = RawFile {
                    version: None,
                    data: None,
                    extras: Extras::new(),
                };
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "version" => file.version = Some(map.next_value::<Value>()?),
                        "data" => file.data = map.next_value::<MaybeData>()?.0,
                        _ => {
                            file.extras.insert(key, map.next_value::<Value>()?);
                        }
                    }
                }
                Ok(file)
            }
        }
        d.deserialize_map(V)
    }
}

/// `data`: an object, or `null` (which the DAW reads as "no data").
struct MaybeData(Option<RawData>);

impl<'de> Deserialize<'de> for MaybeData {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MaybeData;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the song's data object")
            }
            fn visit_unit<E: de::Error>(self) -> Result<MaybeData, E> {
                Ok(MaybeData(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MaybeData, A::Error> {
                let mut data = RawData::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "currentSong" => data.current_song = map.next_value()?,
                        "moduleFormat" => data.module_format = map.next_value()?,
                        "initialSpeed" => data.initial_speed = map.next_value()?,
                        "linearFrequency" => data.linear_frequency = map.next_value()?,
                        "patternRows" => data.pattern_rows = map.next_value()?,
                        "stepSize" => data.step_size = map.next_value()?,
                        "sequence" => data.sequence = map.next_value()?,
                        "currentPatternId" => data.current_pattern_id = map.next_value()?,
                        "activeInstrumentId" => data.active_instrument_id = map.next_value()?,
                        "currentInstrumentPage" => {
                            data.current_instrument_page = map.next_value()?
                        }
                        "patterns" => {
                            data.patterns = map
                                .next_value::<LenientList<NativePattern>>()
                                .map_err(|e| ctx::<A::Error>("data.patterns", e))?
                                .0
                        }
                        "instrumentSlots" => {
                            data.slots = map
                                .next_value::<LenientList<SlotElement>>()
                                .map_err(|e| ctx::<A::Error>("data.instrumentSlots", e))?
                                .0
                        }
                        "songPatches" => {
                            data.patches = map
                                .next_value::<PatchMap>()
                                .map_err(|e| ctx::<A::Error>("data.songPatches", e))?
                                .0
                        }
                        "studio" => {
                            (data.studio, data.studio_kept) =
                                read_or_keep(&map.next_value::<Box<RawValue>>()?, clip::read_studio)
                        }
                        "audio" => {
                            let raw = map.next_value::<Box<RawValue>>()?;
                            (data.audio, data.audio_kept) =
                                read_or_keep(&raw, audio_file::read_audio)
                        }
                        "tab" => {
                            let raw = map.next_value::<Box<RawValue>>()?;
                            (data.tab, data.tab_kept) = read_or_keep(&raw, tab::read_tab)
                        }
                        _ => {
                            data.extras.insert(key, map.next_value::<Value>()?);
                        }
                    }
                }
                Ok(MaybeData(Some(data)))
            }
        }
        d.deserialize_any(V)
    }
}

/// `songPatches`: each patch as the text it has in the file (a borrowed
/// `RawValue`, copied once into an `Arc<str>`).
struct PatchMap(Vec<(String, Arc<str>)>);

impl<'de> Deserialize<'de> for PatchMap {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = PatchMap;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object of patches")
            }
            fn visit_unit<E: de::Error>(self) -> Result<PatchMap, E> {
                Ok(PatchMap(Vec::new()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PatchMap, A::Error> {
                let mut patches: Vec<(String, Arc<str>)> = Vec::new();
                let mut index: HashMap<String, usize> = HashMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    let raw: &'de RawValue = map.next_value()?;
                    let text = raw.get();
                    match text.as_bytes().first() {
                        Some(b'{') => {}
                        // The DAW skips a patch that is `null`.
                        Some(b'n') => continue,
                        _ => {
                            return Err(de::Error::custom(format!("patch {key} is not an object")))
                        }
                    }
                    let text: Arc<str> = Arc::from(text);
                    // A repeated key keeps its first place and its last value
                    // (what `JSON.parse` does).
                    match index.get(&key) {
                        Some(&at) => patches[at].1 = text,
                        None => {
                            index.insert(key.clone(), patches.len());
                            patches.push((key, text));
                        }
                    }
                }
                Ok(PatchMap(patches))
            }
        }
        d.deserialize_any(V)
    }
}

/// The loader: the DAW's `loadSongFile` rules and our refusals.
fn finish(file: RawFile) -> Result<NativeSong, String> {
    let version = check_version(file.version.as_ref())?;
    let Some(data) = file.data else {
        return Err("Cannot read this .cmod: it has no \"data\" (a .cmod holds {\"version\": 1-5, \"data\": {...}}).".into());
    };

    // Which format? An absent tag is native, unless a slot carries the legacy
    // `mod` type, which is how an old MOD import marked itself.
    match &data.module_format {
        Value::String(s) if s == "native" => {}
        Value::String(s) => return Err(foreign_format(s)),
        Value::Null => {
            let legacy_mod = data.slots.iter().flatten().any(|e| match e {
                SlotElement::Slot(_, s) => s.instrument_type.as_deref() == Some("mod"),
                SlotElement::Missing => false,
            });
            if legacy_mod {
                return Err(foreign_format("protracker"));
            }
        }
        other => return Err(foreign_format(&other.to_string())),
    }

    let mut song = NativeSong::empty();
    song.version = version;
    song.file_extras = file.extras.into();

    // currentSong
    song.title = "Untitled song".to_owned();
    song.author = "Unknown".to_owned();
    song.bpm = Number::from(120);
    song.song_extras = Default::default();
    if let Value::Object(meta) = data.current_song {
        for (k, v) in meta {
            match (k.as_str(), v) {
                ("title", Value::String(s)) => song.title = s,
                ("author", Value::String(s)) => song.author = s,
                ("bpm", Value::Number(n)) => song.bpm = n,
                (_, v) => {
                    song.song_extras.insert(k, v);
                }
            }
        }
    }

    song.initial_speed = match &data.initial_speed {
        Value::Number(n) => {
            let v = n.as_f64().unwrap_or(DEFAULT_SPEED as f64);
            js_round(v.clamp(1.0, MAX_INITIAL_SPEED as f64)) as u32
        }
        _ => DEFAULT_SPEED,
    };
    song.linear_frequency = data.linear_frequency.as_bool().unwrap_or(true);
    song.pattern_rows = match &data.pattern_rows {
        Value::Number(n) => clamp_pattern_rows(n.as_f64().unwrap_or(f64::NAN)),
        _ => DEFAULT_PATTERN_ROWS,
    };
    song.step_size = match data.step_size {
        Value::Number(n) => n,
        _ => Number::from(1),
    };
    song.current_instrument_page = match data.current_instrument_page {
        Value::Number(n) => n,
        _ => Number::from(0),
    };
    song.active_instrument_id = match data.active_instrument_id {
        Value::String(s) => Some(s),
        _ => None,
    };
    song.current_pattern_id = match data.current_pattern_id {
        Value::String(s) => Some(s),
        _ => None,
    };

    song.patterns = match data.patterns {
        Some(list) => list.into_iter().map(Arc::new).collect(),
        None => Vec::new(),
    };
    song.sequence = match data.sequence {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect(),
        Value::Null => Vec::new(),
        _ => {
            return Err(
                "Cannot read this .cmod: data.sequence is not a list of pattern ids.".into(),
            )
        }
    };

    song.slots = match data.slots {
        Some(elements) => elements
            .into_iter()
            .take(SLOT_COUNT)
            .enumerate()
            .map(|(i, element)| match element {
                SlotElement::Slot(number, mut slot) => {
                    slot.slot = number.unwrap_or(i as u32 + 1);
                    *slot
                }
                SlotElement::Missing => NativeSlot::empty(i as u32 + 1),
            })
            .collect(),
        None => Vec::new(),
    };
    song.patches = data.patches;
    song.studio = data.studio.map(Arc::new);
    song.studio_kept = data.studio_kept;
    song.audio = data.audio.filter(|a| !a.is_empty()).map(Arc::new);
    song.audio_kept = data.audio_kept.map(|json| KeptAudio {
        json,
        sounds: Vec::new(),
    });
    song.tab = data.tab.filter(|t| !t.is_empty()).map(Arc::new);
    song.tab_kept = data.tab_kept;
    song.data_extras = data.extras.into();

    song.normalize();
    song.check_synth_only()?;
    Ok(song)
}

// ------------------------------------------------------------------- writing

/// The song as a `.cmod` file: a ZIP archive with the entry `song.json`
/// (DEFLATE level 6) and the sounds of its recordings. [`WriteMode::Lossless`].
pub fn write_cmod(song: &NativeSong) -> Result<Vec<u8>, String> {
    write_cmod_with(song, WriteMode::Lossless)
}

/// The song as a `.cmod` file in a [`WriteMode`].
pub fn write_cmod_with(song: &NativeSong, mode: WriteMode) -> Result<Vec<u8>, String> {
    let json = to_json(song, mode)?;
    let sounds = match mode {
        WriteMode::Lossless => audio_file::sounds(song, false),
        WriteMode::DawCanonical => Vec::new(),
    };
    zip::write(json.as_bytes(), zip::Method::Deflate(6), &sounds)
}

/// The song as a `.cmod` file whose entry is STORED, not compressed: the same
/// song, a larger file, written in a fraction of the time. For a host that must
/// not spend milliseconds compressing megabytes on a thread that has frames to
/// draw (a snapshot of the document for the game's own use); every reader
/// reads it. [`WriteMode::Lossless`].
pub fn write_cmod_stored(song: &NativeSong) -> Result<Vec<u8>, String> {
    let json = to_json(song, WriteMode::Lossless)?;
    zip::write(
        json.as_bytes(),
        zip::Method::Stored,
        &audio_file::sounds(song, false),
    )
}

/// The song for a player that is to take this document's edits live: as
/// [`write_cmod_stored`], with the ids of the notes beside them (`"ids"` in a clip), so that
/// the player that reads it knows a note by the id the document has for it. Recordings are
/// without their sound: each has its [`key`](super::Recording::key) (16 hex digits), by which
/// the player finds what it was given once. Not a file for a user: ids mean nothing in one.
pub fn write_cmod_snapshot(song: &NativeSong) -> Result<Vec<u8>, String> {
    let json = json_of(song, WriteMode::Lossless, true, true)?;
    zip::write(json.as_bytes(), zip::Method::Stored, &[])
}

/// The song as a `.cmod` file without the sounds of its recordings: each has its
/// [`key`](super::Recording::key) (16 hex digits), and whoever writes this keeps the sounds
/// ([`Recording::packed`](super::Recording::packed)) under those keys. So a song with an hour
/// of sound is written anew after every edit in no time. Any reader opens it, with those
/// recordings missing; [`NativeSong::give_sounds`] puts them back. Packed lightly, for the
/// thread that draws the frames may be the one that does it. [`WriteMode::Lossless`].
pub fn write_cmod_apart(song: &NativeSong) -> Result<Vec<u8>, String> {
    let json = json_of(song, WriteMode::Lossless, false, true)?;
    let sounds = audio_file::sounds(song, true);
    zip::write(json.as_bytes(), zip::Method::Deflate(1), &sounds)
}

impl NativeSong {
    /// Gives the recordings that are missing here the sounds that `sound` has for their
    /// [`key`](super::Recording::key)s, each as a FLAC file. One that cannot be read or is
    /// another sound is not taken: that recording stays missing, and keeps its key.
    pub fn give_sounds(&mut self, sound: impl FnMut(u64) -> Option<Vec<u8>>) {
        if let Some(audio) = &mut self.audio {
            audio_file::give_sounds(Arc::make_mut(audio), sound);
        }
    }
}

/// The song's JSON, as the DAW writes it: 2-space indent, no trailing newline.
/// What `write_cmod_with` puts in the ZIP; the plain JSON file of v1 and the
/// autosave.
pub fn to_json(song: &NativeSong, mode: WriteMode) -> Result<String, String> {
    json_of(song, mode, false, false)
}

fn json_of(song: &NativeSong, mode: WriteMode, ids: bool, keys: bool) -> Result<String, String> {
    let patches = patches_to_write(song, mode)?;
    let out = SongOut {
        song,
        mode,
        ids,
        keys,
        patches: &patches,
    };
    let mut buf = Vec::new();
    let mut ser =
        serde_json::Serializer::with_formatter(&mut buf, PrettyFormatter::with_indent(b"  "));
    out.serialize(&mut ser)
        .map_err(|e| format!("Cannot write this song: {e}"))?;
    String::from_utf8(buf).map_err(|e| format!("Cannot write this song: {e}"))
}

/// The patches to write, each as a borrowed `RawValue` over the stored text.
fn patches_to_write(song: &NativeSong, mode: WriteMode) -> Result<Vec<(&str, &RawValue)>, String> {
    fn raw<'a>(id: &str, text: &'a str) -> Result<&'a RawValue, String> {
        serde_json::from_str::<&RawValue>(text)
            .map_err(|e| format!("Cannot write this song: patch {id} is not valid JSON ({e})."))
    }
    let mut out = Vec::with_capacity(song.patches.len());
    match mode {
        WriteMode::Lossless => {
            for (id, text) in &song.patches {
                out.push((id.as_str(), raw(id, text)?));
            }
        }
        WriteMode::DawCanonical => {
            // Only patches a slot names, in the order the slots name them.
            for slot in &song.slots {
                let Some(id) = slot.patch_id.as_deref().filter(|id| !id.is_empty()) else {
                    continue;
                };
                if out.iter().any(|(k, _)| *k == id) {
                    continue;
                }
                if let Some((key, text)) = song.patches.iter().find(|(k, _)| k == id) {
                    out.push((key.as_str(), raw(key, text)?));
                }
            }
        }
    }
    Ok(out)
}

struct SongOut<'a> {
    song: &'a NativeSong,
    mode: WriteMode,
    /// Notes with their ids.
    ids: bool,
    /// Recordings with their keys.
    keys: bool,
    patches: &'a [(&'a str, &'a RawValue)],
}

impl Serialize for SongOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("version", &FILE_VERSION)?;
        map.serialize_entry("data", &DataOut(self))?;
        if self.mode == WriteMode::Lossless {
            for (k, v) in &self.song.file_extras {
                if k != "version" && k != "data" {
                    map.serialize_entry(k, v)?;
                }
            }
        }
        map.end()
    }
}

struct DataOut<'a, 'b>(&'b SongOut<'a>);

struct MetaOut<'a>(&'a NativeSong, WriteMode);
struct PatternsOut<'a>(&'a [Arc<NativePattern>], bool);
struct SlotsOut<'a>(&'a [NativeSlot], WriteMode);
struct PatchesOut<'a>(&'a [(&'a str, &'a RawValue)]);

impl Serialize for DataOut<'_, '_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let SongOut {
            song,
            mode,
            ids,
            keys,
            patches,
        } = self.0;
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("currentSong", &MetaOut(song, *mode))?;
        map.serialize_entry("moduleFormat", "native")?;
        map.serialize_entry("initialSpeed", &song.initial_speed)?;
        map.serialize_entry("linearFrequency", &song.linear_frequency)?;
        map.serialize_entry("patternRows", &song.pattern_rows)?;
        map.serialize_entry("stepSize", &song.step_size)?;
        map.serialize_entry("patterns", &PatternsOut(&song.patterns, *ids))?;
        map.serialize_entry("sequence", &song.sequence)?;
        map.serialize_entry("currentPatternId", &song.current_pattern_id)?;
        map.serialize_entry("instrumentSlots", &SlotsOut(&song.slots, *mode))?;
        map.serialize_entry("activeInstrumentId", &song.active_instrument_id)?;
        map.serialize_entry("currentInstrumentPage", &song.current_instrument_page)?;
        map.serialize_entry("songPatches", &PatchesOut(patches))?;
        // (Not in the canonical form: the DAW keeps clips and lanes, which are a pattern's,
        // and drops every key of `data` it does not know.)
        if *mode == WriteMode::Lossless {
            if let Some(kept) = &song.studio_kept {
                map.serialize_entry("studio", kept)?;
            } else if let Some(studio) = &song.studio {
                map.serialize_entry("studio", &StudioOut(studio, song.track_ids()))?;
            }
            if let Some(kept) = &song.audio_kept {
                map.serialize_entry("audio", &kept.json)?;
            } else if let Some(audio) = &song.audio {
                let (ids, keys) = (*ids, *keys);
                let out = AudioOut { audio, ids, keys };
                if !out.is_empty() {
                    map.serialize_entry("audio", &out)?;
                }
            }
            if let Some(kept) = &song.tab_kept {
                map.serialize_entry("tab", kept)?;
            } else if let Some(tab) = song.tab.as_deref().filter(|t| !t.is_empty()) {
                map.serialize_entry("tab", &TabOut(tab))?;
            }
        }
        const OWNED: [&str; 16] = [
            "currentSong",
            "moduleFormat",
            "initialSpeed",
            "linearFrequency",
            "patternRows",
            "stepSize",
            "patterns",
            "sequence",
            "currentPatternId",
            "instrumentSlots",
            "activeInstrumentId",
            "currentInstrumentPage",
            "songPatches",
            "studio",
            "audio",
            "tab",
        ];
        match mode {
            WriteMode::Lossless => {
                for (k, v) in &song.data_extras {
                    if !OWNED.contains(&k.as_str()) {
                        map.serialize_entry(k, v)?;
                    }
                }
            }
            // The one data-level key the DAW writes for a native song.
            WriteMode::DawCanonical => {
                if song.data_extras.get("vblankTiming") == Some(&Value::Bool(true)) {
                    map.serialize_entry("vblankTiming", &true)?;
                }
            }
        }
        map.end()
    }
}

/// `data.tab`, each track on a line.
struct TabOut<'a>(&'a SongTab);

impl Serialize for TabOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let lines = || self.0.lines().map(Raw);
        let mut map = s.serialize_map(Some(1))?;
        map.serialize_entry("tracks", &Lines(lines))?;
        map.end()
    }
}

impl Serialize for MetaOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let MetaOut(song, mode) = self;
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("title", &song.title)?;
        map.serialize_entry("author", &song.author)?;
        map.serialize_entry("bpm", &song.bpm)?;
        if *mode == WriteMode::Lossless {
            for (k, v) in &song.song_extras {
                if !matches!(k.as_str(), "title" | "author" | "bpm") {
                    map.serialize_entry(k, v)?;
                }
            }
        }
        map.end()
    }
}

impl Serialize for PatternsOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        struct One<'a>(&'a NativePattern, bool);
        impl Serialize for One<'_> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                self.0.write(s, self.1)
            }
        }
        let mut seq = s.serialize_seq(Some(self.0.len()))?;
        for pattern in self.0 {
            seq.serialize_element(&One(pattern, self.1))?;
        }
        seq.end()
    }
}

impl Serialize for SlotsOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        struct One<'a>(&'a NativeSlot, bool);
        impl Serialize for One<'_> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                self.0.write(s, self.1)
            }
        }
        let mut seq = s.serialize_seq(Some(self.0.len()))?;
        for slot in self.0 {
            seq.serialize_element(&One(slot, self.1 == WriteMode::Lossless))?;
        }
        seq.end()
    }
}

impl Serialize for PatchesOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (id, raw) in self.0 {
            map.serialize_entry(id, raw)?;
        }
        map.end()
    }
}
