//! MIDI files as native songs one can edit: clips of notes, automation lanes, patches from
//! the General MIDI bank with their `playing`. No engine is built and nothing is played.
//!
//! * [`midi_song_info`] says what is in a file, for a sheet that asks which tracks to take.
//! * [`import_midi`] makes a new song of it.
//! * [`import_midi_into`] makes the edit that puts it into an open song at a row.
//! * [`midi_notes`] gives the bare notes of each track, for one clip.

pub(crate) mod grid;
pub(crate) mod into;
pub(crate) mod new;
pub(crate) mod read;
mod tracks;

use std::collections::HashMap;

use cubed_midi::gm;
use cubed_tracker::native::NativeSong;
use serde_json::{json, Value};

use self::grid::Span;
pub(crate) use self::into::rows_per_quarter;
use self::read::{BankSound, Losses, Part, Read, Scale, TICKS_PER_ROW};
use self::tracks::{Counts, Track};
use crate::midi::{kit_name, MidiBank};

/// How a file is made into a song.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportOptions {
    /// Rows of a quarter note: 2, 3, 4, 6 or 8. (An open song has its own.)
    pub rows_per_beat: u8,
    /// Bars of a pattern, 1 to 64; fewer where they pass 256 rows. (A new song's only.)
    pub bars_per_pattern: u16,
    /// The tracks to take, by [`MidiTrackInfo::index`]; all of them without.
    pub tracks: Option<Vec<usize>>,
    /// Into an open song: the file's tempo too.
    pub tempo: bool,
}

impl Default for ImportOptions {
    fn default() -> ImportOptions {
        ImportOptions {
            rows_per_beat: 4,
            bars_per_pattern: 4,
            tracks: None,
            tempo: false,
        }
    }
}

/// What is in a MIDI file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiSongInfo {
    /// Empty if the file has none.
    pub title: String,
    pub seconds: f64,
    pub bars: usize,
    pub notes: usize,
    /// The slowest and the fastest tempo that notes play at, in quarters a minute.
    pub tempo_min: f64,
    pub tempo_max: f64,
    /// The time signatures in the order they first come, each once.
    pub meters: Vec<(u8, u16)>,
    pub tracks: Vec<MidiTrackInfo>,
}

/// One part of a file: the notes of one of its tracks on one channel with one sound.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiTrackInfo {
    /// For [`ImportOptions::tracks`].
    pub index: usize,
    /// The file's name for it, else its sound's.
    pub name: String,
    /// 1 to 16.
    pub channel: u8,
    pub drums: bool,
    /// The program or kit the file asks for, 0 to 127, and its bank.
    pub program: u8,
    pub bank: (u8, u8),
    /// The sound of the bank that plays it.
    pub sound: String,
    pub notes: usize,
}

/// What an import made, and what it could not keep.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    pub title: String,
    pub tracks: usize,
    /// Notes in the clips. With `dropped` and less `split` it is what the file has.
    pub notes: usize,
    pub patterns: usize,
    /// Slots of the song that the notes play.
    pub instruments: usize,
    pub lanes: usize,
    pub points: usize,
    pub tempo_cells: usize,
    pub seconds: f64,
    /// Notes begun again in the middle because one can not be so long.
    pub split: usize,
    /// Notes that end earlier than in the file because the same key is struck again.
    pub shortened: usize,
    /// Notes left out; `lost` says why.
    pub dropped: usize,
    pub lost: Vec<Lost>,
    pub replaced: Vec<Replaced>,
}

/// Something of a file that the song does not have, or of a song that the file does not.
#[derive(Clone, Debug, PartialEq)]
pub struct Lost {
    /// In words: `poly pressure`.
    pub what: String,
    pub count: usize,
    /// The first place: a position of the order list and a row. None for what has none.
    pub at: Option<(usize, usize)>,
}

/// A sound the bank does not have, and what plays instead.
#[derive(Clone, Debug, PartialEq)]
pub struct Replaced {
    pub program: u8,
    pub bank: (u8, u8),
    pub wanted: String,
    pub got: String,
}

/// A file as a new song.
#[derive(Clone, Debug)]
pub struct Imported {
    pub song: NativeSong,
    pub report: ImportReport,
}

/// The notes of one part of a file ([`midi_notes`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiNotes {
    pub about: MidiTrackInfo,
    /// `[tick, len, pitch, velocity]` from the file's start, 240 ticks a row; by tick.
    pub notes: Vec<[u32; 4]>,
}

