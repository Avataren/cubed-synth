//! A cell as numbers and as text, and the reads of a document.
//!
//! The model keeps each of a cell's five columns as the TEXT the DAW wrote
//! (`"C-4"`, `"01"`, `"40"`, `"A40"`, `"M.5"`), because the DAW's grammar is
//! lossy in numbers: `M.5` is macro 0 at 0x05, `M05` macro 0 at 0x50, `0..` is
//! nothing, flats do not parse. A cell crosses this layer's API as seven
//! numbers, a VIEW of that text:
//!
//! | n | meaning |
//! |---|---|
//! | `note` | 0 none, 1-127 a MIDI note (60 is `C-4`), 255 key off (`###`), 256 MIDI 0 (`C--1`), 128-131 the notes the grammar reaches past 127 (`G#9`..`B-9`); text that is no note reads 0 |
//! | `instrument` | 0 none or `00` / an id no slot has, 1-130 the slot |
//! | `volume` | 0 none, 1-255 the velocity (`FF` is 255), 256 the text `00` (a silent note) |
//! | `effect`, `effect2` | 0-35 the letter of `0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ`; `(0, 0)` with the parameter is an empty column |
//! | `param`, `param2` | 0-255, the two hex digits |
//!
//! `M N O P` are the DAW's instrument macros 0-3, shown and stored like any
//! letter: `M12` is letter 22, parameter 0x12, and plays macro 1 at 0x20 (the
//! DAW's quirk, kept because the text is). Writing numbers writes canonical
//! text (`C-4`, `C#4`, `###`, `01`, `0x40` as `40`, `A40`); a column an edit
//! does not name keeps its text; `text` fields carry raw text through (an
//! `M.5` survives a copy and a paste).

use serde_json::{json, Value};

use super::{NativeDoc, Res};
use crate::native::{
    format_instrument, format_note, format_volume, parse_effect, parse_instrument, parse_note,
    parse_volume, NativeEntry, NativeNote,
};

/// A cell as the seven numbers `[note, instrument, volume, effect, param,
/// effect2, param2]`.
pub type Numbers = [u32; 7];

/// The effect letters, by number.
pub const EFFECT_CHARS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// Key off.
pub const NOTE_OFF: u32 = 255;
/// MIDI note 0 (`C--1`): 0 is "none", so it needs its own number.
pub const NOTE_MIDI0: u32 = 256;
/// The highest note the grammar reaches (`B-9`).
pub const NOTE_MAX: u32 = 131;
/// The volume number of the text `00`.
pub const VOLUME_SILENT: u32 = 256;

/// The number of an effect letter (`'M'` is 22), either case.
pub fn letter_index(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        'A'..='Z' => Some(c as u32 - 'A' as u32 + 10),
        'a'..='z' => Some(c as u32 - 'a' as u32 + 10),
        _ => None,
    }
}

/// The letter of an effect number (0-35).
pub fn effect_letter(index: u32) -> char {
    EFFECT_CHARS.as_bytes()[index.min(35) as usize] as char
}

/// A note's text: `C-4`, `F#3`, `###`, `C--1`, `G#9` (0 is no text).
pub fn note_text(n: u32) -> Option<String> {
    const NAMES: [&str; 12] = [
        "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
    ];
    match n {
        0 => None,
        NOTE_OFF => Some("###".to_owned()),
        NOTE_MIDI0 => Some(format_note(0)),
        1..=NOTE_MAX => Some(format!(
            "{}{}",
            NAMES[(n % 12) as usize],
            (n / 12) as i32 - 1
        )),
        _ => None,
    }
}

/// The note number the text reads as (see the table at the top of the module).
pub fn note_number(text: &str) -> u32 {
    match parse_note(text) {
        NativeNote::None => 0,
        NativeNote::Off => NOTE_OFF,
        NativeNote::On(0) => NOTE_MIDI0,
        NativeNote::On(m) if (1..=NOTE_MAX as i32).contains(&m) => m as u32,
        NativeNote::On(_) => 0,
    }
}

/// An instrument's text (`01`, `130`), none for 0.
pub fn instrument_text(n: u32) -> Option<String> {
    (n != 0).then(|| format_instrument(n as u16))
}

