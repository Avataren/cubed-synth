//! MIDI files as native songs and back: notes, meters, resolutions, controllers, tempo, and
//! files that are broken.

#![cfg(feature = "songs")]

#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::time::{Duration, Instant};

use cubed_midi::file::{Division, Format, TrackEvent};
use cubed_midi::{EventKind, Message, Meta, MidiFile, TextKind, Track};
use cubed_mixer::midi::{MidiBank, SynthOptions};
use cubed_mixer::songs::{
    export_midi, import_midi, import_midi_into, midi_notes, midi_song_info, open_midi,
    open_native_with, ExportOptions, ImportOptions, ImportReport, Imported, NativeBuild,
    SongOptions,
};
use cubed_mixer::Source;
use cubed_tracker::native::{read_cmod_json, to_json, NativeSong, Target, WriteMode};
use midi_songs::{cc, off, on, program};
use serde_json::json;

/// Numbers that look random and are the same every time.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % below.max(1)
    }
}

/// A note anywhere in a song: `(tick, length, pitch, velocity)`.
type Flat = (u64, u64, u8, u8);

/// A track's notes over the whole song, by tick and pitch.
fn notes_of(song: &NativeSong, track: usize) -> Vec<Flat> {
    let mut out = Vec::new();
    let mut start = 0;
    for id in &song.sequence {
        let p = &song.patterns[song.pattern_index(id).unwrap()];
        if let Some(clip) = p.tracks.get(track).and_then(|t| t.clip.as_ref()) {
            for n in &clip.notes {
                out.push((start + n.tick as u64, n.len as u64, n.pitch, n.vel));
            }
        }
        start += p.rows as u64 * 240;
    }
    out.sort();
    out
}

fn all_notes(song: &NativeSong) -> Vec<Vec<Flat>> {
    (0..song.track_count())
        .map(|t| notes_of(song, t))
        .filter(|n| !n.is_empty())
        .collect()
}

fn lost(report: &ImportReport, what: &str) -> usize {
    let found = report.lost.iter().find(|l| l.what == what);
    found.map_or(0, |l| l.count)
}

fn import(file: &MidiFile) -> Imported {
    import_with(file, &ImportOptions::default())
}

fn import_with(file: &MidiFile, options: &ImportOptions) -> Imported {
    let done = import_midi(&file.write(), "a file", options).unwrap();
    check(&done);
    done
}

/// What holds of every import: a file of the song reads back as the same song, and nothing
/// goes missing that the report does not say.
fn check(done: &Imported) {
    let Imported { song, report } = done;
    let text = to_json(song, WriteMode::Lossless).unwrap();
    assert!(
        read_cmod_json(&text).unwrap() == *song,
        "it does not read back as it was written"
    );
    song.check_synth_only().unwrap();
    let (mut notes, mut lanes, mut points, mut cells) = (0, 0, 0, 0);
    for p in &song.patterns {
        assert!((1..=256).contains(&p.rows));
        assert_eq!(p.tracks.len(), report.tracks);
        for t in &p.tracks {
            assert!(t.kept_clip().is_none() && t.kept_lanes().is_none());
            if let Some(clip) = &t.clip {
                notes += clip.notes.len();
                let slot = song.slot_index(clip.instrument as u32).unwrap();
                assert!(song.slots[slot].is_filled());
                // One note at a time on a key.
                let mut ends = [0u32; 128];
                for n in &clip.notes {
                    assert!((n.tick as u32) < p.rows * 240, "a note past its pattern");
                    assert!(n.tick as u32 >= ends[n.pitch as usize]);
                    assert!(n.len > 0 && n.vel > 0);
                    ends[n.pitch as usize] = n.end();
                }
            }
            for lane in t.lanes.iter().flat_map(|l| &l.list) {
                lanes += 1;
                points += lane.points.len();
                assert_eq!(lane.points[0].tick, 0, "a lane says where it starts");
                assert!(lane.points.windows(2).all(|w| w[0].tick < w[1].tick));
                let (min, max, _) = lane.target.range().unwrap();
                for p1 in &lane.points {
                    assert!((min..=max).contains(&p1.value));
                    assert!((p1.tick as u32) < p.rows * 240);
                }
            }
            cells += t.entries.len();
        }
    }
    assert_eq!(notes, report.notes);
    assert_eq!((lanes, points), (report.lanes, report.points));
    assert_eq!(cells, report.tempo_cells);
    assert_eq!(song.patterns.len(), report.patterns);
    assert_eq!(song.sequence.len(), report.patterns);
    let filled = song.slots.iter().filter(|s| s.is_filled()).count();
    assert_eq!(filled, report.instruments);
    assert_eq!(song.patches.len(), report.instruments);
    let json = report.to_json();
    assert_eq!(json["notes"], report.notes);
}

/// The notes a file asks for.
fn strikes(file: &MidiFile) -> usize {
    let events = file.tracks.iter().flat_map(|t| &t.events);
    events
        .filter(|e| {
            matches!(e.kind, EventKind::Message(m) if matches!(m.plain(), Message::NoteOn { .. }))
        })
        .count()
}

/// Notes anywhere, none on a key that sounds.
fn scattered(dice: &mut Dice, count: usize, end: u64, channel: u8) -> (Track, Vec<Flat>) {
    let mut track = Track::new();
    let mut notes = Vec::new();
    let mut free = [0u64; 128];
    for _ in 0..count {
        let key = 20 + dice.next(90) as u8;
        let on = free[key as usize] + dice.next(end / 8);
        let len = 1 + dice.next(end / 6);
        if on + len > end {
            continue;
        }
        free[key as usize] = on + len;
        let vel = 1 + dice.next(127) as u8;
        track.note(on, len, channel, key, vel);
        notes.push((on, len, key, vel));
    }
    notes.sort();
    (track, notes)
}

fn signature(beats: u8, power: u8) -> Meta {
    Meta::TimeSignature {
        numerator: beats,
        denominator_power: power,
        clocks_per_click: 24,
        thirty_seconds_per_quarter: 8,
    }
}

/// Every meter, resolution and row count: the notes are where the file has them, and what an
/// export of the song brings back is the same song.
#[test]
fn notes_go_in_and_out_unchanged_in_every_meter_and_resolution() {
    const METERS: [(u8, u8); 12] = [
        (4, 2),
        (3, 2),
        (2, 1),
        (6, 3),
        (12, 3),
        (5, 2),
        (7, 3),
        (9, 4),
        (1, 2),
        (15, 4),
        (11, 5),
        (4, 0),
    ];
    let mut dice = Dice(0x5EED);
    let mut done = 0;
    for ppq in [
        24u64, 48, 96, 100, 120, 192, 240, 384, 480, 960, 1000, 1024, 32767,
    ] {
        for (i, (beats, power)) in METERS.into_iter().enumerate() {
            let rows = [2u8, 3, 4, 6, 8][(i + done) % 5];
            done += 1;
            let bar = ppq * 4 * beats as u64 / (1 << power);
            let end = bar.max(ppq) * 9;
            let mut first = Track::new();
            first.add(0, Meta::text(TextKind::TrackName, "Round and round"));
            first.add(0, signature(beats, power));
            first.add(0, Meta::bpm(97.0));
            let mut tracks = vec![first];
            let mut wanted: Vec<Vec<Flat>> = Vec::new();
            for channel in [0u8, 3, 9] {
                let (mut track, notes) = scattered(&mut dice, 40, end, channel);
                track.add(
                    0,
                    program(channel, [48, 0, 0, 33, 0, 0, 0, 0, 0, 0][channel as usize]),
                );
                tracks.push(track);
                let scale = |t: u64| (t * 240 * rows as u64 * 2 + ppq) / (2 * ppq);
                let notes = notes.iter().map(|(on, len, key, vel)| {
                    let (a, b) = (scale(*on), scale(on + len));
                    (a, b.saturating_sub(a).max(1), *key, *vel)
                });
                let mut notes: Vec<Flat> = notes.collect();
                // Two that round to the same place: the second is as long as it can be.
                notes.sort();
                wanted.push(notes);
            }
            let file = MidiFile::parallel(ppq as u16, tracks);
            let options = ImportOptions {
                rows_per_beat: rows,
                bars_per_pattern: 1 + (done % 5) as u16,
                ..ImportOptions::default()
            };
            let what = format!("{ppq} ppq, {beats}/{}, {rows} rows", 1 << power);
            let one = import_with(&file, &options);
            assert_eq!(one.report.dropped + one.report.split, 0, "{what}");
            assert_eq!(one.report.notes, strikes(&file), "{what}");
            let got = all_notes(&one.song);
            assert_eq!(got.len(), 3, "{what}");
            for (got, wanted) in got.iter().zip(&wanted) {
                same_notes(got, wanted, &what);
            }

            // Out and in again: the same notes, names, sounds, strips and bars.
            let out = export_midi(&one.song, &ExportOptions::default()).unwrap();
            assert_eq!(out.report.notes, one.report.notes, "{what}");
            // (Fifteen sixteenths are not a whole number of rows of a sixth: no signature
            // says what the song has instead.)
            let whole = (4 * rows as u64 * beats as u64).is_multiple_of(1 << power);
            let lost = &out.report.lost;
            assert!(lost.is_empty() || !whole, "{what}: {lost:?}");
            let two = import_midi(&out.bytes, "again", &options).unwrap();
            check(&two);
            assert_eq!(all_notes(&two.song), got, "{what}");
            assert_eq!(two.song.title, one.song.title);
            assert_eq!(two.song.patches, one.song.patches, "{what}");
            assert_eq!(two.song.bpm, one.song.bpm, "{what}");
            let shape = |s: &NativeSong| {
                s.patterns
                    .iter()
                    .map(|p| (p.rows, p.meter, p.name.clone(), p.tracks[1].name.clone()))
                    .collect::<Vec<_>>()
            };
            if !whole {
                continue;
            }
            assert_eq!(two.song.studio, one.song.studio, "{what}");
            assert_eq!(shape(&two.song), shape(&one.song), "{what}");
        }
    }
}