/// What is in a file. The error is for a person.
pub fn midi_song_info(bytes: &[u8]) -> Result<MidiSongInfo, String> {
    let bank = MidiBank::general_midi();
    let file = read::read(bytes, bank)?;
    // Bars do not depend on how many rows they have.
    let scale = Scale::new(file.division, 4);
    let end = end_row(&file, &file.parts, &scale);
    let tempos = file.tempos.iter().enumerate();
    let last = file.parts.iter().flat_map(|p| &p.notes).map(|n| n.off);
    let last = last.max().unwrap_or(0).max(1);
    let bpm = tempos
        .filter(|(i, t)| *i == 0 || t.0 < last)
        .map(|(_, t)| 60e6 / t.1 as f64);
    let round = |x: f64| (x * 1e3).round() / 1e3;
    Ok(MidiSongInfo {
        title: file.title.clone().unwrap_or_default(),
        seconds: round(scale.seconds(&file.tempo, end)),
        bars: grid::bars(&file, &scale, end),
        notes: file.parts.iter().map(|p| p.notes.len()).sum(),
        tempo_min: round(bpm.clone().fold(f64::INFINITY, f64::min)),
        tempo_max: round(bpm.fold(0.0, f64::max)),
        meters: grid::signatures(&file, &scale, end),
        tracks: about(&file, bank),
    })
}

/// The bare notes of every part of a file, pedals held into their lengths. In the order of
/// [`MidiSongInfo::tracks`].
pub fn midi_notes(bytes: &[u8], rows_per_beat: u8) -> Result<Vec<MidiNotes>, String> {
    check_rows(rows_per_beat)?;
    let bank = MidiBank::general_midi();
    let file = read::read(bytes, bank)?;
    let scale = Scale::new(file.division, rows_per_beat);
    let tick = |midi: u64| u32::try_from(scale.tick(midi)).ok();
    let about = about(&file, bank);
    Ok(about
        .into_iter()
        .zip(&file.parts)
        .map(|(about, part)| MidiNotes {
            about,
            notes: part
                .notes
                .iter()
                .filter_map(|n| {
                    let on = tick(n.on)?;
                    let len = tick(n.off).unwrap_or(u32::MAX).saturating_sub(on).max(1);
                    Some([on, len, n.key as u32, n.vel as u32])
                })
                .collect(),
        })
        .collect())
}

/// A file as a new song. `name` is for a file without a title.
pub fn import_midi(bytes: &[u8], name: &str, options: &ImportOptions) -> Result<Imported, String> {
    check_rows(options.rows_per_beat)?;
    if !(1..=64).contains(&options.bars_per_pattern) {
        return Err(format!(
            "a pattern has 1 to 64 bars, not {}",
            options.bars_per_pattern
        ));
    }
    let bank = MidiBank::general_midi();
    let file = read::read(bytes, bank)?;
    let parts = wanted(&file, options)?;
    Ok(new::song(file, parts, name, options, bank))
}

/// The edit that puts a file into an open song from a row on: one `batch` for
/// `NativeDoc::apply`, so one undo step, all or nothing. `at`: position of the order list, row.
///
/// Each part goes on a track that is empty in the whole song, or on a new one. Patterns are
/// added where the order list ends, and one that is played elsewhere too is copied first.
/// What the song has already, its tempo, meter and output stage among it, stays; with
/// [`ImportOptions::tempo`] the file's tempo is written into cells. An instrument the song
/// has already is used again.
pub fn import_midi_into(
    song: &NativeSong,
    bytes: &[u8],
    at: (usize, usize),
    options: &ImportOptions,
) -> Result<(Value, ImportReport), String> {
    let bank = MidiBank::general_midi();
    let file = read::read(bytes, bank)?;
    let parts = wanted(&file, options)?;
    into::batch(song, file, parts, at, options, bank)
}

pub(crate) fn check_rows(rows_per_beat: u8) -> Result<(), String> {
    if [2, 3, 4, 6, 8].contains(&rows_per_beat) {
        Ok(())
    } else {
        Err(format!(
            "a beat can have 2, 3, 4, 6 or 8 rows, not {rows_per_beat}"
        ))
    }
}

/// The parts the options ask for.
fn wanted(file: &Read, options: &ImportOptions) -> Result<Vec<Part>, String> {
    let parts = match &options.tracks {
        None => file.parts.clone(),
        Some(chosen) => {
            if let Some(i) = chosen.iter().find(|i| **i >= file.parts.len()) {
                return Err(format!(
                    "the file has no track {i} ({} with notes, from 0)",
                    file.parts.len()
                ));
            }
            let parts = file.parts.iter().enumerate();
            parts
                .filter(|(i, _)| chosen.contains(i))
                .map(|(_, p)| p.clone())
                .collect()
        }
    };
    if parts.is_empty() {
        return Err("there are no notes to import".to_owned());
    }
    Ok(parts)
}

