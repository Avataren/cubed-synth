//! Editing a native song as data.
//!
//! A [`NativeDoc`] holds a [`NativeSong`] (the DAW's `.cmod`: patterns of
//! tracks of text cells, 130 instrument slots with a synth patch behind each)
//! and changes it the way the DAW's tracker does, checking every change
//! against the format's limits: 1-32 tracks, patterns of 1-256 rows, speed
//! 1-31, tempo 32-255, a slot volume of 0-2. A change that does not fit is
//! refused with a message and leaves the song as it was.
//!
//! Everything is available as typed methods and as one JSON entry point,
//! [`NativeDoc::apply`], for hosts that talk JSON (the Lua editor does):
//! `{"op": "set_cell", "pattern": 0, "row": 3, "channel": 1, "note": 60}`
//! returns `{"cell": [..], "changed": {..}}` and any result fields.
//!
//! The document sits on the song model of [`crate::native`] and is as
//! lossless as it: entries are kept in file order, duplicates and rows past
//! the pattern's end included, until an edit rewrites that row; unknown keys
//! at every level, number spellings and a patch the document never edits
//! come back byte for byte from [`NativeDoc::to_bytes`].
//!
//! # Numbers
//!
//! Patterns, rows, tracks (the "channel" of an edit) and orders count from 0;
//! a cell names an instrument by its slot number, 1-130 (0 is none). Ranges
//! (`row0`..`row1`, `channel0`..`channel1`) include both ends. A cell is the
//! array `[note, instrument, volume, effect, param, effect2, param2]` (see
//! the table in the `view` module): the notes are MIDI numbers, an effect is
//! the number 0-35 of its letter in `0-9A-Z`, and the operations also take the
//! note as text (`"C-4"`) and an effect as its letter.
//!
//! # Instruments
//!
//! A slot is an instrument when it holds a patch. A patch is the synth's own
//! patch JSON, edited with [`cubed_dsp::patch_edit::PatchDoc`]: the document
//! opens a slot's patch on its first `patch_op` and keeps it decoded while it
//! is edited (a knob drag must not parse megabytes per move); `group`ed ops
//! of one drag are one undo step. A parameter or macro move is a live edit
//! ([`LiveEdit::PatchParam`]); every other patch edit is heard by building
//! the song again.
//!
//! # Clips, lanes and the mix
//!
//! A track of a pattern may hold a clip of notes beside its cells and automation
//! lanes (see [`crate::native::clip`]), and the song a studio: a strip per track, an
//! output, a meter, chains of effects for the tracks and the song
//! ([`crate::native::chain`], `chains.rs`) and the editor's state. Time is 240 ticks a row; notes and points
//! are named by their ids. Clips and lanes are replaced whole by every edit and are
//! `Arc`s: [`NativeDoc::song_edits_of`] hands a player the very block that is in the
//! song. A view reads [`NativeDoc::revs`] and only what differs there.
//!
//! # Tabs
//!
//! A note may say how it is played on a string ([`crate::native::Play`]), and a track may have a
//! fretboard, in all patterns (`tab.rs`). A tab is another view of the notes there are, for who
//! asks for one: nothing gives a track a fretboard or a note a string by itself.
//!
//! # Recorded sound
//!
//! What was recorded into the song and the clips that play it lie on the song's timeline, not
//! in patterns (see [`crate::native::audio`]): edits of the order list and of whole tracks take
//! the clips along. It is one block behind an `Arc`, with the recordings shared, so an edit
//! copies no sound. [`NativeDoc::times`] says when each place of the song is played.
//!
//! # Undo
//!
//! Every edit is undoable: [`NativeDoc::undo`] and [`NativeDoc::redo`] step
//! through the log and return what changed. Edits made between
//! [`NativeDoc::begin_group`] and [`NativeDoc::end_group`] are one step, and so are
//! operations in a row that carry the same `group` (a drag): the step holds one old
//! block however long the drag, and [`NativeDoc::cancel_group`] takes it back
//! without a trace. A step has a label for a menu. The
//! log records only what each edit overwrites (see `history.rs`), so it is
//! small, it is bounded in steps and bytes, and a patch is never copied.

mod audio;
mod audio_clips;
mod audio_ops;
mod audio_reads;
mod block;
mod chains;
mod changes;
mod clips;
mod convert;
mod doc;
mod fields;
mod fingering;
mod history;
mod instruments;
mod lanes;
mod mix;
mod notes;
mod ops;
mod overview;
mod reads;
mod tab;
mod tracks;
mod view;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::edit::json::Res;
use crate::native::audio::{
    MAX_AUDIO_CLIPS, MAX_CLIP_GAIN, MAX_RECORDINGS, MAX_RECORDING_SECONDS, MAX_SONG_SAMPLES,
    MAX_TAKES, MIN_CLIP_SECONDS,
};
use crate::native::chain::{MAX_CHAIN, MAX_SONG_EFFECTS};
use crate::native::clip::{
    Counters, MAX_CLIP_NOTES, MAX_LANES, MAX_LANE_POINTS, MAX_SONG_NOTES, MAX_SONG_POINTS,
};
use crate::native::{
    read_cmod, to_json, write_cmod, write_cmod_apart, write_cmod_snapshot, write_cmod_stored,
    write_cmod_with, LiveCell, NativeEntry, NativePattern, NativeSong, Number, WriteMode,
    FILE_VERSION, MAX_CELLS as PROGRAM_MAX_CELLS, MAX_PATTERN_ROWS, MAX_TRACKS, SLOT_COUNT,
    TICKS_PER_ROW,
};