/// The same notes, but for the end of one that would run into the next of its key when both
/// are rounded.
fn same_notes(got: &[Flat], wanted: &[Flat], what: &str) {
    assert_eq!(got.len(), wanted.len(), "{what}");
    for (g, w) in got.iter().zip(wanted) {
        assert_eq!((g.0, g.2, g.3), (w.0, w.2, w.3), "{what}");
        assert!(g.1.abs_diff(w.1) <= 1, "{what}: {g:?} for {w:?}");
    }
}

fn four_four(tracks: Vec<Track>) -> MidiFile {
    MidiFile::parallel(480, tracks)
}

fn lanes(song: &NativeSong, pattern: usize, track: usize) -> Vec<Target> {
    let lanes = song.patterns[pattern].tracks[track].lanes.as_ref();
    lanes.map_or(Vec::new(), |l| {
        l.list.iter().map(|l| l.target.clone()).collect()
    })
}

/// What a track's target is at a tick of a pattern: its lane's, else its strip's.
fn value(song: &NativeSong, (pattern, track): (usize, usize), target: Target, tick: f64) -> f32 {
    let lanes = song.patterns[pattern].tracks[track].lanes.as_ref();
    if let Some(lane) = lanes.and_then(|l| l.lane(&target)) {
        return lane.value_at(tick, |v| v, |v| v).unwrap();
    }
    let strip = song.strip(track);
    match target {
        Target::Volume => strip.volume,
        Target::Pan => strip.pan,
        Target::Reverb => strip.reverb,
        Target::Chorus => strip.chorus,
        Target::Macro(1 | 2) => 0.5,
        _ => 0.0,
    }
}

#[test]
fn each_track_channel_and_sound_is_a_track() {
    let mut first = Track::new();
    first.add(0, Meta::text(TextKind::TrackName, "  A\ttune\n"));
    first.add(0, Meta::text(TextKind::Copyright, "Somebody"));
    let mut strings = Track::new();
    strings.add(0, Meta::text(TextKind::TrackName, "Strings"));
    strings.add(0, program(2, 48));
    strings.note(0, 480, 2, 60, 100);
    strings.note(480, 480, 2, 62, 90);
    // Both hands on one channel, in two tracks.
    let mut left = Track::new();
    left.add(0, Meta::text(TextKind::TrackName, "Left"));
    left.note(0, 960, 0, 40, 80);
    let mut right = Track::new();
    right.add(0, Meta::text(TextKind::TrackName, "Right"));
    right.note(0, 960, 0, 72, 80);
    // A program change in the middle, and drums, without a name.
    let mut more = Track::new();
    more.add(0, program(4, 80));
    more.note(0, 240, 4, 70, 64);
    more.add(960, program(4, 81));
    more.note(960, 240, 4, 70, 64);
    more.add(0, program(9, 25));
    more.note(0, 120, 9, 36, 127);
    more.note(480, 120, 9, 3, 127);
    let file = four_four(vec![first, strings, left, right, more]);
    let done = import(&file);
    let song = &done.song;
    let names: Vec<&str> = song.patterns[0]
        .tracks
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Strings",
            "Left",
            "Right",
            "Lead 1 (square)",
            "Lead 2 (sawtooth)",
            "Analog Kit"
        ]
    );
    assert_eq!(
        (song.title.as_str(), song.author.as_str()),
        ("A tune", "Somebody")
    );
    let filled = song.slots.iter().filter(|s| s.is_filled());
    let filled: Vec<&str> = filled.map(|s| s.instrument_name.as_str()).collect();
    assert_eq!(filled.len(), 5, "the piano is there once: {filled:?}");
    assert_eq!(filled[4], "Analog Kit");
    assert!(song.slot_patch(5).unwrap().contains("\"kit\""));
    assert_eq!(done.report.dropped, 0);
    assert_eq!(lost(&done.report, "drums without a sound"), 1);

    let info = midi_song_info(&file.write()).unwrap();
    assert_eq!(info.title, "A tune");
    assert_eq!(info.notes, 8);
    assert_eq!((info.bars, info.meters.as_slice()), (1, &[(4, 4)][..]));
    let tracks: Vec<_> = info
        .tracks
        .iter()
        .map(|t| (t.index, t.name.as_str(), t.channel, t.program, t.notes))
        .collect();
    assert_eq!(tracks[0], (0, "Strings", 3, 48, 2));
    assert_eq!(tracks[5], (5, "Analog Kit", 10, 25, 2));
    assert!(info.tracks[5].drums && !info.tracks[4].drums);
    assert_eq!(info.to_json()["tracks"][3]["sound"], "Lead 1 (square)");
    assert_eq!(info.to_json()["meters"], json!([[4, 4]]));

    // Some of them only.
    let some = ImportOptions {
        tracks: Some(vec![5, 1]),
        ..ImportOptions::default()
    };
    let done = import_with(&file, &some);
    assert_eq!((done.report.tracks, done.report.notes), (2, 3));
    let wrong = ImportOptions {
        tracks: Some(vec![6]),
        ..ImportOptions::default()
    };
    let e = import_midi(&file.write(), "", &wrong).unwrap_err();
    assert_eq!(e, "the file has no track 6 (6 with notes, from 0)");

    // The bare notes, for one clip.
    let notes = midi_notes(&file.write(), 4).unwrap();
    assert_eq!(notes[0].notes, [[0, 960, 60, 100], [960, 960, 62, 90]]);
    let json = notes[0].to_json();
    assert_eq!((&json["count"], &json["stride"]), (&json!(2), &json!(4)));
    assert_eq!(json["notes"], json!([0, 960, 60, 100, 960, 960, 62, 90]));
}

#[test]
fn pedals_become_lengths() {
    let mut t = Track::new();
    // Sustain: down over two notes, one of them struck again under it.
    t.add(100, cc(0, 64, 127));
    t.note(0, 240, 0, 60, 100);
    t.note(240, 240, 0, 64, 100);
    t.note(480, 60, 0, 60, 100);
    t.add(960, cc(0, 64, 0));
    // Sostenuto holds what is down as it comes down, and no more.
    t.note(1000, 100, 0, 50, 100);
    t.add(1050, cc(0, 66, 127));
    t.note(1060, 40, 0, 52, 100);
    t.add(1500, cc(0, 66, 0));
    // Notes that something else ends.
    t.add(2000, on(0, 70, 100));
    t.add(2100, cc(0, 123, 0));
    t.add(2200, on(0, 71, 100));
    t.add(2300, cc(0, 120, 0));
    // One nothing ends.
    t.add(2400, on(0, 72, 100));
    t.end = 3000;
    // The soft pedal is in the velocity.
    t.add(2399, cc(0, 67, 127));
    let done = import(&four_four(vec![t]));
    // (Two ticks of the song to one of the file.)
    let wanted: Vec<Flat> = [
        (0, 480, 60, 100),
        (240, 720, 64, 100),
        (480, 480, 60, 100),
        (1000, 500, 50, 100),
        (1060, 40, 52, 100),
        (2000, 100, 70, 100),
        (2200, 100, 71, 100),
        (2400, 600, 72, 67),
    ]
    .into_iter()
    .map(|(on, len, key, vel)| (on * 2, len * 2, key, vel))
    .collect();
    assert_eq!(notes_of(&done.song, 0), wanted);
    assert_eq!(lost(&done.report, "controller 64"), 0);
}

#[test]
fn a_key_struck_again_ends_its_note() {
    let mut t = Track::new();
    // Overlapping, with both ends in the file: the first end is the first note's.
    t.add(0, on(0, 60, 100));
    t.add(100, on(0, 60, 90));
    t.add(150, off(0, 60));
    t.add(400, off(0, 60));
    // Struck twice at once.
    t.add(480, on(0, 62, 50));
    t.add(480, on(0, 62, 70));
    t.add(600, off(0, 62));
    t.add(700, off(0, 62));
    // No length at all.
    t.add(960, on(0, 64, 100));
    t.add(960, off(0, 64));
    // Another track's end.
    t.add(1440, on(0, 65, 100));
    let mut other = Track::new();
    other.add(1500, off(0, 65));
    let done = import(&four_four(vec![t, other]));
    assert_eq!(
        notes_of(&done.song, 0),
        [
            (0, 200, 60, 100),
            (200, 600, 60, 90),
            (960, 440, 62, 70),
            (1920, 1, 64, 100),
            (2880, 120, 65, 100),
        ]
    );
    assert_eq!((done.report.shortened, done.report.dropped), (2, 1));
    assert_eq!(lost(&done.report, "notes struck twice at once"), 1);
}

