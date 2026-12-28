//! The clipboard: a rectangle of a pattern with its cells, the notes of its clips and the
//! points of its lanes, and pasting it onto tracks of either kind.
//!
//! A track keeps its kind: notes pasted onto a track of cells become cells and cells pasted
//! onto a clip become notes, by the rules of `convert.rs`; an empty track takes what comes.

use std::sync::Arc;

use cubed_dsp::catalog::ParamKind;
use serde_json::{json, Value};

use super::convert::lane_number;
use super::fields::{list, number_of, only_of, opt_number, switch_of, whole_of};
use super::fingering::refit;
use super::lanes::LaneEdit;
use super::notes::{edited, NotesEdit};
use super::view::TextCols;
use super::{Changes, Clip, NativeDoc, PasteMode, Pasted, PointSet, Region};
use crate::edit::json::{field, Res};
use crate::native::clip::{
    Counters, Note, MAX_CLIP_NOTES, MAX_LANES, MAX_LANE_POINTS, MAX_NOTE_LEN, MAX_TICK,
};
use crate::native::{
    NativeEntry, NoteClip, Play, Point, Target, MAX_TRACKS, SLOT_COUNT, TICKS_PER_ROW,
};

/// A copied rectangle.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// Its cells.
    pub cells: Clip,
    /// The clips' notes that start in it, their ticks counting from its first row.
    pub notes: Vec<BlockNotes>,
    pub lanes: Vec<BlockLane>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockNotes {
    /// Counting from the block's first track.
    pub channel: usize,
    pub instrument: u8,
    /// The clip's, for one that is made of them ([`NoteClip::touch`]).
    pub touch: f32,
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockLane {
    pub channel: usize,
    pub target: Target,
    pub off: bool,
    pub points: Vec<Point>,
}

impl From<Clip> for Block {
    fn from(cells: Clip) -> Block {
        Block {
            cells,
            notes: Vec::new(),
            lanes: Vec::new(),
        }
    }
}

/// Numbers of a note in a block's flat list: tick, length, pitch, velocity, mute.
const NOTE_STRIDE: usize = 5;
/// Numbers of a point: tick, value, hold, curve.
const POINT_STRIDE: usize = 4;

/// The rows of a flat list of `stride` numbers.
fn flat<'a>(v: &'a Value, key: &str, stride: usize, most: usize) -> Res<Vec<&'a [Value]>> {
    let all = list(v, key)?;
    if !all.len().is_multiple_of(stride) {
        return Err(format!(
            "'{key}' is {stride} numbers each, not {}",
            all.len()
        ));
    }
    if all.len() / stride > most {
        return Err(format!("'{key}' holds more than {most}"));
    }
    Ok(all.chunks_exact(stride).collect())
}

impl Block {
    /// As [`Clip::to_json`], with `"notes": [{"channel", "instrument", "touch"?, "stride": 5,
    /// "notes": [tick, len, pitch, vel, mute, ..], "play"?: [[which of them, how it is played],
    /// ..]}]` and `"lanes": [{"channel", "target", "off"?, "stride": 4, "points": [tick, value,
    /// hold, curve, ..]}]` when there are any.
    pub fn to_json(&self) -> Value {
        let mut v = self.cells.to_json();
        if !self.notes.is_empty() {
            v["notes"] = self
                .notes
                .iter()
                .map(|b| {
                    let flat: Vec<Value> = b
                        .notes
                        .iter()
                        .flat_map(|n| {
                            [
                                n.tick as u32,
                                n.len as u32,
                                n.pitch as u32,
                                n.vel as u32,
                                n.mute as u32,
                            ]
                        })
                        .map(Value::from)
                        .collect();
                    let mut v = json!({
                        "channel": b.channel,
                        "instrument": b.instrument,
                        "stride": NOTE_STRIDE,
                        "notes": flat,
                    });
                    if b.touch != 1.0 {
                        v["touch"] = lane_number(b.touch);
                    }
                    let played = b.notes.iter().enumerate();
                    let played = played.filter(|(_, n)| !n.play.is_plain());
                    let play: Vec<Value> =
                        played.map(|(i, n)| json!([i, n.play.to_json()])).collect();
                    if !play.is_empty() {
                        v["play"] = json!(play);
                    }
                    v
                })
                .collect();
        }
        if !self.lanes.is_empty() {
            v["lanes"] = self
                .lanes
                .iter()
                .map(|l| {
                    let flat: Vec<Value> = l
                        .points
                        .iter()
                        .flat_map(|p| {
                            [
                                json!(p.tick),
                                lane_number(p.value),
                                json!(p.hold as u8),
                                lane_number(p.curve),
                            ]
                        })
                        .collect();
                    let mut v = json!({
                        "channel": l.channel,
                        "target": l.target.to_string(),
                        "stride": POINT_STRIDE,
                        "points": flat,
                    });
                    if l.off {
                        v["off"] = json!(true);
                    }
                    v
                })
                .collect();
        }
        v
    }

