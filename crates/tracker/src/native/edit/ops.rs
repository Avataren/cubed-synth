//! The JSON entry point: [`NativeDoc::apply`].

use serde_json::{json, Value};

use super::instruments::InstrumentEdit;
use super::reads::lanes_json;
use super::view::{cell_from_json, letter_of_text, TextCols, NOTE_MIDI0, NOTE_OFF};
use super::{
    fields, Block, CellUpdate, Changes, ClearMask, LiveEdit, NativeDoc, PasteMode, Region,
};
use crate::edit::json::{
    field, opt_bool, opt_i64, opt_str, opt_usize, req_i64, req_str, req_usize, Res,
};
use crate::native::{parse_note, InterpKind, NativeNote};

/// The operations that belong to tracker modules (and are no use on a song).
const MODULE_ONLY: &[&str] = &[
    "set_sample",
    "import_sample",
    "generate_wave",
    "generate_pulse",
    "normalize_sample",
    "reverse_sample",
    "clear_sample",
    "halve_sample",
    "add_sample",
    "remove_sample",
    "set_envelope",
    "set_keymap",
    "set_global_volume",
    "set_flag",
    "set_mod_flavor",
    "samples",
    "peaks",
];

/// What only reads, or walks the history: no undo step, and `group` and `label` say nothing.
fn is_no_edit(name: &str, op: &Value) -> bool {
    matches!(
        name,
        "info"
            | "order"
            | "patterns"
            | "tracks"
            | "instruments"
            | "instrument"
            | "validate"
            | "live_edits"
            | "rows"
            | "copy_range"
            | "patch"
            | "patch_query"
            | "interpolations"
            | "revs"
            | "track_notes"
            | "lanes"
            | "lane_curve"
            | "targets"
            | "mix"
            | "play_settings"
            | "kit"
            | "ui"
            | "overview"
            | "audio"
            | "fretboard"
            | "tab_revs"
            | "begin_group"
            | "end_group"
            | "cancel_group"
            | "undo"
            | "redo"
            | "set_ui"
    ) || (matches!(name, "convert_track" | "set_pattern_rows")
        && op.get("dry") == Some(&Value::Bool(true)))
}

/// What the undo step of an operation is called when the caller gives it no `label`.
/// `None`: the operations inside it say.
fn default_label(name: &str, op: &Value) -> Option<&'static str> {
    let is = |key: &str, value: &str| op.get(key).and_then(Value::as_str) == Some(value);
    let has = |key: &str| (op.get(key).and_then(Value::as_array)).is_some_and(|l| !l.is_empty());
    Some(match name {
        "batch" => return None,
        "set_cell" => "Edit cell",
        "clear_range" => "Clear",
        "insert_row" => "Insert rows",
        "delete_row" => "Delete rows",
        "transpose" => "Transpose",
        "paste" => "Paste",
        "set_pattern_rows" => "Change pattern length",
        "new_pattern" => "New pattern",
        "duplicate_pattern" => "Duplicate pattern",
        "delete_pattern" => "Delete pattern",
        "set_pattern_name" => "Rename pattern",
        "set_channels" => "Change track count",
        "set_channel" => "Edit track",
        "move_track" => "Move track",
        "duplicate_track" => "Duplicate track",
        "remove_track" => "Remove track",
        "add_interpolation"
        | "remove_interpolation"
        | "clear_interpolations"
        | "toggle_interpolation"
        | "interpolate" => "Edit ramp",
        "set_order" | "insert_order" | "delete_order" | "move_order" => "Edit arrangement",
        "set_title" => "Change title",
        "set_author" => "Change author",
        "set_speed" => "Change speed",
        "set_tempo" => "Change tempo",
        "add_instrument" => "Add instrument",
        "set_instrument" => "Change instrument",
        "clear_instrument" | "remove_instrument" => "Remove instrument",
        "copy_instrument" => "Copy instrument",
        "patch_op" => "Edit sound",
        "set_playing" => "Change how it plays",
        "edit_notes" => "Edit notes",
        "set_clip" => "Change clip",
        "clear_clip" => "Remove clip",
        "convert_track" if is("to", "cells") => "Convert to cells",
        "convert_track" => "Convert to notes",
        "transform_notes" => match op.get("action").and_then(Value::as_str) {
            Some("move") => "Move notes",
            Some("length") => "Change note length",
            Some("velocity") => "Change velocity",
            Some("quantise" | "quantize") => "Quantise",
            Some("legato") => "Legato",
            Some("duplicate") => "Duplicate notes",
            Some("stretch") => "Stretch notes",
            Some("split") => "Split notes",
            Some("join") => "Join notes",
            Some("mute") => "Mute notes",
            _ => "Edit notes",
        },
        "edit_lane" => "Edit automation",
        "clear_lane" => "Remove automation",
        "set_strip" => "Change mix",
        "set_returns" => "Change shared effects",
        "set_output" => "Change output",
        "add_effect" => "Add effect",
        "set_effect" => "Change effect",
        "move_effect" if op.get("copy") == Some(&Value::Bool(true)) => "Copy effect",
        "move_effect" => "Move effect",
        "remove_effect" => "Remove effect",
        "set_chain" | "edit_chain" => "Change effects",
        "set_meter" => "Change meter",
        "set_audio_track" => "Change audio track",
        "add_recording" => "Add recording",
        "rename_recording" => "Rename recording",
        "drop_recordings" => "Remove unused recordings",
        "edit_audio" if has("add") => "Add recorded clip",
        "edit_audio" if has("remove") && !has("set") => "Remove recorded clip",
        "edit_audio" => "Change recorded clip",
        "move_audio" if op.get("copy") == Some(&Value::Bool(true)) => "Copy recorded clip",
        "move_audio" => "Move recorded clip",
        "trim_audio" => "Trim recorded clip",
        "set_fretboard" => "Change tuning",
        "suggest_strings" => "Find strings",
        "finger_note" => "Change string or fret",
        "split_audio" => "Split recorded clip",
        "join_audio" => "Join recorded clips",
        _ => "Edit",
    })
}

