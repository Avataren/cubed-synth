//! A file into an open song, as the edits that put it there.

use std::collections::HashMap;

use cubed_tracker::native::{NativeSong, NativeTrack, Point, MAX_CELLS, MAX_TRACKS, SLOT_COUNT};
use serde_json::{json, Value};

use super::grid::{self, Span, MAX_PATTERNS, MAX_ROWS};
use super::read::{BankSound, Loss, Losses, Part, Read, Scale};
use super::tracks::{self, Counts, Room};
use super::{ImportOptions, ImportReport};
use crate::midi::MidiBank;

pub(super) fn batch(
    song: &NativeSong,
    file: Read,
    parts: Vec<Part>,
    (order, row): (usize, usize),
    options: &ImportOptions,
    bank: &MidiBank,
) -> Result<(Value, ImportReport), String> {
    let quarter = rows_per_quarter(song);
    let scale = Scale::new(file.division, quarter);
    let end = super::end_row(&file, &parts, &scale);
    let places = Places::of(song, (order, row), end, quarter, options.bars_per_pattern)?;

    let free: Vec<usize> = (0..MAX_TRACKS).filter(|t| is_empty(song, *t)).collect();
    if free.is_empty() {
        return Err(format!("all {MAX_TRACKS} tracks of the song are in use"));
    }
    let new: u64 = places.spans[places.there..].iter().map(|s| s.rows).sum();
    let rows = new + song.patterns.iter().map(|p| p.rows as u64).sum::<u64>();
    if rows * MAX_TRACKS as u64 > MAX_CELLS as u64 {
        return Err("the file is too long for what the song has left".to_owned());
    }
    let mut counts = Counts::default();
    let mut lost = Losses::default();
    let sources = tracks::sources(parts.clone(), free.len(), &scale, &mut counts, &mut lost);
    let room = Room::beside(song.note_and_point_count());
    let spans = &places.spans;
    let laid = tracks::lay(
        &sources,
        &file.lines,
        &scale,
        spans,
        room,
        &mut counts,
        &mut lost,
    );

    let mut ops: Vec<Value> = Vec::new();
    let last = free[laid.len() - 1];
    if last >= song.track_count() {
        ops.push(json!({ "op": "set_channels", "count": last + 1 }));
    }
    let names = super::names(&file, bank, laid.iter().map(|t| (t.track, t.line, t.sound)));
    for ((track, channel), name) in laid.iter().zip(&free).zip(names) {
        ops.push(json!({ "op": "set_channel", "channel": channel, "name": name }));
        ops.push(json!({
            "op": "set_strip",
            "channel": channel,
            "volume": number(track.strip.volume),
            "pan": number(track.strip.pan),
            "reverb": number(track.strip.reverb),
            "chorus": number(track.strip.chorus),
        }));
    }
    let slots = slots(song, &super::sounds(&laid), bank, &mut ops)?;

    // The tempo goes on the first of the tracks: nothing is on it yet.
    let rows = spans.last().map_or(0, |s| s.start + s.rows);
    let mut tempo = Vec::new();
    if options.tempo {
        let plan = grid::tempo(
            &file.tempos,
            &file.tempo,
            &scale,
            rows,
            Some(song.initial_speed),
            &mut lost,
        );
        tempo = plan.cells;
        if tempo.is_empty() {
            tempo.push((0, plan.bpm.round() as u8));
        }
    } else {
        let changes = file.tempos.iter().skip(1);
        let changes = changes.take_while(|t| scale.rows(t.0) < end as f64);
        for (tick, _) in changes {
            lost.add(Loss::TempoChanges, *tick);
        }
    }
    let meters = file.signatures.iter();
    for (tick, beats, power) in meters.take_while(|s| scale.rows(s.0) < end as f64) {
        let bar = *beats as f64 * 4.0 / (1u32 << power) as f64 * quarter as f64;
        let at = grid::span_at(spans, scale.tick(*tick));
        if (bar - spans[at].meter.rows_per_bar as f64).abs() > 1e-6 {
            lost.add(Loss::Meter, *tick);
        }
    }

    // A pattern is changed only where it is played here and nowhere else.
    let mut patterns = Patterns::of(song);
    let mut done = vec![0; laid.len()];
    let mut cells = tempo.iter().peekable();
    for (at, span) in spans.iter().enumerate() {
        let has = laid
            .iter()
            .zip(&done)
            .any(|(t, next)| t.spans.get(*next).is_some_and(|s| s.0 == at))
            || cells.peek().is_some_and(|c| c.0 < span.start + span.rows);
        let offset = if at == 0 { places.row } else { 0 };
        let pattern = patterns.at(order + at, span, has, &mut ops);
        for (i, track) in laid.iter().enumerate() {
            let Some((_, notes, lanes)) = track.spans.get(done[i]).filter(|s| s.0 == at) else {
                continue;
            };
            done[i] += 1;
            let channel = free[i];
            let first = (offset * 240) as u32;
            if !notes.is_empty() {
                let add: Vec<Value> = notes
                    .iter()
                    .map(|n| json!([n.tick as u32 + first, n.len, n.pitch, n.vel]))
                    .collect();
                ops.push(json!({
                    "op": "edit_notes",
                    "pattern": pattern,
                    "channel": channel,
                    "instrument": slots[&track.sound],
                    "add": add,
                }));
            }
            for lane in lanes {
                let add: Vec<Value> = lane.points.iter().map(|p| point(p, first)).collect();
                ops.push(json!({
                    "op": "edit_lane",
                    "pattern": pattern,
                    "channel": channel,
                    "target": lane.target.to_string(),
                    "add": add,
                }));
            }
        }
        while let Some((row, bpm)) = cells.next_if(|c| c.0 < span.start + span.rows) {
            ops.push(json!({
                "op": "set_cell",
                "pattern": pattern,
                "row": row - span.start + offset,
                "channel": free[0],
                "text": { "macro": format!("F{bpm:02X}") },
            }));
        }
    }

    let first_row = places.row;
    let mut report = super::report(
        &file, &parts, &laid, bank, &scale, spans, order, first_row, counts, lost,
    );
    report.tempo_cells = tempo.len();
    let batch = json!({ "op": "batch", "label": "Import MIDI", "ops": ops });
    Ok((batch, report))
}

