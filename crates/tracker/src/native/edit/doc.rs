//! The edits of a song: cells, ranges, rows, the clipboard, patterns, tracks,
//! the order list, interpolation ranges and the header.
//!
//! Every edit goes through `put_cell` and friends, which record what they
//! overwrite as entry-level changes (`history.rs`): a cell is the entry (or
//! the duplicate entries, the last of which wins) at its row of its track,
//! and an edit that rewrites a row leaves one entry there, at the place the
//! winning entry held in the file.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{json, Value};

use super::convert::pitch_name;
use super::fields::{counted, NoteSet};
use super::history::{Change, HeaderState, SequenceState};
use super::notes::{by_pitch, overlaps, without_overlaps, NotesEdit};
use super::view::{
    check_numbers, effect_text, effect_view, extra_text, instrument_text, note_text, numbers_of,
    volume_text, CellUpdate, ClearMask, Clip, ClipCell, Numbers, PasteMode, Pasted, Region,
    TextCols, NOTE_MIDI0,
};
use super::{
    check_speed, check_tempo, fresh_pattern_id, tempo_number, Changes, NativeDoc, MAX_ORDERS,
    MAX_PATTERNS,
};
use crate::edit::json::Res;
use crate::native::clip::{note_order, Lanes, Note, MAX_SONG_POINTS, TICKS_PER_ROW};
use crate::native::{
    js_number, parse_effect, InterpKind, Interpolation, NativeEntry, NativePattern, NativeTrack,
    Number, ParsedEffect, MAX_PATTERN_ROWS, MAX_TRACKS,
};

/// The entry holds something a player reads: a text column that is not blank,
/// or raw effect bytes (`effectCommand`, from a file another tool converted)
/// that say an effect.
pub(super) fn has_content(e: &NativeEntry) -> bool {
    [&e.note, &e.instrument, &e.volume, &e.macro_, &e.macro2]
        .iter()
        .any(|c| c.as_deref().is_some_and(|s| !s.trim().is_empty()))
        || (e.extras.contains_key("effectCommand") && e.cell().columns[0].is_some())
}

/// `Number(value)` of a JSON value the way JavaScript reads a row.
fn js_of(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => *b as u8 as f64,
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js_number(s).unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// A range's start or end row as JavaScript compares it (`NaN` when the file
/// has none or junk).
fn js_row(r: &Interpolation, start: bool) -> f64 {
    let (typed, key) = if start {
        (&r.start_row, "startRow")
    } else {
        (&r.end_row, "endRow")
    };
    match typed {
        Some(n) => n.as_f64().unwrap_or(f64::NAN),
        None => r.extras.get(key).map_or(f64::NAN, js_of),
    }
}

fn row_number(f: f64) -> Value {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.0e15 {
        json!(f as i64)
    } else {
        json!(f)
    }
}

fn curve_name(kind: InterpKind) -> &'static str {
    match kind {
        InterpKind::Linear => "linear",
        InterpKind::Exponential => "exponential",
    }
}

const NO_RAMP: &str =
    "a ramp needs a macro cell above and below on this track, with the same letter";

/// A macro cell of a track as a ramp's end sees it.
#[derive(Clone, Copy)]
struct MacroCell {
    row: u32,
    index: u8,
    value: f64,
}

fn macro_of(e: &NativeEntry) -> Option<MacroCell> {
    let row = e.row_index()?;
    match parse_effect(e.macro_.as_deref()?)? {
        ParsedEffect::Macro { index, value } => Some(MacroCell { row, index, value }),
        _ => None,
    }
}

/// The nearest macro cell above (`-1`) or below (`1`) `row` on a track: the
/// DAW's `findNearestMacroEntry` (entries sorted by row, the first match from
/// the row outwards; entries whose row is not a whole number are ignored).
fn nearest_macro(track: &NativeTrack, row: u32, direction: i32) -> Option<MacroCell> {
    let mut sorted: Vec<&NativeEntry> = track
        .entries
        .iter()
        .filter(|e| e.row_index().is_some())
        .collect();
    sorted.sort_by_key(|e| e.row_index());
    let mut found = |e: &&NativeEntry| {
        let r = e.row_index().unwrap_or(0);
        if (direction < 0 && r >= row) || (direction > 0 && r <= row) {
            return None;
        }
        macro_of(e)
    };
    if direction < 0 {
        sorted.iter().rev().find_map(&mut found)
    } else {
        sorted.iter().find_map(&mut found)
    }
}

/// A range's list after a rows shift of its track (insert or delete `count`
/// rows at `row` of a pattern of `total` rows): `Some(list)` when it changed.
fn shifted_ranges(
    list: &[Interpolation],
    row: u32,
    count: u32,
    total: u32,
    insert: bool,
) -> Option<Vec<Interpolation>> {
    let mut out = Vec::with_capacity(list.len());
    let mut changed = false;
    for r in list {
        let (Some(s), Some(e)) = (r.start_row_index(), r.end_row_index()) else {
            out.push(r.clone());
            continue;
        };
        // A row in a file can be anything up to u32::MAX: the sums saturate (a row that is
        // past the end of the pattern after the shift is dropped or cut below either way).
        let (s2, e2) = if insert {
            (
                if s >= row { s.saturating_add(count) } else { s },
                if e >= row { e.saturating_add(count) } else { e },
            )
        } else {
            let after = row.saturating_add(count);
            let map = |p: u32| {
                if p >= after {
                    p - count
                } else if p >= row {
                    row
                } else {
                    p
                }
            };
            (map(s), map(e))
        };
        if s2 >= total {
            changed = true;
            continue;
        }
        let e2 = e2.min(total - 1);
        if (s2, e2) == (s, e) {
            out.push(r.clone());
            continue;
        }
        changed = true;
        if s2 >= e2 {
            continue; // nothing left of it
        }
        let mut moved = r.clone();
        moved.start_row = Some(Number::from(s2));
        moved.end_row = Some(Number::from(e2));
        out.push(moved);
    }
    changed.then_some(out)
}

/// What a shorter pattern loses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WouldCut {
    pub cells: usize,
    /// Notes of clips that start past the new end.
    pub notes: usize,
    /// Points of lanes.
    pub points: usize,
    /// The tracks that lose something.
    pub tracks: usize,
}

/// A clip's notes with overlapping ones of a pitch parted, the later one winning.
pub(super) fn parted(notes: Vec<Note>) -> Vec<Note> {
    if !overlaps(&notes) {
        return notes;
    }
    let mut notes = without_overlaps(by_pitch(notes), |_, _| {});
    notes.sort_unstable_by(note_order);
    notes
}

impl NativeDoc {
    // ----- regions --------------------------------------------------------------

    /// A region, checked against its pattern and the song's tracks. `channels`
    /// defaults to every track.
    pub fn region(
        &self,
        pattern: usize,
        rows: (usize, usize),
        channels: Option<(usize, usize)>,
    ) -> Res<Region> {
        let p = self.pattern_ref(pattern)?;
        let tracks = self.tracks();
        let (row0, row1) = (rows.0.min(rows.1), rows.0.max(rows.1));
        let (channel0, channel1) = channels.unwrap_or((0, tracks - 1));
        let (channel0, channel1) = (channel0.min(channel1), channel0.max(channel1));
        if row1 >= p.rows as usize {
            return Err(format!(
                "row {row1} is past the end of pattern {pattern} ({} rows)",
                p.rows
            ));
        }
        if channel1 >= tracks {
            return Err(format!(
                "track {channel1} does not exist (the song has {tracks}; tracks count from 0)"
            ));
        }
        Ok(Region {
            pattern,
            row0,
            row1,
            channel0,
            channel1,
        })
    }