pub use audio::{AudioEdit, AudioSet};
pub use block::{Block, BlockLane, BlockNotes};
pub use chains::EffectSet;
pub use changes::{Changes, LiveEdit, SongEdit, MAX_CELLS, SONG_CHAIN};
pub use clips::{NotesEdit, NotesEdited};
pub use convert::{Chords, ConvertReport, Lost};
pub use doc::WouldCut;
pub use fields::{NoteSet, PlaySet, PointSet};
pub use fingering::{finger_notes, Fingered};
pub use instruments::{InstrumentEdit, InstrumentResult};
pub use lanes::{LaneEdit, LaneEdited, Remap};
pub use overview::Overview;
pub use reads::{KitView, LaneView, PlaySettings, TargetGroup, TargetView, TrackNotes};
pub use tab::KeepNotes;
pub use view::{
    check_numbers, effect_letter, effect_text, effect_view, instrument_text, letter_index,
    note_number, note_text, numbers_of, volume_text, CellUpdate, ClearMask, Clip, ClipCell,
    Numbers, PasteMode, Pasted, Region, TextCols, EFFECT_CHARS, NOTE_MAX, NOTE_MIDI0, NOTE_OFF,
    VOLUME_SILENT,
};

use history::{Change, History};
use instruments::{EditGroup, PatchWork, Queried, Summary};

/// The most patterns (and order entries) a song may have: the mixer's probe
/// carries a position in 12 bits.
pub const MAX_PATTERNS: usize = 4096;
/// The most order entries.
pub const MAX_ORDERS: usize = 4096;

/// What a new song is made of.
#[derive(Clone, Debug, PartialEq)]
pub struct NewSong {
    pub title: String,
    pub author: String,
    /// 1-32 (8).
    pub tracks: usize,
    /// 1-256 (64).
    pub rows: usize,
    /// 32-255 (120).
    pub tempo: f64,
    /// 1-31 (6).
    pub speed: u32,
}

impl Default for NewSong {
    fn default() -> NewSong {
        NewSong {
            title: "Untitled song".into(),
            author: "Unknown".into(),
            tracks: 8,
            rows: 64,
            tempo: 120.0,
            speed: 6,
        }
    }
}

/// A native song being edited. See the module docs.
#[derive(Debug)]
pub struct NativeDoc {
    /// The song. The patch text of a slot that is being edited is stale here
    /// until it is frozen: read it through [`NativeDoc::song`] or
    /// [`NativeDoc::patch_json`].
    pub(crate) song: NativeSong,
    /// Decoded patches by slot index: the one being edited (dirty), or read.
    pub(crate) work: RefCell<BTreeMap<usize, PatchWork>>,
    /// What `instruments()` shows of a patch, by slot index, valid while the
    /// slot's patch text is the very `Arc` it was made from.
    pub(crate) summaries: RefCell<BTreeMap<usize, (Arc<str>, Arc<Summary>)>>,
    /// The patch a read decoded (at most one: see [`Queried`]).
    pub(crate) queried: RefCell<Option<Queried>>,
    pub(crate) history: History,
    revision: u64,
    /// What the last edit, undo or redo changed.
    last: Changes,
    /// What the edit being made reports beyond the changes it records (live
    /// parameter moves, patches to build again).
    pub(crate) side: Changes,
    /// The edit being made counts as a change even if it records none (a
    /// drag step joined to the one before).
    pub(crate) bump: bool,
    /// How many `edit` calls are running inside each other: only the outermost
    /// counts a revision (a batch that fails in its last operation did not happen).
    nesting: usize,
    /// Where the outermost running `edit` began in the open step's log: a
    /// refused batch is undone back to here (meaningful while `nesting > 0`).
    pub(crate) edit_mark: usize,
    /// The last `group`ed edit that changed something, to join the next one to it.
    pub(crate) group: Option<EditGroup>,
    /// When the song's places are played, for as long as what it was made from is the same.
    pub(crate) times: RefCell<Option<audio_reads::Times>>,
    /// The next ids of notes, points and clips of sound and the next `rev`. They only go up: what an undo
    /// took away keeps its numbers for a redo.
    pub(crate) counters: Counters,
    /// A number per pattern that moves with every change of it (see
    /// [`pattern_revisions`](NativeDoc::pattern_revisions)).
    pub(crate) pattern_revs: Vec<u64>,
    /// What patterns hand on to the next, by their revision (see `convert.rs`).
    pub(crate) hands: RefCell<HashMap<u64, Arc<convert::Hands>>>,
    /// How instruments are played and what kits they are, by slot index, valid as `summaries`.
    pub(crate) sounds: RefCell<HashMap<usize, (Arc<str>, Arc<reads::Sound>)>>,
    /// [`engine_count`](Self::engine_count) of a revision.
    pub(crate) engines: Cell<Option<(u64, usize)>>,
    /// The state of the song when it was last saved (see `History::state`).
    saved: Option<u64>,
}

