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
//! # Undo
//!
//! Every edit is undoable: [`NativeDoc::undo`] and [`NativeDoc::redo`] step
//! through the log and return what changed. Edits made between
//! [`NativeDoc::begin_group`] and [`NativeDoc::end_group`] are one step. The
//! log records only what each edit overwrites (see `history.rs`), so it is
//! small, it is bounded in steps and bytes, and a patch is never copied.

mod changes;
mod doc;
mod history;
mod instruments;
mod ops;
mod view;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::edit::json::Res;
use crate::native::{
    read_cmod, to_json, write_cmod, write_cmod_stored, write_cmod_with, LiveCell, NativeEntry,
    NativePattern, NativeSong, Number, WriteMode, FILE_VERSION, MAX_CELLS as PROGRAM_MAX_CELLS,
    MAX_PATTERN_ROWS, MAX_TRACKS, SLOT_COUNT,
};

pub use changes::{Changes, LiveEdit, MAX_CELLS};
pub use instruments::{InstrumentEdit, InstrumentResult};
pub use view::{
    check_numbers, effect_letter, effect_text, effect_view, instrument_text, letter_index,
    note_number, note_text, numbers_of, volume_text, CellUpdate, ClearMask, Clip, ClipCell,
    Numbers, PasteMode, Pasted, Region, TextCols, EFFECT_CHARS, NOTE_MAX, NOTE_MIDI0, NOTE_OFF,
    VOLUME_SILENT,
};

use history::{Change, History};
use instruments::{PatchGroup, PatchWork, Queried, Summary};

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
    /// The last `group`ed instrument edit that changed something, to join the next one to it.
    pub(crate) group: Option<PatchGroup>,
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
        Ok(NativeDoc {
            song,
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
        let song = read_cmod(bytes)?;
        song.check_synth_only()?;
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
    pub fn live_edits_of(&self, c: &Changes) -> Option<Vec<LiveEdit>> {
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
    /// "history_bytes"}`. A row lasts `2.5 * speed / tempo` seconds.
    pub fn info(&self) -> Value {
        let song = &self.song;
        let tempo = whole(&song.bpm);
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
            "rows_per_beat": 4,
            "instruments": SLOT_COUNT,
            "used_instruments": song.slots.iter().filter(|s| s.is_filled()).count(),
            "step_size": whole(&song.step_size),
            "pattern_rows": song.pattern_rows,
            "limits": {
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
            },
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
        self.history.push_redo(produced);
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
        self.history.push_undo_keep_redo(produced);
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
        }
        out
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