/// The row a song of these parts ends at: with its last note, or with the file if that goes
/// on for a little (a loop's last bar).
fn end_row(file: &Read, parts: &[Part], scale: &Scale) -> u64 {
    const MOST_REST_QUARTERS: u64 = 16;
    let last = parts.iter().flat_map(|p| &p.notes).map(|n| n.off).max();
    let last = scale.tick(last.unwrap_or(0));
    let rest = MOST_REST_QUARTERS * scale.rows_per_quarter as u64 * TICKS_PER_ROW;
    let end = scale
        .tick(file.end)
        .min(last.saturating_add(rest))
        .max(last);
    end.div_ceil(TICKS_PER_ROW).max(1)
}

/// What the parts are, for a list.
fn about(file: &Read, bank: &MidiBank) -> Vec<MidiTrackInfo> {
    let names = names(
        file,
        bank,
        file.parts.iter().map(|p| (p.track, p.line, p.sound)),
    );
    file.parts
        .iter()
        .zip(names)
        .enumerate()
        .map(|(index, (p, name))| MidiTrackInfo {
            index,
            name,
            channel: file.lines[p.line].channel + 1,
            drums: matches!(p.sound, BankSound::Kit(_)),
            program: p.program,
            bank: p.bank,
            sound: sound_name(bank, p.sound),
            notes: p.notes.len(),
        })
        .collect()
}

pub(crate) fn sound_name(bank: &MidiBank, sound: BankSound) -> String {
    match sound {
        BankSound::Program(i) => bank.programs()[i].name.clone(),
        BankSound::Kit(i) => kit_name(&bank.kits()[i]),
    }
}

/// What tracks are called: as the file calls theirs, with the sound where several have one
/// name, else as their sound, with the channel where two sound the same. `tracks`: the
/// file's track, the line and the sound of each.
fn names(
    file: &Read,
    bank: &MidiBank,
    tracks: impl Iterator<Item = (usize, usize, BankSound)> + Clone,
) -> Vec<String> {
    let mut shared = vec![0usize; file.names.len()];
    for (track, ..) in tracks.clone() {
        shared[track] += 1;
    }
    let names = tracks.clone().map(|(track, _, sound)| {
        let sound = sound_name(bank, sound);
        match &file.names[track] {
            // (The name of a file's only track is the song's.)
            Some(name) if shared[track] == 1 && file.names.len() > 1 => name.clone(),
            Some(name) if file.names.len() > 1 => format!("{name} ({sound})"),
            _ => sound,
        }
    });
    let names: Vec<String> = names.collect();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for name in &names {
        *count.entry(name).or_default() += 1;
    }
    let numbered = names.iter().zip(tracks).map(|(name, (_, line, _))| {
        if count[name.as_str()] > 1 {
            format!("{name}, channel {}", file.lines[line].channel + 1)
        } else {
            name.clone()
        }
    });
    numbered.collect()
}

/// The slot patches a song needs: each sound once, in the order of the tracks.
fn sounds(tracks: &[Track]) -> Vec<BankSound> {
    let mut out: Vec<BankSound> = Vec::new();
    for t in tracks {
        if !out.contains(&t.sound) {
            out.push(t.sound);
        }
    }
    out
}

/// A sound's name and the patch for a slot.
pub(crate) fn slot_patch(bank: &MidiBank, sound: BankSound) -> (String, String) {
    let patch = match sound {
        BankSound::Program(i) => bank.song_patch(&bank.programs()[i]),
        BankSound::Kit(i) => bank.kit_patch(&bank.kits()[i]),
    };
    (sound_name(bank, sound), patch)
}