#[test]
fn controllers_become_strips_and_lanes() {
    let mut t = Track::new();
    t.note(0, 480 * 16, 0, 60, 100);
    t.add(0, cc(0, 7, 90));
    t.add(0, cc(0, 10, 32));
    t.add(0, cc(0, 91, 64));
    // Something between bars 2 and 3 of the four of the first pattern.
    t.add(480 * 5, cc(0, 7, 45));
    t.add(480 * 6, cc(0, 7, 90));
    // A swell of the expression over a beat, one step every ten ticks.
    for i in 0..=48u64 {
        t.add(480 * 8 + i * 10, cc(0, 11, 127 - i as u8));
    }
    t.add(480 * 10, cc(0, 11, 127));
    // The wheel, brightness and breath.
    t.add(480 * 12, cc(0, 1, 127));
    t.add(480 * 12, cc(0, 74, 127));
    t.add(480 * 13, cc(0, 74, 0));
    t.add(480 * 13, cc(0, 2, 127));
    let done = import(&four_four(vec![t]));
    let song = &done.song;
    let level = |v: f32, e: f32| (v / 127.0).powi(2) * (e / 127.0).powi(2);
    let strip = song.strip(0);
    assert!((strip.volume - level(90.0, 127.0)).abs() < 1e-5);
    assert!((strip.pan + 32.0 / 63.0).abs() < 1e-5);
    assert!((strip.reverb - 64.0 / 127.0).abs() < 1e-5);
    assert_eq!(strip.chorus, 0.0);
    assert_eq!(
        lanes(song, 0, 0),
        [
            Target::Volume,
            Target::Macro(0),
            Target::Macro(1),
            Target::Macro(3)
        ]
    );
    let at = |target: Target, beat: f64| value(song, (0, 0), target, beat * 960.0);
    assert_eq!(at(Target::Volume, 4.9), strip.volume);
    assert!((at(Target::Volume, 5.5) - level(45.0, 127.0)).abs() < 1e-5);
    // The swell: within a step of the controller all the way, in a few points.
    for i in 0..=48 {
        let got = at(Target::Volume, 8.0 + i as f64 / 48.0).sqrt();
        let wanted = level(90.0, 127.0 - i as f32).sqrt();
        assert!(
            (got - wanted).abs() < 1.0 / 127.0 + 1e-6,
            "{i}: {got} for {wanted}"
        );
    }
    let lane = song.patterns[0].tracks[0].lanes.as_ref().unwrap();
    let volume = lane.lane(&Target::Volume).unwrap();
    assert!(volume.points.len() < 12, "{:?}", volume.points.len());
    assert_eq!(at(Target::Macro(0), 11.0), 0.0);
    assert_eq!(at(Target::Macro(0), 12.5), 1.0);
    assert_eq!(at(Target::Macro(1), 11.0), 0.5);
    assert_eq!(at(Target::Macro(1), 12.0), 1.0);
    assert_eq!(at(Target::Macro(1), 13.0), 0.0);
    assert_eq!(at(Target::Macro(3), 13.0), 1.0);
    assert_eq!(done.report.lost, []);
}

#[test]
fn bends_and_tunings_become_a_pitch_lane_and_whole_semitones_notes() {
    let bend = |value: i16| Message::PitchBend { channel: 0, value };
    let mut t = Track::new();
    // A range of twelve, and two semitones up by the coarse tuning.
    for (c, v) in [(101, 0), (100, 0), (6, 12), (101, 0), (100, 2), (6, 66)] {
        t.add(0, cc(0, c, v));
    }
    t.note(0, 480 * 8, 0, 60, 100);
    t.add(480, bend(4096));
    t.add(960, bend(0));
    let done = import(&four_four(vec![t]));
    assert_eq!(notes_of(&done.song, 0)[0].2, 62);
    let at = |beat: f64| value(&done.song, (0, 0), Target::Pitch, beat * 960.0);
    assert_eq!([at(0.5), at(1.0), at(1.5), at(2.0)], [0.0, 6.0, 6.0, 0.0]);
    // Out and in: the bend is the same.
    let out = export_midi(&done.song, &ExportOptions::default()).unwrap();
    let again = import_midi(&out.bytes, "", &ImportOptions::default()).unwrap();
    let bend = value(&again.song, (0, 0), Target::Pitch, 1000.0);
    assert!((bend - 6.0).abs() < 0.001, "{bend}");
}

/// The time of every row as the song plays it, against the file's.
fn worst_drift(song: &NativeSong, file: &MidiFile, rows: u64) -> f64 {
    let sequence = cubed_midi::Sequence::new(file);
    let speed = song.initial_speed as f64;
    let mut bpm = song.bpm.as_f64().unwrap();
    let (mut time, mut row, mut worst) = (0.0f64, 0u64, 0.0f64);
    for p in &song.patterns {
        for r in 0..p.rows {
            let quarter = sequence.tempo().ticks_per_quarter() as f64;
            let tick = row as f64 * quarter / rows as f64;
            let before = sequence.tempo().seconds_at(tick as u64);
            let after = sequence.tempo().seconds_at(tick as u64 + 1);
            worst = worst.max((time - before - (after - before) * tick.fract()).abs());
            for t in &p.tracks {
                if let Some(e) = t.entry_at(r) {
                    let text = e.macro_.as_deref().unwrap();
                    bpm = i64::from_str_radix(&text[1..], 16).unwrap() as f64;
                }
            }
            time += 60.0 / bpm / 4.0 * (speed / 6.0);
            row += 1;
        }
    }
    worst
}

#[test]
fn the_tempo_follows_the_file() {
    let song = |tempos: &[(u64, f64)]| {
        let mut t = Track::new();
        for (tick, bpm) in tempos {
            t.add(*tick, Meta::bpm(*bpm));
        }
        for i in 0..120 {
            t.note(i * 480, 400, 0, 60, 100);
        }
        four_four(vec![t])
    };
    // One tempo is the song's, with its fraction.
    let file = song(&[(0, 97.4)]);
    let done = import(&file);
    assert_eq!(done.report.tempo_cells, 0);
    assert!((done.song.bpm.as_f64().unwrap() - 97.4).abs() < 1e-3);
    assert_eq!(done.song.initial_speed, 6);
    assert!(worst_drift(&done.song, &file, 4) < 1e-3);

    // Several: whole numbers that never leave the file by more than can be heard.
    let mut slower: Vec<(u64, f64)> = (0..200)
        .map(|i| (i * 60 + 4800, 120.3 - i as f64 / 4.0))
        .collect();
    slower.insert(0, (0, 120.3));
    slower.push((30_000, 141.41));
    for (rows, tempos) in [
        (4u8, slower.clone()),
        (3, slower),
        (8, vec![(0, 99.5), (9600, 77.7)]),
    ] {
        let file = song(&tempos);
        let options = ImportOptions {
            rows_per_beat: rows,
            ..ImportOptions::default()
        };
        let done = import_with(&file, &options);
        let first = &done.song.patterns[0].tracks[0].entries[0];
        assert_eq!(
            first.row_index(),
            Some(0),
            "a song that plays round starts as it did"
        );
        let drift = worst_drift(&done.song, &file, rows as u64);
        assert!(drift < 0.03, "{drift} s off with {rows} rows");
        assert_eq!(lost(&done.report, "tempos out of range"), 0);
        // Out again: the time each note starts is the song's.
        let out = export_midi(&done.song, &ExportOptions::default()).unwrap();
        let again = MidiFile::parse(&out.bytes).unwrap();
        let (a, b) = (
            cubed_midi::Sequence::new(&file),
            cubed_midi::Sequence::new(&again),
        );
        let seconds = |s: &cubed_midi::Sequence, tick: u64| s.tempo().seconds_at(tick);
        for i in 0..120u64 {
            let off = seconds(&a, i * 480) - seconds(&b, i * 240 * rows as u64);
            assert!(off.abs() < 0.03, "note {i} is {off} s off");
        }
    }

    // Too fast and too slow for a song: twice or half the speed and the tempo.
    let fast = import(&song(&[(0, 300.0), (4800, 260.0)]));
    assert_eq!(
        (fast.song.initial_speed, fast.song.bpm.as_f64()),
        (3, Some(150.0))
    );
    let slow = import(&song(&[(0, 20.0)]));
    assert_eq!(
        (slow.song.initial_speed, slow.song.bpm.as_f64()),
        (12, Some(40.0))
    );
    assert_eq!(lost(&fast.report, "tempos out of range"), 0);
    // Both in one file: held to the limit, and counted.
    let both = import(&song(&[(0, 20.0), (9600, 500.0)]));
    assert_eq!(lost(&both.report, "tempos out of range"), 2);
}