    /// Reads what [`Block::to_json`] wrote; without `notes` and `lanes` it is the cells
    /// alone, as [`Clip::from_json`] reads them.
    pub fn from_json(v: &Value) -> Res<Block> {
        let mut block = Block::from(Clip::from_json(v)?);
        if !v.is_object() {
            return Ok(block);
        }
        let channels = block.cells.channels;
        let channel = |v: &Value| -> Res<usize> {
            let c = field(v, "channel").ok_or("a copied track has no 'channel'")?;
            Ok(whole_of("'channel'", c, 0, channels as i64 - 1)? as usize)
        };
        for (i, b) in list(v, "notes")?.iter().enumerate() {
            let map = b.as_object().ok_or("copied notes are an object")?;
            only_of(
                "copied notes",
                map,
                &["channel", "instrument", "touch", "stride", "notes", "play"],
            )?;
            if i >= MAX_TRACKS {
                return Err(format!("more than {MAX_TRACKS} tracks of notes"));
            }
            let instrument = field(b, "instrument").ok_or("copied notes have no 'instrument'")?;
            let mut notes = Vec::new();
            for n in flat(b, "notes", NOTE_STRIDE, MAX_CLIP_NOTES)? {
                notes.push(Note {
                    tick: whole_of("tick", &n[0], 0, MAX_TICK as i64)? as u16,
                    len: whole_of("len", &n[1], 1, MAX_NOTE_LEN as i64)? as u16,
                    pitch: whole_of("pitch", &n[2], 0, 127)? as u8,
                    vel: whole_of("vel", &n[3], 1, 127)? as u8,
                    mute: switch_of("mute", &n[4])?,
                    id: 0,
                    play: Play::default(),
                });
            }
            let play = list(b, "play")?;
            if play.len() > notes.len() {
                return Err("'play' says more than there are notes".to_owned());
            }
            for p in play {
                let Some([which, how]) = p.as_array().map(Vec::as_slice) else {
                    return Err("'play' is a list of [which note, how it is played]".to_owned());
                };
                let last = notes.len() as i64 - 1;
                let which = whole_of("a note in 'play'", which, 0, last)? as usize;
                notes[which].play = Play::from_json(how)?;
            }
            block.notes.push(BlockNotes {
                channel: channel(b)?,
                instrument: whole_of("'instrument'", instrument, 1, SLOT_COUNT as i64)? as u8,
                touch: opt_number(b, "touch", 0.0, 1.0)?.unwrap_or(1.0),
                notes,
            });
        }
        for (i, l) in list(v, "lanes")?.iter().enumerate() {
            let map = l.as_object().ok_or("a copied lane is an object")?;
            only_of(
                "a copied lane",
                map,
                &["channel", "target", "off", "stride", "points"],
            )?;
            if i >= MAX_TRACKS * MAX_LANES {
                return Err("more lanes than a pattern holds".to_owned());
            }
            let target = super::fields::target(l)?;
            let (min, max, _) = target.range().unwrap_or((f32::MIN, f32::MAX, 0.0));
            let mut points = Vec::new();
            for p in flat(l, "points", POINT_STRIDE, MAX_LANE_POINTS)? {
                points.push(Point {
                    tick: whole_of("tick", &p[0], 0, MAX_TICK as i64)? as u16,
                    value: number_of("value", &p[1], min, max)?,
                    hold: switch_of("hold", &p[2])?,
                    curve: number_of("curve", &p[3], -1.0, 1.0)?,
                    id: 0,
                });
            }
            block.lanes.push(BlockLane {
                channel: channel(l)?,
                target,
                off: field(l, "off").map_or(Ok(false), |v| switch_of("'off'", v))?,
                points,
            });
        }
        Ok(block)
    }
}