/// A volume's text (`40`, `00` for 256), none for 0.
pub fn volume_text(v: u32) -> Option<String> {
    match v {
        0 => None,
        VOLUME_SILENT => Some("00".to_owned()),
        v => Some(format_volume(v as u8)),
    }
}

/// An effect column's text (`A40`), none for the empty column `(0, 0)`.
pub fn effect_text(effect: u32, param: u32) -> Option<String> {
    (effect != 0 || param != 0).then(|| format!("{}{:02X}", effect_letter(effect), param & 0xFF))
}

/// What an effect column's text shows as a letter number and a parameter:
/// the letter, then two hex digits (`.` and anything else is 0). `(0, 0)` for
/// no text or a first character that is no letter.
pub fn effect_view(text: Option<&str>) -> (u32, u32) {
    let Some(t) = text else { return (0, 0) };
    let mut chars = t.trim().chars();
    let Some(effect) = chars.next().and_then(letter_index) else {
        return (0, 0);
    };
    let mut nibble = || chars.next().and_then(|c| c.to_digit(16)).unwrap_or(0);
    let hi = nibble();
    let lo = nibble();
    (effect, hi * 16 + lo)
}

/// The seven numbers of the cell an entry holds (`None`: an empty cell).
pub fn numbers_of(entry: Option<&NativeEntry>) -> Numbers {
    let Some(e) = entry else { return [0; 7] };
    let note = e.note.as_deref().map_or(0, note_number);
    let instrument = e
        .instrument
        .as_deref()
        .and_then(parse_instrument)
        .map_or(0, u32::from);
    let volume = match e.volume.as_deref().and_then(parse_volume) {
        None => 0,
        Some(0) => VOLUME_SILENT,
        Some(v) => v as u32,
    };
    let (effect, param) = effect_view(e.macro_.as_deref());
    let (effect2, param2) = effect_view(e.macro2.as_deref());
    [note, instrument, volume, effect, param, effect2, param2]
}

/// The five text columns of a cell, `None` where the column is absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextCols {
    pub note: Option<String>,
    pub instrument: Option<String>,
    pub volume: Option<String>,
    /// Effect column 1 (JSON `macro`).
    pub macro_: Option<String>,
    /// Effect column 2 (JSON `macro2`).
    pub macro2: Option<String>,
}

fn present(c: &Option<String>) -> Option<&str> {
    c.as_deref().filter(|s| !s.trim().is_empty())
}

impl TextCols {
    /// The text of the canonical cell of these numbers.
    pub fn canonical(n: &Numbers) -> TextCols {
        TextCols {
            note: note_text(n[0]),
            instrument: instrument_text(n[1]),
            volume: volume_text(n[2]),
            macro_: effect_text(n[3], n[4]),
            macro2: effect_text(n[5], n[6]),
        }
    }

    /// The columns an entry holds.
    pub fn of(e: &NativeEntry) -> TextCols {
        TextCols {
            note: e.note.clone(),
            instrument: e.instrument.clone(),
            volume: e.volume.clone(),
            macro_: e.macro_.clone(),
            macro2: e.macro2.clone(),
        }
    }

    /// Whether two cells' text is the same (an absent column and a blank one
    /// are the same).
    pub fn same_as(&self, other: &TextCols) -> bool {
        present(&self.note) == present(&other.note)
            && present(&self.instrument) == present(&other.instrument)
            && present(&self.volume) == present(&other.volume)
            && present(&self.macro_) == present(&other.macro_)
            && present(&self.macro2) == present(&other.macro2)
    }

    pub fn is_empty(&self) -> bool {
        *self == TextCols::default()
    }

    /// `{"note", "instrument", "volume", "macro", "macro2"}`, the columns present.
    pub fn to_json(&self) -> Value {
        let mut v = json!({});
        for (key, col) in [
            ("note", &self.note),
            ("instrument", &self.instrument),
            ("volume", &self.volume),
            ("macro", &self.macro_),
            ("macro2", &self.macro2),
        ] {
            if let Some(text) = col {
                v[key] = json!(text);
            }
        }
        v
    }