#[test]
fn bars_start_patterns_where_the_meter_changes() {
    let mut first = Track::new();
    first.add(0, signature(3, 2));
    // Five bars of three, two of six eighths, then a bar cut short by the next.
    first.add(5 * 1440, signature(6, 3));
    first.add(7 * 1440, signature(4, 2));
    first.add(7 * 1440 + 960, signature(4, 2));
    first.add(0, Meta::text(TextKind::Marker, "Intro"));
    first.add(5 * 1440, Meta::text(TextKind::Marker, "The dance"));
    let mut t = Track::new();
    t.note(0, 7 * 1440 + 4000, 0, 60, 100);
    let done = import(&four_four(vec![first, t]));
    let shape: Vec<_> = done
        .song
        .patterns
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let m = done.song.meter(i);
            (p.name.as_str(), p.rows, m.rows_per_beat, m.rows_per_bar)
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("Intro", 48, 4, 12),
            ("Bar 5", 12, 4, 12),
            ("The dance", 24, 6, 12),
            ("Bar 8", 8, 4, 16),
            ("Bar 9", 32, 4, 16),
        ]
    );
    assert_eq!(
        midi_song_info(&four_four(vec![Track::new()]).write())
            .unwrap()
            .notes,
        0
    );

    // A meter that the rows do not divide: patterns are whole rows and no note moves.
    let mut first = Track::new();
    first.add(0, signature(7, 3));
    let mut t = Track::new();
    for i in 0..40 {
        t.note(i * 240, 240, 0, 60, 100);
    }
    let options = ImportOptions {
        rows_per_beat: 3,
        bars_per_pattern: 1,
        ..ImportOptions::default()
    };
    let done = import_with(&four_four(vec![first, t]), &options);
    let rows: Vec<u32> = done.song.patterns.iter().map(|p| p.rows).collect();
    assert_eq!(rows[..4], [10, 11, 10, 11]);
    let ticks: Vec<u64> = notes_of(&done.song, 0).iter().map(|n| n.0).collect();
    assert!(ticks.iter().enumerate().all(|(i, t)| *t == i as u64 * 360));
}

#[test]
fn long_notes_are_struck_again_and_crowds_are_joined() {
    // A note of 300 bars.
    let mut t = Track::new();
    t.note(0, 300 * 1920, 0, 60, 100);
    let done = import(&four_four(vec![t]));
    assert_eq!(done.report.split, 300 * 1920 * 2 / 61_440);
    assert_eq!(done.report.notes, 1 + done.report.split);
    let notes = notes_of(&done.song, 0);
    assert!(notes.windows(2).all(|w| w[0].0 + w[0].1 == w[1].0));

    // Forty tracks on two channels: they fit when those of a channel go together.
    let mut tracks = Vec::new();
    for i in 0..40u8 {
        let mut t = Track::new();
        for n in 0..=i as u64 {
            t.note(n * 60, 60, i % 2, 20 + i, 100);
        }
        tracks.push(t);
    }
    let file = four_four(tracks);
    let done = import(&file);
    assert_eq!(
        (done.report.tracks, done.report.notes),
        (32, strikes(&file))
    );
    assert_eq!(done.report.dropped, 0);

    // Forty sounds: the eight with the fewest notes stay out, and are counted.
    let mut tracks = Vec::new();
    for i in 0..40u8 {
        let mut t = Track::new();
        t.add(0, program(0, i));
        t.note(i as u64 * 480, 60, 0, 60, 100);
        if i >= 8 {
            t.note(i as u64 * 480 + 120, 60, 0, 60, 100);
        }
        tracks.push(t);
    }
    let mut one = Track::new();
    let mut at = Vec::new();
    for t in &tracks {
        at.extend(t.events.iter().cloned());
    }
    at.retain(|e| !matches!(e.kind, EventKind::Message(Message::ProgramChange { .. })));
    for (i, _) in tracks.iter().enumerate() {
        at.push(TrackEvent {
            tick: i as u64 * 480,
            kind: program(0, i as u8).into(),
        });
    }
    at.sort_by_key(|e| e.tick);
    one.events = at;
    one.end = 40 * 480;
    let file = MidiFile::single(480, one);
    let done = import(&file);
    assert_eq!(done.report.tracks, 32);
    assert_eq!(done.report.dropped, 8);
    assert_eq!(done.report.notes + 8, strikes(&file));
    assert_eq!(lost(&done.report, "notes of tracks past the 32nd"), 8);
}

#[test]
fn what_is_not_kept_is_counted_with_its_first_place() {
    let mut t = Track::new();
    t.add(0, cc(0, 0, 9));
    t.add(0, program(0, 8));
    t.note(0, 9600, 0, 60, 100);
    t.add(
        1920,
        Message::PolyPressure {
            channel: 0,
            key: 60,
            pressure: 9,
        },
    );
    t.add(
        2040,
        Message::PolyPressure {
            channel: 0,
            key: 60,
            pressure: 90,
        },
    );
    t.add(0, cc(0, 73, 80));
    t.add(0, cc(0, 72, 64));
    t.add(0, cc(0, 77, 1));
    t.add(0, cc(0, 94, 0));
    t.add(480, cc(0, 80, 5));
    t.add(0, EventKind::SysEx(vec![0x41, 1, 2, 3]));
    t.add(0, EventKind::SysEx(vec![0x7E, 0x7F, 0x09, 0x03]));
    t.add(8640, Meta::text(TextKind::Lyric, "la"));
    t.add(960, Meta::text(TextKind::Marker, "loopStart"));
    for (c, v) in [(99, 1), (98, 8), (6, 30), (101, 0), (100, 5), (6, 1)] {
        t.add(960, cc(0, c, v));
    }
    t.add(1000, cc(0, 65, 127));
    t.note(1000, 100, 0, 72, 100);
    // Nobody plays on this one: nothing of it is lost.
    t.add(0, cc(5, 73, 1));
    let done = import(&four_four(vec![t]));
    let lost: Vec<(&str, usize, Option<(usize, usize)>)> = done
        .report
        .lost
        .iter()
        .map(|l| (l.what.as_str(), l.count, l.at))
        .collect();
    assert_eq!(
        lost,
        [
            ("portamento", 1, Some((0, 8))),
            ("poly pressure", 2, Some((0, 16))),
            ("attack, decay and release", 1, Some((0, 0))),
            ("vibrato rate, depth and delay", 1, Some((0, 0))),
            ("vibrato range of the wheel", 1, Some((0, 8))),
            ("sound edits (NRPN)", 1, Some((0, 8))),
            ("system messages", 1, Some((0, 0))),
            ("loop points", 1, Some((0, 8))),
            ("lyrics", 1, Some((1, 8))),
            ("controller 80", 1, Some((0, 4))),
        ]
    );
}

#[test]
fn a_sound_the_bank_does_not_have_is_said() {
    let mut t = Track::new();
    t.add(0, cc(0, 0, 77));
    t.add(0, program(0, 8));
    t.note(0, 480, 0, 60, 100);
    t.add(0, program(9, 56));
    t.note(0, 480, 9, 38, 100);
    let done = import(&four_four(vec![t]));
    let got: Vec<_> = done
        .report
        .replaced
        .iter()
        .map(|r| (r.program, r.bank, r.wanted.as_str(), r.got.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (8, (77, 0), "Celesta of bank 77/0", "Celesta"),
            (56, (0, 0), "Drum kit 56", "Standard Kit"),
        ]
    );
}

#[test]
fn files_of_film_time_of_several_pieces_and_of_two_outputs() {
    // 25 frames of 40 ticks: a tick is a millisecond, and half a second a quarter.
    let mut t = Track::new();
    t.note(500, 250, 0, 60, 100);
    t.note(1125, 125, 0, 62, 100);
    let mut file = MidiFile::single(480, t);
    file.division = Division::Smpte {
        frames_per_second: 25,
        ticks_per_frame: 40,
    };
    let done = import(&file);
    assert_eq!(
        notes_of(&done.song, 0),
        [(960, 480, 60, 100), (2160, 240, 62, 100)]
    );
    assert_eq!(done.song.bpm.as_f64(), Some(120.0));

    // Two pieces: one after the other, and the second knows nothing of the first.
    let mut a = Track::new();
    a.add(0, program(0, 40));
    a.add(0, Meta::bpm(60.0));
    a.note(0, 1920, 0, 60, 100);
    let mut b = Track::new();
    b.note(0, 480, 0, 61, 100);
    let mut file = MidiFile::parallel(480, vec![a, b]);
    file.format = Format::Sequential;
    let done = import(&file);
    let names: Vec<_> = done.song.patterns[0]
        .tracks
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, ["Violin", "Acoustic Grand Piano"]);
    assert_eq!(notes_of(&done.song, 1), [(3840, 960, 61, 100)]);

    // A second output with a program of its own has its own channels.
    let part = |port: u8, number: u8, key: u8| {
        let mut t = Track::new();
        t.add(0, Meta::Port(port));
        t.add(0, program(3, number));
        t.add(0, cc(3, 7, 50 + number));
        t.note(0, 480, 3, key, 100);
        t
    };
    let done = import(&four_four(vec![part(0, 40, 60), part(1, 56, 60)]));
    let names: Vec<_> = done.song.patterns[0]
        .tracks
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, ["Violin", "Trumpet"]);
    assert_ne!(done.song.strip(0).volume, done.song.strip(1).volume);
}