fn opt_f64(op: &Value, key: &str) -> Res<Option<f64>> {
    match field(op, key) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("'{key}' must be a number")),
    }
}

/// A cell field that is a whole number (or, where `letter`, an effect letter).
fn opt_number(op: &Value, key: &str, letter: bool) -> Res<Option<u32>> {
    match field(op, key) {
        None => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|u| u32::try_from(u).ok())
            .map(Some)
            .ok_or_else(|| format!("'{key}' must be a whole number, not negative")),
        Some(Value::String(s)) if letter => letter_of_text(s).map(Some),
        Some(_) => Err(format!(
            "'{key}' must be a whole number{}",
            if letter { " or an effect letter" } else { "" }
        )),
    }
}

/// A note field: a number (edit-layer numbering: 0 none, 1-127 MIDI, 128-131,
/// 255 key off, 256 MIDI 0), or text (`"C-4"`, `"C#4"`, `"C4"`, `"###"`,
/// `"off"`, `"---"`).
fn note_value(v: &Value) -> Res<u32> {
    match v {
        Value::Number(n) => n
            .as_u64()
            .and_then(|u| u32::try_from(u).ok())
            .ok_or_else(|| "a note is not negative".to_owned()),
        Value::String(s) => {
            let t = s.trim();
            match t.to_ascii_lowercase().as_str() {
                "" | "---" | "..." | "none" => return Ok(0),
                "off" | "###" | "^^^" | "===" => return Ok(NOTE_OFF),
                _ => {}
            }
            match parse_note(t) {
                NativeNote::None => Err(format!(
                    "'{s}' is not a note (C-4, C#4, F-3; a flat is written as the sharp below: Db4 is C#4)"
                )),
                NativeNote::Off => Ok(NOTE_OFF),
                NativeNote::On(0) => Ok(NOTE_MIDI0),
                NativeNote::On(m) => u32::try_from(m)
                    .ok()
                    .filter(|&m| m <= super::NOTE_MAX)
                    .ok_or_else(|| format!("'{s}' is outside the notes a cell holds (C--1 to B-9)")),
            }
        }
        _ => Err("a note is a number or text like \"C-4\"".into()),
    }
}

fn cell_update(op: &Value) -> Res<CellUpdate> {
    let mut u = CellUpdate::default();
    if let Some(cell) = field(op, "cell") {
        let c = cell_from_json(cell)?;
        u = CellUpdate::whole(c.numbers);
        if let Some(t) = c.text {
            u.text = t;
        }
    }
    if let Some(v) = field(op, "note") {
        u.note = Some(note_value(v)?);
    }
    if let Some(n) = opt_number(op, "instrument", false)? {
        u.instrument = Some(n);
    }
    if let Some(n) = opt_number(op, "volume", false)? {
        u.volume = Some(n);
    }
    if let Some(n) = opt_number(op, "effect", true)? {
        u.effect = Some(n);
    }
    if let Some(n) = opt_number(op, "param", false)? {
        u.param = Some(n);
    }
    if let Some(n) = opt_number(op, "effect2", true)? {
        u.effect2 = Some(n);
    }
    if let Some(n) = opt_number(op, "param2", false)? {
        u.param2 = Some(n);
    }
    if let Some(t) = field(op, "text") {
        let raw = TextCols::from_json(t)?;
        u.text = TextCols {
            note: raw.note.or(u.text.note),
            instrument: raw.instrument.or(u.text.instrument),
            volume: raw.volume.or(u.text.volume),
            macro_: raw.macro_.or(u.text.macro_),
            macro2: raw.macro2.or(u.text.macro2),
        };
    }
    Ok(u)
}

/// The instrument an operation names: `instrument` or `n`.
fn instrument_arg(op: &Value) -> Res<usize> {
    opt_usize(op, "instrument")?
        .or(opt_usize(op, "n")?)
        .ok_or_else(|| "'instrument' is needed (the slot number, 1-130)".to_owned())
}

fn live_json(e: &LiveEdit) -> Value {
    match e {
        LiveEdit::Cell {
            pattern,
            track,
            row,
            cell,
        } => json!({
            "kind": "cell",
            "pattern": pattern,
            "channel": track,
            "row": row,
            "cell": {
                "note": cell.note,
                "instrument": cell.instrument,
                "volume": cell.volume,
                "effect": cell.effect,
                "param": cell.param,
                "effect2": cell.effect2,
                "param2": cell.param2,
            },
        }),
        LiveEdit::PatchParam { instrument, edit } => json!({
            "kind": "param",
            "instrument": instrument,
            "node": edit.node.to_string(),
            "param": edit.param,
            "value": edit.value,
        }),
    }
}