/// What a report says of the tracks: of parts that were asked for, the counts, the losses
/// with their places and the sounds that stand in for others.
#[allow(clippy::too_many_arguments)]
fn report(
    file: &Read,
    parts: &[Part],
    tracks: &[Track],
    bank: &MidiBank,
    scale: &Scale,
    spans: &[Span],
    first_order: usize,
    first_row: u64,
    counts: Counts,
    mut lost: Losses,
) -> ImportReport {
    lost.merge(&file.lost);
    let mut lines: Vec<usize> = parts.iter().map(|p| p.line).collect();
    lines.sort_unstable();
    lines.dedup();
    for line in lines {
        lost.merge(&file.lines[line].lost);
    }
    let mut replaced: Vec<Replaced> = Vec::new();
    for p in parts {
        let one = match p.sound {
            BankSound::Kit(i) => {
                let kit = &bank.kits()[i];
                for n in p.notes.iter().filter(|n| kit.drum(n.key).is_none()) {
                    lost.add(read::Loss::NoDrum, n.on);
                }
                (kit.program != p.program).then(|| Replaced {
                    program: p.program,
                    bank: p.bank,
                    wanted: format!("Drum kit {}", p.program),
                    got: kit_name(kit),
                })
            }
            BankSound::Program(i) => {
                let program = &bank.programs()[i];
                let there = program.program == p.program && program.banks.contains(&p.bank);
                (!there).then(|| Replaced {
                    program: p.program,
                    bank: p.bank,
                    wanted: format!(
                        "{} of bank {}/{}",
                        gm::program_name(p.program),
                        p.bank.0,
                        p.bank.1
                    ),
                    got: program.name.clone(),
                })
            }
        };
        if let Some(one) = one.filter(|one| !replaced.contains(one)) {
            replaced.push(one);
        }
    }
    let lost = lost
        .iter()
        .map(|(what, count, tick)| {
            let at = grid::span_at(spans, scale.tick(tick));
            let place = spans.get(at).map(|span| {
                let row = (scale.tick(tick) / TICKS_PER_ROW).saturating_sub(span.start);
                let row = row.min(span.rows - 1) + if at == 0 { first_row } else { 0 };
                (first_order + at, row as usize)
            });
            Lost {
                what: what.text(),
                count,
                at: place,
            }
        })
        .collect();
    let end = spans.last().map_or(0, |s| s.start + s.rows);
    ImportReport {
        title: file.title.clone().unwrap_or_default(),
        tracks: tracks.len(),
        notes: tracks.iter().map(Track::notes).sum(),
        patterns: spans.len(),
        instruments: sounds(tracks).len(),
        lanes: tracks.iter().map(|t| t.lanes().count()).sum(),
        points: tracks
            .iter()
            .flat_map(Track::lanes)
            .map(|l| l.points.len())
            .sum(),
        tempo_cells: 0,
        seconds: (scale.seconds(&file.tempo, end) * 1e3).round() / 1e3,
        split: counts.split,
        shortened: counts.shortened,
        dropped: counts.dropped,
        lost,
        replaced,
    }
}

impl MidiSongInfo {
    /// `{title, seconds, bars, notes, tempo_min, tempo_max, meters = {{3, 4}}, tracks}`.
    pub fn to_json(&self) -> Value {
        json!({
            "title": self.title,
            "seconds": self.seconds,
            "bars": self.bars,
            "notes": self.notes,
            "tempo_min": self.tempo_min,
            "tempo_max": self.tempo_max,
            "meters": self.meters,
            "tracks": self.tracks.iter().map(MidiTrackInfo::to_json).collect::<Vec<_>>(),
        })
    }
}

impl MidiTrackInfo {
    /// `{index, name, channel, drums, program, bank = {msb, lsb}, sound, notes}`.
    pub fn to_json(&self) -> Value {
        json!({
            "index": self.index,
            "name": self.name,
            "channel": self.channel,
            "drums": self.drums,
            "program": self.program,
            "bank": [self.bank.0, self.bank.1],
            "sound": self.sound,
            "notes": self.notes,
        })
    }
}

impl MidiNotes {
    pub const STRIDE: usize = 4;

    /// As [`MidiTrackInfo::to_json`], with `count`, and in `notes` the flat numbers `tick, len,
    /// pitch, vel` of each (`stride` = 4).
    pub fn to_json(&self) -> Value {
        let mut v = self.about.to_json();
        v["count"] = json!(self.notes.len());
        v["stride"] = json!(Self::STRIDE);
        v["notes"] = self.notes.iter().flatten().copied().collect();
        v
    }
}

impl ImportReport {
    pub fn to_json(&self) -> Value {
        json!({
            "title": self.title,
            "tracks": self.tracks,
            "notes": self.notes,
            "patterns": self.patterns,
            "instruments": self.instruments,
            "lanes": self.lanes,
            "points": self.points,
            "tempo_cells": self.tempo_cells,
            "seconds": self.seconds,
            "split": self.split,
            "shortened": self.shortened,
            "dropped": self.dropped,
            "lost": self.lost.iter().map(Lost::to_json).collect::<Vec<_>>(),
            "replaced": self.replaced.iter().map(Replaced::to_json).collect::<Vec<_>>(),
        })
    }
}

impl Lost {
    /// `{what, count}`, with `order` and `row` if it has a place.
    pub fn to_json(&self) -> Value {
        let mut v = json!({ "what": self.what, "count": self.count });
        if let Some((order, row)) = self.at {
            v["order"] = json!(order);
            v["row"] = json!(row);
        }
        v
    }
}

impl Replaced {
    pub fn to_json(&self) -> Value {
        json!({
            "program": self.program,
            "bank": [self.bank.0, self.bank.1],
            "wanted": self.wanted,
            "got": self.got,
        })
    }
}