// ----- export ------------------------------------------------------------------------------

/// The notes a file plays, as `(tick, length, channel, key, velocity)`.
fn played(bytes: &[u8]) -> Vec<(u64, u64, u8, u8, u8)> {
    let file = MidiFile::parse(bytes).unwrap();
    let mut out = Vec::new();
    for track in &file.tracks {
        let mut open: Vec<(u64, u8, u8, u8)> = Vec::new();
        for e in &track.events {
            match e.kind {
                EventKind::Message(Message::NoteOn {
                    channel,
                    key,
                    velocity,
                }) => {
                    open.push((e.tick, channel, key, velocity));
                }
                EventKind::Message(Message::NoteOff { channel, key, .. }) => {
                    let i = open
                        .iter()
                        .position(|o| (o.1, o.2) == (channel, key))
                        .unwrap();
                    let o = open.remove(i);
                    out.push((o.0, e.tick - o.0, o.1, o.2, o.3));
                }
                _ => {}
            }
        }
        assert!(open.is_empty(), "a note without an end");
    }
    out.sort();
    out
}

/// A song of cells: `(pattern, track, row, note, instrument, volume, effect)`.
type CellText<'a> = (usize, usize, u32, &'a str, &'a str, &'a str, &'a str);

fn song_of_cells(patterns: usize, rows: u32, cells: &[CellText]) -> NativeSong {
    use cubed_tracker::native::{NativeEntry, NativePattern, Number};
    // Two instruments of the bank.
    let mut t = Track::new();
    t.note(0, 480, 0, 60, 100);
    t.add(0, program(1, 33));
    t.note(0, 480, 1, 60, 100);
    let mut song = import(&four_four(vec![t])).song;
    song.patterns = (0..patterns)
        .map(|i| {
            let mut p = NativePattern::new(format!("p{i}"), format!("Part {i}"), rows, 3);
            for (_, track, row, note, instrument, volume, effect) in
                cells.iter().filter(|c| c.0 == i)
            {
                let text = |t: &str| (!t.is_empty()).then(|| t.to_owned());
                p.tracks[*track].entries.push(NativeEntry {
                    row: Some(Number::from(*row)),
                    note: text(note),
                    instrument: text(instrument),
                    volume: text(volume),
                    macro_: text(effect),
                    ..NativeEntry::default()
                });
            }
            p.into()
        })
        .collect();
    song.sequence = song.patterns.iter().map(|p| p.id.clone()).collect();
    song.normalize();
    song
}

