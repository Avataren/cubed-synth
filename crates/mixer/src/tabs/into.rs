//! A tab into an open song, as the edits that put it there.

use cubed_tab::tab::Fretboard;
use cubed_tracker::native::{NativeSong, Note, NoteClip, Target, MAX_CELLS, MAX_TRACKS};
use serde_json::{json, Value};

use super::lay::{self, Counts, Laid, Room};
use super::music::Music;
use super::plan::{self, Plan};
use super::{ImportOptions, TabReport};
use crate::midi::MidiBank;
use crate::songs::midi_import::grid;
use crate::songs::midi_import::into::{is_empty, number, point, slots, Patterns, Places};
use crate::songs::midi_import::read::Losses;

pub(super) fn batch(
    song: &NativeSong,
    music: &Music,
    parts: &[usize],
    (order, row): (usize, usize),
    options: &ImportOptions,
    bank: &MidiBank,
) -> Result<(Value, TabReport), String> {
    let quarter = music.rows_per_quarter();
    let (pieces, end) = Plan::unrolled(music);
    let rows = end.div_ceil(240).max(1);
    let places = Places::of(song, (order, row), rows, quarter, options.bars_per_pattern)?;
    let spans = &places.spans;

    let channels = channels(song, parts, options)?;
    let new: u64 = spans[places.there..].iter().map(|s| s.rows).sum();
    let rows = new + song.patterns.iter().map(|p| p.rows as u64).sum::<u64>();
    if rows * MAX_TRACKS as u64 > MAX_CELLS as u64 {
        return Err("the tab is too long for what the song has left".to_owned());
    }
    let mut counts = Counts::default();
    let mut room = Room::beside(song.note_and_point_count());
    let mut laid: Vec<Laid> = Vec::with_capacity(parts.len());
    for part in parts {
        laid.push(lay::lay(
            music,
            *part,
            &pieces,
            spans,
            bank,
            &mut room,
            &mut counts,
        ));
    }
    let names = super::names(music, &laid, bank);
    let mut warnings = Vec::new();

    let mut ops: Vec<Value> = Vec::new();
    let last = channels.iter().max().copied().unwrap_or(0);
    if last >= song.track_count() {
        ops.push(json!({ "op": "set_channels", "count": last + 1 }));
    }
    // A track that is written over keeps its name, its levels and its instrument.
    let over = options.channel;
    let own = over.and_then(|channel| instrument(song, channel));
    for ((track, channel), name) in laid.iter_mut().zip(&channels).zip(&names) {
        if over.is_none() {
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
        let Some(board) = &music.parts[track.part].board else {
            continue;
        };
        match song.fretboard(*channel) {
            None => ops.push(set_board(*channel, board)),
            Some(own) if own == board => {}
            Some(own) => warnings.extend(refinger(own, track)),
        }
    }
    let sounds = match own {
        Some(_) => Vec::new(),
        None => super::sounds(&laid),
    };
    let slots = slots(song, &sounds, bank, &mut ops)?;

    let tempos = plan::tempos(music, &pieces);
    let mut losses = Losses::default();
    let rows = spans.last().map_or(0, |s| s.start + s.rows);
    let mut tempo = Vec::new();
    if options.tempo {
        let speed = Some(song.initial_speed);
        let plan = plan::tempo(&tempos, quarter, rows, speed, &mut losses);
        tempo = plan.cells;
        if tempo.is_empty() {
            tempo.push((0, plan.bpm.round() as u8));
        }
        super::out_of_range(music, &losses, &pieces, &mut counts);
    } else {
        let bar = music.bars.iter().position(|b| !b.tempos.is_empty());
        let changes = music.bars.iter().map(|b| b.tempos.len()).sum();
        counts.lose("tempo changes", changes, bar.unwrap_or(0));
    }
    // Bars that are not as long as the song's.
    let mut before = None;
    for piece in &pieces {
        let bar = &music.bars[piece.bar];
        let meter = spans[grid::span_at(spans, piece.start)].meter;
        let rows = bar.length().to_f64() * quarter as f64;
        let here = Some((bar.beats, bar.unit));
        if before != here && (rows - meter.rows_per_bar as f64).abs() > 1e-6 {
            counts.lose("time signatures", 1, piece.bar);
        }
        before = here;
    }

    // A pattern is changed only where it is played here and nowhere else.
    let mut patterns = Patterns::of(song);
    let mut done = vec![0; laid.len()];
    let mut cells = tempo.iter().peekable();
    for (at, span) in spans.iter().enumerate() {
        let offset = if at == 0 { places.row } else { 0 };
        let first = offset * 240;
        // The notes that are written over, where the tab is.
        let long = end.saturating_sub(span.start * 240).min(span.rows * 240);
        let clip = over.and_then(|channel| {
            let id = song.sequence.get(order + at)?;
            let track = song.patterns[song.pattern_index(id)?].tracks.get(channel)?;
            track.clip.clone()
        });
        let hit = |n: &Note| (first..first + long).contains(&(n.tick as u64));
        let cleared = clip.as_deref().is_some_and(|c| c.notes.iter().any(hit));
        let mut lies = laid.iter().zip(&done);
        let has = cleared
            || lies.any(|(t, next)| t.cells.get(*next).is_some_and(|c| c.span == at))
            || cells.peek().is_some_and(|c| c.0 < span.start + span.rows);
        let pattern = patterns.at(order + at, span, has, &mut ops);
        if let Some(clip) = clip.as_deref().filter(|_| cleared) {
            write_over(clip, (pattern, channels[0]), first, &hit, &mut ops);
        }
        for (i, track) in laid.iter().enumerate() {
            let Some(cell) = track.cells.get(done[i]).filter(|c| c.span == at) else {
                continue;
            };
            done[i] += 1;
            let channel = channels[i];
            if !cell.notes.is_empty() {
                let there = clip.as_ref().map(|c| c.instrument as u32).or(own);
                let instrument = there.or_else(|| slots.get(&cell.sound).copied());
                let add = cell.notes.iter().map(|n| note(n, first as u32));
                ops.push(json!({
                    "op": "edit_notes",
                    "pattern": pattern,
                    "channel": channel,
                    "instrument": instrument,
                    "add": add.collect::<Vec<Value>>(),
                }));
                // (A clip that was taken away was told as much of the velocity.)
                if let Some(clip) = clip.as_deref().filter(|c| cleared && c.touch != 1.0) {
                    ops.push(json!({
                        "op": "set_clip",
                        "pattern": pattern,
                        "channel": channel,
                        "touch": number(clip.touch),
                    }));
                }
            }
            let levels = over.is_none();
            let lanes = cell.lanes.iter();
            for lane in lanes.filter(|l| levels || l.target == Target::Pitch) {
                let add = lane.points.iter().map(|p| point(p, first as u32));
                ops.push(json!({
                    "op": "edit_lane",
                    "pattern": pattern,
                    "channel": channel,
                    "target": lane.target.to_string(),
                    "add": add.collect::<Vec<Value>>(),
                }));
            }
        }
        while let Some((row, bpm)) = cells.next_if(|c| c.0 < span.start + span.rows) {
            ops.push(json!({
                "op": "set_cell",
                "pattern": pattern,
                "row": row - span.start + offset,
                "channel": channels[0],
                "text": { "macro": format!("F{bpm:02X}") },
            }));
        }
    }

    let place = |bar: usize| {
        let tick = pieces.iter().find(|p| p.bar == bar)?.start;
        let span = grid::span_at(spans, tick);
        let row = tick / 240 - spans[span].start + if span == 0 { places.row } else { 0 };
        Some((order + span, row as usize))
    };
    let mut report = super::report(music, parts, &laid, bank, counts, place);
    report.names = names;
    report.tracks = channels;
    report.warnings.extend(warnings);
    if !music.order.iter().copied().eq(0..music.bars.len()) {
        let what = "The repeats are written out, as the song has its own order.";
        report.warnings.push(what.to_owned());
    }
    report.import.patterns = spans.len();
    report.import.instruments = sounds.len().max(1);
    report.import.tempo_cells = tempo.len();
    report.import.seconds = plan::seconds(music, &tempos, &pieces);
    let batch = json!({ "op": "batch", "label": "Import tab", "ops": ops });
    Ok((batch, report))
}

/// Takes the notes of a clip away that are hit. (By their ids they could not be found in a copy
/// of the pattern, so all go and the others come back.)
fn write_over(
    clip: &NoteClip,
    (pattern, channel): (usize, usize),
    first: u64,
    hit: &dyn Fn(&Note) -> bool,
    ops: &mut Vec<Value>,
) {
    ops.push(json!({ "op": "clear_clip", "pattern": pattern, "channel": channel }));
    let mut keep: Vec<Value> = Vec::new();
    for n in clip.notes.iter().filter(|n| !hit(n)) {
        let mut n = *n;
        // One from before the tab ends where that begins.
        if (n.tick as u64) < first && n.end() as u64 > first {
            n.len = (first - n.tick as u64) as u16;
        }
        keep.push(note(&n, 0));
    }
    if !keep.is_empty() {
        ops.push(json!({
            "op": "edit_notes",
            "pattern": pattern,
            "channel": channel,
            "instrument": clip.instrument,
            "add": keep,
        }));
    }
}

/// The tracks of the song that the parts go to.
fn channels(
    song: &NativeSong,
    parts: &[usize],
    options: &ImportOptions,
) -> Result<Vec<usize>, String> {
    if let Some(channel) = options.channel {
        if parts.len() != 1 {
            return Err(format!(
                "one track of the tab goes on a track of the song, and here are {}: choose one",
                parts.len()
            ));
        }
        if channel >= MAX_TRACKS {
            return Err(format!(
                "a song has {MAX_TRACKS} tracks, not {}",
                channel + 1
            ));
        }
        return Ok(vec![channel]);
    }
    let free: Vec<usize> = (0..MAX_TRACKS).filter(|t| is_empty(song, *t)).collect();
    match free.len() {
        0 => Err(format!("all {MAX_TRACKS} tracks of the song are in use")),
        n if n < parts.len() => Err(format!(
            "the tab has {} tracks, and the song has room for {n} more: choose some",
            parts.len()
        )),
        _ => Ok(free[..parts.len()].to_vec()),
    }
}

/// The instrument that the notes of a track have, if there are any.
fn instrument(song: &NativeSong, channel: usize) -> Option<u32> {
    let mut tracks = song.patterns.iter().filter_map(|p| p.tracks.get(channel));
    let clip = tracks.find_map(|t| t.clip.as_ref())?;
    Some(clip.instrument as u32)
}

fn set_board(channel: usize, board: &Fretboard) -> Value {
    json!({
        "op": "set_fretboard",
        "channel": channel,
        "tuning": board.tuning,
        "capo": board.capo,
        "frets": board.frets,
    })
}

/// The notes of a tab on a track that is tuned otherwise: they keep their pitches, and the
/// strings that have them. A warning for the others.
fn refinger(own: &Fretboard, laid: &mut Laid) -> Option<String> {
    let mut lost = 0;
    for note in laid.cells.iter_mut().flat_map(|c| &mut c.notes) {
        if note.play.string != 0 && own.held(note.pitch, &note.play).is_none() {
            note.play.string = 0;
            lost += 1;
        }
    }
    (lost > 0).then(|| {
        format!(
            "The track is tuned otherwise than the tab: {lost} notes keep their pitch and have \
             no string yet."
        )
    })
}

/// A note as an operation adds it.
fn note(n: &Note, first: u32) -> Value {
    let mut v = json!({
        "tick": n.tick as u32 + first,
        "len": n.len,
        "pitch": n.pitch,
        "vel": n.vel,
    });
    if n.mute {
        v["mute"] = json!(true);
    }
    if !n.play.is_plain() {
        v["play"] = n.play.to_json();
    }
    v
}