    /// Reads `to_json`'s shape, checking each text's syntax (an empty string
    /// is a column to clear).
    pub fn from_json(v: &Value) -> Res<TextCols> {
        let obj = v
            .as_object()
            .ok_or("'text' is {note, instrument, volume, macro, macro2}: the cell's raw text")?;
        let mut cols = TextCols::default();
        for (key, value) in obj {
            let text = match value {
                Value::Null => continue,
                Value::String(s) => s.clone(),
                _ => return Err(format!("text '{key}' must be a string")),
            };
            let blank = text.trim().is_empty();
            match key.as_str() {
                "note" => {
                    if !blank && parse_note(&text) == NativeNote::None {
                        return Err(format!("'{text}' is not a note text (C-4, C#4, F-3, ###)"));
                    }
                    cols.note = Some(text);
                }
                "instrument" => {
                    if !blank && !(text.len() <= 3 && text.bytes().all(|b| b.is_ascii_digit())) {
                        return Err(format!("'{text}' is not an instrument text (01 to 130)"));
                    }
                    cols.instrument = Some(text);
                }
                "volume" => {
                    if !blank
                        && !(text.len() <= 2
                            && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'.'))
                    {
                        return Err(format!(
                            "'{text}' is not a volume text (00 to FF, . for a digit)"
                        ));
                    }
                    cols.volume = Some(text);
                }
                "macro" | "macro2" => {
                    let b = text.as_bytes();
                    let ok = blank
                        || (b.len() == 3
                            && (b[0].is_ascii_alphanumeric() || b[0] == b'.')
                            && b[1..].iter().all(|c| c.is_ascii_hexdigit() || *c == b'.'));
                    if !ok {
                        return Err(format!(
                            "'{text}' is not an effect text (a letter or digit, then two hex digits: A40, M80, M.5)"
                        ));
                    }
                    if key == "macro" {
                        cols.macro_ = Some(text);
                    } else {
                        cols.macro2 = Some(text);
                    }
                }
                other => {
                    return Err(format!(
                        "'{other}' is not a text column (note, instrument, volume, macro, macro2)"
                    ))
                }
            }
        }
        Ok(cols)
    }
}

/// The columns of a clip's cell whose text is not what its numbers would
/// write, or `None` when the numbers say it all.
pub(crate) fn extra_text(e: &NativeEntry, n: &Numbers) -> Option<TextCols> {
    let actual = TextCols::of(e);
    if actual.same_as(&TextCols::canonical(n)) {
        None
    } else {
        Some(actual)
    }
}

/// A cell of a clip.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipCell {
    pub numbers: Numbers,
    /// The raw text, for a cell whose text is not what its numbers write.
    pub text: Option<TextCols>,
}

/// Cells copied out of a pattern, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub rows: usize,
    pub channels: usize,
    pub cells: Vec<ClipCell>,
}

impl Clip {
    /// Whether the clip is what it says: `rows * channels` cells (the fields
    /// are public, so a hand-built clip can be short or long).
    pub fn check(&self) -> Res<()> {
        match self.rows.checked_mul(self.channels) {
            Some(n) if n == self.cells.len() => Ok(()),
            _ => Err(format!(
                "the clip is {} rows of {} channels and holds {} cells",
                self.rows,
                self.channels,
                self.cells.len()
            )),
        }
    }

    /// `{"format": "cmod", "rows", "channels", "cells": [[[7 numbers (, {text})] per channel] per row]}`:
    /// a cell whose text is not what its numbers write has the raw text as an
    /// 8th element, `{"note", "instrument", "volume", "macro", "macro2"}`. A
    /// cell a hand-built clip lacks is empty.
    pub fn to_json(&self) -> Value {
        let rows: Vec<Value> = (0..self.rows)
            .map(|r| {
                Value::Array(
                    (0..self.channels)
                        .map(|c| match self.cells.get(r * self.channels + c) {
                            Some(cell) => {
                                let mut v = json!(cell.numbers);
                                if let Some(text) = &cell.text {
                                    v.as_array_mut().unwrap().push(text.to_json());
                                }
                                v
                            }
                            None => json!([0, 0, 0, 0, 0, 0, 0]),
                        })
                        .collect(),
                )
            })
            .collect();
        json!({"format": "cmod", "rows": self.rows, "channels": self.channels, "cells": rows})
    }