#[test]
fn cells_are_written_as_they_are_played() {
    let song = song_of_cells(
        3,
        16,
        &[
            (0, 0, 0, "C-4", "01", "", ""),
            (0, 0, 4, "E-4", "01", "40", ""),
            (0, 0, 8, "###", "", "", ""),
            (0, 1, 2, "A-2", "02", "", ""),
            // The next pattern but one, from its third row; pattern 1 is never played.
            (0, 2, 11, "", "", "", "B02"),
            (2, 0, 0, "G-4", "01", "", "EC3"),
            // A held row: time goes on.
            (2, 2, 4, "", "", "", "EE2"),
            (2, 0, 5, "C-5", "01", "", ""),
            // A tune that glides is the same tune.
            (2, 0, 8, "D-5", "01", "", "320"),
            // Round again to the start: one pass is enough.
            (2, 2, 11, "", "", "", "B00"),
        ],
    );
    let out = export_midi(&song, &ExportOptions::default()).unwrap();
    let row = 240;
    let second = 12 * row;
    let first: Vec<_> = played(&out.bytes)
        .into_iter()
        .filter(|n| n.2 == 0)
        .collect();
    assert_eq!(first[0], (0, 4 * row, 0, 60, 127));
    assert_eq!((first[1].0, first[1].1, first[1].3), (4 * row, 4 * row, 64));
    assert!(
        first[1].4 < 40,
        "a volume cell is the velocity: {}",
        first[1].4
    );
    // Cut at the third of six ticks; the row after the held one comes two rows later.
    assert_eq!((first[2].0, first[2].1, first[2].3), (second, row / 2, 67));
    assert_eq!(
        (first[3].0, first[3].1, first[3].3),
        (second + 7 * row, 3 * row, 72)
    );
    assert_eq!(
        (first[4].0, first[4].1, first[4].3),
        (second + 10 * row, 4 * row, 74)
    );
    assert_eq!(first.len(), 5);
    // The bass goes on until the song ends.
    let bass: Vec<_> = played(&out.bytes)
        .into_iter()
        .filter(|n| n.2 == 1)
        .collect();
    assert_eq!(bass, [(2 * row, second + 14 * row - 2 * row, 1, 45, 127)]);
    let info = midi_song_info(&out.bytes).unwrap();
    assert_eq!(info.tracks[1].program, 33);
    let lost: Vec<_> = out
        .report
        .lost
        .iter()
        .map(|l| (l.what.as_str(), l.count))
        .collect();
    assert_eq!(lost, [("glides", 1)]);
    assert_eq!(out.report.guessed, []);
    let file = MidiFile::parse(&out.bytes).unwrap();
    let marks: Vec<_> = file.tracks[0]
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Meta(Meta::Text(TextKind::Marker, t)) => {
                Some((e.tick, String::from_utf8_lossy(t).into_owned()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        marks,
        [(0, "Part 0".to_owned()), (second, "Part 2".to_owned())]
    );

    // One track, one pattern, a muted track.
    let one = ExportOptions {
        channel: Some(1),
        ..ExportOptions::default()
    };
    assert_eq!(export_midi(&song, &one).unwrap().report.notes, 1);
    let one = ExportOptions {
        pattern: Some(2),
        ..ExportOptions::default()
    };
    let out = export_midi(&song, &one).unwrap();
    assert_eq!(out.report.notes, 3);
    assert_eq!(played(&out.bytes)[0].0, 0);
    let quiet = ExportOptions {
        muted: 0b10,
        ..ExportOptions::default()
    };
    assert_eq!(export_midi(&song, &quiet).unwrap().report.notes, 5);
    for (options, why) in [
        (
            ExportOptions {
                channel: Some(3),
                ..ExportOptions::default()
            },
            "track 3 does not exist (the song has 3; tracks count from 0)",
        ),
        (
            ExportOptions {
                pattern: Some(3),
                ..ExportOptions::default()
            },
            "pattern 3 does not exist (the song has 3; patterns count from 0)",
        ),
    ] {
        assert_eq!(export_midi(&song, &options).unwrap_err(), why);
    }
}

#[test]
fn twenty_parts_share_fifteen_channels_and_say_so() {
    let mut tracks = Vec::new();
    for i in 0..20u8 {
        let mut t = Track::new();
        t.add(0, Meta::Port(i / 10));
        let channel = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10][i as usize % 10];
        t.add(0, program(channel, i.min(18)));
        t.add(0, cc(channel, 7, 60 + i));
        for n in 0..4 {
            t.note(n * 1920 + i as u64 * 60, 400, channel, 40 + i, 100);
        }
        tracks.push(t);
    }
    let file = four_four(tracks);
    let done = import(&file);
    assert_eq!(done.report.tracks, 20);
    let out = export_midi(&done.song, &ExportOptions::default()).unwrap();
    assert_eq!(out.report.shared.len(), 5);
    assert!(out.report.shared.iter().all(|s| s.channel == 16));
    let again = import_midi(&out.bytes, "", &ImportOptions::default()).unwrap();
    // Every note comes back with its own sound, whoever the channel belonged to before.
    let sounds = |song: &NativeSong| {
        let mut all = Vec::new();
        for t in 0..song.track_count() {
            for p in &song.patterns {
                if let Some(c) = &p.tracks[t].clip {
                    let name = &song.slots[c.instrument as usize - 1].instrument_name;
                    all.extend(c.notes.iter().map(|n| (n.tick, n.pitch, name.clone())));
                }
            }
        }
        all.sort();
        all
    };
    assert_eq!(sounds(&again.song), sounds(&done.song));
}

// ----- into an open song -------------------------------------------------------------------

/// The edits for an open song, by name. (That a document takes them and what comes of it is
/// in `cubed-tracker`'s tests, which have one.)
#[test]
fn an_open_song_gets_edits_for_what_is_missing_only() {
    let mut t = Track::new();
    t.add(0, program(0, 48));
    t.add(0, Meta::bpm(90.0));
    t.note(480, 480, 0, 60, 100);
    t.note(1920 * 3, 480, 0, 62, 100);
    let bytes = four_four(vec![t]).write();
    let song = song_of_cells(2, 16, &[(0, 0, 0, "C-4", "01", "", "")]);
    let mut song = song;
    song.sequence = ["p0", "p1", "p0"].map(str::to_owned).to_vec();
    let options = ImportOptions::default();
    let (batch, report) = import_midi_into(&song, &bytes, (1, 8), &options).unwrap();
    let ops = batch["ops"].as_array().unwrap();
    let names: Vec<&str> = ops.iter().map(|o| o["op"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "set_channel",
            "set_strip",
            "add_instrument",
            "edit_notes",
            "new_pattern",
            "insert_order",
            "edit_notes",
        ]
    );
    assert_eq!(
        ops[0]["channel"], 1,
        "the first track that is empty throughout"
    );
    assert_eq!(ops[2]["name"], "String Ensemble 1");
    // From row 8 of the second position on.
    assert_eq!(ops[3]["pattern"], 1);
    assert_eq!(ops[3]["add"], json!([[8 * 240 + 960, 960, 60, 100]]));
    // Row 48 of the file: 8 in the pattern, 16 in the one after it (played there already, and
    // not written to), then a new one.
    assert_eq!(
        (ops[4]["rows"].as_u64(), ops[5]["index"].as_u64()),
        (Some(32), Some(3))
    );
    assert_eq!(ops[6]["add"], json!([[24 * 240, 960, 62, 100]]));
    assert_eq!((report.notes, report.patterns), (2, 3));
    assert_eq!(lost(&report, "tempo changes"), 0);

    // A sound the song has is used again, and a pattern played twice is copied first.
    let mut t = Track::new();
    t.note(0, 480, 0, 60, 100);
    t.add(0, Meta::bpm(90.0));
    let bytes = four_four(vec![t]).write();
    let with_tempo = ImportOptions {
        tempo: true,
        ..ImportOptions::default()
    };
    let (batch, _) = import_midi_into(&song, &bytes, (2, 0), &with_tempo).unwrap();
    let ops = batch["ops"].as_array().unwrap();
    let names: Vec<&str> = ops.iter().map(|o| o["op"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "set_channel",
            "set_strip",
            "duplicate_pattern",
            "set_order",
            "edit_notes",
            "set_cell"
        ]
    );
    assert_eq!(
        (ops[3]["index"].as_u64(), ops[3]["pattern"].as_u64()),
        (Some(2), Some(2))
    );
    assert_eq!(ops[4]["pattern"], 2);
    assert_eq!(ops[4]["instrument"], 1);
    assert_eq!(ops[5]["text"]["macro"], "F5A");
    for (at, why) in [
        ((4, 0), "the song has 3 positions, not 4"),
        ((0, 16), "position 0 has 16 rows, not 16"),
        ((3, 1), "a file added at the end starts at row 0"),
    ] {
        assert_eq!(
            import_midi_into(&song, &bytes, at, &options).unwrap_err(),
            why
        );
    }
}

// ----- broken files, real files, time ------------------------------------------------------

/// Everything that can be done with bytes from outside. An error is fine; a panic, a hang or
/// a song that cannot be saved is not.
fn try_everything(bytes: &[u8], dice: &mut Dice) -> bool {
    let options = ImportOptions {
        rows_per_beat: [2, 3, 4, 6, 8][dice.next(5) as usize],
        bars_per_pattern: 1 + dice.next(16) as u16,
        ..ImportOptions::default()
    };
    let info = midi_song_info(bytes);
    let Ok(done) = import_midi(bytes, "", &options) else {
        return false;
    };
    // (A tick out of place makes a song of hours. A few of those will do.)
    if done.report.patterns > 100 && dice.next(20) > 0 {
        return true;
    }
    check(&done);
    assert_eq!(
        done.report.notes + done.report.dropped - done.report.split,
        info.unwrap().notes
    );
    let out = export_midi(&done.song, &ExportOptions::default()).unwrap();
    let again = import_midi(&out.bytes, "", &options);
    assert_eq!(again.is_err(), done.report.notes == 0);
    let _ = import_midi_into(&done.song, bytes, (0, 0), &options);
    true
}

/// Files with bytes changed, cut out, doubled and swapped, for a second (or
/// `MIDI_FUZZ_SECONDS`).
#[test]
fn broken_files_break_nothing() {
    let seconds = std::env::var("MIDI_FUZZ_SECONDS").ok();
    let seconds: f64 = seconds.and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let seed = std::env::var("MIDI_FUZZ_SEED").ok();
    let mut dice = Dice(seed.and_then(|s| s.parse().ok()).unwrap_or(0xF22));
    let whole: Vec<Vec<u8>> = {
        let mut all = vec![
            midi_songs::dense(2).write(),
            midi_songs::dense(1).to_single().write(),
        ];
        let mut t = Track::new();
        t.add(0, signature(5, 3));
        t.add(0, Meta::Tempo(1));
        t.add(240, signature(255, 0));
        t.add(480, signature(1, 255));
        t.add(500, Meta::Tempo(0xFF_FFFF));
        t.add(0, Meta::Port(3));
        t.add(0, cc(0, 64, 100));
        t.note(0, 48_000, 0, 60, 100);
        t.note(100, 1, 0, 60, 100);
        t.add(0, cc(0, 126, 0));
        t.add(0, EventKind::SysEx(vec![0x7F, 0x7F, 4, 4, 0, 127]));
        t.note(200, 100_000_000, 0, 125, 100);
        let mut file = MidiFile::parallel(1, vec![t.clone(), t.clone()]);
        all.push(file.write());
        all.push(MidiFile::parallel(96, vec![t.clone()]).write());
        file.format = Format::Sequential;
        file.division = Division::Smpte {
            frames_per_second: 29,
            ticks_per_frame: 1,
        };
        all.push(file.write());
        all.push(MidiFile::parallel(32767, vec![t]).write());
        all
    };
    for file in &whole {
        assert!(try_everything(file, &mut dice));
    }
    let start = Instant::now();
    let (mut tried, mut read) = (0, 0);
    let mut slowest = Duration::ZERO;
    while start.elapsed().as_secs_f64() < seconds {
        let mut bytes = whole[dice.next(whole.len() as u64) as usize].clone();
        for _ in 0..1 + dice.next(12) {
            let at = dice.next(bytes.len() as u64) as usize;
            let len = 1 + dice.next(24) as usize;
            let end = (at + len).min(bytes.len());
            match dice.next(6) {
                0 => bytes[at] = dice.next(256) as u8,
                1 => bytes[at] ^= 1 << dice.next(8),
                2 => drop(bytes.drain(at..end)),
                3 => {
                    let part = bytes[at..end].to_vec();
                    let to = dice.next(bytes.len() as u64) as usize;
                    bytes.splice(to..to, part);
                }
                4 => bytes[at..end].fill([0, 0x7F, 0x80, 0xFF][dice.next(4) as usize]),
                _ => bytes.truncate(at.max(20)),
            }
            if bytes.is_empty() {
                break;
            }
        }
        let one = Instant::now();
        // (Says which file it was: the dice are the same every time.)
        let result = std::panic::catch_unwind(|| {
            let mut dice = Dice(tried + 1);
            try_everything(&bytes, &mut dice)
        });
        match result {
            Ok(ok) => read += ok as u32,
            Err(e) => {
                let path = std::env::temp_dir().join("broken.mid");
                std::fs::write(&path, &bytes).unwrap();
                eprintln!("file {tried} is in {}", path.display());
                std::panic::resume_unwind(e);
            }
        }
        slowest = slowest.max(one.elapsed());
        tried += 1;
    }
    println!("{tried} files, {read} of them with notes; the slowest took {slowest:?}");
    assert!(slowest < Duration::from_secs(10));
}

/// Files with a great many of one thing, a few megabytes each: none keeps anybody waiting.
#[test]
fn a_flood_of_anything_is_over_soon() {
    let event = |tick: u64, kind: EventKind| TrackEvent { tick, kind };
    let track = |events: Vec<TrackEvent>| {
        let end = events.last().map_or(0, |e| e.tick);
        Track { events, end }
    };
    let many = |count: u64, kind: &dyn Fn(u64) -> EventKind| {
        let mut events = vec![event(0, on(0, 60, 100).into())];
        events.extend((0..count).map(|i| event(i, kind(i))));
        events.push(event(count, off(0, 60).into()));
        track(events)
    };
    let c = |c: u8, v: u64| EventKind::from(cc(0, c, v as u8 & 127));
    let mut chords: Vec<TrackEvent> = (0..128).map(|k| event(0, on(0, k, 1).into())).collect();
    chords.extend((0..500_000u64).map(|i| event(i, c(64, i * 64))));
    let roland = |v: u8| {
        let body = [0x40, 0, 4, v];
        let sum: u32 = body.iter().map(|b| *b as u32).sum();
        let mut data = vec![0x41, 0x10, 0x42, 0x12];
        data.extend(body);
        data.push((128 - sum as u8 % 128) % 128);
        EventKind::SysEx(data)
    };
    let mut outputs: Vec<Track> = (0..160u8)
        .map(|i| {
            let mut t = Track::new();
            t.add(0, Meta::Port(i / 16));
            t.add(0, program(i % 16, i % 128));
            t.note(0, 100, i % 16, 60, 100);
            t
        })
        .collect();
    outputs.push(many(200_000, &|i| roland(i as u8 & 127)));
    let floods = [
        (
            "signatures",
            four_four(vec![many(400_000, &|i| {
                signature(1 + (i % 7) as u8, 3).into()
            })]),
        ),
        (
            "tempos",
            four_four(vec![many(400_000, &|i| {
                Meta::Tempo(300_000 + i as u32).into()
            })]),
        ),
        (
            "markers",
            four_four(vec![many(300_000, &|i| {
                Meta::text(TextKind::Marker, &i.to_string()).into()
            })]),
        ),
        ("volumes", four_four(vec![many(800_000, &|i| c(7, i * 37))])),
        (
            "bends",
            four_four(vec![many(800_000, &|i| {
                Message::PitchBend {
                    channel: 0,
                    value: (i * 7919 % 16384) as i16 - 8192,
                }
                .into()
            })]),
        ),
        (
            "programs",
            four_four(vec![track(
                (0..400_000u64)
                    .flat_map(|i| {
                        [
                            event(i, program(0, i as u8 & 127).into()),
                            event(i, on(0, i as u8 & 127, 1).into()),
                        ]
                    })
                    .collect(),
            )]),
        ),
        (
            "notes",
            four_four(vec![track(
                (0..800_000u64)
                    .map(|i| event(i, on(0, i as u8 & 127, 1).into()))
                    .collect(),
            )]),
        ),
        ("pedals", four_four(vec![track(chords)])),
        ("system messages", four_four(outputs)),
        (
            "tracks",
            four_four(
                (0..60_000u64)
                    .map(|i| {
                        let mut t = Track::new();
                        t.note(i, 10_000, (i % 16) as u8, 60, 100);
                        t
                    })
                    .collect(),
            ),
        ),
        (
            "time",
            MidiFile::parallel(
                1,
                (0..60)
                    .map(|i| {
                        let mut t = Track::new();
                        t.add(0, program(0, i));
                        t.add(0, Meta::Port(i));
                        t.note(0, 1 << 32, 0, i, 1);
                        t
                    })
                    .collect(),
            ),
        ),
    ];
    std::thread::scope(|scope| {
        for (what, file) in &floods {
            scope.spawn(move || {
                let bytes = file.write();
                let start = Instant::now();
                let done = import_midi(&bytes, "", &ImportOptions::default()).unwrap();
                let took = start.elapsed();
                println!(
                    "{what}: {} kB, {took:?}: {} notes, {} patterns, {} points",
                    bytes.len() / 1000,
                    done.report.notes,
                    done.report.patterns,
                    done.report.points
                );
                assert_eq!(
                    done.report.notes + done.report.dropped - done.report.split,
                    midi_song_info(&bytes).unwrap().notes
                );
                assert!(took < Duration::from_secs(if cfg!(debug_assertions) { 60 } else { 6 }));
            });
        }
    });
}

/// Songs of any cells, clips and lanes there can be: each is written, and read again with as
/// many notes as the export says.
#[test]
fn any_song_can_be_written() {
    use cubed_tracker::native::{Lane, Lanes, Meter, Note, NoteClip, Point, Studio};
    let mut dice = Dice(0xCE11);
    let mut notes = 0;
    for _ in 0..300 {
        let rows = 1 + dice.next(40) as u32;
        let mut cells = Vec::new();
        let texts: Vec<[String; 4]> = (0..40)
            .map(|_| {
                let n = |dice: &mut Dice, k| dice.next(k) as u8;
                let name = ["C-", "D#", "F-", "A-", "B-"][n(&mut dice, 5) as usize];
                let note = match n(&mut dice, 8) {
                    0 => "###".to_owned(),
                    1 => String::new(),
                    _ => format!("{name}{}", n(&mut dice, 10)),
                };
                let effect = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"[n(&mut dice, 36) as usize];
                let instrument = ["01", "02", "01", "", "07"][n(&mut dice, 5) as usize];
                let volume = format!("{:02X}", n(&mut dice, 0xFF));
                let effect = format!("{}{:02X}", effect as char, n(&mut dice, 0xFF) % 0x40);
                [
                    note,
                    instrument.to_owned(),
                    [String::new(), volume][n(&mut dice, 2) as usize].clone(),
                    [String::new(), effect][n(&mut dice, 2) as usize].clone(),
                ]
            })
            .collect();
        for t in &texts {
            cells.push((
                dice.next(3) as usize,
                dice.next(3) as usize,
                dice.next(rows as u64) as u32,
                t[0].as_str(),
                t[1].as_str(),
                t[2].as_str(),
                t[3].as_str(),
            ));
        }
        cells.sort_by_key(|c| (c.0, c.1, c.2));
        cells.dedup_by_key(|c| (c.0, c.1, c.2));
        let mut song = song_of_cells(3, rows, &cells);
        for p in &mut song.patterns {
            let p = std::sync::Arc::make_mut(p);
            for track in &mut p.tracks {
                let mut clip = NoteClip::new(1 + dice.next(3) as u8);
                clip.notes = (0..dice.next(12))
                    .map(|i| Note {
                        tick: (i * 200 + dice.next(100)) as u16,
                        len: 1 + dice.next(3000) as u16,
                        pitch: 60 + i as u8,
                        vel: 1 + dice.next(127) as u8,
                        mute: dice.next(5) == 0,
                        id: 0,
                    })
                    .collect();
                if !clip.notes.is_empty() {
                    track.clip = Some(clip.into());
                }
                let targets = ["volume", "pan", "pitch", "macro2", "reverb", "chorus"];
                let list = targets
                    .iter()
                    .filter(|_| dice.next(3) == 0)
                    .collect::<Vec<_>>();
                let list = list.into_iter().map(|t| {
                    let mut lane = Lane::new(Target::parse(t).unwrap());
                    let (min, max, _) = lane.target.range().unwrap();
                    lane.points = (0..1 + dice.next(6))
                        .map(|i| Point {
                            tick: (i * 500 + dice.next(400)) as u16,
                            hold: dice.next(2) == 0,
                            value: min + (max - min) * dice.next(101) as f32 / 100.0,
                            ..Point::default()
                        })
                        .collect();
                    lane
                });
                let list: Vec<Lane> = list.collect();
                if !list.is_empty() {
                    track.lanes = Some(
                        Lanes {
                            list,
                            ..Lanes::default()
                        }
                        .into(),
                    );
                }
            }
        }
        song.studio = Some(
            Studio {
                meter: Some(Meter {
                    rows_per_beat: 1 + dice.next(8) as u8,
                    rows_per_bar: 1 + dice.next(32) as u16,
                }),
                ..Studio::default()
            }
            .into(),
        );
        song.normalize();
        let options = ExportOptions {
            macros: dice.next(2) == 0,
            pattern: (dice.next(4) == 0).then_some(1),
            ..ExportOptions::default()
        };
        let out = export_midi(&song, &options).unwrap();
        assert_eq!(played(&out.bytes).len(), out.report.notes);
        notes += out.report.notes;
        if out.report.notes > 0 {
            check(&import_midi(&out.bytes, "", &ImportOptions::default()).unwrap());
        }
    }
    assert!(notes > 5000, "{notes}");
}

fn midi_files_in(folder: std::path::PathBuf) -> Vec<std::path::PathBuf> {
    let mut folders = vec![folder];
    let mut files = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "mid") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// The MIDI files under a folder (`MIDI_FOLDER`), for whoever has some: each is imported
/// with every note it has. It says how many there were and nothing of what is in them.
#[test]
fn real_files_keep_every_note() {
    let Some(folder) = std::env::var_os("MIDI_FOLDER") else {
        return;
    };
    let files = midi_files_in(folder.into());
    let mut total = ImportReport::default();
    let mut lost_all: std::collections::BTreeMap<String, usize> = Default::default();
    let mut slowest = Duration::ZERO;
    for (i, path) in files.iter().enumerate() {
        let bytes = std::fs::read(path).unwrap();
        let file = MidiFile::parse(&bytes).unwrap();
        let start = Instant::now();
        let done = import_midi(&bytes, "", &ImportOptions::default())
            .unwrap_or_else(|e| panic!("file {i}: {e}"));
        slowest = slowest.max(start.elapsed());
        check(&done);
        let r = &done.report;
        assert_eq!(r.notes + r.dropped - r.split, strikes(&file), "file {i}");
        let info = midi_song_info(&bytes).unwrap();
        assert_eq!(info.notes, strikes(&file), "file {i}");
        assert!((info.seconds - r.seconds).abs() < 15.0, "file {i}");
        let drift = worst_drift(&done.song, &file, 4);
        assert!(drift < 0.03, "file {i} is {drift} s off");
        // Out and in again: the same notes at the same places.
        let out = export_midi(&done.song, &ExportOptions::default()).unwrap();
        let again = import_midi(&out.bytes, "", &ImportOptions::default()).unwrap();
        check(&again);
        assert_eq!(all_notes(&again.song), all_notes(&done.song), "file {i}");
        total.tracks += r.tracks;
        total.notes += r.notes;
        total.patterns += r.patterns;
        total.lanes += r.lanes;
        total.points += r.points;
        total.tempo_cells += r.tempo_cells;
        total.dropped += r.dropped;
        total.split += r.split;
        total.shortened += r.shortened;
        for l in &r.lost {
            *lost_all.entry(l.what.clone()).or_default() += l.count;
        }
    }
    println!(
        "{} files, the slowest in {slowest:?}: {total:?}; {lost_all:?}",
        files.len()
    );
}

#[test]
fn ten_thousand_notes_are_quick() {
    let file = midi_songs::dense(48);
    let bytes = file.write();
    let count = strikes(&file);
    assert!(count > 9000, "{count}");
    let mut best = Duration::MAX;
    for _ in 0..5 {
        let start = Instant::now();
        let done = import_midi(&bytes, "", &ImportOptions::default()).unwrap();
        best = best.min(start.elapsed());
        assert_eq!(done.report.notes, count);
    }
    println!("{count} notes in {best:?}");
    if !cfg!(debug_assertions) {
        assert!(best < Duration::from_millis(120), "{best:?}");
    }
}

/// The edits of two imports into open songs, for the test in `cubed-tracker` that applies
/// them. `MIDI_FIXTURE_WRITE=1` writes the file anew.
#[test]
fn the_edits_of_an_import_are_the_ones_the_document_is_tested_with() {
    let file = {
        let mut low = Track::new();
        low.add(0, Meta::text(TextKind::TrackName, "Low"));
        low.add(0, Meta::bpm(100.0));
        low.add(0, program(0, 22));
        low.add(0, cc(0, 10, 0));
        for i in 0..32 {
            low.note(i * 480, 480, 0, 48 + (i % 12) as u8, 90);
        }
        for i in 0..20u64 {
            low.add(28 * 480 + i * 24, cc(0, 11, 127 - 5 * i as u8));
        }
        let mut high = Track::new();
        high.add(0, Meta::text(TextKind::TrackName, "High"));
        high.add(0, program(1, 6));
        high.note(0, 1920, 1, 72, 100);
        high.note(30 * 480, 960, 1, 74, 100);
        four_four(vec![low, high])
    };
    let bytes = file.write();
    let with_tempo = ImportOptions {
        tempo: true,
        ..ImportOptions::default()
    };
    let case = |song: &NativeSong, at: (usize, usize), options: &ImportOptions| {
        let (batch, report) = import_midi_into(song, &bytes, at, options).unwrap();
        let song = to_json(song, WriteMode::Lossless).unwrap();
        let song: serde_json::Value = serde_json::from_str(&song).unwrap();
        json!({ "song": song, "batch": batch, "report": report.to_json() })
    };
    let mut one = import(&file).song;
    let again = one.sequence[0].clone();
    one.sequence.insert(1, again);
    let all = json!({
        "empty": case(&NativeSong::empty(), (0, 0), &with_tempo),
        "beside": case(&one, (1, 4), &ImportOptions::default()),
    });
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tracker/tests/fixtures/midi_into.json"
    );
    let want = format!("{all}\n");
    if std::env::var_os("MIDI_FIXTURE_WRITE").is_some() {
        std::fs::write(path, want).unwrap();
        return;
    }
    let have = std::fs::read_to_string(path).unwrap();
    assert!(
        have == want,
        "imports changed: run this test with MIDI_FIXTURE_WRITE=1, then cubed-tracker's native_midi"
    );
}