/// The rows of a quarter note of an open song: what an import wrote down, else its beats.
pub(crate) fn rows_per_quarter(song: &NativeSong) -> u8 {
    let noted = song
        .studio
        .as_ref()
        .and_then(|s| s.ui.get("midi")?.get("rowsPerQuarter")?.as_u64())
        .filter(|n| (1..=32).contains(n));
    noted.map_or(song.song_meter().rows_per_beat.max(1), |n| n as u8)
}

pub(crate) fn number(v: f32) -> f64 {
    (v as f64 * 1e5).round() / 1e5
}

pub(crate) fn point(p: &Point, first: u32) -> Value {
    if p.hold {
        json!([p.tick as u32 + first, number(p.value), "hold"])
    } else {
        json!([p.tick as u32 + first, number(p.value)])
    }
}

/// Whether a track has nothing in any pattern.
pub(crate) fn is_empty(song: &NativeSong, track: usize) -> bool {
    let empty = |t: &NativeTrack| {
        t.clip.is_none()
            && t.lanes.is_none()
            && t.kept_clip().is_none()
            && t.kept_lanes().is_none()
            && t.interpolations.as_ref().is_none_or(Vec::is_empty)
            && t.entries.iter().all(|e| e.is_blank())
    };
    let tracks = song.patterns.iter().filter_map(|p| p.tracks.get(track));
    tracks.into_iter().all(empty)
}

/// The places of the order list the file goes to, those it is made longer by among them.
pub(crate) struct Places {
    pub spans: Vec<Span>,
    /// How many of them the song has already.
    pub there: usize,
    /// The row of the first pattern the file starts at.
    pub row: u64,
}