impl NativeDoc {
    /// A region of rows in tracks from an operation: `pattern`, `row0`/`row`,
    /// `row1`, `channel0`/`channel`, `channel1`.
    pub(crate) fn region_from_op(&self, op: &Value) -> Res<Region> {
        let pattern = req_usize(op, "pattern")?;
        let p = self.pattern_ref(pattern)?;
        let row0 = opt_usize(op, "row0")?
            .or(opt_usize(op, "row")?)
            .unwrap_or(0);
        let row1 = opt_usize(op, "row1")?.unwrap_or(p.rows as usize - 1);
        let c0 = opt_usize(op, "channel0")?.or(opt_usize(op, "channel")?);
        let c1 = opt_usize(op, "channel1")?;
        let channels = match (c0, c1) {
            (None, None) => None,
            (Some(a), None) => Some((a, a)),
            (None, Some(b)) => Some((0, b)),
            (Some(a), Some(b)) => Some((a, b)),
        };
        self.region(pattern, (row0, row1), channels)
    }

    /// Runs one operation described as JSON and returns its result as JSON.
    /// Edits return `{"changed": {...}}` (see [`Changes::to_json`]) with their
    /// own fields; a failed edit returns the message and changes nothing.
    ///
    /// Reading:
    /// - `{"op": "info"}`, `{"op": "order"}`, `{"op": "patterns"}`,
    ///   `{"op": "tracks", "pattern"?}`, `{"op": "instruments"}`,
    ///   `{"op": "instrument", "instrument"}`, `{"op": "validate"}` ->
    ///   `{"problems": [..]}`
    /// - `{"op": "rows", "pattern", "row0"?, "count"?, "flat"?}`
    /// - `{"op": "copy_range", "pattern", "row0"?, "row1"?, "channel0"?,
    ///   "channel1"?}` -> the clip (`format`, `rows`, `channels`, `cells`)
    /// - `{"op": "patch", "instrument"}` -> `{"json", "id", "bytes"}`; `{"op":
    ///   "patch_query", "instrument", "question": {..}}`
    /// - `{"op": "interpolations", "pattern", "channel"?}`
    /// - `{"op": "live_edits"}` -> `{"edits": [..]}` for the last edit when a
    ///   playing song can take it live, else `{"edits": null}` (build the song
    ///   again)
    /// - `revs` (`pattern`), `track_notes` (`pattern`, `channel`), `lanes`
    ///   (`pattern`, `channel`), `lane_curve` (`pattern`, `channel`, `target`,
    ///   `tick0`, `tick1`, `count`), `targets` (`channel`, `instrument`?),
    ///   `mix`, `play_settings` (`instrument`), `kit` (`instrument`), `ui`
    ///   (`key`), `overview` (`pattern`, `columns`): the methods of the same
    ///   names, as their `to_json`; `audio`: [`audio_view`](Self::audio_view)
    ///
    /// Cells:
    /// - `set_cell` (`pattern`, `row`, `channel`, and `cell: [note, instrument,
    ///   volume, effect, param, effect2, param2]` (the last two may be left
    ///   out) or any of `note`, `instrument`, `volume`, `effect`, `param`,
    ///   `effect2`, `param2`, `text: {note, instrument, volume, macro, macro2}`;
    ///   a note may be text, an effect a letter; the 8th element of a `cell`
    ///   is `text`) -> `{"cell": [7 numbers]}`
    /// - `clear_range` (a range as in `rows`, optional `columns: ["note",
    ///   "instrument", "volume", "effect", "effect2", "clip", "lanes"]`; without
    ///   it all but the lanes)
    /// - `insert_row` / `delete_row` (`pattern`, `row`, `count`, optional
    ///   `channel0`/`channel1` or `channel`) -> `{"notes", "points"}` of clips
    ///   and lanes that were lost
    /// - `transpose` (a range, `semitones`, `clamp`, `instrument`) -> `{"count"}`
    /// - `paste` (`pattern`, `row`, `channel`, `clip` or `cells`, `mode`:
    ///   `"overwrite"` or `"mix"`) -> `{"rows", "channels", "clipped",
    ///   "notes", "moved", "dropped"}`
    ///
    /// Clips and lanes (their fields are checked: one they do not know is an
    /// error): `edit_notes`, `set_clip`, `clear_clip`, `transform_notes`,
    /// `convert_track`, `edit_lane`, `clear_lane`. The mix: `set_strip`,
    /// `set_returns`, `set_output`, `set_meter`. How an instrument is played: `set_playing`.
    /// `set_ui` (`key`, `value`) stores a view's state in the song: no undo
    /// step, no revision.
    ///
    /// Effects (names, ranges and defaults: [`cubed_dsp::chain_effects`]) stand in the chain of a
    /// track (`channel`) or in the song's (`song: true`), and are named by their ids:
    /// - `add_effect` (a place, `kind`, `at`: before which one, else last, `params`: numbers by
    ///   their names, `off`, `key`: the track it listens to, `input_db`: with the first effect of
    ///   a chain) -> `{"id"}`
    /// - `set_effect` (`id`, `params`: only what changes; null, false: back to the default, `off`,
    ///   `key`: a track or false)
    /// - `move_effect` (`id`, `at`: which one it is to be, a place if it is another, `copy`) ->
    ///   `{"id"}`; `remove_effect` (`id`)
    /// - `set_chain` (a place, `effects: [{kind, params, off, key}, ..]`: all of them, none clears
    ///   it, `input_db`, `off`) -> `{"ids"}`; `edit_chain` (a place, `input_db`, `off`)
    ///
    /// `mix` says what there is.
    ///
    /// Tabs: how a note is played goes with it, `play: {string, reach, bend, ..}` in `edit_notes`
    /// (see [`Play`](crate::native::Play)): in `set` only what is named there changes, null takes
    /// it away. `set_fretboard` (`channel`, `tuning`: the keys of the open strings, the thinnest
    /// first, `capo`, `frets`: what is left out stays, or is an ordinary guitar's; `keep`: the
    /// `pitches` of the notes that have strings, or their `frets`; `tuning: null` takes it away)
    /// -> `{"fretboard", "notes": how many changed}`. `suggest_strings` (`pattern`, `channel`,
    /// `ids`, `all`: also for notes that have one) -> `{"set", "out": the ids no string can
    /// play}`. `finger_note` (`pattern`, `channel`, `id`, `string`: at the same pitch, `fret`:
    /// another one) -> `{"id", "pitch", "string", "fret"}`. Reads: `fretboard` (`channel`) ->
    /// `{"tuning", "capo", "frets", "strings"}` or null, `tab_revs` -> a `rev` for each track, 0
    /// where there is none. The `split` of `transform_notes` takes `reach`: how the second half is
    /// reached (`hammer` ..; it is struck).
    ///
    /// Recorded sound (these check their fields too; places are `order` and `tick`, clips are
    /// named by their ids, and a clip is `{channel, order, tick, seconds, recording, from |
    /// takes: [{recording, from}, ..], take, gain, fade_in, fade_out, mute, name}`):
    /// - `set_audio_track` (`channel`, `instrument`: what its recordings go through, or null)
    /// - `add_recording` (`name`, `data`: a WAV file in base64, `rate`: what it was in truth) ->
    ///   `{"recording", "seconds"}`, `rename_recording` (`recording`, `name`),
    ///   `drop_recordings`: those no clip has -> `{"dropped"}`
    /// - `edit_audio` (`add`: clips, `set`: `{id, ..}` with what changes, `remove`: ids, `cut`)
    ///   -> `{"ids"}` of those added. `cut` trims, splits or removes what else lies on the track
    ///   under those added and set
    /// - `move_audio` (`ids`, `ticks`, `channels`, `copy`, `cut`) -> `{"ids", "ticks"}`, as far as
    ///   the song allows; `trim_audio` (`id`, `edge`: `"start"` or `"end"`, `order`, `tick`) ->
    ///   `{"order", "tick", "seconds"}`, as far as the recording does
    /// - `split_audio` (`ids`, `order`, `tick`) -> `{"left", "right"}`: ids; `join_audio` (`ids`)
    ///   -> `{"id"}`
    ///
    /// Patterns and tracks: `set_pattern_rows` (`pattern`, `rows`, `force`;
    /// with `dry` -> `{"would_cut": {"cells", "notes", "points", "tracks"}}`),
    /// `new_pattern` (`rows`, `name`) -> `{"pattern"}`, `duplicate_pattern`,
    /// `delete_pattern`, `set_pattern_name`, `set_channels` (`count`,
    /// `force`), `set_channel` (`channel`, `name`, `color`). Whole tracks, through every
    /// pattern and with all that is theirs, the strip too: `move_track` (`channel`, `to`),
    /// `duplicate_track` (`channel`) -> `{"channel"}`, the copy behind it, and `remove_track`
    /// (`channel`, `force`).
    ///
    /// Interpolation ranges: `add_interpolation` (`pattern`, `channel`,
    /// `row0`, `row1`, `macro`, `start`, `end`, `curve`) -> `{"index"}`,
    /// `remove_interpolation` (`index`), `clear_interpolations`,
    /// `toggle_interpolation` (`pattern`, `channel`, `row`) and `interpolate`
    /// (`pattern`, `channel`, `row0`, `row1`) -> `{"action", "index"?,
    /// "row0", "row1", "macro", "curve"}`.
    ///
    /// Song: `set_order` (`index`, `pattern`), `insert_order`, `delete_order`
    /// (`index`), `move_order` (`from`, `to`), `set_title`, `set_author`,
    /// `set_speed` (1-31), `set_tempo` (32-255).
    ///
    /// Instruments (`instrument` or `n`, the slot number 1-130): `add_instrument`
    /// (`name`, `patch_json`, `bank_name`, `volume`), `set_instrument` (`name`,
    /// `volume` 0-2, `patch_json`, `bank_name`, `group`) -> `{"instrument",
    /// "patch_id", "warnings", "volume"}`, `clear_instrument`,
    /// `remove_instrument` (`force`), `copy_instrument` (`from`, `to`),
    /// `patch_op` (`instrument`, `patch_edit`: a `PatchDoc` operation,
    /// `group`; a `group` inside `patch_edit` counts when there is none outside).
    ///
    /// Every edit takes a `label` (up to 80 characters) for its undo step, and a
    /// `group`: it joins the step before it when that has the same one and
    /// nothing came between (a drag). `cancel_group` (`group`) takes such a
    /// step back and forgets it.
    ///
    /// History: `begin_group` (`label`?), `end_group`, `undo`, `redo` (each
    /// returns `{"changed"}`), and `{"op": "batch", "ops": [...]}`, which runs the
    /// operations as one undo step and, if one fails, none of them. A batch
    /// cannot hold `begin_group`, `end_group`, `undo` or `redo` (it is one
    /// step: it opens and closes no group and walks no history); it may be
    /// run inside a group the caller opened, and is refused or done whole there.
    pub fn apply(&mut self, op: &Value) -> Res<Value> {
        let name = req_str(op, "op")?;
        if is_no_edit(name, op) {
            return self.run(name, op);
        }
        let label = opt_str(op, "label")?.map(fields::label_text).transpose()?;
        let group = opt_str(op, "group")?;
        let label = match label {
            Some(label) => Some((label, true)),
            None => default_label(name, op).map(|label| (label.to_owned(), false)),
        };
        // (These two join by themselves: only edits of the same slot.)
        let joins_itself = matches!(name, "set_instrument" | "patch_op");
        let group = group.filter(|_| !joins_itself);
        self.named_step(label, group, |d| d.run(name, op))
    }

