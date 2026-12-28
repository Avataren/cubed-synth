//! A tab as a song of its own.

use std::sync::Arc;

use cubed_tracker::native::{
    Lanes, NativeEntry, NativePattern, NativeSong, NoteClip, SongTab, Studio, TabTrack, SLOT_COUNT,
};
use serde_json::json;

use super::lay::{self, Counts, Laid, Room};
use super::music::Music;
use super::plan::{self, Plan};
use super::{ImportOptions, Imported};
use crate::midi::MidiBank;
use crate::songs::midi_import::grid;
use crate::songs::midi_import::new::{fill_slots, output, set_tempo};
use crate::songs::midi_import::read::{BankSound, Losses};

/// The bars at which a part has another sound than before. One within a bar parts that bar from
/// those around it.
fn sound_changes(music: &Music, parts: &[usize]) -> Vec<usize> {
    let mut out = Vec::new();
    for part in parts {
        for (tick, _) in music.parts[*part].programs().iter().skip(1) {
            let bar = music.bar_at(*tick);
            out.push(bar);
            if music.starts[bar] < *tick {
                out.push(bar + 1);
            }
        }
    }
    out
}

pub(super) fn song(
    music: &Music,
    parts: &[usize],
    options: &ImportOptions,
    bank: &MidiBank,
) -> Result<Imported, String> {
    let mut counts = Counts::default();
    let changes = sound_changes(music, parts);
    let bars = options.bars_per_pattern as usize;
    let plan = Plan::once(music, bars, &changes, parts.len());
    if plan.spans.is_empty() {
        return Err("the first bar is longer than a song can be".to_owned());
    }
    let last = music.bars.len().saturating_sub(plan.cut);
    counts.lose("bars past the longest song", plan.cut, last);
    let uneven = "bars that end between two rows (a little silence is after them)";
    counts.lose(uneven, plan.uneven, 0);
    let mut room = Room::beside((0, 0));
    let mut laid: Vec<Laid> = Vec::with_capacity(parts.len());
    for part in parts {
        let (pieces, spans) = (&plan.pieces, &plan.spans);
        laid.push(lay::lay(
            music,
            *part,
            pieces,
            spans,
            bank,
            &mut room,
            &mut counts,
        ));
    }

    let quarter = music.rows_per_quarter();
    let tempos = plan::tempos(music, &plan.pieces);
    let mut losses = Losses::default();
    let mut tempo = plan::tempo(&tempos, quarter, plan.rows(), None, &mut losses);
    plan::again(&plan, &mut tempo);
    super::out_of_range(music, &losses, &plan.pieces, &mut counts);

    let mut song = NativeSong::empty();
    let title = [&music.title, &options.name];
    if let Some(title) = title.into_iter().find(|t| !t.trim().is_empty()) {
        song.title = title.trim().to_owned();
    }
    let author = [&music.artist, &music.copyright];
    if let Some(author) = author.into_iter().find(|a| !a.is_empty()) {
        song.author = author.clone();
    }
    set_tempo(&mut song, &tempo);
    let mut sounds = super::sounds(&laid);
    sounds.truncate(SLOT_COUNT);
    fill_slots(&mut song, &sounds, bank);

    let meter = grid::common_meter(&plan.spans);
    let names = super::names(music, &laid, bank);
    song.patterns = Vec::with_capacity(plan.spans.len());
    let mut next = vec![0; laid.len()];
    let mut cells = tempo.cells.iter().peekable();
    for (at, span) in plan.spans.iter().enumerate() {
        let id = format!("pattern-{}", at + 1);
        let mut p = NativePattern::new(id, &span.name, span.rows as u32, laid.len());
        if span.meter != meter {
            p.meter = Some(span.meter);
        }
        for (i, track) in laid.iter().enumerate() {
            let out = &mut p.tracks[i];
            out.name = names[i].clone();
            let Some(cell) = track.cells.get(next[i]).filter(|c| c.span == at) else {
                continue;
            };
            next[i] += 1;
            if !cell.notes.is_empty() {
                let mut clip = NoteClip::new(slot(&sounds, cell.sound));
                clip.notes = cell.notes.clone();
                out.clip = Some(Arc::new(clip));
            }
            if !cell.lanes.is_empty() {
                out.lanes = Some(Arc::new(Lanes {
                    list: cell.lanes.clone(),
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
    let id = |span: &usize| song.patterns[*span].id.clone();
    song.sequence = plan.order.iter().map(id).collect();
    song.current_pattern_id = song.sequence.first().cloned();
    song.pattern_rows = plan.spans.first().map_or(64, |s| s.rows as u32);

    let mut studio = Studio {
        meter: Some(meter),
        tracks: laid.iter().map(|t| Some(t.strip)).collect(),
        output: Some(output(bank)),
        ..Studio::default()
    };
    // (As a MIDI file's: what a quarter note is.)
    studio
        .ui
        .insert("midi".to_owned(), json!({ "rowsPerQuarter": quarter }));
    song.studio = Some(Arc::new(studio));
    let boards = laid.iter().enumerate().filter_map(|(track, l)| {
        Some(TabTrack {
            track: track as u8,
            board: music.parts[l.part].board.clone()?,
            rev: 0,
        })
    });
    let tab = SongTab {
        tracks: boards.collect(),
    };
    if !tab.is_empty() {
        song.tab = Some(Arc::new(tab));
    }
    song.normalize();

    let place = |bar: usize| {
        let tick = plan.tick_of(bar)?;
        let span = grid::span_at(&plan.spans, tick);
        let order = plan.order.iter().position(|s| *s == span)?;
        let row = tick / 240 - plan.spans[span].start;
        Some((order, row as usize))
    };
    let mut report = super::report(music, parts, &laid, bank, counts, place);
    report.names = names;
    report.tracks = (0..laid.len()).collect();
    report.import.title = song.title.clone();
    report.import.patterns = plan.spans.len();
    report.import.instruments = sounds.len();
    report.import.tempo_cells = tempo.cells.len();
    report.import.seconds = plan::seconds(music, &tempos, &plan.pieces);
    Ok(Imported { song, report })
}

/// The slot of a sound; the first for one that found none.
fn slot(sounds: &[BankSound], sound: BankSound) -> u8 {
    sounds.iter().position(|s| *s == sound).unwrap_or(0) as u8 + 1
}