impl NativeDoc {
    // ----- making and reading ------------------------------------------------

    /// A new, empty song: one empty pattern of `o.rows` rows with `o.tracks`
    /// tracks (`T01`.. in the DAW's palette), 130 empty slots.
    pub fn new(o: &NewSong) -> Res<NativeDoc> {
        if !(1..=MAX_TRACKS).contains(&o.tracks) {
            return Err(format!(
                "a song has 1-{MAX_TRACKS} tracks, not {}",
                o.tracks
            ));
        }
        if !(1..=MAX_PATTERN_ROWS as usize).contains(&o.rows) {
            return Err(format!(
                "a pattern has 1-{MAX_PATTERN_ROWS} rows, not {}",
                o.rows
            ));
        }
        let mut song = NativeSong::empty();
        song.bpm = tempo_number(check_tempo(o.tempo)?);
        song.initial_speed = check_speed(o.speed)?;
        song.title = o.title.clone();
        song.author = o.author.clone();
        song.pattern_rows = o.rows as u32;
        let id = fresh_pattern_id(&[]);
        song.patterns = vec![Arc::new(NativePattern::new(
            id.clone(),
            "Pattern 1",
            o.rows as u32,
            o.tracks,
        ))];
        song.sequence = vec![id.clone()];
        song.current_pattern_id = Some(id);
        NativeDoc::from_song(song)
    }

    /// Edits a song the caller built or read. The loader's rules are applied
    /// (they change nothing in a song that was read); a song with more than
    /// 32 tracks or 4096 patterns or order entries is refused.
    pub fn from_song(mut song: NativeSong) -> Res<NativeDoc> {
        song.normalize();
        if song.track_count() > MAX_TRACKS {
            return Err(format!(
                "This .cmod has {} tracks; songs of up to {MAX_TRACKS} tracks (1-{MAX_TRACKS}) open here (tracks {}+ are not supported).",
                song.track_count(),
                MAX_TRACKS + 1
            ));
        }
        if song.patterns.len() > MAX_PATTERNS {
            return Err(format!(
                "This .cmod has {} patterns; songs of up to {MAX_PATTERNS} open here.",
                song.patterns.len()
            ));
        }
        if song.sequence.len() > MAX_ORDERS {
            return Err(format!(
                "This .cmod has {} order entries; songs of up to {MAX_ORDERS} open here.",
                song.sequence.len()
            ));
        }
        let mut counters = song.number_notes();
        let pattern_revs = song.patterns.iter().map(|_| counters.rev()).collect();
        Ok(NativeDoc {
            song,
            counters,
            pattern_revs,
            hands: RefCell::default(),
            sounds: RefCell::default(),
            engines: Cell::new(None),
            times: RefCell::default(),
            saved: Some(0),
            work: RefCell::default(),
            summaries: RefCell::default(),
            queried: RefCell::new(None),
            history: History::new(),
            revision: 0,
            last: Changes::default(),
            side: Changes::default(),
            bump: false,
            nesting: 0,
            edit_mark: 0,
            group: None,
        })
    }

    /// Reads a `.cmod` (a ZIP or plain JSON) and refuses what cannot play
    /// here: another format, a sampler or chip instrument, more than 32
    /// tracks, more than 4096 patterns.
    pub fn from_bytes(bytes: &[u8]) -> Res<NativeDoc> {
        NativeDoc::from_bytes_apart(bytes, |_| None)
    }

    /// The same for a song whose sounds are elsewhere ([`to_bytes_apart`](Self::to_bytes_apart)):
    /// `sound` gives the FLAC file for a recording's key, if there is one. What it does not give,
    /// or what is not that sound, [is missing](crate::native::Recording::is_missing).
    pub fn from_bytes_apart(
        bytes: &[u8],
        sound: impl FnMut(u64) -> Option<Vec<u8>>,
    ) -> Res<NativeDoc> {
        let mut song = read_cmod(bytes)?;
        song.check_synth_only()?;
        song.give_sounds(sound);
        NativeDoc::from_song(song)
    }

    /// The song as a `.cmod`: version 5, a ZIP with `song.json` first and
    /// alone, DEFLATE, every key the file had.
    pub fn to_bytes(&self) -> Res<Vec<u8>> {
        write_cmod(&self.song())
    }

    /// The same file with a STORED entry: what a game thread may write, since
    /// it does not compress megabytes (the reader takes both).
    pub fn to_bytes_stored(&self) -> Res<Vec<u8>> {
        write_cmod_stored(&self.song())
    }

    /// The song without the sounds of its recordings, which are named by their keys: see
    /// [`write_cmod_apart`].
    pub fn to_bytes_apart(&self) -> Res<Vec<u8>> {
        write_cmod_apart(&self.song())
    }