/// `weak` with the notes of `strong` over them; those of `strong` keep their ids, the others
/// get new ones.
fn merged(
    mut weak: Vec<Note>,
    strong: &[Note],
    ticks: u32,
    counters: &mut Counters,
) -> Res<Vec<Note>> {
    for n in weak.iter_mut().filter(|n| n.id == 0) {
        n.id = counters.id();
    }
    let edit = NotesEdit {
        add: strong.to_vec(),
        ..NotesEdit::default()
    };
    let mut after = edited(&weak, &edit, None, ticks, counters)?;
    for (new, old) in after.ids.iter().zip(strong) {
        if old.id > 0 {
            if let Some(n) = after.notes.iter_mut().find(|n| n.id == *new) {
                n.id = old.id;
            }
        }
    }
    Ok(after.notes)
}

/// What a track of the song takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Clip(u8),
    Cells,
    Empty,
}

impl NativeDoc {
    /// The cells of a region with the clip notes that start in it and the lane points in
    /// it, for a clipboard.
    pub fn copy_block(&self, region: Region) -> Res<Block> {
        let mut block = Block::from(self.copy_range(region)?);
        let start = region.row0 as u32 * TICKS_PER_ROW;
        let ticks = start..start + block.cells.rows as u32 * TICKS_PER_ROW;
        for (channel, t) in (region.channel0..=region.channel1).enumerate() {
            if let Some(clip) = self.clip_ref(region.pattern, t) {
                let notes = clip
                    .notes
                    .iter()
                    .filter(|n| ticks.contains(&(n.tick as u32)))
                    .map(|n| Note {
                        tick: n.tick - start as u16,
                        id: 0,
                        ..*n
                    })
                    .collect();
                block.notes.push(BlockNotes {
                    channel,
                    instrument: clip.instrument,
                    touch: clip.touch,
                    notes,
                });
            }
            let lanes = self.lanes_ref(region.pattern, t);
            for lane in lanes.iter().flat_map(|l| &l.list) {
                let points: Vec<Point> = lane
                    .points
                    .iter()
                    .filter(|p| ticks.contains(&(p.tick as u32)))
                    .map(|p| Point {
                        tick: p.tick - start as u16,
                        id: 0,
                        ..*p
                    })
                    .collect();
                if !points.is_empty() {
                    block.lanes.push(BlockLane {
                        channel,
                        target: lane.target.clone(),
                        off: lane.off,
                        points,
                    });
                }
            }
        }
        Ok(block)
    }

    fn kind_of(&self, pattern: usize, channel: usize) -> Kind {
        match self.clip_ref(pattern, channel) {
            Some(clip) => Kind::Clip(clip.instrument),
            None if self.track_is_empty(pattern, channel) => Kind::Empty,
            None => Kind::Cells,
        }
    }