    /// Reads what [`Clip::to_json`] wrote (the `cells` array alone is enough);
    /// a cell is 5 or 7 numbers, and an 8th element (or a 6th, after 5) of raw text.
    pub fn from_json(v: &Value) -> Res<Clip> {
        let cells = v.get("cells").unwrap_or(v);
        let rows = cells
            .as_array()
            .ok_or("a clip is {\"cells\": [[[n,i,v,e,p,e2,p2],..],..]}")?;
        let channels = rows.first().and_then(Value::as_array).map_or(0, Vec::len);
        if rows.is_empty() || channels == 0 {
            return Err("the clip is empty".into());
        }
        let mut out = Vec::with_capacity(rows.len() * channels);
        for (r, row) in rows.iter().enumerate() {
            let row = row.as_array().ok_or("a clip row is a list of cells")?;
            if row.len() != channels {
                return Err(format!(
                    "clip row {r} has {} cells, the first has {channels}",
                    row.len()
                ));
            }
            for cell in row {
                out.push(cell_from_json(cell)?);
            }
        }
        Ok(Clip {
            rows: rows.len(),
            channels,
            cells: out,
        })
    }
}

/// Checks the seven numbers of a cell against what the grammar can hold.
pub fn check_numbers(n: &Numbers) -> Res<()> {
    let note = n[0];
    if note != 0 && note != NOTE_OFF && note != NOTE_MIDI0 && !(1..=NOTE_MAX).contains(&note) {
        return Err(format!(
            "note {note} is not 0 (none), 1-127 (MIDI), 128-131 (G#9 to B-9), 255 (key off) or 256 (MIDI 0)"
        ));
    }
    if n[1] > 130 {
        return Err(format!("instrument {} is 0 (none) or 1-130", n[1]));
    }
    if n[2] > VOLUME_SILENT {
        return Err(format!(
            "volume {} is 0 (none), 1-255 or 256 (the text 00, velocity 0)",
            n[2]
        ));
    }
    for (what, v) in [("effect", n[3]), ("effect2", n[5])] {
        if v > 35 {
            return Err(format!(
                "{what} {v} is a letter number 0-35 (0-9 then A-Z) or the letter"
            ));
        }
    }
    for (what, v) in [("param", n[4]), ("param2", n[6])] {
        if v > 255 {
            return Err(format!("{what} {v} is 0-255"));
        }
    }
    Ok(())
}

/// A cell from its array: 7 numbers, or 5 (the second effect column empty),
/// and optionally the raw text as the last element.
pub(crate) fn cell_from_json(v: &Value) -> Res<ClipCell> {
    let a = v
        .as_array()
        .ok_or("a cell is [note, instrument, volume, effect, param, effect2, param2]")?;
    let (nums, text) = match a.last() {
        Some(Value::Object(_)) => (
            &a[..a.len() - 1],
            Some(TextCols::from_json(a.last().unwrap())?),
        ),
        _ => (&a[..], None),
    };
    if nums.len() != 5 && nums.len() != 7 {
        return Err("a cell is [note, instrument, volume, effect, param, effect2, param2] (the last two may be left out)".into());
    }
    let mut n = [0u32; 7];
    for (i, x) in nums.iter().enumerate() {
        n[i] = match x {
            Value::Number(x) => x
                .as_u64()
                .and_then(|u| u32::try_from(u).ok())
                .ok_or("a cell holds whole numbers, not negative")?,
            Value::String(s) if i == 3 || i == 5 => letter_of_text(s)?,
            _ => return Err("a cell holds whole numbers".into()),
        };
    }
    check_numbers(&n)?;
    Ok(ClipCell { numbers: n, text })
}

/// An effect given as a letter (`"M"`, `"a"`, `"7"`).
pub(crate) fn letter_of_text(s: &str) -> Res<u32> {
    let mut chars = s.trim().chars();
    match (chars.next().and_then(letter_index), chars.next()) {
        (Some(i), None) => Ok(i),
        _ => Err(format!("'{s}' is not an effect letter (0-9, A-Z)")),
    }
}