    /// The song for a player on the other side of a message (the web's audio thread): a
    /// stored `.cmod` whose clips carry the ids of their notes, so that the edits sent
    /// after it name them. Not a file to keep.
    pub fn to_snapshot(&self) -> Res<Vec<u8>> {
        write_cmod_snapshot(&self.song())
    }

    /// The song as a `.cmod` in the given mode (`DawCanonical` is what the DAW
    /// writes back after loading it).
    pub fn to_bytes_with(&self, mode: WriteMode) -> Res<Vec<u8>> {
        write_cmod_with(&self.song(), mode)
    }

    /// The `song.json` text alone, plain (the DAW opens it too).
    pub fn to_json_bytes(&self) -> Res<Vec<u8>> {
        to_json(&self.song(), WriteMode::Lossless).map(String::into_bytes)
    }

    /// A frozen copy of the song for a player or a writer: the patch being
    /// edited is written into it. A pattern is an `Arc`, a patch an `Arc<str>`
    /// and the unknown keys of the file (of the file object, `data`,
    /// `currentSong` and each slot) are shared too, so this copies pointers,
    /// not megabytes (an edited patch is serialised once per edit, however
    /// often this is called).
    pub fn song(&self) -> NativeSong {
        let mut song = self.song.clone();
        self.overlay_frozen(&mut song);
        song
    }

    /// The song as it is held, without freezing a patch being edited: its
    /// text is stale (see [`NativeDoc::song`]). For cheap reads of the rest.
    pub fn model(&self) -> &NativeSong {
        &self.song
    }

    /// Counts every change made (and every undo and redo): a UI can cache by it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// What the last edit, undo or redo changed (also what its result's
    /// `changed` says).
    pub fn last_changes(&self) -> &Changes {
        &self.last
    }

    /// The last change as live edits: see [`live_edits_of`](Self::live_edits_of).
    pub fn live_edits(&self) -> Option<Vec<LiveEdit>> {
        self.live_edits_of(&self.last)
    }

    /// A [`Changes`] this document returned as live edits for a song that is
    /// playing it: `Some` with the edits to send (parameter moves, then slot
    /// volumes, then cells) when the change was nothing a playing song must be
    /// built again for: cell content that a live cell says exactly, a
    /// parameter or macro, a slot's volume, and what no one hears (titles,
    /// names, colours). `None` when the change moved the song's shape
    /// (patterns, order list, tracks, instruments, patches, interpolation
    /// ranges, speed and tempo), touched more than [`MAX_CELLS`] cells, or
    /// wrote a cell whose text a live cell cannot carry (an `M.5`, a note
    /// past 127, junk): open the edited song and swap it in.
    ///
    /// What this layer cannot know is what the host built: a live `Cell` may
    /// name a filled slot that the playing song has no engine for (a song
    /// builds engines only for the slots its cells named when it was opened,
    /// plus the host's warm slots). [`Changes::instruments`] names the slots a
    /// cell began to name; the host checks those against what it built and
    /// opens the edited song when one is missing.
    ///
    /// A change of a clip, a lane, a strip, an effect, the output, a meter or the recorded sound is no
    /// [`LiveEdit`]: `None`.
    /// A player that takes those asks [`song_edits_of`](Self::song_edits_of).
    pub fn live_edits_of(&self, c: &Changes) -> Option<Vec<LiveEdit>> {
        if c.touches_clips_or_mix() {
            return None;
        }
        self.cell_edits_of(c)
    }

    /// [`live_edits_of`](Self::live_edits_of) for a player that also takes clips, lanes,
    /// strips, chains of effects, the output, the song's meter and its recorded sound live: those come after the cells, each
    /// place once and as it is now. `None`: build the song again.
    pub fn song_edits_of(&self, c: &Changes) -> Option<Vec<SongEdit>> {
        let mut out: Vec<SongEdit> = self
            .cell_edits_of(c)?
            .into_iter()
            .map(SongEdit::Live)
            .collect();
        let at = |p: usize, t: usize| {
            let track = self.song.patterns.get(p).and_then(|p| p.tracks.get(t));
            Some((u16::try_from(p).ok()?, u8::try_from(t).ok()?, track))
        };
        for &(p, t, _) in &c.clips {
            let (pattern, channel, track) = at(p, t)?;
            out.push(SongEdit::Clip {
                pattern,
                channel,
                clip: track.and_then(|t| t.clip.clone()),
            });
        }
        for &(p, t, _) in &c.lanes {
            let (pattern, channel, track) = at(p, t)?;
            out.push(SongEdit::Lanes {
                pattern,
                channel,
                lanes: track.and_then(|t| t.lanes.clone()),
            });
        }
        for &t in &c.strips {
            out.push(SongEdit::Strip {
                channel: u8::try_from(t).ok()?,
                strip: self.song.strip(t),
            });
        }
        for place in c.chain_places() {
            let chain = self.song.chain(place).cloned();
            out.push(SongEdit::Chain { place, chain });
        }
        if c.mix {
            out.push(SongEdit::Returns(self.song.returns()));
            out.push(SongEdit::Output(self.song.output()));
            out.push(SongEdit::Meter(self.song.song_meter()));
        }
        if c.audio {
            out.push(SongEdit::Audio(self.song.audio.clone()));
        }
        // (Nobody hears a fretboard.)
        Some(out)
    }