    /// Writes a block with its top-left cell at (`row`, `channel`): cells as
    /// [`paste`](Self::paste) does, notes and lanes as each track takes them. `Overwrite`
    /// replaces what starts in the block's rows, with `Mix` what is there wins.
    pub fn paste_block(
        &mut self,
        pattern: usize,
        row: usize,
        channel: usize,
        block: &Block,
        mode: PasteMode,
    ) -> Res<(Pasted, Changes)> {
        let clips = (0..block.cells.channels)
            .any(|c| self.clip_ref(pattern, channel.saturating_add(c)).is_some());
        if block.notes.is_empty() && block.lanes.is_empty() && !clips {
            return self.paste(pattern, row, channel, &block.cells, mode);
        }
        block.cells.check()?;
        let kinds: Vec<Kind> = (0..block.cells.channels)
            .map(|c| channel + c)
            .take_while(|t| *t < self.tracks())
            .map(|t| self.kind_of(pattern, t))
            .collect();
        self.edit(|d| {
            // The cells first. A column that goes into a clip as notes leaves the song's
            // effects of its cells; the others are pasted as they are.
            let mut cells = block.cells.clone();
            let mut heard: Vec<Option<Vec<Note>>> = vec![None; kinds.len()];
            let rows = block.cells.rows.min(
                d.pattern_ref(pattern)?.rows as usize
                    - row.min(d.pattern_ref(pattern)?.rows as usize),
            );
            for (c, kind) in kinds.iter().enumerate() {
                if !matches!(kind, Kind::Clip(_)) || rows == 0 {
                    continue;
                }
                let entries = column(&block.cells, c, rows);
                let (track, stay) = d.heard_block(pattern, row, rows, entries);
                for r in 0..block.cells.rows {
                    let cell = &mut cells.cells[r * block.cells.channels + c];
                    cell.numbers = [0; 7];
                    cell.text = stay
                        .iter()
                        .find(|e| e.row_index() == Some(r as u32))
                        .map(TextCols::of);
                    if let Some(text) = &mut cell.text {
                        // Nothing but its effects: the canonical text of no cell otherwise.
                        text.note = None;
                    }
                }
                heard[c] = Some(track.notes);
            }
            let (mut done, _) = d.paste(pattern, row, channel, &cells, mode)?;
            let ticks = d.pattern_ticks(pattern)?;
            let at = row as u32 * TICKS_PER_ROW;
            let span = (row as u32, (row + done.rows) as u32);
            for (c, kind) in kinds.iter().enumerate() {
                let t = channel + c;
                // The notes that come: the block's clip, and what its cells are heard as.
                let own = block.notes.iter().find(|b| b.channel == c);
                let mut coming: Vec<Note> = heard[c].take().unwrap_or_default();
                coming.extend(own.iter().flat_map(|b| &b.notes));
                let come = coming.len();
                let coming: Vec<Note> = coming
                    .into_iter()
                    .filter(|n| at + (n.tick as u32) < ticks)
                    .map(|n| Note {
                        tick: (at + n.tick as u32) as u16,
                        id: 0,
                        ..n
                    })
                    .collect();
                done.clipped |= coming.len() < come;
                let mut coming = coming;
                if let Some(board) = d.fretboard(t) {
                    // (Copied from another guitar.)
                    refit(board, &mut coming, |_| true);
                }
                let instrument = own.map(|b| b.instrument);
                match (kind, instrument) {
                    (Kind::Clip(_), _) | (Kind::Empty, Some(_)) => {
                        let clip = d.clip_ref(pattern, t).cloned();
                        let clip = clip.unwrap_or_else(|| {
                            Arc::new(NoteClip {
                                touch: own.map_or(1.0, |b| b.touch),
                                ..NoteClip::new(instrument.unwrap_or(1))
                            })
                        });
                        done.notes += coming.len();
                        d.paste_notes(pattern, t, &clip, coming, span, mode)?;
                    }
                    (Kind::Cells, Some(instrument)) => {
                        let report = d.put_notes_in_cells(pattern, t, instrument, &coming)?;
                        done.notes += report.notes;
                        done.moved += report.moved;
                        done.dropped += report.dropped;
                    }
                    (_, None) => {}
                }
                for lane in block.lanes.iter().filter(|l| l.channel == c) {
                    if !d.paste_lane(pattern, t, lane, instrument, span, mode)? {
                        done.dropped += 1;
                    }
                }
            }
            done.clipped |= block.cells.channels > kinds.len();
            Ok(done)
        })
    }