    /// Runs edits by the methods as [`apply`](Self::apply) runs an operation with a `label` and
    /// a `group`: whatever `f` does is one undo step of that name, which joins the step before
    /// it when that is the same group's and nothing came between (operations with that `group`
    /// too). When `f` fails, the song is as it was.
    ///
    /// ```
    /// # use cubed_tracker::native::{edit::{NativeDoc, NewSong}, Recording};
    /// # use serde_json::json;
    /// # let mut doc = NativeDoc::new(&NewSong::default())?;
    /// # doc.set_audio_track(0, Some(1))?;
    /// let take = Recording::from_frames("Take 1", &[0.25; 48_000], 1, 48_000.0)?;
    /// let id = doc.step(Some("Record"), Some("take 1"), |d| {
    ///     Ok(d.add_recording(take)?.0)
    /// })?;
    /// let clip = json!({"channel": 0, "order": 0, "tick": 0, "recording": id});
    /// doc.apply(&json!({"op": "edit_audio", "add": [clip], "group": "take 1"}))?;
    /// assert_eq!(doc.undo_label(), Some("Record"));
    /// doc.undo(); // Both.
    /// # assert!(doc.audio().unwrap().recordings.is_empty());
    /// # Ok::<(), String>(())
    /// ```
    pub fn step<T>(
        &mut self,
        label: Option<&str>,
        group: Option<&str>,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let label = label.map(fields::label_text).transpose()?;
        let label = label.map(|label| (label, true));
        self.named_step(label, group, |d| Ok(d.edit(f)?.0))
    }

