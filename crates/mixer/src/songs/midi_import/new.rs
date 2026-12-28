//! A file as a song of its own.

use std::sync::Arc;

use cubed_tracker::native::{
    Lanes, NativeEntry, NativePattern, NativeSlot, NativeSong, Number, Output, Studio, MAX_CELLS,
    MAX_TRACKS,
};
use serde_json::{json, Value};

use super::read::{BankSound, Losses, Part, Read, Scale};
use super::{grid, tracks, Counts, ImportOptions, Imported};
use crate::midi::MidiBank;

/// The output stage that makes a song as loud as the MIDI synth plays its file: that has
/// the bank's level at the end, and its pan takes 3 dB from the middle where a track's
/// takes none.
pub(crate) fn output(bank: &MidiBank) -> Output {
    let level = bank.settings().level as f64 / std::f64::consts::SQRT_2;
    Output {
        level: ((level * 1e5).round() / 1e5) as f32,
        limiter: true,
    }
}

pub(super) fn song(
    file: Read,
    parts: Vec<Part>,
    name: &str,
    options: &ImportOptions,
    bank: &MidiBank,
) -> Imported {
    let scale = Scale::new(file.division, options.rows_per_beat);
    let mut counts = Counts::default();
    let mut lost = Losses::default();
    let sources = tracks::sources(parts.clone(), MAX_TRACKS, &scale, &mut counts, &mut lost);
    // A song has so many cells and no more, notes or not.
    let most = (MAX_CELLS / sources.len().max(1)) as u64 - grid::MAX_ROWS;
    let end = super::end_row(&file, &parts, &scale).min(most);
    let spans = grid::spans(&file, &scale, options.bars_per_pattern as u64, end);
    let rows = spans.last().map_or(1, |s| s.start + s.rows);
    let laid = tracks::lay(
        &sources,
        &file.lines,
        &scale,
        &spans,
        tracks::Room::beside((0, 0)),
        &mut counts,
        &mut lost,
    );
    let tempo = grid::tempo(&file.tempos, &file.tempo, &scale, rows, None, &mut lost);

    let mut song = NativeSong::empty();
    let title = file.title.clone().unwrap_or_else(|| name.trim().to_owned());
    if !title.is_empty() {
        song.title = title;
    }
    if let Some(author) = &file.copyright {
        song.author = author.clone();
    }
    set_tempo(&mut song, &tempo);
    let slots = super::sounds(&laid);
    fill_slots(&mut song, &slots, bank);

    let meter = grid::common_meter(&spans);
    let names = super::names(&file, bank, laid.iter().map(|t| (t.track, t.line, t.sound)));
    song.patterns = Vec::with_capacity(spans.len());
    let mut next: Vec<usize> = vec![0; laid.len()];
    let mut cells = tempo.cells.iter().peekable();
    for (at, span) in spans.iter().enumerate() {
        let id = format!("pattern-{}", at + 1);
        let mut p = NativePattern::new(id, &span.name, span.rows as u32, laid.len());
        if span.meter != meter {
            p.meter = Some(span.meter);
        }
        for (i, track) in laid.iter().enumerate() {
            let out = &mut p.tracks[i];
            out.name = names[i].clone();
            let Some((_, notes, lanes)) = track.spans.get(next[i]).filter(|s| s.0 == at) else {
                continue;
            };
            next[i] += 1;
            if !notes.is_empty() {
                let slot = slots.iter().position(|s| *s == track.sound).unwrap_or(0);
                out.clip = Some(Arc::new(tracks::clip(slot as u8 + 1, notes)));
            }
            if !lanes.is_empty() {
                out.lanes = Some(Arc::new(Lanes {
                    list: lanes.clone(),
                    ..Lanes::default()
                }));
            }
        }
        while let Some((row, bpm)) = cells.next_if(|c| c.0 < span.start + span.rows) {
            p.tracks[0].entries.push(NativeEntry {
                macro_: Some(format!("F{bpm:02X}")),
                ..NativeEntry::new((row - span.start) as u32)
            });
        }
        song.patterns.push(Arc::new(p));
    }
    song.sequence = song.patterns.iter().map(|p| p.id.clone()).collect();
    song.current_pattern_id = song.sequence.first().cloned();
    song.pattern_rows = spans.first().map_or(64, |s| s.rows as u32);

    let mut studio = Studio {
        meter: Some(meter),
        tracks: laid.iter().map(|t| Some(t.strip)).collect(),
        output: Some(output(bank)),
        ..Studio::default()
    };
    // What a quarter note is: a meter alone does not say whether six rows are three
    // eighths or one and a half quarters.
    studio.ui.insert(
        "midi".to_owned(),
        json!({ "rowsPerQuarter": options.rows_per_beat }),
    );
    song.studio = Some(Arc::new(studio));
    song.normalize();

    let mut report = super::report(
        &file, &parts, &laid, bank, &scale, &spans, 0, 0, counts, lost,
    );
    report.title = song.title.clone();
    report.tempo_cells = tempo.cells.len();
    Imported { song, report }
}

/// Gives a song the tempo of a plan, but for its cells.
pub(crate) fn set_tempo(song: &mut NativeSong, plan: &grid::TempoPlan) {
    song.bpm = Number::from_f64(plan.bpm).unwrap_or_else(|| Number::from(120));
    if plan.bpm.fract() == 0.0 {
        song.bpm = Number::from(plan.bpm as u32);
    }
    song.initial_speed = plan.speed;
}

/// Puts sounds of the bank into the slots of a new song, the first into slot 1.
pub(crate) fn fill_slots(song: &mut NativeSong, sounds: &[BankSound], bank: &MidiBank) {
    song.patches.clear();
    for (i, sound) in sounds.iter().enumerate() {
        let (name, patch) = super::slot_patch(bank, *sound);
        let id = patch_id(&patch).unwrap_or_else(|| format!("midi_{}", i + 1));
        song.slots[i] = NativeSlot {
            bank_name: "General MIDI".to_owned(),
            patch_id: Some(id.clone()),
            patch_name: name.clone(),
            instrument_name: name,
            source: Some("song".to_owned()),
            instrument_type: Some("synth".to_owned()),
            instrument_format: Some("native".to_owned()),
            volume: Some(Number::from(1)),
            ..NativeSlot::empty(i as u32 + 1)
        };
        song.patches.push((id, Arc::from(patch)));
    }
}

/// The id in a patch's metadata.
fn patch_id(patch: &str) -> Option<String> {
    let patch: Value = serde_json::from_str(patch).ok()?;
    Some(patch.pointer("/metadata/id")?.as_str()?.to_owned())
}