/// A rectangle of cells in one pattern: rows `row0..=row1` of tracks
/// `channel0..=channel1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub pattern: usize,
    pub row0: usize,
    pub row1: usize,
    pub channel0: usize,
    pub channel1: usize,
}

impl Region {
    pub fn rows(&self) -> usize {
        self.row1 - self.row0 + 1
    }

    pub fn channels(&self) -> usize {
        self.channel1 - self.channel0 + 1
    }
}

/// Which columns a clear touches (`effect` clears its parameter too).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearMask {
    pub note: bool,
    pub instrument: bool,
    pub volume: bool,
    pub effect: bool,
    pub effect2: bool,
    /// The clip's notes that start in the rows.
    pub clip: bool,
    /// The lanes' points in the rows.
    pub lanes: bool,
}

impl ClearMask {
    /// The cells and the clip. (Lanes stay unless they are named.)
    pub const ALL: ClearMask = ClearMask {
        note: true,
        instrument: true,
        volume: true,
        effect: true,
        effect2: true,
        clip: true,
        lanes: false,
    };

    /// From a list of column names (`note`, `instrument`, `volume`, `effect`,
    /// `effect2`; `param` and `param2` alias their effect, `macro` and
    /// `macro2` too), `clip` and `lanes`.
    pub fn from_names(names: &[&str]) -> Res<ClearMask> {
        let mut m = ClearMask {
            note: false,
            instrument: false,
            volume: false,
            effect: false,
            effect2: false,
            clip: false,
            lanes: false,
        };
        for n in names {
            match *n {
                "note" => m.note = true,
                "instrument" => m.instrument = true,
                "volume" => m.volume = true,
                "effect" | "param" | "macro" => m.effect = true,
                "effect2" | "param2" | "macro2" => m.effect2 = true,
                "clip" => m.clip = true,
                "lanes" => m.lanes = true,
                other => {
                    return Err(format!(
                        "'{other}' is not a column (note, instrument, volume, effect, effect2, clip, lanes)"
                    ))
                }
            }
        }
        Ok(m)
    }
}

/// How a paste combines with what is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PasteMode {
    /// The pasted cells replace the cells under them.
    #[default]
    Overwrite,
    /// A pasted column fills only a column that is empty (note, instrument,
    /// volume, effect with its parameter, second effect); columns already
    /// there stay.
    Mix,
}

/// What a paste did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pasted {
    pub rows: usize,
    pub channels: usize,
    /// Part of the clip fell outside the pattern and was left out.
    pub clipped: bool,
    /// Notes put into clips, or made cells of, or read from cells into a clip.
    pub notes: usize,
    /// Notes whose start moved to a row.
    pub moved: usize,
    /// Notes and lanes that found no place.
    pub dropped: usize,
}

/// The fields of one cell an edit changes (`None` leaves a column alone).
/// Numbers as in the table at the top of this module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellUpdate {
    pub note: Option<u32>,
    pub instrument: Option<u32>,
    pub volume: Option<u32>,
    pub effect: Option<u32>,
    pub param: Option<u32>,
    pub effect2: Option<u32>,
    pub param2: Option<u32>,
    /// Raw text for columns, stored after a syntax check; an empty string
    /// clears the column. Beats the numbers for the columns it names.
    pub text: TextCols,
    /// Replace the whole cell: every column not named is cleared (what
    /// `cell: [..]` means) instead of kept.
    pub whole: bool,
}

impl CellUpdate {
    /// Every field of the cell `numbers`, to replace a cell outright.
    pub fn whole(numbers: Numbers) -> CellUpdate {
        CellUpdate {
            note: Some(numbers[0]),
            instrument: Some(numbers[1]),
            volume: Some(numbers[2]),
            effect: Some(numbers[3]),
            param: Some(numbers[4]),
            effect2: Some(numbers[5]),
            param2: Some(numbers[6]),
            text: TextCols::default(),
            whole: true,
        }
    }
}

// ---------------------------------------------------------------------------
// reads