    fn paste_notes(
        &mut self,
        pattern: usize,
        channel: usize,
        clip: &Arc<NoteClip>,
        coming: Vec<Note>,
        (row0, row1): (u32, u32),
        mode: PasteMode,
    ) -> Res<()> {
        let ticks = self.pattern_ticks(pattern)?;
        let mut counters = self.counters;
        // What starts past the end stays there, and out of this.
        let (mut held, beyond): (Vec<Note>, Vec<Note>) =
            clip.notes.iter().partition(|n| (n.tick as u32) < ticks);
        let notes = match mode {
            PasteMode::Overwrite => {
                let rows = row0 * TICKS_PER_ROW..row1 * TICKS_PER_ROW;
                held.retain(|n| !rows.contains(&(n.tick as u32)));
                merged(held, &coming, ticks, &mut counters)?
            }
            PasteMode::Mix => merged(coming, &held, ticks, &mut counters)?,
        };
        let mut next = NoteClip {
            notes,
            ..(**clip).clone()
        };
        next.notes.extend(beyond);
        if next.notes.len() > MAX_CLIP_NOTES {
            return Err(format!("a clip holds {MAX_CLIP_NOTES} notes"));
        }
        let had = self.clip_ref(pattern, channel).map(|c| c.notes.len());
        self.room_for_notes(next.notes.len().saturating_sub(had.unwrap_or(0)))?;
        let same = had.is_some()
            && next == **clip
            && next
                .notes
                .iter()
                .zip(&clip.notes)
                .all(|(a, b)| a.id == b.id);
        if !same {
            self.counters = counters;
            self.put_clip(pattern, channel, Some(next));
        }
        Ok(())
    }

    /// Pastes a lane's points; false when the track has nothing it could move. `from` is the
    /// instrument of the block's clip.
    fn paste_lane(
        &mut self,
        pattern: usize,
        channel: usize,
        lane: &BlockLane,
        from: Option<u8>,
        (row0, row1): (u32, u32),
        mode: PasteMode,
    ) -> Res<bool> {
        let here = self.clip_ref(pattern, channel).map(|c| c.instrument);
        let target = match (lane.target.slot(), here) {
            // A parameter of the instrument that was copied is the same one of the
            // instrument that is here.
            (Some(slot), Some(here)) if Some(slot) == from && slot != here => {
                match self.same_parameter(&lane.target, here) {
                    Some(target) => target,
                    None => return Ok(false),
                }
            }
            _ => lane.target.clone(),
        };
        let spec = match target.slot().map(|_| self.moved_parameter(&target)) {
            None => None,
            Some(Ok(moved)) => Some(moved.spec),
            Some(Err(_)) => return Ok(false),
        };
        let ticks = self.pattern_ticks(pattern)?;
        let (start, end) = (row0 * TICKS_PER_ROW, row1 * TICKS_PER_ROW);
        let held = self
            .lanes_ref(pattern, channel)
            .and_then(|l| l.lane(&target))
            .cloned();
        if mode == PasteMode::Mix
            && held.as_ref().is_some_and(|l| {
                let inside = |p: &Point| (start..end).contains(&(p.tick as u32));
                l.points.iter().any(inside)
            })
        {
            return Ok(true);
        }
        let mut edit = LaneEdit::new(target);
        edit.replace = Some((start, end));
        if held.is_none() {
            edit.off = Some(lane.off);
        }
        for p in &lane.points {
            let tick = start + p.tick as u32;
            let mut p = *p;
            // (A file's lane may hold what the parameter cannot have.)
            if let Some(spec) = spec {
                p.value = p.value.clamp(spec.min as f32, spec.max as f32);
                if spec.kind != ParamKind::Float {
                    p.value = p.value.round();
                    p.hold = true;
                }
            }
            if tick < ticks {
                edit.add.push(PointSet {
                    id: 0,
                    tick: Some(tick as u16),
                    value: Some(lane_number(p.value)),
                    hold: Some(p.hold),
                    curve: (!p.hold).then_some(p.curve),
                });
            }
        }
        self.edit_lane(pattern, channel, &edit)?;
        Ok(true)
    }
}

/// The first `rows` cells of a copied column as entries, rows counting from 0.
fn column(cells: &Clip, channel: usize, rows: usize) -> Vec<NativeEntry> {
    (0..rows)
        .filter_map(|r| {
            let cell = &cells.cells[r * cells.channels + channel];
            let text = cell
                .text
                .clone()
                .unwrap_or_else(|| TextCols::canonical(&cell.numbers));
            let mut e = NativeEntry::new(r as u32);
            e.note = text.note;
            e.instrument = text.instrument;
            e.volume = text.volume;
            e.macro_ = text.macro_;
            e.macro2 = text.macro2;
            super::doc::has_content(&e).then_some(e)
        })
        .collect()
}