    /// The last change as [`song_edits_of`](Self::song_edits_of) says it.
    pub fn song_edits(&self) -> Option<Vec<SongEdit>> {
        self.song_edits_of(&self.last)
    }

    fn cell_edits_of(&self, c: &Changes) -> Option<Vec<LiveEdit>> {
        if c.layout
            || c.orders
            || c.timing
            || c.instrument_list
            || c.cells_overflow
            || !c.patches.is_empty()
            || !c.interpolations.is_empty()
        {
            return None;
        }
        let mut out = Vec::new();
        for &(slot, edit) in &c.params {
            out.push(LiveEdit::PatchParam {
                instrument: u8::try_from(slot).ok()?,
                edit,
            });
        }
        for &number in &c.volumes {
            let i = self.song.slot_index(number as u32)?;
            out.push(LiveEdit::PatchParam {
                instrument: u8::try_from(number).ok()?,
                edit: cubed_dsp::live::ParamEdit::gain(self.song.slots[i].volume_f64() as f32),
            });
        }
        for &(p, r, t) in &c.cells {
            let pattern = self.song.patterns.get(p)?;
            if r >= pattern.rows as usize || t >= MAX_TRACKS {
                continue; // never played
            }
            let entry = pattern.tracks.get(t).and_then(|tr| tr.entry_at(r as u32));
            let live = live_cell(&numbers_of(entry));
            if live.to_cell() != entry.map(NativeEntry::cell).unwrap_or_default() {
                return None;
            }
            out.push(LiveEdit::Cell {
                pattern: u16::try_from(p).ok()?,
                track: t as u8,
                row: u16::try_from(r).ok()?,
                cell: live,
            });
        }
        Some(out)
    }

    /// Why this song cannot be played, if it cannot: a sampler or chip
    /// instrument, more tracks or patterns than the player holds, a song too
    /// big. `None`: it plays (an empty song is silence, not a refusal).
    pub fn refusal(&self) -> Option<String> {
        if let Err(e) = self.song.check_synth_only() {
            return Some(e);
        }
        if self.song.track_count() > MAX_TRACKS {
            return Some(format!(
                "tracks {}+ are not supported ({} tracks)",
                MAX_TRACKS + 1,
                self.song.track_count()
            ));
        }
        if self.song.patterns.len() > MAX_PATTERNS || self.song.sequence.len() > MAX_ORDERS {
            return Some(format!(
                "more than {MAX_PATTERNS} patterns or order entries"
            ));
        }
        let cells: usize = self
            .song
            .patterns
            .iter()
            .map(|p| p.rows as usize * p.tracks.len().min(MAX_TRACKS))
            .sum();
        if cells > PROGRAM_MAX_CELLS {
            return Some(format!(
                "The song is too big to play: its patterns hold {cells} cells and the limit is {PROGRAM_MAX_CELLS}"
            ));
        }
        None
    }