impl Places {
    pub fn of(
        song: &NativeSong,
        (order, row): (usize, usize),
        end: u64,
        quarter: u8,
        bars_per_pattern: u16,
    ) -> Result<Places, String> {
        let orders = song.sequence.len();
        if order > orders {
            return Err(format!("the song has {orders} positions, not {order}"));
        }
        let mut spans = Vec::new();
        let mut start = 0;
        let mut skip = row as u64;
        for id in &song.sequence[order..] {
            if start >= end {
                break;
            }
            let Some(pattern) = song.pattern_index(id) else {
                continue;
            };
            let rows = song.patterns[pattern].rows as u64;
            if skip >= rows {
                return Err(format!("position {order} has {rows} rows, not {row}"));
            }
            spans.push(Span {
                start,
                rows: rows - skip,
                meter: song.meter(pattern),
                name: String::new(),
            });
            start += rows - skip;
            skip = 0;
        }
        if order == orders && row > 0 {
            return Err("a file added at the end starts at row 0".to_owned());
        }
        let there = spans.len();
        // New patterns of whole bars.
        let meter = song.song_meter();
        let bar = match meter.rows_per_bar as u64 {
            0 => 4 * quarter as u64,
            bar => bar.min(MAX_ROWS),
        };
        let bars = (bars_per_pattern.max(1) as u64).min(MAX_ROWS / bar);
        let new = song.patterns.len()..MAX_PATTERNS;
        let mut new = new.len().min(MAX_PATTERNS - orders);
        while start < end {
            if new == 0 {
                return Err("the file is too long for what the song has left".to_owned());
            }
            new -= 1;
            let left = (end - start).div_ceil(bar);
            let rows = bar * bars.min(left).max(1);
            spans.push(Span {
                start,
                rows,
                meter,
                name: String::new(),
            });
            start += rows;
        }
        Ok(Places {
            spans,
            there,
            row: row as u64,
        })
    }
}

/// The patterns of the order list as the edits leave them.
pub(crate) struct Patterns {
    /// By position.
    order: Vec<usize>,
    /// How often the order list plays each pattern.
    uses: Vec<usize>,
}

impl Patterns {
    pub fn of(song: &NativeSong) -> Patterns {
        let mut uses = vec![0; song.patterns.len()];
        let index = |id: &String| song.pattern_index(id).unwrap_or(0);
        let order: Vec<usize> = song.sequence.iter().map(index).collect();
        for p in &order {
            uses[*p] += 1;
        }
        Patterns { order, uses }
    }

    /// The pattern to write to for a position; a new one past the end of the list.
    /// `write`: there is something to write, so nothing else may play it.
    pub fn at(&mut self, position: usize, span: &Span, write: bool, ops: &mut Vec<Value>) -> usize {
        let new = self.uses.len();
        let Some(pattern) = self.order.get(position).copied() else {
            ops.push(json!({ "op": "new_pattern", "rows": span.rows }));
            ops.push(json!({ "op": "insert_order", "index": position, "pattern": new }));
            self.order.push(new);
            self.uses.push(1);
            return new;
        };
        if !write || self.uses[pattern] < 2 {
            return pattern;
        }
        ops.push(json!({ "op": "duplicate_pattern", "pattern": pattern }));
        ops.push(json!({ "op": "set_order", "index": position, "pattern": new }));
        self.uses[pattern] -= 1;
        self.uses.push(1);
        self.order[position] = new;
        new
    }
}

/// The slot of each sound: one the song has it in, else the next empty one.
pub(crate) fn slots(
    song: &NativeSong,
    sounds: &[BankSound],
    bank: &MidiBank,
    ops: &mut Vec<Value>,
) -> Result<HashMap<BankSound, u32>, String> {
    let mut empty: Vec<u32> = song
        .slots
        .iter()
        .filter(|s| !s.is_filled() && s.instrument_name.is_empty() && s.patch_name.is_empty())
        .map(|s| s.slot)
        .filter(|n| (1..=SLOT_COUNT as u32).contains(n))
        .collect();
    empty.sort_unstable_by(|a, b| b.cmp(a));
    let mut out = HashMap::new();
    for &sound in sounds {
        let (name, patch) = super::slot_patch(bank, sound);
        let slot = match slot_with(song, &patch, &name) {
            Some(slot) => slot,
            None => {
                ops.push(json!({
                    "op": "add_instrument",
                    "name": name,
                    "patch_json": patch,
                    "bank_name": "General MIDI",
                }));
                empty
                    .pop()
                    .ok_or_else(|| format!("all {SLOT_COUNT} instrument slots are in use"))?
            }
        };
        out.insert(sound, slot);
    }
    Ok(out)
}

/// A slot that has this patch already, at full volume.
fn slot_with(song: &NativeSong, patch: &str, name: &str) -> Option<u32> {
    let sound = |text: &str| -> Option<Value> {
        let mut v: Value = serde_json::from_str(text).ok()?;
        v.as_object_mut()?.remove("metadata");
        Some(v)
    };
    let mut wanted = None;
    song.slots
        .iter()
        .filter(|s| s.is_filled() && s.patch_name == name && s.volume_f64() == 1.0)
        .find(|s| {
            let has = song.slot_patch(s.slot).and_then(|text| sound(text));
            has.is_some() && has == *wanted.get_or_insert_with(|| sound(patch))
        })
        .map(|s| s.slot)
}