impl NativeDoc {
    /// The cells of `count` rows from `row0` of a pattern, for drawing:
    /// `{"pattern", "row0", "count", "rows" (the pattern's length), "channels"
    /// (the song's), "cells": [[[7 numbers] per channel] per row]}`. Rows past
    /// the end are left out; tracks a short pattern lacks read as empty cells.
    /// With `flat`, `cells` is one array of `count * channels * 7` numbers.
    pub fn rows(&self, pattern: usize, row0: usize, count: usize, flat: bool) -> Res<Value> {
        let p = self.pattern_ref(pattern)?;
        let channels = self.tracks();
        let end = row0.saturating_add(count).min(p.rows as usize);
        let row0 = row0.min(end);
        let w = end - row0;
        let mut grid = vec![[0u32; 7]; w * channels];
        for (t, track) in p.tracks.iter().enumerate().take(channels) {
            let mut win: Vec<Option<&NativeEntry>> = vec![None; w];
            for e in &track.entries {
                if let Some(r) = e.row_index() {
                    let r = r as usize;
                    if r >= row0 && r < end {
                        win[r - row0] = Some(e); // the last entry of a row wins
                    }
                }
            }
            for (i, e) in win.iter().enumerate() {
                grid[i * channels + t] = numbers_of(*e);
            }
        }
        let cells = if flat {
            Value::Array(grid.iter().flatten().map(|&n| json!(n)).collect())
        } else {
            Value::Array(
                (0..w)
                    .map(|r| {
                        Value::Array(
                            (0..channels)
                                .map(|c| json!(grid[r * channels + c]))
                                .collect(),
                        )
                    })
                    .collect(),
            )
        };
        Ok(json!({
            "pattern": pattern,
            "row0": row0,
            "count": w,
            "rows": p.rows,
            "channels": channels,
            "cells": cells,
        }))
    }

    /// The seven numbers of one cell (`None` when the pattern, row or track
    /// does not exist).
    pub fn cell_numbers(&self, pattern: usize, row: usize, track: usize) -> Option<Numbers> {
        let p = self.song.patterns.get(pattern)?;
        if row >= p.rows as usize || track >= self.tracks() {
            return None;
        }
        Some(numbers_of(
            p.tracks.get(track).and_then(|t| t.entry_at(row as u32)),
        ))
    }

    /// The cells of a region, for a clipboard.
    pub fn copy_range(&self, region: Region) -> Res<Clip> {
        let region = self.region(
            region.pattern,
            (region.row0, region.row1),
            Some((region.channel0, region.channel1)),
        )?;
        let p = &self.song.patterns[region.pattern];
        let mut cells = Vec::with_capacity(region.rows() * region.channels());
        for row in region.row0..=region.row1 {
            for ch in region.channel0..=region.channel1 {
                let entry = p.tracks.get(ch).and_then(|t| t.entry_at(row as u32));
                let numbers = numbers_of(entry);
                let text = entry.and_then(|e| extra_text(e, &numbers));
                cells.push(ClipCell { numbers, text });
            }
        }
        Ok(Clip {
            rows: region.rows(),
            channels: region.channels(),
            cells,
        })
    }

    /// The song: `{"orders": [pattern numbers], "restart": 0, "rows": [the
    /// length of each order's pattern], "pattern_rows": [the length of every
    /// pattern], "ids": [pattern ids], "names": [pattern names]}`.
    pub fn order(&self) -> Value {
        let orders = self.orders();
        json!({
            "orders": orders,
            "restart": 0,
            "rows": orders.iter().map(|&o| self.song.patterns[o].rows).collect::<Vec<_>>(),
            "pattern_rows": self.song.patterns.iter().map(|p| p.rows).collect::<Vec<_>>(),
            "ids": self.song.patterns.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            "names": self.song.patterns.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        })
    }

    /// The order list as pattern numbers (a sequence id that names no pattern
    /// is skipped, as the player skips it).
    pub fn orders(&self) -> Vec<usize> {
        self.song
            .sequence
            .iter()
            .filter_map(|id| self.song.pattern_index(id))
            .collect()
    }