    /// The song's summary: `{"format": "cmod", "module_format": "native",
    /// "file_version", "loaded_version", "title", "author", "channels",
    /// "tracks", "patterns", "orders", "restart", "speed", "tempo", "bpm",
    /// "rows_per_beat", "instruments", "used_instruments", "step_size",
    /// "pattern_rows", "limits", "patch_bytes", "playable" (null, or why not),
    /// "revision", "can_undo", "can_redo", "undo_steps", "redo_steps",
    /// "history_bytes", "tpr" (ticks per row, 240), "rows_per_beat",
    /// "rows_per_bar" (the song's; a pattern's own are in `patterns()`), "clips",
    /// "notes" (in clips), "lanes", "engines" (what clips, keys and lanes need of
    /// their own: see [`engine_count`](Self::engine_count)), "modified" (since
    /// [`saved`](Self::saved)), "audio" (counts of the recorded sound: "tracks", "clips",
    /// "recordings", those that are "unused" and "missing", and the "bytes" of their samples),
    /// "undo_label", "redo_label" (null when there is
    /// nothing)}`. A row lasts `2.5 * speed / tempo` seconds.
    pub fn info(&self) -> Value {
        let song = &self.song;
        let tempo = whole(&song.bpm);
        let meter = song.song_meter();
        let tracks = || song.patterns.iter().flat_map(|p| &p.tracks);
        let limits = json!({
            "tracks": [1, MAX_TRACKS],
            "rows": [1, MAX_PATTERN_ROWS],
            "patterns": MAX_PATTERNS,
            "orders": MAX_ORDERS,
            "instruments": SLOT_COUNT,
            "speed": [1, 31],
            "tempo": [32, 255],
            "volume": {"none": 0, "min": 1, "max": 255, "silent": VOLUME_SILENT},
            "slot_volume": [0, 2],
            "macros": 4,
            "patch_voices": [1, 8],
            "notes": {"clip": MAX_CLIP_NOTES, "song": MAX_SONG_NOTES},
            "points": {"lane": MAX_LANE_POINTS, "song": MAX_SONG_POINTS},
            "lanes": MAX_LANES,
            "effects": {"chain": MAX_CHAIN, "song": MAX_SONG_EFFECTS},
            "audio": {
                "clips": MAX_AUDIO_CLIPS,
                "recordings": MAX_RECORDINGS,
                "takes": MAX_TAKES,
                "seconds": [MIN_CLIP_SECONDS, MAX_RECORDING_SECONDS],
                "gain": [0, MAX_CLIP_GAIN],
                "bytes": 2 * MAX_SONG_SAMPLES,
            },
        });
        json!({
            "format": "cmod",
            "module_format": "native",
            "file_version": FILE_VERSION,
            "loaded_version": song.version,
            "title": song.title,
            "author": song.author,
            "channels": self.tracks(),
            "tracks": self.tracks(),
            "patterns": song.patterns.len(),
            "orders": self.orders().len(),
            "restart": 0,
            "speed": song.initial_speed,
            "tempo": tempo,
            "bpm": tempo,
            "tpr": TICKS_PER_ROW,
            "rows_per_beat": meter.rows_per_beat,
            "rows_per_bar": meter.rows_per_bar,
            "clips": tracks().filter(|t| t.clip.is_some()).count(),
            "notes": song.note_and_point_count().0,
            "lanes": tracks().filter_map(|t| t.lanes.as_ref()).map(|l| l.list.len()).sum::<usize>(),
            "engines": self.engine_count(),
            "audio": self.audio_info(),
            "modified": self.is_modified(),
            "undo_label": self.undo_label(),
            "redo_label": self.redo_label(),
            "instruments": SLOT_COUNT,
            "used_instruments": song.slots.iter().filter(|s| s.is_filled()).count(),
            "step_size": whole(&song.step_size),
            "pattern_rows": song.pattern_rows,
            "limits": limits,
            "patch_bytes": self.patch_bytes(),
            "decoded_patches": self.decoded_patches(),
            "playable": self.refusal(),
            "revision": self.revision,
            "can_undo": self.can_undo(),
            "can_redo": self.can_redo(),
            "undo_steps": self.history.undo_steps(),
            "redo_steps": self.history.redo_steps(),
            "history_bytes": self.history.bytes(),
        })
    }

    /// The song's starting speed (ticks per row) and tempo (beats per minute):
    /// a row lasts `2.5 * speed / tempo` seconds.
    pub fn timing(&self) -> (u32, f64) {
        (
            self.song.initial_speed,
            self.song.bpm.as_f64().unwrap_or(120.0),
        )
    }

    /// The tracks of the song (the most of any pattern, at least 1).
    pub fn tracks(&self) -> usize {
        self.song.track_count().max(1)
    }

    pub fn pattern_count(&self) -> usize {
        self.song.patterns.len()
    }

    /// The length of a pattern in ticks.
    pub(crate) fn pattern_ticks(&self, pattern: usize) -> Res<u32> {
        Ok(self.pattern_ref(pattern)?.rows * TICKS_PER_ROW)
    }

    pub fn pattern_rows(&self, pattern: usize) -> Option<usize> {
        self.song.patterns.get(pattern).map(|p| p.rows as usize)
    }

    // ----- history ------------------------------------------------------------

    /// Starts a group: the edits until the matching [`end_group`](Self::end_group)
    /// are undone as one step. Groups nest.
    pub fn begin_group(&mut self) {
        self.history.depth += 1;
    }