// ----- how loud it is ----------------------------------------------------------------------

/// The power of every window of two seconds.
fn windows(mut source: Box<dyn Source>, seconds: f64) -> Vec<f64> {
    const RATE: usize = 48_000;
    let (mut left, mut right) = ([0.0f32; 512], [0.0f32; 512]);
    let mut out = Vec::new();
    let (mut sum, mut count) = (0.0f64, 0);
    for _ in 0..(seconds * RATE as f64) as usize / 512 {
        source.render(&mut left, &mut right);
        let square = |x: &[f32; 512]| x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>();
        sum += square(&left) + square(&right);
        count += 512;
        if count >= 2 * RATE {
            out.push(sum / (2 * count) as f64);
            (sum, count) = (0.0, 0);
        }
    }
    out
}

/// The import of a file beside the file itself on the MIDI synth, both without a voice taken
/// from another: `[imported, synth, synth again]` in dB for each window. Sounds that beat and
/// drift are as loud as chance has it, so each is the mean power of `dice` seeds, and the
/// third, with seeds of its own, says how far apart chance alone leaves two.
fn side_by_side(bytes: &[u8], most: f64, dice: u64) -> Vec<[f64; 3]> {
    let bank = MidiBank::general_midi();
    let options = SongOptions {
        looped: false,
        ..SongOptions::default()
    };
    let done = import_midi(bytes, "", &ImportOptions::default()).unwrap();
    let seconds = done.report.seconds.min(most);
    let synth = |seed: u64| {
        let synth = SynthOptions {
            max_voices: 256,
            seed: 0xD1CE + 1000 * seed,
            // The song's sounds ring to their ends too.
            unheard_db: None,
            ..SynthOptions::default()
        };
        let file = open_midi(bytes, bank, 48_000.0, options, false, &synth).unwrap();
        windows(file, seconds)
    };
    let song = |seed: u64| {
        let build = NativeBuild {
            note_limit: 256,
            seed: 0x5EED + 1000 * seed,
            ..NativeBuild::default()
        };
        let song = open_native_with(done.song.clone(), 48_000.0, options, false, &build).unwrap();
        windows(song, seconds)
    };
    let mean = |one: &dyn Fn(u64) -> Vec<f64>, seeds: std::ops::Range<u64>| {
        let mut sum: Vec<f64> = Vec::new();
        for seed in seeds {
            let power = one(seed);
            sum.resize(power.len(), 0.0);
            sum.iter_mut().zip(power).for_each(|(s, p)| *s += p);
        }
        let db = |s: f64| 10.0 * (s / dice as f64 + 1e-12).log10();
        sum.into_iter().map(db).collect::<Vec<f64>>()
    };
    let (a, b, c) = std::thread::scope(|scope| {
        let a = scope.spawn(|| mean(&song, 0..dice));
        let b = scope.spawn(|| mean(&synth, 0..dice));
        let c = mean(&synth, dice..2 * dice);
        (a.join().unwrap(), b.join().unwrap(), c)
    });
    assert_eq!((a.len(), b.len()), (c.len(), c.len()));
    (0..a.len()).map(|i| [a[i], b[i], c[i]]).collect()
}