    /// The patterns: `{"patterns": [{"pattern", "id", "name", "rows", "tracks",
    /// "entries", "clips", "lanes", "rows_per_beat", "rows_per_bar", "own_meter",
    /// "rev"}]}`: the meter is the pattern's, its own or the song's; `rev` moves with
    /// every change of the pattern.
    pub fn patterns(&self) -> Value {
        json!({"patterns": self.song.patterns.iter().enumerate().map(|(i, p)| json!({
            "pattern": i,
            "id": p.id,
            "name": p.name,
            "rows": p.rows,
            "tracks": p.tracks.len(),
            "entries": p.tracks.iter().map(|t| t.entries.len()).sum::<usize>(),
            "clips": p.tracks.iter().filter(|t| t.clip.is_some()).count(),
            "lanes": p.tracks.iter().filter_map(|t| t.lanes.as_ref()).map(|l| l.list.len()).sum::<usize>(),
            "rows_per_beat": self.song.meter(i).rows_per_beat,
            "rows_per_bar": self.song.meter(i).rows_per_bar,
            "own_meter": p.meter.is_some(),
            "rev": self.pattern_revs[i],
        })).collect::<Vec<_>>()})
    }

    /// The tracks of a pattern: `{"pattern", "tracks": [{"track", "id", "name",
    /// "color", "kind" ("clip", "cells", "empty"), "instrument" (the clip's), "notes"
    /// (in the clip), "lanes"}]}`.
    pub fn track_info(&self, pattern: usize) -> Res<Value> {
        let p = self.pattern_ref(pattern)?;
        Ok(
            json!({"pattern": pattern, "tracks": p.tracks.iter().enumerate().map(|(i, t)| json!({
            "track": i,
            "id": t.id,
            "name": t.name,
            "color": t.color,
            "kind": if t.clip.is_some() {
                "clip"
            } else if self.track_is_empty(pattern, i) {
                "empty"
            } else {
                "cells"
            },
            "instrument": t.clip.as_ref().map(|c| c.instrument),
            "notes": t.clip.as_ref().map_or(0, |c| c.notes.len()),
            "lanes": t.lanes.as_ref().map_or(0, |l| l.list.len()),
        })).collect::<Vec<_>>()}),
        )
    }

    /// The interpolation ranges (the DAW's per-track macro ramps) of a pattern,
    /// or of one track: `{"interpolations": [{"pattern", "channel", "index",
    /// "row0", "row1", "macro", "start", "end", "curve"}]}`. `index` is the
    /// range's place in its track's list; a field a hand-made file gave an
    /// unusable value reads `null`.
    pub fn interpolations(&self, pattern: usize, track: Option<usize>) -> Res<Value> {
        let p = self.pattern_ref(pattern)?;
        if let Some(t) = track {
            if t >= p.tracks.len() {
                return Err(format!(
                    "track {t} does not exist (pattern {pattern} has {}; tracks count from 0)",
                    p.tracks.len()
                ));
            }
        }
        let mut out = Vec::new();
        for (t, tr) in p.tracks.iter().enumerate() {
            if track.is_some_and(|only| only != t) {
                continue;
            }
            for (i, r) in tr.interpolations.iter().flatten().enumerate() {
                out.push(json!({
                    "pattern": pattern,
                    "channel": t,
                    "index": i,
                    "row0": r.start_row_index(),
                    "row1": r.end_row_index(),
                    "macro": r.macro_slot(),
                    "start": r.start_f64(),
                    "end": r.end_f64(),
                    "curve": match r.kind() {
                        crate::native::InterpKind::Linear => "linear",
                        crate::native::InterpKind::Exponential => "exponential",
                    },
                }));
            }
        }
        Ok(json!({"interpolations": out}))
    }
}

/// A column's text that holds nothing the player reads as an effect (`0..`,
/// `00.`, `000`, `...`, blank).
pub(crate) fn blank_effect_text(text: &str) -> bool {
    text.trim().chars().all(|c| c == '.' || c == '0')
}

/// Why an effect column's text plays nothing, if it does not and is not
/// meant to be empty.
pub(crate) fn effect_problem(text: &str) -> Option<String> {
    if blank_effect_text(text) || parse_effect(text).is_some() {
        return None;
    }
    Some(format!("effect '{text}' is not an effect the DAW plays"))
}