    /// The tracks of a pattern are padded to hold track `track` (a pattern
    /// with fewer tracks than the song's most: a write pads it).
    pub(super) fn ensure_track(&mut self, pattern: usize, track: usize) {
        let have = self.song.patterns[pattern].tracks.len();
        if track < have {
            return;
        }
        let mut grown = (*self.song.patterns[pattern]).clone();
        for i in have..=track {
            grown.tracks.push(NativeTrack::new(i));
        }
        self.change(Change::Pattern {
            index: pattern,
            pattern: Arc::new(grown),
        });
    }

    /// Makes the cell at `row` of `track` hold `new` (`None`: empty). A cell
    /// that already says so is left alone; otherwise it ends up as ONE entry,
    /// at the place the winning (last) entry held, or, for a cell that had
    /// none, in row order.
    pub(super) fn put_cell(
        &mut self,
        pattern: usize,
        track: usize,
        row: u32,
        new: Option<NativeEntry>,
    ) {
        // A pattern with fewer tracks than the song's most reads as empty there: an
        // empty cell written to a track it lacks is nothing to write, so nothing is padded.
        if new.is_none() && track >= self.song.patterns[pattern].tracks.len() {
            return;
        }
        self.ensure_track(pattern, track);
        let positions: Vec<usize> = self.song.patterns[pattern].tracks[track]
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.row_index() == Some(row))
            .map(|(i, _)| i)
            .collect();
        match (positions.split_last(), new) {
            (Some((&last, earlier)), Some(e)) => {
                if self.song.patterns[pattern].tracks[track].entries[last] == e {
                    return;
                }
                for &pos in earlier.iter().rev() {
                    self.change(Change::EntryRemove {
                        pattern,
                        track,
                        pos,
                        row: None,
                        inst: None,
                    });
                }
                self.change(Change::EntrySet {
                    pattern,
                    track,
                    pos: last - earlier.len(),
                    entry: Box::new(e),
                    other_row: None,
                    other_inst: None,
                });
            }
            (Some(_), None) => {
                for &pos in positions.iter().rev() {
                    self.change(Change::EntryRemove {
                        pattern,
                        track,
                        pos,
                        row: None,
                        inst: None,
                    });
                }
            }
            (None, Some(e)) => {
                let entries = &self.song.patterns[pattern].tracks[track].entries;
                let pos = entries
                    .iter()
                    .position(|x| x.row_index().is_some_and(|r| r > row))
                    .unwrap_or(entries.len());
                self.change(Change::EntryInsert {
                    pattern,
                    track,
                    pos,
                    entry: Box::new(e),
                });
            }
            (None, None) => {}
        }
    }

    /// The entry that plays at a cell.
    pub(super) fn entry_ref(&self, pattern: usize, track: usize, row: u32) -> Option<&NativeEntry> {
        self.song
            .patterns
            .get(pattern)?
            .tracks
            .get(track)?
            .entry_at(row)
    }

    // ----- cells ------------------------------------------------------------------

    /// The entry a cell becomes when `u` is applied to `base`: named columns
    /// are rewritten as canonical text (or as the raw text of `u.text`), the
    /// rest keep theirs. `None`: the cell is empty.
    pub(super) fn updated_entry(
        &self,
        base: Option<&NativeEntry>,
        row: u32,
        u: &CellUpdate,
    ) -> Res<Option<NativeEntry>> {
        let mut e = base.cloned().unwrap_or_else(|| NativeEntry::new(row));
        let mut col1 = u.whole;
        if u.whole {
            e.note = None;
            e.instrument = None;
            e.volume = None;
            e.macro_ = None;
            e.macro2 = None;
        }
        // The numbers are checked as a cell: the columns a field leaves out are
        // zero, which is always valid.
        check_numbers(&[
            u.note.unwrap_or(0),
            u.instrument.unwrap_or(0),
            u.volume.unwrap_or(0),
            u.effect.unwrap_or(0),
            u.param.unwrap_or(0),
            u.effect2.unwrap_or(0),
            u.param2.unwrap_or(0),
        ])?;
        if let Some(n) = u.note {
            e.note = note_text(n);
        }
        if let Some(n) = u.instrument {
            e.instrument = instrument_text(n);
        }
        if let Some(v) = u.volume {
            e.volume = volume_text(v);
        }
        for (column, effect, param) in [(1, u.effect, u.param), (2, u.effect2, u.param2)] {
            if effect.is_none() && param.is_none() {
                continue;
            }
            let held = if column == 1 { &e.macro_ } else { &e.macro2 };
            let (now_effect, now_param) = effect_view(held.as_deref());
            // An effect without a parameter clears the old one's.
            let (eff, par) = match (effect, param) {
                (Some(eff), None) => (eff, 0),
                (None, Some(par)) => (now_effect, par),
                (Some(eff), Some(par)) => (eff, par),
                (None, None) => (now_effect, now_param),
            };
            let text = effect_text(eff, par);
            if column == 1 {
                e.macro_ = text;
                col1 = true;
            } else {
                e.macro2 = text;
            }
        }
        for (target, raw) in [
            (&mut e.note, &u.text.note),
            (&mut e.instrument, &u.text.instrument),
            (&mut e.volume, &u.text.volume),
            (&mut e.macro_, &u.text.macro_),
            (&mut e.macro2, &u.text.macro2),
        ] {
            if let Some(text) = raw {
                *target = (!text.trim().is_empty()).then(|| text.clone());
            }
        }
        col1 |= u.text.macro_.is_some();
        if col1 {
            // A raw effect byte the entry carries beside its text would beat it.
            e.extras.remove("effectCommand");
            e.extras.remove("effectParam");
        }
        Ok(has_content(&e).then_some(e))
    }

    /// Changes columns of one cell. Returns the cell's numbers as stored.
    pub fn set_cell(
        &mut self,
        pattern: usize,
        row: usize,
        channel: usize,
        update: &CellUpdate,
    ) -> Res<(Numbers, Changes)> {
        let r = self.region(pattern, (row, row), Some((channel, channel)))?;
        let new = self.updated_entry(
            self.entry_ref(pattern, channel, row as u32),
            row as u32,
            update,
        )?;
        let ((), changes) = self.edit(|d| {
            d.put_cell(r.pattern, channel, row as u32, new);
            Ok(())
        })?;
        let numbers = self.cell_numbers(pattern, row, channel).unwrap_or([0; 7]);
        Ok((numbers, changes))
    }

    /// Clears the columns of `mask` in a region: of the cells, and the notes of clips that
    /// start in its rows and the points of lanes in them.
    pub fn clear_range(&mut self, region: Region, mask: ClearMask) -> Res<Changes> {
        let region = self.region(
            region.pattern,
            (region.row0, region.row1),
            Some((region.channel0, region.channel1)),
        )?;
        let ((), changes) = self.edit(|d| {
            for ch in region.channel0..=region.channel1 {
                for row in region.row0..=region.row1 {
                    let Some(base) = d.entry_ref(region.pattern, ch, row as u32) else {
                        continue;
                    };
                    let mut e = base.clone();
                    if mask.note {
                        e.note = None;
                    }
                    if mask.instrument {
                        e.instrument = None;
                    }
                    if mask.volume {
                        e.volume = None;
                    }
                    if mask.effect {
                        e.macro_ = None;
                        e.extras.remove("effectCommand");
                        e.extras.remove("effectParam");
                    }
                    if mask.effect2 {
                        e.macro2 = None;
                    }
                    d.put_cell(region.pattern, ch, row as u32, has_content(&e).then_some(e));
                }
                let rows = (region.row0 as u32, region.row1 as u32 + 1);
                if mask.clip {
                    d.clear_notes(region.pattern, ch, rows);
                }
                if mask.lanes {
                    d.clear_points(region.pattern, ch, rows);
                }
            }
            Ok(())
        })?;
        Ok(changes)
    }

    /// Takes the notes that start in rows `rows.0` up to `rows.1` out of a track's clip.
    pub(super) fn clear_notes(&mut self, pattern: usize, channel: usize, rows: (u32, u32)) {
        let ticks = rows.0 * TICKS_PER_ROW..rows.1 * TICKS_PER_ROW;
        let Some(clip) = self.clip_ref(pattern, channel) else {
            return;
        };
        if clip.notes.iter().any(|n| ticks.contains(&(n.tick as u32))) {
            let mut clip = (**clip).clone();
            clip.notes.retain(|n| !ticks.contains(&(n.tick as u32)));
            self.put_clip(pattern, channel, Some(clip));
        }
    }

    /// Takes the points in those rows out of a track's lanes; a lane without points goes.
    fn clear_points(&mut self, pattern: usize, channel: usize, rows: (u32, u32)) {
        let ticks = rows.0 * TICKS_PER_ROW..rows.1 * TICKS_PER_ROW;
        let all = rows.0 == 0 && rows.1 >= self.song.patterns[pattern].rows;
        let track = self.song.patterns[pattern].tracks.get(channel);
        // The whole track: what could not be read goes too.
        let unread = track.is_some_and(|t| {
            t.kept_lanes().is_some() || t.lanes.as_ref().is_some_and(|l| !l.kept.is_empty())
        });
        let hit = |l: &Lanes| {
            l.list
                .iter()
                .flat_map(|l| &l.points)
                .any(|p| ticks.contains(&(p.tick as u32)))
        };
        let held = self.lanes_ref(pattern, channel);
        if !(all && unread || held.is_some_and(|l| hit(l))) {
            return;
        }
        let mut lanes = held.map(|l| (**l).clone()).unwrap_or_default();
        for i in (0..lanes.list.len()).rev() {
            let had = !lanes.list[i].points.is_empty();
            lanes.list[i]
                .points
                .retain(|p| !ticks.contains(&(p.tick as u32)));
            if had && lanes.list[i].points.is_empty() {
                lanes.take(i);
            }
        }
        if all {
            lanes.kept.clear();
        }
        self.put_lanes(pattern, channel, lanes);
    }

    /// Inserts `count` empty rows at `row`, pushing the rows below down in the
    /// tracks given (all by default); rows pushed past the end of the pattern
    /// are lost. The tracks' interpolation ranges, the notes of their clips and the points of
    /// their lanes follow their rows.
    pub fn insert_row(
        &mut self,
        pattern: usize,
        row: usize,
        channels: Option<(usize, usize)>,
        count: usize,
    ) -> Res<Changes> {
        self.shift_rows(pattern, row, channels, count, true)
            .map(|(_, changes)| changes)
    }

    /// Deletes `count` rows at `row`, pulling the rows below up in the tracks
    /// given (all by default); the rows at the end become empty. Ranges follow.
    pub fn delete_row(
        &mut self,
        pattern: usize,
        row: usize,
        channels: Option<(usize, usize)>,
        count: usize,
    ) -> Res<Changes> {
        self.shift_rows(pattern, row, channels, count, false)
            .map(|(_, changes)| changes)
    }

    /// Moves the notes and points of a track that are at or past `row` by `count` rows, later
    /// (`insert`) or earlier: those of deleted rows, or moved past the pattern's end, go.
    /// Returns how many.
    fn shift_ticks(
        &mut self,
        pattern: usize,
        channel: usize,
        (row, count): (u32, u32),
        insert: bool,
    ) -> (usize, usize) {
        let from = row * TICKS_PER_ROW;
        let by = count * TICKS_PER_ROW;
        let end = self.song.patterns[pattern].rows * TICKS_PER_ROW;
        // Where a tick goes; `None`: away. (What lies past the end stays there.)
        let moved = |tick: u16| -> Option<u16> {
            let t = tick as u32;
            if t < from || t >= end {
                Some(tick)
            } else if insert {
                (t + by < end).then_some((t + by) as u16)
            } else {
                (t >= from + by).then(|| (t - by) as u16)
            }
        };
        let mut lost = (0, 0);
        if let Some(clip) = self.clip_ref(pattern, channel).cloned() {
            if clip.notes.iter().any(|n| moved(n.tick) != Some(n.tick)) {
                let mut next = (*clip).clone();
                next.notes.retain_mut(|n| match moved(n.tick) {
                    Some(tick) => {
                        n.tick = tick;
                        true
                    }
                    None => false,
                });
                lost.0 = clip.notes.len() - next.notes.len();
                // Rows taken out from under a long note can bring the next one of its pitch
                // into it.
                next.notes = parted(next.notes);
                self.put_clip(pattern, channel, Some(next));
            }
        }
        if let Some(lanes) = self.lanes_ref(pattern, channel).cloned() {
            let all = || lanes.list.iter().flat_map(|l| &l.points);
            if all().any(|p| moved(p.tick) != Some(p.tick)) {
                let mut next = (*lanes).clone();
                for i in (0..next.list.len()).rev() {
                    let had = !next.list[i].points.is_empty();
                    next.list[i].points.retain_mut(|p| match moved(p.tick) {
                        Some(tick) => {
                            p.tick = tick;
                            true
                        }
                        None => false,
                    });
                    if had && next.list[i].points.is_empty() {
                        next.take(i);
                    }
                }
                lost.1 = lanes.points() - next.points();
                self.put_lanes(pattern, channel, next);
            }
        }
        lost
    }

    /// [`insert_row`](Self::insert_row) or [`delete_row`](Self::delete_row) with the numbers
    /// of clip notes and lane points that were lost.
    pub fn shift_rows(
        &mut self,
        pattern: usize,
        row: usize,
        channels: Option<(usize, usize)>,
        count: usize,
        insert: bool,
    ) -> Res<((usize, usize), Changes)> {
        let total = self.pattern_ref(pattern)?.rows as usize;
        if count == 0 {
            return Err("count must be at least 1".into());
        }
        let r = self.region(pattern, (row, total - 1), channels)?;
        let k = count.min(total) as u32;
        let (row, total) = (row as u32, total as u32);
        self.edit(|d| {
            let mut lost = (0, 0);
            for ch in r.channel0..=r.channel1 {
                let gone = d.shift_ticks(pattern, ch, (row, k), insert);
                lost = (lost.0 + gone.0, lost.1 + gone.1);
                let Some(track) = d.song.patterns[pattern].tracks.get(ch) else {
                    continue;
                };
                let mut sets = Vec::new();
                let mut removals = Vec::new();
                for (pos, e) in track.entries.iter().enumerate() {
                    let Some(er) = e.row_index().filter(|&er| er >= row && er < total) else {
                        continue;
                    };
                    let moved = if insert {
                        er.checked_add(k).filter(|&nr| nr < total)
                    } else if er < row.saturating_add(k) {
                        None
                    } else {
                        Some(er - k)
                    };
                    match moved {
                        Some(nr) => {
                            let mut shifted = e.clone();
                            shifted.row = Some(Number::from(nr));
                            sets.push((pos, shifted));
                        }
                        None => removals.push(pos),
                    }
                }
                let ranges = track
                    .interpolations
                    .as_deref()
                    .and_then(|l| shifted_ranges(l, row, k, total, insert));
                for (pos, entry) in sets {
                    d.change(Change::EntrySet {
                        pattern,
                        track: ch,
                        pos,
                        entry: Box::new(entry),
                        other_row: None,
                        other_inst: None,
                    });
                }
                for pos in removals.into_iter().rev() {
                    d.change(Change::EntryRemove {
                        pattern,
                        track: ch,
                        pos,
                        row: None,
                        inst: None,
                    });
                }
                if let Some(list) = ranges {
                    d.change(Change::Interps {
                        pattern,
                        track: ch,
                        list: Some(list),
                    });
                }
            }
            Ok(lost)
        })
    }

    /// Moves the notes of a region by `semitones` (1-127 and MIDI 0; notes
    /// past 127 and text that is no note stay). A note that would leave
    /// 0-127 refuses the whole edit, or is held at the edge when `clamp` is
    /// set. `instrument` restricts it to cells that play that instrument, and
    /// to clips of it. The notes of clips that start in the rows move too (they
    /// win over notes that stay). Returns the number of cells and notes changed.
    pub fn transpose(
        &mut self,
        region: Region,
        semitones: i32,
        clamp: bool,
        instrument: Option<u32>,
    ) -> Res<(usize, Changes)> {
        let region = self.region(
            region.pattern,
            (region.row0, region.row1),
            Some((region.channel0, region.channel1)),
        )?;
        let mut plan = Vec::new();
        for ch in region.channel0..=region.channel1 {
            for row in region.row0..=region.row1 {
                let Some(e) = self.entry_ref(region.pattern, ch, row as u32) else {
                    continue;
                };
                let n = numbers_of(Some(e));
                let midi = match n[0] {
                    NOTE_MIDI0 => 0,
                    m @ 1..=127 => m as i32,
                    _ => continue,
                };
                if instrument.is_some_and(|i| i != n[1]) {
                    continue;
                }
                let moved = midi.saturating_add(semitones);
                let moved = if (0..=127).contains(&moved) {
                    moved
                } else if clamp {
                    moved.clamp(0, 127)
                } else {
                    return Err(format!(
                        "{} moved by {semitones} leaves the range ({} to {}) at pattern {}, row {row}, track {ch}",
                        note_text(if midi == 0 { NOTE_MIDI0 } else { midi as u32 }).unwrap_or_default(),
                        note_text(NOTE_MIDI0).unwrap_or_default(),
                        note_text(127).unwrap_or_default(),
                        region.pattern,
                    ));
                };
                if moved == midi {
                    continue;
                }
                let mut e = e.clone();
                e.note = note_text(if moved == 0 { NOTE_MIDI0 } else { moved as u32 });
                plan.push((ch, row, e));
            }
        }
        let ticks = region.row0 as u32 * TICKS_PER_ROW..(region.row1 as u32 + 1) * TICKS_PER_ROW;
        let mut clips = Vec::new();
        for ch in region.channel0..=region.channel1 {
            let Some(clip) = self.clip_ref(region.pattern, ch) else {
                continue;
            };
            if instrument.is_some_and(|i| i != clip.instrument as u32) {
                continue;
            }
            let mut edit = NotesEdit::default();
            for n in clip
                .notes
                .iter()
                .filter(|n| ticks.contains(&(n.tick as u32)))
            {
                let moved = (n.pitch as i32).saturating_add(semitones);
                if !(0..=127).contains(&moved) && !clamp {
                    return Err(format!(
                        "{} moved by {semitones} leaves the range ({} to {}) at pattern {}, tick {}, track {ch}",
                        pitch_name(n.pitch),
                        pitch_name(0),
                        pitch_name(127),
                        region.pattern,
                        n.tick,
                    ));
                }
                let moved = moved.clamp(0, 127) as u8;
                if moved != n.pitch {
                    edit.set.push(NoteSet {
                        id: n.id,
                        pitch: Some(moved),
                        ..NoteSet::default()
                    });
                }
            }
            if !edit.set.is_empty() {
                clips.push((ch, edit));
            }
        }
        let count = plan.len() + clips.iter().map(|(_, e)| e.set.len()).sum::<usize>();
        let ((), changes) = self.edit(|d| {
            for (ch, row, e) in plan {
                d.put_cell(region.pattern, ch, row as u32, Some(e));
            }
            for (ch, edit) in clips {
                d.edit_notes(region.pattern, ch, &edit)?;
            }
            Ok(())
        })?;
        Ok((count, changes))
    }

    /// Writes a clip with its top-left cell at (`row`, `channel`). The part
    /// that falls outside the pattern or the song's tracks is left out
    /// (`clipped`). Every pasted cell is checked first: one that does not fit
    /// refuses the whole paste. A clip cell's raw text beats its numbers.
    pub fn paste(
        &mut self,
        pattern: usize,
        row: usize,
        channel: usize,
        clip: &Clip,
        mode: PasteMode,
    ) -> Res<(Pasted, Changes)> {
        clip.check()?;
        let p = self.pattern_ref(pattern)?;
        let tracks = self.tracks();
        if row >= p.rows as usize || channel >= tracks {
            return Err(format!(
                "row {row}, track {channel} is outside pattern {pattern}"
            ));
        }
        let rows = clip.rows.min(p.rows as usize - row);
        let channels = clip.channels.min(tracks - channel);
        let mut plan = Vec::with_capacity(rows * channels);
        for rr in 0..rows {
            for cc in 0..channels {
                let src = &clip.cells[rr * clip.channels + cc];
                check_numbers(&src.numbers)
                    .map_err(|e| format!("pasted cell (row {rr}, track {cc}) does not fit: {e}"))?;
                let (r, t) = (row + rr, channel + cc);
                let dst = self.entry_ref(pattern, t, r as u32);
                let text = src
                    .text
                    .clone()
                    .unwrap_or_else(|| TextCols::canonical(&src.numbers));
                let new = match mode {
                    PasteMode::Overwrite => {
                        let mut e = dst.cloned().unwrap_or_else(|| NativeEntry::new(r as u32));
                        e.note = text.note;
                        e.instrument = text.instrument;
                        e.volume = text.volume;
                        e.macro_ = text.macro_;
                        e.macro2 = text.macro2;
                        e.extras.remove("effectCommand");
                        e.extras.remove("effectParam");
                        has_content(&e).then_some(e)
                    }
                    PasteMode::Mix => {
                        let mut e = dst.cloned().unwrap_or_else(|| NativeEntry::new(r as u32));
                        let empty =
                            |c: &Option<String>| c.as_deref().is_none_or(|s| s.trim().is_empty());
                        let mut col1 = false;
                        if empty(&e.note) {
                            e.note = text.note;
                        }
                        if empty(&e.instrument) {
                            e.instrument = text.instrument;
                        }
                        if empty(&e.volume) {
                            e.volume = text.volume;
                        }
                        if empty(&e.macro_) && text.macro_.is_some() {
                            e.macro_ = text.macro_;
                            col1 = true;
                        }
                        if empty(&e.macro2) {
                            e.macro2 = text.macro2;
                        }
                        if col1 {
                            e.extras.remove("effectCommand");
                            e.extras.remove("effectParam");
                        }
                        has_content(&e).then_some(e)
                    }
                };
                plan.push((r, t, new));
            }
        }
        let ((), changes) = self.edit(|d| {
            for (r, t, new) in plan {
                d.put_cell(pattern, t, r as u32, new);
            }
            Ok(())
        })?;
        Ok((
            Pasted {
                rows,
                channels,
                clipped: rows < clip.rows || channels < clip.channels,
                notes: 0,
                moved: 0,
                dropped: 0,
            },
            changes,
        ))
    }

    /// A clip of a region of cells given as numbers (what a script pastes).
    pub fn clip_of(rows: usize, channels: usize, cells: Vec<Numbers>) -> Clip {
        Clip {
            rows,
            channels,
            cells: cells
                .into_iter()
                .map(|numbers| ClipCell {
                    numbers,
                    text: None,
                })
                .collect(),
        }
    }

    /// The text columns of the cell at a position, `None` for an empty cell
    /// (for tests and tools that want exactly what is stored).
    pub fn cell_text(&self, pattern: usize, row: usize, track: usize) -> Option<TextCols> {
        let e = self.entry_ref(pattern, track, row as u32)?;
        Some(TextCols::of(e))
    }

    /// Whether the text of a cell is what its numbers would write (a clip
    /// would carry no raw text for it).
    pub fn cell_is_canonical(&self, pattern: usize, row: usize, track: usize) -> bool {
        match self.entry_ref(pattern, track, row as u32) {
            Some(e) => extra_text(e, &numbers_of(Some(e))).is_none(),
            None => true,
        }
    }

    // ----- the pattern list --------------------------------------------------------

    /// What a pattern of `rows` rows would lose.
    pub fn would_cut(&self, pattern: usize, rows: usize) -> Res<WouldCut> {
        let p = self.pattern_ref(pattern)?;
        if !(1..=MAX_PATTERN_ROWS as usize).contains(&rows) {
            return Err(format!(
                "a pattern has 1-{MAX_PATTERN_ROWS} rows, not {rows}"
            ));
        }
        let mut cut = WouldCut::default();
        for t in &p.tracks {
            let past: HashSet<u32> = t
                .entries
                .iter()
                .filter(|e| has_content(e))
                .filter_map(NativeEntry::row_index)
                .filter(|r| (rows as u32..p.rows).contains(r))
                .collect();
            let ticks = rows as u32 * TICKS_PER_ROW..p.rows * TICKS_PER_ROW;
            let starts = |tick: u16| ticks.contains(&(tick as u32));
            let notes = t.clip.iter().flat_map(|c| &c.notes);
            let notes = notes.filter(|n| starts(n.tick)).count();
            let points = t.lanes.iter().flat_map(|l| &l.list).flat_map(|l| &l.points);
            let points = points.filter(|p| starts(p.tick)).count();
            cut.cells += past.len();
            cut.notes += notes;
            cut.points += points;
            cut.tracks += usize::from(past.len() + notes + points > 0);
        }
        Ok(cut)
    }

    /// Gives a pattern `rows` rows. Shortening drops the rows past the new end
    /// (and cuts or drops the ranges there) with the notes of clips that start in
    /// them and the points of lanes: refused when they hold any
    /// unless `force`.
    pub fn set_pattern_rows(&mut self, pattern: usize, rows: usize, force: bool) -> Res<Changes> {
        let p = self.pattern_ref(pattern)?;
        if !(1..=MAX_PATTERN_ROWS as usize).contains(&rows) {
            return Err(format!(
                "a pattern has 1-{MAX_PATTERN_ROWS} rows, not {rows}"
            ));
        }
        let old = p.rows as usize;
        if rows == old {
            // Nothing to change, but the edit still runs: what the last change was is now
            // "nothing" (a host that reads `live_edits()` after an edit must not see the
            // edit before this one).
            return self.edit(|_| Ok(())).map(|((), changes)| changes);
        }
        let new_rows = rows as u32;
        if rows < old && !force {
            for (t, track) in p.tracks.iter().enumerate() {
                if let Some(e) = track
                    .entries
                    .iter()
                    .find(|e| e.row_index().is_some_and(|r| r >= new_rows) && has_content(e))
                {
                    return Err(format!(
                        "row {} of pattern {pattern} (track {t}) has data that rows={rows} would drop (pass force to drop it)",
                        e.row_index().unwrap_or(0)
                    ));
                }
            }
        }
        let cut = self.would_cut(pattern, rows)?;
        if !force && cut.notes + cut.points > 0 {
            return Err(format!(
                "rows={rows} would drop {} and {} on {} of pattern {pattern} (pass force to drop them)",
                counted(cut.notes, "note"),
                counted(cut.points, "point"),
                counted(cut.tracks, "track")
            ));
        }
        let ((), changes) = self.edit(|d| {
            if rows < old {
                for t in 0..d.song.patterns[pattern].tracks.len() {
                    d.clear_notes(pattern, t, (new_rows, old as u32));
                    d.clear_points(pattern, t, (new_rows, old as u32));
                    let track = &d.song.patterns[pattern].tracks[t];
                    let gone: Vec<usize> = track
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| e.row_index().is_some_and(|r| r >= new_rows))
                        .map(|(i, _)| i)
                        .collect();
                    let ranges = track.interpolations.as_deref().and_then(|l| {
                        let mut changed = false;
                        let mut out = Vec::new();
                        for r in l {
                            let (Some(s), Some(e)) = (r.start_row_index(), r.end_row_index())
                            else {
                                out.push(r.clone());
                                continue;
                            };
                            if s >= new_rows {
                                changed = true;
                            } else if e >= new_rows {
                                changed = true;
                                if s.saturating_add(1) < new_rows {
                                    let mut cut = r.clone();
                                    cut.end_row = Some(Number::from(new_rows - 1));
                                    out.push(cut);
                                }
                            } else {
                                out.push(r.clone());
                            }
                        }
                        changed.then_some(out)
                    });
                    for pos in gone.into_iter().rev() {
                        d.change(Change::EntryRemove {
                            pattern,
                            track: t,
                            pos,
                            row: None,
                            inst: None,
                        });
                    }
                    if let Some(list) = ranges {
                        d.change(Change::Interps {
                            pattern,
                            track: t,
                            list: Some(list),
                        });
                    }
                }
            }
            d.change(Change::PatternRows {
                index: pattern,
                rows: new_rows,
            });
            Ok(())
        })?;
        Ok(changes)
    }

    fn pattern_ids(&self) -> Vec<&str> {
        self.song.patterns.iter().map(|p| p.id.as_str()).collect()
    }

    /// Appends an empty pattern: the last one's length by default, its tracks
    /// (names and colours) without cells. It is not in the order list.
    pub fn new_pattern(
        &mut self,
        rows: Option<usize>,
        name: Option<&str>,
    ) -> Res<(usize, Changes)> {
        if self.song.patterns.len() >= MAX_PATTERNS {
            return Err(format!("a song holds {MAX_PATTERNS} patterns"));
        }
        let last = self.song.patterns.last().cloned();
        let rows = rows.unwrap_or_else(|| last.as_ref().map_or(64, |p| p.rows as usize));
        if !(1..=MAX_PATTERN_ROWS as usize).contains(&rows) {
            return Err(format!(
                "a pattern has 1-{MAX_PATTERN_ROWS} rows, not {rows}"
            ));
        }
        let index = self.song.patterns.len();
        let mut pattern = NativePattern::new(
            fresh_pattern_id(&self.pattern_ids()),
            name.map_or_else(|| format!("Pattern {}", index + 1), str::to_owned),
            rows as u32,
            self.tracks(),
        );
        if let Some(last) = last {
            for (t, track) in pattern.tracks.iter_mut().enumerate() {
                if let Some(model) = last.tracks.get(t) {
                    track.id = model.id.clone();
                    track.name = model.name.clone();
                    track.color = model.color.clone();
                }
            }
        }
        let ((), changes) = self.edit(|d| {
            d.change(Change::PatternInsert {
                index,
                pattern: Arc::new(pattern),
            });
            Ok(())
        })?;
        Ok((index, changes))
    }

    /// Appends a copy of a pattern (a new id; not in the order list).
    pub fn duplicate_pattern(&mut self, pattern: usize) -> Res<(usize, Changes)> {
        let source = self.pattern_ref(pattern)?;
        if self.song.patterns.len() >= MAX_PATTERNS {
            return Err(format!("a song holds {MAX_PATTERNS} patterns"));
        }
        let mut copy = source.clone();
        let (mut notes, mut points) = (0, 0);
        for t in &copy.tracks {
            notes += t.clip.as_ref().map_or(0, |c| c.notes.len());
            points += t.lanes.as_ref().map_or(0, |l| l.points());
        }
        self.room_for_notes(notes)?;
        if points > 0 && self.song.note_and_point_count().1 + points > MAX_SONG_POINTS {
            return Err(format!("a song holds {MAX_SONG_POINTS} points in lanes"));
        }
        copy.id = fresh_pattern_id(&self.pattern_ids());
        copy.name = format!("{} copy", source.name);
        let index = self.song.patterns.len();
        for track in &mut copy.tracks {
            self.number_track(track);
        }
        let ((), changes) = self.edit(|d| {
            d.change(Change::PatternInsert {
                index,
                pattern: Arc::new(copy),
            });
            Ok(())
        })?;
        Ok((index, changes))
    }

    /// Removes a pattern. Its order entries go, with the recorded clips that start there; a song
    /// keeps at least one
    /// pattern and one order entry.
    pub fn delete_pattern(&mut self, pattern: usize) -> Res<Changes> {
        let id = self.pattern_ref(pattern)?.id.clone();
        if self.song.patterns.len() == 1 {
            return Err("a song needs at least one pattern".into());
        }
        let sequence: Vec<String> = self
            .song
            .sequence
            .iter()
            .filter(|s| **s != id)
            .cloned()
            .collect();
        if sequence.is_empty() {
            return Err(format!(
                "pattern {pattern} is the whole song: put another pattern in the order list first"
            ));
        }
        let current = match &self.song.current_pattern_id {
            Some(c) if *c != id => Some(c.clone()),
            _ => Some(sequence[0].clone()),
        };
        // Where each place of the order list goes when those of this pattern are taken out.
        let mut left = 0;
        let places: Vec<Option<usize>> = (self.song.sequence.iter())
            .map(|s| {
                let place = (*s != id).then_some(left);
                left += usize::from(*s != id);
                place
            })
            .collect();
        let ((), changes) = self.edit(|d| {
            d.change(Change::Sequence(SequenceState { sequence, current }));
            d.change(Change::PatternRemove { index: pattern });
            d.move_audio_orders(|o| match places.get(o) {
                Some(place) => *place,
                None => Some(o - (places.len() - left)),
            });
            Ok(())
        })?;
        Ok(changes)
    }

    pub fn set_pattern_name(&mut self, pattern: usize, name: &str) -> Res<Changes> {
        self.pattern_ref(pattern)?;
        let ((), changes) = self.edit(|d| {
            if d.song.patterns[pattern].name != name {
                d.change(Change::PatternName {
                    index: pattern,
                    name: name.to_owned(),
                });
            }
            Ok(())
        })?;
        Ok(changes)
    }

    /// Gives every pattern exactly `count` tracks: tracks are added at the end
    /// (`T09` / `Track 9` in the DAW's palette), or the last ones removed with their strips,
    /// which is refused when they hold cells, notes, lanes or recorded clips unless `force`.
    pub fn set_channels(&mut self, count: usize, force: bool) -> Res<Changes> {
        if !(1..=MAX_TRACKS).contains(&count) {
            return Err(format!("a song has 1-{MAX_TRACKS} tracks, not {count}"));
        }
        if !force {
            self.check_no_audio(count..MAX_TRACKS)?;
            for (i, p) in self.song.patterns.iter().enumerate() {
                for (t, track) in p.tracks.iter().enumerate().skip(count) {
                    let more = track.clip.as_ref().is_some_and(|c| !c.notes.is_empty())
                        || track.lanes.as_ref().is_some_and(|l| l.len() > 0)
                        || track.kept_clip().is_some_and(|k| k.why().is_some())
                        || track.kept_lanes().is_some_and(|k| k.why().is_some());
                    if more || track.entries.iter().any(has_content) {
                        return Err(format!(
                            "track {t} of pattern {i} has data that {count} tracks would drop (pass force to drop it)"
                        ));
                    }
                }
            }
        }
        let ids = self.track_ids(count);
        let gone = (count..self.tracks()).map(|t| self.gone_id(t, |t| t < count));
        let gone: Vec<String> = gone.collect();
        let ((), changes) = self.edit(|d| {
            for i in 0..d.song.patterns.len() {
                let len = d.song.patterns[i].tracks.len();
                if len == count {
                    continue;
                }
                let mut next = (*d.song.patterns[i]).clone();
                next.tracks.truncate(count);
                for t in len..count {
                    let mut track = NativeTrack::new(t);
                    track.id.clone_from(&ids[t]);
                    next.tracks.push(track);
                }
                d.change(Change::Pattern {
                    index: i,
                    pattern: Arc::new(next),
                });
            }
            d.drop_strips(count, &gone);
            d.fit_chains()?;
            d.move_audio_tracks(|t| (t < count).then_some(t));
            d.move_fretboards(|t| (t < count).then_some(t));
            Ok(())
        })?;
        Ok(changes)
    }

    /// Renames or recolours a track in every pattern (`color`: `Some("")`
    /// removes the colour). Mute and solo are the player's, not the file's.
    pub fn set_channel(
        &mut self,
        channel: usize,
        name: Option<&str>,
        color: Option<&str>,
    ) -> Res<Changes> {
        if channel >= self.tracks() {
            return Err(format!(
                "track {channel} does not exist (the song has {}; tracks count from 0)",
                self.tracks()
            ));
        }
        let mut items = Vec::new();
        for (i, p) in self.song.patterns.iter().enumerate() {
            let Some(t) = p.tracks.get(channel) else {
                continue;
            };
            let new_name = name.map_or_else(|| t.name.clone(), str::to_owned);
            let new_color = match color {
                None => t.color.clone(),
                Some("") => None,
                Some(c) => Some(c.to_owned()),
            };
            if new_name != t.name || new_color != t.color {
                items.push((i, channel, new_name, new_color));
            }
        }
        let ((), changes) = self.edit(|d| {
            if !items.is_empty() {
                d.change(Change::TrackMeta { items });
            }
            Ok(())
        })?;
        Ok(changes)
    }

    // ----- the order list --------------------------------------------------------------

    /// Replaces the order list. `goes` says where the clips of recorded sound at each of its
    /// places go: to another, or away with it.
    fn set_sequence(
        &mut self,
        sequence: Vec<String>,
        goes: impl Fn(usize) -> Option<usize>,
    ) -> Res<Changes> {
        if sequence.len() > MAX_ORDERS {
            return Err(format!("an order list holds {MAX_ORDERS} entries"));
        }
        let current = self.song.current_pattern_id.clone();
        let ((), changes) = self.edit(|d| {
            d.change(Change::Sequence(SequenceState { sequence, current }));
            d.move_audio_orders(goes);
            Ok(())
        })?;
        Ok(changes)
    }

    fn id_of(&self, pattern: usize) -> Res<String> {
        Ok(self.pattern_ref(pattern)?.id.clone())
    }

    fn order_ids(&self) -> Vec<String> {
        self.song.sequence.clone()
    }

    pub fn set_order(&mut self, index: usize, pattern: usize) -> Res<Changes> {
        let id = self.id_of(pattern)?;
        let mut seq = self.order_ids();
        let len = seq.len();
        *seq.get_mut(index).ok_or_else(|| {
            format!("order {index} does not exist (the song has {len}; orders count from 0)")
        })? = id;
        self.set_sequence(seq, Some)
    }

    pub fn insert_order(&mut self, index: usize, pattern: usize) -> Res<Changes> {
        let id = self.id_of(pattern)?;
        let mut seq = self.order_ids();
        if index > seq.len() {
            return Err(format!(
                "order {index} is past the end of the order list ({} entries)",
                seq.len()
            ));
        }
        seq.insert(index, id);
        self.set_sequence(seq, |o| Some(o + usize::from(o >= index)))
    }

    pub fn delete_order(&mut self, index: usize) -> Res<Changes> {
        let mut seq = self.order_ids();
        if index >= seq.len() {
            return Err(format!(
                "order {index} does not exist (the song has {})",
                seq.len()
            ));
        }
        if seq.len() == 1 {
            return Err("a song needs at least one order entry".into());
        }
        seq.remove(index);
        self.set_sequence(seq, |o| match o {
            o if o == index => None,
            o => Some(o - usize::from(o > index)),
        })
    }

    pub fn move_order(&mut self, from: usize, to: usize) -> Res<Changes> {
        let mut seq = self.order_ids();
        if from >= seq.len() || to >= seq.len() {
            return Err(format!(
                "the order list has {} entries, there is no order {}",
                seq.len(),
                from.max(to)
            ));
        }
        let id = seq.remove(from);
        seq.insert(to, id);
        self.set_sequence(seq, |o| Some(moved(o, from, to)))
    }

    // ----- the header --------------------------------------------------------------------

    fn set_header(&mut self, f: impl FnOnce(&mut HeaderState)) -> Res<Changes> {
        let mut next = HeaderState::of(&self.song);
        f(&mut next);
        let ((), changes) = self.edit(|d| {
            let now = HeaderState::of(&d.song);
            // 140 and 140.0 are one number (JavaScript cannot tell them apart): the
            // file's spelling stays unless the value moves.
            if next.bpm.as_f64() == now.bpm.as_f64() {
                next.bpm = now.bpm.clone();
            }
            if next.title != now.title
                || next.author != now.author
                || next.bpm != now.bpm
                || next.initial_speed != now.initial_speed
            {
                d.change(Change::Header(Box::new(next)));
            }
            Ok(())
        })?;
        Ok(changes)
    }

    pub fn set_title(&mut self, title: &str) -> Res<Changes> {
        self.set_header(|h| h.title = title.to_owned())
    }

    pub fn set_author(&mut self, author: &str) -> Res<Changes> {
        self.set_header(|h| h.author = author.to_owned())
    }

    /// The song's starting speed (ticks per row, 1-31). A change is heard by
    /// building the song again.
    pub fn set_speed(&mut self, speed: u32) -> Res<Changes> {
        let speed = check_speed(speed)?;
        self.set_header(|h| h.initial_speed = speed)
    }

    /// The song's starting tempo (beats per minute, 32-255; a row lasts
    /// `2.5 * speed / tempo` seconds).
    pub fn set_tempo(&mut self, tempo: f64) -> Res<Changes> {
        let tempo = tempo_number(check_tempo(tempo)?);
        self.set_header(|h| h.bpm = tempo)
    }

    // ----- interpolation ranges ----------------------------------------------------------

    fn track_ranges(&self, pattern: usize, track: usize) -> Res<Vec<Interpolation>> {
        let p = self.pattern_ref(pattern)?;
        let t = p.tracks.get(track).ok_or_else(|| {
            format!(
                "track {track} does not exist (pattern {pattern} has {}; tracks count from 0)",
                p.tracks.len()
            )
        })?;
        Ok(t.interpolations.clone().unwrap_or_default())
    }

    fn put_ranges(&mut self, pattern: usize, track: usize, list: Vec<Interpolation>) {
        self.change(Change::Interps {
            pattern,
            track,
            list: Some(list),
        });
    }

    /// Adds a macro ramp over rows `row0..row1` of a track: macro `macro_index`
    /// (0-3) from `start` to `end` (0-1). Returns its place in the track's list.
    #[allow(clippy::too_many_arguments)]
    pub fn add_interpolation(
        &mut self,
        pattern: usize,
        channel: usize,
        row0: usize,
        row1: usize,
        macro_index: usize,
        start: f64,
        end: f64,
        kind: InterpKind,
    ) -> Res<(usize, Changes)> {
        let rows = self.pattern_ref(pattern)?.rows as usize;
        let mut list = self.track_ranges(pattern, channel)?;
        if row0 >= row1 || row1 >= rows {
            return Err(format!(
                "a ramp runs from a row to a later row of the pattern (0-{}), not {row0} to {row1}",
                rows - 1
            ));
        }
        if macro_index > 3 {
            return Err(format!("there are 4 macros (0-3), not {macro_index}"));
        }
        for (what, v) in [("start", start), ("end", end)] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("a ramp's {what} is a macro value 0-1, not {v}"));
            }
        }
        let index = list.len();
        list.push(Interpolation::new(
            row0 as u32,
            row1 as u32,
            macro_index as u8,
            start,
            end,
            kind,
        ));
        let ((), changes) = self.edit(|d| {
            d.put_ranges(pattern, channel, list);
            Ok(())
        })?;
        Ok((index, changes))
    }

    pub fn remove_interpolation(
        &mut self,
        pattern: usize,
        channel: usize,
        index: usize,
    ) -> Res<Changes> {
        let mut list = self.track_ranges(pattern, channel)?;
        if index >= list.len() {
            return Err(format!(
                "range {index} does not exist (track {channel} has {})",
                list.len()
            ));
        }
        list.remove(index);
        let ((), changes) = self.edit(|d| {
            d.put_ranges(pattern, channel, list);
            Ok(())
        })?;
        Ok(changes)
    }

    pub fn clear_interpolations(&mut self, pattern: usize, channel: usize) -> Res<Changes> {
        let list = self.track_ranges(pattern, channel)?;
        let ((), changes) = self.edit(|d| {
            if !list.is_empty() {
                d.put_ranges(pattern, channel, Vec::new());
            }
            Ok(())
        })?;
        Ok(changes)
    }

    /// The DAW's gesture on a row (`toggleInterpolationRangeAt`,
    /// TrackerPage.vue): a range containing the row cycles linear ->
    /// exponential -> removed (every range that holds the row goes); on a row
    /// whose first effect column is blank, with the nearest macro cells above
    /// and below naming the same macro, a linear range between them is made
    /// (ranges overlapping it are dropped, touching ones kept); else refused.
    /// `{"action": "created" | "curve" | "removed", "index"?, "row0", "row1",
    /// "macro", "curve"}`.
    pub fn toggle_interpolation(
        &mut self,
        pattern: usize,
        channel: usize,
        row: usize,
    ) -> Res<(Value, Changes)> {
        let rows = self.pattern_ref(pattern)?.rows as usize;
        let list = self.track_ranges(pattern, channel)?;
        if row >= rows {
            return Err(format!(
                "row {row} is past the end of pattern {pattern} ({rows} rows)"
            ));
        }
        let at = row as f64;
        let holds = |r: &Interpolation| at >= js_row(r, true) && at <= js_row(r, false);
        let described =
            |action: &str, index: Option<usize>, r: &Interpolation, curve: InterpKind| {
                let mut v = json!({
                    "action": action,
                    "row0": row_number(js_row(r, true)),
                    "row1": row_number(js_row(r, false)),
                    "macro": r.macro_slot(),
                    "curve": curve_name(curve),
                });
                if let Some(i) = index {
                    v["index"] = json!(i);
                }
                v
            };
        if let Some((i, existing)) = list.iter().enumerate().find(|(_, r)| holds(r)) {
            let existing = existing.clone();
            if existing.interpolation == Some(InterpKind::Linear) {
                let mut next = list;
                next[i].interpolation = Some(InterpKind::Exponential);
                let ((), changes) = self.edit(|d| {
                    d.put_ranges(pattern, channel, next);
                    Ok(())
                })?;
                return Ok((
                    described("curve", Some(i), &existing, InterpKind::Exponential),
                    changes,
                ));
            }
            let next: Vec<Interpolation> = list.into_iter().filter(|r| !holds(r)).collect();
            let ((), changes) = self.edit(|d| {
                d.put_ranges(pattern, channel, next);
                Ok(())
            })?;
            return Ok((
                described("removed", None, &existing, existing.kind()),
                changes,
            ));
        }
        let track = &self.song.patterns[pattern].tracks[channel];
        if let Some(here) = track
            .entries
            .iter()
            .find(|e| e.row_index() == Some(row as u32))
        {
            if here.macro_.as_deref().is_some_and(|m| !m.trim().is_empty()) {
                return Err(NO_RAMP.into());
            }
        }
        let (Some(above), Some(below)) = (
            nearest_macro(track, row as u32, -1),
            nearest_macro(track, row as u32, 1),
        ) else {
            return Err(NO_RAMP.into());
        };
        if above.index != below.index {
            return Err(NO_RAMP.into());
        }
        self.make_range(pattern, channel, list, above, below)
    }

    /// The same range [`toggle_interpolation`](Self::toggle_interpolation)
    /// makes, between two macro cells given by their rows (a ramp from `row0`
    /// to `row1`; both cells name the same macro and no cell between them
    /// does). Returns `{"action": "created", ...}` too.
    pub fn interpolate(
        &mut self,
        pattern: usize,
        channel: usize,
        row0: usize,
        row1: usize,
    ) -> Res<(Value, Changes)> {
        let rows = self.pattern_ref(pattern)?.rows as usize;
        let list = self.track_ranges(pattern, channel)?;
        let (row0, row1) = (row0.min(row1), row0.max(row1));
        if row0 == row1 || row1 >= rows {
            return Err(format!(
                "a ramp runs between two rows of the pattern (0-{}), not {row0} and {row1}",
                rows - 1
            ));
        }
        let track = &self.song.patterns[pattern].tracks[channel];
        let at = |r: usize| track.entry_at(r as u32).and_then(macro_of);
        let (Some(a), Some(b)) = (at(row0), at(row1)) else {
            return Err(format!(
                "rows {row0} and {row1} of track {channel} need effect cells that set a macro (letters M N O P)"
            ));
        };
        if a.index != b.index {
            return Err(format!(
                "rows {row0} and {row1} set different macros ({} and {})",
                a.index, b.index
            ));
        }
        if let Some(mid) = track
            .entries
            .iter()
            .filter_map(macro_of)
            .find(|m| m.index == a.index && m.row > row0 as u32 && m.row < row1 as u32)
        {
            return Err(format!(
                "row {} sets the same macro between rows {row0} and {row1}: ramp between neighbours",
                mid.row
            ));
        }
        self.make_range(pattern, channel, list, a, b)
    }

    /// The range of the DAW's gesture between two macro cells.
    fn make_range(
        &mut self,
        pattern: usize,
        channel: usize,
        list: Vec<Interpolation>,
        above: MacroCell,
        below: MacroCell,
    ) -> Res<(Value, Changes)> {
        let (a, b) = (above.row as f64, below.row as f64);
        // Ranges that end at or before the new start, or start at or after the
        // new end, stay (touching is allowed); a range with no usable rows goes.
        let mut next: Vec<Interpolation> = list
            .into_iter()
            .filter(|r| js_row(r, false) <= a || js_row(r, true) >= b)
            .collect();
        let range = Interpolation::new(
            above.row,
            below.row,
            above.index,
            above.value,
            below.value,
            InterpKind::Linear,
        );
        next.push(range.clone());
        let index = next.len() - 1;
        let ((), changes) = self.edit(|d| {
            d.put_ranges(pattern, channel, next);
            Ok(())
        })?;
        Ok((
            json!({
                "action": "created",
                "index": index,
                "row0": above.row,
                "row1": below.row,
                "macro": above.index,
                "curve": "linear",
            }),
            changes,
        ))
    }
}

/// Where item `i` of a list is after the one at `from` was moved to `to`.
pub(super) fn moved(i: usize, from: usize, to: usize) -> usize {
    match i {
        i if i == from => to,
        i if (from + 1..=to).contains(&i) => i - 1,
        i if (to..from).contains(&i) => i + 1,
        i => i,
    }
}