/// How far `one` is from the synth where there is something to hear.
fn apart(all: &[[f64; 3]], one: usize) -> Vec<f64> {
    let heard = all.iter().filter(|w| w[one].max(w[1]) > -50.0);
    heard.map(|w| w[one] - w[1]).collect()
}

#[test]
fn an_import_is_as_loud_as_the_file() {
    let file = midi_songs::dense(12);
    let all = side_by_side(&file.write(), 30.0, 1);
    let apart = apart(&all, 0);
    println!("{all:.1?}");
    assert!(apart.len() >= 9);
    assert!(apart.iter().all(|d| d.abs() < 1.0), "{apart:.2?}");
}

/// The same for the files of `MIDI_FOLDER` (`MIDI_SECONDS` of each, `MIDI_DICE` seeds; every `MIDI_PART`th from
/// the number after the slash, to share them out): how far apart, and no names.
#[test]
fn real_files_are_as_loud_as_they_were() {
    let Some(folder) = std::env::var_os("MIDI_FOLDER") else {
        return;
    };
    let number = |name: &str| std::env::var(name).ok().and_then(|s| s.parse().ok());
    let most: f64 = number("MIDI_SECONDS").unwrap_or(20.0);
    let dice = number("MIDI_DICE").unwrap_or(1.0) as u64;
    let part = std::env::var("MIDI_PART").unwrap_or("0/1".to_owned());
    let (part, parts) = part.split_once('/').unwrap();
    let (part, parts): (usize, usize) = (part.parse().unwrap(), parts.parse().unwrap());
    let files = midi_files_in(folder.into());
    for (i, path) in files.iter().enumerate().filter(|(i, _)| i % parts == part) {
        let all = side_by_side(&std::fs::read(path).unwrap(), most, dice);
        let line = [0, 2].map(|one| {
            let apart = apart(&all, one);
            let over = apart.iter().filter(|d| d.abs() >= 1.0).count();
            let mean = apart.iter().sum::<f64>() / apart.len().max(1) as f64;
            let worst = apart.iter().fold(0.0f64, |a, b| a.max(b.abs()));
            format!(
                "mean {mean:+.2} worst {worst:.2} dB, {over} of {} over",
                apart.len()
            )
        });
        println!("file {i}: import {}; other dice {}", line[0], line[1]);
    }
}