    /// Runs `f` with a name for the step it makes (and whether somebody gave it: the step takes
    /// the first that is given, a made-up one only until then).
    fn named_step<T>(
        &mut self,
        label: Option<(String, bool)>,
        group: Option<&str>,
        f: impl FnOnce(&mut Self) -> Res<T>,
    ) -> Res<T> {
        let held = self.history.held_label();
        if let Some((label, given)) = label {
            self.history.name_step(label, given);
        }
        let result = match group {
            Some(key) if self.is_outermost() => self.grouped(key, f),
            _ => f(self),
        };
        if result.is_err() {
            self.history.put_label(held);
        } else {
            self.history.unname();
        }
        result
    }

    fn run(&mut self, name: &str, op: &Value) -> Res<Value> {
        let done = |changes: Changes| Ok(json!({"changed": changes.to_json()}));
        match name {
            // ---- reading
            "info" => Ok(self.info()),
            "order" => Ok(self.order()),
            "patterns" => Ok(self.patterns()),
            "tracks" => self.track_info(opt_usize(op, "pattern")?.unwrap_or(0)),
            "instruments" => Ok(self.instruments()),
            "instrument" => self.instrument(instrument_arg(op)?),
            "validate" => Ok(json!({"problems": self.validate()})),
            "live_edits" => Ok(json!({
                "edits": self.live_edits().map(|v| v.iter().map(live_json).collect::<Vec<_>>()),
            })),
            "rows" => self.rows(
                req_usize(op, "pattern")?,
                opt_usize(op, "row0")?.unwrap_or(0),
                opt_usize(op, "count")?.unwrap_or(usize::MAX),
                opt_bool(op, "flat")?.unwrap_or(false),
            ),
            "copy_range" => {
                let region = self.region_from_op(op)?;
                Ok(self.copy_block(region)?.to_json())
            }
            "patch" => {
                let n = instrument_arg(op)?;
                let text = self.patch_json(n)?;
                let id = self.song.slots[self.slot_at(n)?].patch_id.clone();
                Ok(json!({"json": &*text, "id": id, "bytes": text.len()}))
            }
            "patch_query" => {
                let question = op
                    .get("question")
                    .ok_or("patch_query needs 'question': {query = ..., ...}")?;
                self.patch_query(instrument_arg(op)?, question)
            }
            "interpolations" => self.interpolations(
                req_usize(op, "pattern")?,
                opt_usize(op, "channel")?,
            ),
            "revs" => Ok(json!(self.revs(req_usize(op, "pattern")?)?)),
            "track_notes" => Ok(self
                .track_notes(req_usize(op, "pattern")?, req_usize(op, "channel")?)?
                .to_json()),
            "lanes" => Ok(lanes_json(
                &self.lanes(req_usize(op, "pattern")?, req_usize(op, "channel")?)?,
            )),
            "lane_curve" => {
                let values = self.lane_curve(
                    (req_usize(op, "pattern")?, req_usize(op, "channel")?),
                    &fields::target(op)?,
                    (req_usize(op, "tick0")?, req_usize(op, "tick1")?),
                    req_usize(op, "count")?,
                )?;
                Ok(values.into_iter().map(super::convert::lane_number).collect())
            }
            "targets" => {
                let groups =
                    self.targets(req_usize(op, "channel")?, opt_usize(op, "instrument")?)?;
                Ok(groups.iter().map(|g| g.to_json()).collect())
            }
            "mix" => Ok(self.mix()),
            "play_settings" => Ok(self.play_settings(instrument_arg(op)?)?.to_json()),
            "kit" => Ok(self
                .kit(instrument_arg(op)?)?
                .map_or(Value::Null, |k| k.to_json())),
            "ui" => Ok(self.ui(req_str(op, "key")?).cloned().unwrap_or(Value::Null)),
            "overview" => Ok(self
                .overview(req_usize(op, "pattern")?, req_usize(op, "columns")?)?
                .to_json()),
            // ---- history
            "begin_group" | "end_group" | "undo" | "redo" | "cancel_group" if self.nesting > 0 => Err(format!(
                "'{name}' cannot be run inside a batch: a batch is one undo step already (it would close or move a group the batch did not open)"
            )),
            "begin_group" => {
                let label = opt_str(op, "label")?.map(fields::label_text).transpose()?;
                self.begin_group();
                if let Some(label) = label {
                    self.history.name_step(label, true);
                }
                Ok(json!({}))
            }
            "cancel_group" => done(self.cancel_group(req_str(op, "group")?)),
            "end_group" => {
                self.end_group();
                Ok(json!({}))
            }
            "undo" => match self.undo() {
                Some(c) => done(c),
                None => Err("nothing to undo".into()),
            },
            "redo" => match self.redo() {
                Some(c) => done(c),
                None => Err("nothing to redo".into()),
            },
            "batch" => {
                let ops = op
                    .get("ops")
                    .and_then(Value::as_array)
                    .ok_or("batch needs 'ops': a list of operations")?;
                let (results, changes) = self.edit(|d| {
                    let mut results = Vec::with_capacity(ops.len());
                    for (i, o) in ops.iter().enumerate() {
                        let r = d.apply(o).map_err(|e| {
                            format!(
                                "operation {i} ({}) failed: {e}",
                                o.get("op").and_then(Value::as_str).unwrap_or("?")
                            )
                        })?;
                        results.push(r);
                    }
                    Ok(results)
                })?;
                Ok(json!({"results": results, "changed": changes.to_json()}))
            }
            // ---- cells
            "set_cell" => {
                let update = cell_update(op)?;
                let (cell, changes) = self.set_cell(
                    req_usize(op, "pattern")?,
                    req_usize(op, "row")?,
                    req_usize(op, "channel")?,
                    &update,
                )?;
                Ok(json!({"cell": cell, "changed": changes.to_json()}))
            }
            "clear_range" => {
                let region = self.region_from_op(op)?;
                let mask = match op.get("columns").and_then(Value::as_array) {
                    Some(list) => {
                        let names: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
                        ClearMask::from_names(&names)?
                    }
                    None => ClearMask::ALL,
                };
                done(self.clear_range(region, mask)?)
            }
            "insert_row" | "delete_row" => {
                let pattern = req_usize(op, "pattern")?;
                let row = req_usize(op, "row")?;
                let count = opt_usize(op, "count")?.unwrap_or(1);
                let channels = match (opt_usize(op, "channel0")?, opt_usize(op, "channel1")?) {
                    (None, None) => opt_usize(op, "channel")?.map(|c| (c, c)),
                    (a, b) => Some((a.unwrap_or(0), b.unwrap_or(usize::MAX))),
                };
                let last = self.tracks() - 1;
                let channels = channels.map(|(a, b)| (a.min(last), b.min(last)));
                let ((notes, points), c) =
                    self.shift_rows(pattern, row, channels, count, name == "insert_row")?;
                Ok(json!({"notes": notes, "points": points, "changed": c.to_json()}))
            }
            "transpose" => {
                let region = self.region_from_op(op)?;
                let semitones = req_i64(op, "semitones")?;
                let instrument = opt_number(op, "instrument", false)?;
                let (count, changes) = self.transpose(
                    region,
                    semitones.clamp(-255, 255) as i32,
                    opt_bool(op, "clamp")?.unwrap_or(false),
                    instrument,
                )?;
                Ok(json!({"count": count, "changed": changes.to_json()}))
            }
            "paste" => {
                let block = Block::from_json(
                    op.get("clip")
                        .or_else(|| op.get("cells"))
                        .ok_or("paste needs 'cells' (as copy_range returns them)")?,
                )?;
                let mode = match opt_str(op, "mode")? {
                    None | Some("overwrite") => PasteMode::Overwrite,
                    Some("mix") => PasteMode::Mix,
                    Some(other) => {
                        return Err(format!("'{other}' is not a paste mode (overwrite, mix)"))
                    }
                };
                let (p, changes) = self.paste_block(
                    req_usize(op, "pattern")?,
                    req_usize(op, "row")?,
                    opt_usize(op, "channel")?.unwrap_or(0),
                    &block,
                    mode,
                )?;
                Ok(json!({
                    "rows": p.rows,
                    "channels": p.channels,
                    "clipped": p.clipped,
                    "notes": p.notes,
                    "moved": p.moved,
                    "dropped": p.dropped,
                    "changed": changes.to_json(),
                }))
            }
            // ---- clips, lanes, the mix
            "edit_notes" => self.op_edit_notes(op),
            "set_clip" => self.op_set_clip(op),
            "clear_clip" => self.op_clear_clip(op),
            "transform_notes" => self.op_transform_notes(op),
            "convert_track" => self.op_convert_track(op),
            "edit_lane" => self.op_edit_lane(op),
            "clear_lane" => self.op_clear_lane(op),
            "set_strip" => self.op_set_strip(op),
            "set_returns" => self.op_set_returns(op),
            "set_output" => self.op_set_output(op),
            "set_meter" => self.op_set_meter(op),
            "add_effect" => self.op_add_effect(op),
            "set_effect" => self.op_set_effect(op),
            "move_effect" => self.op_move_effect(op),
            "remove_effect" => self.op_remove_effect(op),
            "set_chain" => self.op_set_chain(op),
            "edit_chain" => self.op_edit_chain(op),
            "set_playing" => self.op_set_playing(op),
            "set_ui" => self.op_set_ui(op),
            // ---- tabs
            "fretboard" => self.fretboard_view(fields::index(op, "channel")?),
            "tab_revs" => Ok(json!(self.tab_revs())),
            "set_fretboard" => self.op_set_fretboard(op),
            "suggest_strings" => self.op_suggest_strings(op),
            "finger_note" => self.op_finger_note(op),
            // ---- recorded sound
            "audio" => Ok(self.audio_view()),
            "set_audio_track" => self.op_set_audio_track(op),
            "add_recording" => self.op_add_recording(op),
            "rename_recording" => self.op_rename_recording(op),
            "drop_recordings" => self.op_drop_recordings(op),
            "edit_audio" => self.op_edit_audio(op),
            "move_audio" => self.op_move_audio(op),
            "trim_audio" => self.op_trim_audio(op),
            "split_audio" => self.op_split_audio(op),
            "join_audio" => self.op_join_audio(op),
            // ---- patterns and tracks
            "set_pattern_rows" if opt_bool(op, "dry")? == Some(true) => {
                let cut = self.would_cut(req_usize(op, "pattern")?, req_usize(op, "rows")?)?;
                Ok(json!({"would_cut": {
                    "cells": cut.cells,
                    "notes": cut.notes,
                    "points": cut.points,
                    "tracks": cut.tracks,
                }}))
            }
            "set_pattern_rows" => done(self.set_pattern_rows(
                req_usize(op, "pattern")?,
                req_usize(op, "rows")?,
                opt_bool(op, "force")?.unwrap_or(false),
            )?),
            "new_pattern" => {
                let (p, c) = self.new_pattern(opt_usize(op, "rows")?, opt_str(op, "name")?)?;
                Ok(json!({"pattern": p, "changed": c.to_json()}))
            }
            "duplicate_pattern" => {
                let (p, c) = self.duplicate_pattern(req_usize(op, "pattern")?)?;
                Ok(json!({"pattern": p, "changed": c.to_json()}))
            }
            "delete_pattern" => done(self.delete_pattern(req_usize(op, "pattern")?)?),
            "set_pattern_name" => done(
                self.set_pattern_name(req_usize(op, "pattern")?, req_str(op, "name")?)?,
            ),
            "set_channels" => done(self.set_channels(
                req_usize(op, "count")?,
                opt_bool(op, "force")?.unwrap_or(false),
            )?),
            "set_channel" => done(self.set_channel(
                req_usize(op, "channel")?,
                opt_str(op, "name")?,
                opt_str(op, "color")?,
            )?),
            "move_track" => self.op_move_track(op),
            "duplicate_track" => self.op_duplicate_track(op),
            "remove_track" => self.op_remove_track(op),
            // ---- interpolation ranges
            "add_interpolation" => {
                let kind = match opt_str(op, "curve")? {
                    None | Some("linear") => InterpKind::Linear,
                    Some("exponential") => InterpKind::Exponential,
                    Some(other) => {
                        return Err(format!("'{other}' is not a curve (linear, exponential)"))
                    }
                };
                let (index, c) = self.add_interpolation(
                    req_usize(op, "pattern")?,
                    req_usize(op, "channel")?,
                    req_usize(op, "row0")?,
                    req_usize(op, "row1")?,
                    req_usize(op, "macro")?,
                    opt_f64(op, "start")?.ok_or("'start' is needed (the macro's value at row0, 0-1)")?,
                    opt_f64(op, "end")?.ok_or("'end' is needed (the macro's value at row1, 0-1)")?,
                    kind,
                )?;
                Ok(json!({"index": index, "changed": c.to_json()}))
            }
            "remove_interpolation" => done(self.remove_interpolation(
                req_usize(op, "pattern")?,
                req_usize(op, "channel")?,
                req_usize(op, "index")?,
            )?),
            "clear_interpolations" => done(
                self.clear_interpolations(req_usize(op, "pattern")?, req_usize(op, "channel")?)?,
            ),
            "toggle_interpolation" => {
                let (mut v, c) = self.toggle_interpolation(
                    req_usize(op, "pattern")?,
                    req_usize(op, "channel")?,
                    req_usize(op, "row")?,
                )?;
                v["changed"] = c.to_json();
                Ok(v)
            }
            "interpolate" => {
                let (mut v, c) = self.interpolate(
                    req_usize(op, "pattern")?,
                    req_usize(op, "channel")?,
                    req_usize(op, "row0")?,
                    req_usize(op, "row1")?,
                )?;
                v["changed"] = c.to_json();
                Ok(v)
            }
            // ---- song
            "set_order" => {
                done(self.set_order(req_usize(op, "index")?, req_usize(op, "pattern")?)?)
            }
            "insert_order" => {
                done(self.insert_order(req_usize(op, "index")?, req_usize(op, "pattern")?)?)
            }
            "delete_order" => done(self.delete_order(req_usize(op, "index")?)?),
            "move_order" => done(self.move_order(req_usize(op, "from")?, req_usize(op, "to")?)?),
            "set_restart" => {
                Err("a .cmod song has no restart position: it loops to its first order".into())
            }
            "set_option" => Err("a .cmod song has no options".into()),
            "set_title" => {
                let c = self.set_title(req_str(op, "title")?)?;
                Ok(json!({"title": self.song.title, "changed": c.to_json()}))
            }
            "set_author" => {
                let c = self.set_author(req_str(op, "author")?)?;
                Ok(json!({"author": self.song.author, "changed": c.to_json()}))
            }
            "set_speed" => {
                let speed = opt_i64(op, "speed")?.ok_or("'speed' is needed (1-31)")?;
                done(self.set_speed(u32::try_from(speed).unwrap_or(0))?)
            }
            "set_tempo" => {
                let tempo = opt_f64(op, "tempo")?.ok_or("'tempo' is needed (32-255)")?;
                done(self.set_tempo(tempo)?)
            }
            // ---- instruments
            "add_instrument" => {
                let (r, c) = self.add_instrument(
                    opt_str(op, "name")?,
                    opt_str(op, "patch_json")?,
                    opt_str(op, "bank_name")?,
                    opt_f64(op, "volume")?,
                )?;
                let mut v = r.to_json();
                v["changed"] = c.to_json();
                Ok(v)
            }
            "set_instrument" => {
                let edit = InstrumentEdit {
                    name: opt_str(op, "name")?.map(str::to_owned),
                    volume: opt_f64(op, "volume")?,
                    patch_json: opt_str(op, "patch_json")?.map(str::to_owned),
                    bank_name: opt_str(op, "bank_name")?.map(str::to_owned),
                    group: opt_str(op, "group")?.map(str::to_owned),
                };
                let (r, c) = self.set_instrument(instrument_arg(op)?, &edit)?;
                let mut v = r.to_json();
                v["changed"] = c.to_json();
                Ok(v)
            }
            "clear_instrument" => done(self.clear_instrument(instrument_arg(op)?)?),
            "remove_instrument" => done(self.remove_instrument(
                instrument_arg(op)?,
                opt_bool(op, "force")?.unwrap_or(false),
            )?),
            "copy_instrument" => {
                let from = opt_usize(op, "from")?.ok_or("'from' is needed (the slot to copy)")?;
                let (r, c) = self.copy_instrument(from, opt_usize(op, "to")?)?;
                let mut v = r.to_json();
                v["changed"] = c.to_json();
                Ok(v)
            }
            "patch_op" => {
                let edit = op.get("patch_edit").ok_or(
                    "patch_op needs 'patch_edit': the patch operation, {op = \"set_param\", id = ..., key = ..., value = ...}",
                )?;
                let (mut v, c) = self.patch_op(instrument_arg(op)?, edit, opt_str(op, "group")?)?;
                if !v.is_object() {
                    v = json!({"result": v});
                }
                v["changed"] = c.to_json();
                Ok(v)
            }
            other if MODULE_ONLY.contains(&other) => Err(format!(
                "'{other}' is for tracker modules: a .cmod instrument is a synth patch (set_instrument, patch_op)"
            )),
            other => Err(format!("unknown operation '{other}'")),
        }
    }
}