    /// Ends a group (the outermost one closes the undo step).
    pub fn end_group(&mut self) {
        if self.history.depth > 0 {
            self.history.depth -= 1;
            if self.history.depth == 0 {
                self.history.commit();
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Bounds the log: at most `steps` undo steps and `bytes` of recorded
    /// changes (the oldest go first; the newest step always stays). A patch
    /// counts at its full size.
    pub fn set_history_limits(&mut self, steps: usize, bytes: usize) {
        self.history.max_steps = steps.max(1);
        self.history.max_bytes = bytes;
        // A host that lowers the budget (a memory warning) wants the memory back now.
        self.history.trim();
    }

    /// What a menu calls the step that [`undo`](Self::undo) takes back.
    pub fn undo_label(&self) -> Option<&str> {
        self.can_undo()
            .then(|| self.history.undo_label().unwrap_or("Edit"))
    }

    /// What a menu calls the step that [`redo`](Self::redo) does again.
    pub fn redo_label(&self) -> Option<&str> {
        self.can_redo()
            .then(|| self.history.redo_label().unwrap_or("Edit"))
    }

    /// Names the open group, or the step the next edit makes (up to 80 characters).
    pub fn set_label(&mut self, label: &str) -> Res<()> {
        self.history.name_step(fields::label_text(label)?, true);
        Ok(())
    }

    /// Says that the song was written to a file as it is now: it is not modified until
    /// something changes, and again when undo comes back to here.
    pub fn saved(&mut self) {
        self.saved = self.history.state();
    }

    /// Whether the song differs from what was last saved (or opened). Editor state
    /// (`set_ui`) does not count.
    pub fn is_modified(&self) -> bool {
        self.history
            .state()
            .is_none_or(|now| self.saved != Some(now))
    }

    /// Takes back the step that edits with this `group` are making and forgets it: it is
    /// neither in undo nor in redo (Escape in a drag). Nothing happens when the last step
    /// is not that group's.
    pub fn cancel_group(&mut self, key: &str) -> Changes {
        let ours = self.history.can_undo()
            && self.nesting == 0
            && self
                .group
                .as_ref()
                .is_some_and(|g| g.key == key && g.revision == self.revision);
        let step = if ours { self.history.pop_undo() } else { None };
        let Some(step) = step else {
            self.last = Changes::default();
            return Changes::default();
        };
        let (_, changes) = self.run_step(step.changes);
        self.finish_history_move(&changes);
        changes
    }

    /// Forgets all undo and redo steps (after a save, say).
    pub fn clear_history(&mut self) {
        self.history.clear();
        self.group = None;
    }

    /// Undoes the last step; what changed, or `None` if there is nothing to
    /// undo (or a group is open).
    pub fn undo(&mut self) -> Option<Changes> {
        if !self.history.can_undo() {
            return None;
        }
        let step = self.history.pop_undo()?;
        let (produced, changes) = self.run_step(step.changes);
        self.history
            .push_redo(produced, (step.label, step.before, step.after));
        self.finish_history_move(&changes);
        Some(changes)
    }

    /// Redoes the step the last undo took back.
    pub fn redo(&mut self) -> Option<Changes> {
        if !self.history.can_redo() {
            return None;
        }
        let step = self.history.pop_redo()?;
        let (produced, changes) = self.run_step(step.changes);
        self.history
            .push_undo_keep_redo(produced, (step.label, step.before, step.after));
        self.finish_history_move(&changes);
        Some(changes)
    }

    fn run_step(&mut self, changes: Vec<Change>) -> (Vec<Change>, Changes) {
        let mut produced = Vec::with_capacity(changes.len());
        let mut out = Changes::default();
        for c in changes.into_iter().rev() {
            let inverse = c.apply(self);
            inverse.touch(self, &mut out);
            produced.push(inverse);
        }
        out.fit_tracks(self.tracks());
        (produced, out)
    }

    fn finish_history_move(&mut self, changes: &Changes) {
        self.revision += 1;
        self.last = changes.clone();
        self.group = None;
    }

    // ----- the edit machinery --------------------------------------------------

    /// Applies a change and records what undoes it.
    pub(crate) fn change(&mut self, c: Change) {
        let inverse = c.apply(self);
        self.history.open.push(inverse);
    }

    /// Runs an edit as part of the current group (or a group of its own). If it
    /// fails, whatever it already changed is put back. Returns what it touched.
    pub(crate) fn edit<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<(T, Changes)> {
        self.history.depth += 1;
        let mark = self.history.open.len();
        if self.nesting == 0 {
            self.edit_mark = mark;
        }
        self.nesting += 1;
        let outer_side = std::mem::take(&mut self.side);
        let outer_bump = std::mem::replace(&mut self.bump, false);
        let result = f(self);
        let inner_side = std::mem::replace(&mut self.side, outer_side);
        let inner_bump = std::mem::replace(&mut self.bump, outer_bump);
        let out = match result {
            Ok(v) => {
                let mut changes = inner_side.clone();
                for c in &self.history.open[mark..] {
                    c.touch(self, &mut changes);
                }
                changes.fit_tracks(self.tracks());
                if self.nesting == 1 && (self.history.open.len() > mark || inner_bump) {
                    self.revision += 1;
                }
                // The enclosing edit reports these too.
                self.side.merge(&inner_side);
                self.bump |= inner_bump;
                // Only the outermost edit says what the last change was: an inner
                // one of a batch that is refused later did not happen.
                if self.nesting == 1 {
                    self.last = changes.clone();
                }
                Ok((v, changes))
            }
            Err(e) => {
                while self.history.open.len() > mark {
                    if let Some(c) = self.history.open.pop() {
                        c.apply(self);
                    }
                }
                Err(e)
            }
        };
        self.history.depth -= 1;
        self.nesting -= 1;
        if self.history.depth == 0 {
            self.history.commit();
        } else if self.nesting == 0 {
            // In a group that stays open for long, a clip that is replaced again and again
            // is held once.
            self.history.drop_covered(mark);
        }
        out
    }

    /// Runs an edit that joins the step before it (the newest one on the log, which the
    /// caller has checked is there): what the edit records goes to the end of that step, so
    /// that undo puts back what this edit overwrote and then what the step did. It counts a
    /// revision only if something changed.
    pub(crate) fn joined<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<(T, Changes)> {
        self.history.depth += 1;
        let mark = self.history.open.len();
        // The edits inside count as parts of this one.
        self.nesting += 1;
        let outer_mark = std::mem::replace(&mut self.edit_mark, mark);
        let side = std::mem::take(&mut self.side);
        let outer_bump = std::mem::replace(&mut self.bump, false);
        let result = f(self);
        let inner = std::mem::replace(&mut self.side, side);
        let bump = std::mem::replace(&mut self.bump, outer_bump);
        self.edit_mark = outer_mark;
        self.nesting -= 1;
        self.history.depth -= 1;
        let value = match result {
            Ok(v) => v,
            Err(e) => {
                while self.history.open.len() > mark {
                    if let Some(c) = self.history.open.pop() {
                        c.apply(self);
                    }
                }
                return Err(e);
            }
        };
        let kept: Vec<Change> = self.history.open.drain(mark..).collect();
        let mut changes = inner;
        for c in &kept {
            c.touch(self, &mut changes);
        }
        changes.fit_tracks(self.tracks());
        self.last = changes.clone();
        if bump || !kept.is_empty() {
            self.revision += 1;
            self.history.join_newest(kept);
        }
        Ok((value, changes))
    }

    /// Runs an operation that carries a `group`: it joins the step before it when that is
    /// the same group's and nothing came between. Inside another edit or an open group the
    /// key says nothing: that is one step already.
    pub(crate) fn grouped<T>(&mut self, key: &str, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let before = self.revision;
        let value = if self.joins(None, Some(key)) {
            self.joined(f)?.0
        } else {
            f(self)?
        };
        self.remember_group(None, Some(key), before);
        Ok(value)
    }

    /// No edit is running and no group is open: the next edit is a step of its own.
    pub(crate) fn is_outermost(&self) -> bool {
        self.nesting == 0 && self.history.depth == 0
    }

    // ----- small helpers the layers share ---------------------------------------

    pub(crate) fn pattern_ref(&self, pattern: usize) -> Res<&NativePattern> {
        self.song
            .patterns
            .get(pattern)
            .map(|p| &**p)
            .ok_or_else(|| {
                format!(
                    "pattern {pattern} does not exist (the song has {})",
                    self.song.patterns.len()
                )
            })
    }

    /// The pattern, made unique (a frozen copy of the song elsewhere keeps the
    /// old one).
    pub(crate) fn pattern_mut(&mut self, index: usize) -> &mut NativePattern {
        self.pattern_revs[index] = self.counters.rev();
        Arc::make_mut(&mut self.song.patterns[index])
    }

    pub(crate) fn track_mut(
        &mut self,
        pattern: usize,
        track: usize,
    ) -> &mut crate::native::NativeTrack {
        &mut self.pattern_mut(pattern).tracks[track]
    }
}

/// A live cell saying what the seven numbers say.
pub(crate) fn live_cell(n: &Numbers) -> LiveCell {
    let column = |effect: u32, param: u32| {
        if effect == 0 && param == 0 {
            (0u8, 0u8)
        } else {
            (effect_letter(effect) as u8, param as u8)
        }
    };
    let (effect, param) = column(n[3], n[4]);
    let (effect2, param2) = column(n[5], n[6]);
    LiveCell {
        note: match n[0] {
            0 => 0,
            NOTE_OFF => 255,
            NOTE_MIDI0 => 128,
            m @ 1..=127 => m as u8,
            _ => 0,
        },
        instrument: n[1] as u8,
        volume: match n[2] {
            0 => None,
            VOLUME_SILENT => Some(0),
            v => Some(v as u8),
        },
        effect,
        param,
        effect2,
        param2,
    }
}

/// A tempo as a JSON number: an integer when whole (as JavaScript prints it).
pub(crate) fn tempo_number(t: f64) -> Number {
    if t.fract() == 0.0 && t.abs() < 9.0e15 {
        Number::from(t as i64)
    } else {
        Number::from_f64(t).unwrap_or_else(|| Number::from(120))
    }
}

/// A number as JSON, an integer when whole.
fn whole(n: &Number) -> Value {
    match n.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => json!(f as i64),
        _ => Value::Number(n.clone()),
    }
}

pub(crate) fn check_tempo(t: f64) -> Res<f64> {
    if !t.is_finite() || !(32.0..=255.0).contains(&t) {
        return Err(format!("a tempo is 32-255 (beats per minute), not {t}"));
    }
    Ok(t)
}

pub(crate) fn check_speed(s: u32) -> Res<u32> {
    if !(1..=31).contains(&s) {
        return Err(format!("a speed is 1-31 (ticks per row), not {s}"));
    }
    Ok(s)
}

/// A pattern id like the DAW's (a version 4 UUID) made from a counter, one no
/// pattern in `taken` has: deterministic, so it needs no clock or randomness.
pub(crate) fn fresh_pattern_id(taken: &[&str]) -> String {
    let mut n = taken.len() as u64 + 1;
    loop {
        let id = uuid_like(n);
        if !taken.contains(&id.as_str()) {
            return id;
        }
        n += 1;
    }
}

fn uuid_like(n: u64) -> String {
    fn mix(mut x: u64) -> u64 {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }
    let (a, b) = (mix(n), mix(n ^ 0xA5A5_A5A5_A5A5_A5A5));
    format!(
        "{:08x}-{:04x}-4{:03x}-{:x}{:03x}-{:012x}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        (a & 0xFFF) as u16,
        8 | ((b >> 60) & 3),
        ((b >> 48) & 0xFFF) as u16,
        b & 0xFFFF_FFFF_FFFF
    )
}
