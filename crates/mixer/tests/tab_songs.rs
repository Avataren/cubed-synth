//! Guitar tabs as native songs: patterns, repeats, tempo, fretboards, levels, and into an open
//! song.

#![cfg(feature = "songs")]

use cubed_mixer::tabs::{
    import_tab, import_tab_into, score_into, song_from_score, tab_info, ImportOptions, Imported,
};
use cubed_tab::score::{
    Beat, Change, Kind, MasterBar, Note, Score, Sign, Target, TempoChange, Track, Until, Value,
};
use cubed_tab::Frac;
use cubed_tracker::native::edit::NativeDoc;
use cubed_tracker::native::tab::{Bend, BendPoint, Reach};
use cubed_tracker::native::{read_cmod_json, to_json, NativeSong, WriteMode};
use serde_json::json;

const E4: u8 = 64;

fn note(string: u8, fret: u8) -> Note {
    let open = [64, 59, 55, 50, 45, 40][string as usize - 1];
    let mut note = Note {
        fret,
        pitch: open + fret,
        vel: 95,
        ..Note::default()
    };
    note.play.string = string;
    note
}

fn beat(part: u16, notes: &[Note]) -> Beat {
    Beat {
        value: Value {
            part,
            ..Value::default()
        },
        notes: notes.to_vec(),
        ..Beat::default()
    }
}

/// Bars of 4/4 on a guitar, each with one whole note whose fret is the bar's number.
fn score(count: usize) -> Score {
    let bar = MasterBar {
        beats: 4,
        unit: 4,
        ..MasterBar::default()
    };
    let bars = (0..count).map(|i| vec![vec![beat(1, &[note(1, i as u8)])]]);
    Score {
        title: "A song".to_owned(),
        artist: "Somebody".to_owned(),
        tempo: 120.0,
        sure: 1.0,
        tracks: vec![Track {
            name: "Lead".to_owned(),
            tuning: vec![64, 59, 55, 50, 45, 40],
            frets: 24,
            program: 29,
            volume: 1.0,
            bars: bars.collect(),
            ..Track::default()
        }],
        bars: vec![bar; count],
        ..Score::default()
    }
}

fn made(score: &Score) -> Imported {
    let made = song_from_score(score, &ImportOptions::default()).unwrap();
    sound(&made.song);
    made
}

/// The song is one that can be saved, opened and edited.
fn sound(song: &NativeSong) {
    let text = to_json(song, WriteMode::Lossless).unwrap();
    let again = read_cmod_json(&text).unwrap();
    assert_eq!(to_json(&again, WriteMode::Lossless).unwrap(), text);
    let doc = NativeDoc::from_song(song.clone()).unwrap();
    assert_eq!(doc.validate(), Vec::<String>::new());
}

/// The notes of a track as they are played: `(row, pitch)`.
fn played(song: &NativeSong, track: usize) -> Vec<(u32, u8)> {
    let mut out = Vec::new();
    let mut start = 0;
    for id in &song.sequence {
        let p = &song.patterns[song.pattern_index(id).unwrap()];
        if let Some(clip) = p.tracks.get(track).and_then(|t| t.clip.as_ref()) {
            out.extend(
                clip.notes
                    .iter()
                    .map(|n| (start + n.tick as u32 / 240, n.pitch)),
            );
        }
        start += p.rows;
    }
    out
}

/// The frets of a track in the order they are played.
fn frets(song: &NativeSong) -> Vec<u8> {
    played(song, 0).iter().map(|n| n.1 - E4).collect()
}

fn cells(song: &NativeSong) -> Vec<(usize, u32, String)> {
    let mut out = Vec::new();
    for (i, p) in song.patterns.iter().enumerate() {
        for e in p.tracks.iter().flat_map(|t| &t.entries) {
            let row = e.row.as_ref().and_then(|r| r.as_u64()).unwrap() as u32;
            out.push((i, row, e.macro_.clone().unwrap()));
        }
    }
    out
}

#[test]
fn a_score_is_a_song() {
    let mut s = score(3);
    s.tracks[0].bars[1][0] = vec![
        beat(4, &[note(2, 5), note(3, 7)]),
        beat(2, &[]),
        beat(4, &[note(1, 3)]),
    ];
    let Imported { song, report } = made(&s);
    assert_eq!(
        (song.title.as_str(), song.author.as_str()),
        ("A song", "Somebody")
    );
    assert_eq!((song.bpm.as_f64(), song.initial_speed), (Some(120.0), 6));
    assert_eq!((song.patterns.len(), song.patterns[0].rows), (1, 48));
    assert_eq!(
        played(&song, 0),
        [(0, 64), (16, 62), (16, 64), (28, 67), (32, 66)]
    );
    let board = song.fretboard(0).unwrap();
    assert_eq!(board.tuning, [64, 59, 55, 50, 45, 40]);
    let clip = song.patterns[0].tracks[0].clip.as_ref().unwrap();
    let strings: Vec<u8> = clip.notes.iter().map(|n| n.play.string).collect();
    assert_eq!(strings, [1, 3, 2, 1, 1]);
    assert_eq!(song.patterns[0].tracks[0].name, "Lead");
    assert_eq!((report.import.notes, report.import.tracks), (5, 1));
    assert_eq!((report.tracks, report.fretboards), (vec![0], 1));
    assert_eq!((report.import.seconds, report.import.lost.len()), (6.0, 0));
    assert_eq!(report.warnings, Vec::<String>::new());
}

#[test]
fn repeats_and_endings_are_in_the_order() {
    let mut s = score(6);
    s.bars[1].repeat_open = true;
    (s.bars[2].endings, s.bars[2].repeat_times) = (1, 2);
    s.bars[3].endings = 2;
    s.bars[4].section = "Chorus".to_owned();
    let song = made(&s).song;
    assert_eq!(frets(&song), [0, 1, 2, 1, 3, 4, 5]);
    // Bar 1 | 2 | 3 | 4 | 5 and 6.
    let names: Vec<&str> = song.patterns.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Bar 1", "Bar 2", "Bar 3", "Bar 4", "Chorus"]);
    assert_eq!(song.sequence.len(), 6);

    let mut s = score(5);
    s.bars[1].signs = vec![Sign::DaCoda];
    s.bars[2].signs = vec![Sign::Back {
        to: Target::Start,
        until: Until::Coda,
    }];
    s.bars[4].signs = vec![Sign::Coda];
    let made = made(&s);
    assert_eq!(frets(&made.song), [0, 1, 2, 0, 1, 4]);
    // The bar that nobody plays is there, but not in the order.
    let notes: usize = made
        .song
        .patterns
        .iter()
        .filter_map(|p| p.tracks[0].clip.as_ref())
        .map(|c| c.notes.len())
        .sum();
    assert_eq!((notes, made.report.import.notes), (5, 5));
}

#[test]
fn a_long_song_is_cut_at_bars() {
    let song = made(&score(37)).song;
    let rows: Vec<u32> = song.patterns.iter().map(|p| p.rows).collect();
    assert_eq!(rows, [256, 256, 80]);
    assert_eq!(frets(&song), (0..37).collect::<Vec<u8>>());
    // Rather two halves than a bar left over.
    let song = made(&score(17)).song;
    let rows: Vec<u32> = song.patterns.iter().map(|p| p.rows).collect();
    assert_eq!(rows, [128, 144]);
    // A bar longer than a pattern goes on in the next.
    let mut s = score(1);
    (s.bars[0].beats, s.bars[0].unit) = (70, 1);
    let long = [note(1, 1), note(1, 2)].map(|n| beat(1, &[n]));
    s.tracks[0].bars[0][0] = long.into_iter().cycle().take(70).collect();
    let song = made(&s).song;
    let rows: Vec<u32> = song.patterns.iter().map(|p| p.rows).collect();
    assert_eq!(
        (rows, song.sequence.len()),
        (vec![256, 256, 256, 256, 96], 5)
    );
    assert_eq!(played(&song, 0).len(), 70);
}

#[test]
fn metres_and_pickups_have_patterns_of_their_own() {
    let mut s = score(5);
    s.bars[0].short = Some(Frac::whole(1));
    for bar in &mut s.bars[3..] {
        (bar.beats, bar.unit) = (7, 8);
    }
    let song = made(&s).song;
    let of: Vec<(u32, Option<(u8, u16)>)> = song
        .patterns
        .iter()
        .map(|p| (p.rows, p.meter.map(|m| (m.rows_per_beat, m.rows_per_bar))))
        .collect();
    assert_eq!(of, [(4, None), (32, None), (28, Some((2, 14)))]);
    // Bars that need finer rows have them.
    let mut s = score(2);
    (s.bars[1].beats, s.bars[1].unit) = (13, 32);
    let song = made(&s).song;
    let rows: Vec<u32> = song.patterns.iter().map(|p| p.rows).collect();
    assert_eq!((rows, song.initial_speed), (vec![32, 13], 3));
}

#[test]
fn the_tempo_is_right_after_every_jump() {
    let mut s = score(4);
    s.bars[0].repeat_open = true;
    s.bars[1].tempos = vec![TempoChange {
        at: Frac::whole(2),
        bpm: 90.0,
        glides: false,
    }];
    s.bars[1].repeat_times = 2;
    let made = made(&s);
    // The repeat begins with 120 again, and what is after it goes on with 90.
    let found = cells(&made.song);
    assert_eq!(found, [(0, 0, "F78".to_owned()), (0, 24, "F5A".to_owned())]);
    assert_eq!(frets(&made.song), [0, 1, 0, 1, 2, 3]);
    let bar = |bpm: f64| 240.0 / bpm;
    let seconds = 2.0 * (bar(120.0) * 1.5 + bar(90.0) * 0.5) + 2.0 * bar(90.0);
    assert!((made.report.import.seconds - seconds).abs() < 0.01);
    // One that glides goes through all between.
    s.bars[1].tempos[0].glides = true;
    s.bars[2].tempos = vec![TempoChange {
        at: Frac::whole(2),
        bpm: 120.0,
        glides: false,
    }];
    s.bars[1].repeat_times = 0;
    let found = cells(&song_from_score(&s, &ImportOptions::default()).unwrap().song);
    assert!(found.len() > 8, "{found:?}");
    assert_eq!(found.last().unwrap().2, "F78");
}

#[test]
fn levels_and_the_whammy_bar_are_lanes() {
    let mut s = score(3);
    s.tracks[0].volume = 0.5;
    s.tracks[0].pan = -0.5;
    s.tracks[0].bars[2][0][0].changes = vec![Change::Volume(1.0)];
    s.tracks[0].bars[1][0][0].whammy = vec![(0.0, 0.0), (0.5, -200.0), (1.0, 0.0)];
    let Imported { song, report } = made(&s);
    let strip = song.studio.as_ref().unwrap().tracks[0].unwrap();
    assert_eq!((strip.volume, strip.pan), (0.25, -0.5));
    let lanes = &song.patterns[0].tracks[0].lanes.as_ref().unwrap().list;
    let lane = |name: &str| -> Vec<(u16, f32, bool)> {
        let lane = lanes.iter().find(|l| l.target.to_string() == name);
        let points = lane.unwrap().points.iter();
        points.map(|p| (p.tick / 240, p.value, p.hold)).collect()
    };
    assert_eq!(lane("volume"), [(0, 0.25, true), (32, 1.0, true)]);
    let pitch = lane("pitch");
    assert!(pitch.contains(&(24, -2.0, false)), "{pitch:?}");
    assert_eq!((pitch[0].1, pitch[pitch.len() - 1].1), (0.0, 0.0));
    assert_eq!(report.import.lanes, 2);

    s.tracks[0].mute = true;
    let Imported { song, report } = made(&s);
    assert_eq!(song.studio.as_ref().unwrap().tracks[0].unwrap().volume, 0.0);
    assert_eq!(
        report.warnings,
        ["Lead is muted in the file: its volume is 0 here."]
    );
}

/// A file that is mixed low is made louder, all of it by the same.
#[test]
fn a_file_mixed_low_is_as_loud_as_others() {
    let mut s = score(4);
    s.tracks.push(s.tracks[0].clone());
    (s.tracks[0].volume, s.tracks[1].volume) = (0.4, 0.2);
    s.tracks[1].bars[2][0][0].changes = vec![Change::Volume(0.1)];
    let Imported { song, report } = made(&s);
    let strip = |t: usize| song.studio.as_ref().unwrap().tracks[t].unwrap().volume;
    assert!((strip(0) - 0.64).abs() < 1e-3 && (strip(1) / strip(0) - 0.25).abs() < 1e-3);
    assert!((report.louder - 12.04).abs() < 0.01, "{}", report.louder);
    // The usual volume stays, and so does silence.
    for volume in [0.8, 1.0, 0.0] {
        s.tracks[0].volume = volume;
        s.tracks[1].volume = volume;
        s.tracks[1].bars[2][0][0].changes.clear();
        let Imported { song, report } = made(&s);
        let strip = song.studio.as_ref().unwrap().tracks[0].unwrap();
        assert_eq!((strip.volume, report.louder), (volume * volume, 0.0));
    }
}

/// A song of a guitar and a bass; the bass plays `frets` of its strings, a quarter each.
fn band(bass: &[(u8, u8)]) -> Score {
    let mut s = score(bass.len().div_ceil(4));
    let mut track = s.tracks[0].clone();
    track.name = "Low".to_owned();
    track.tuning = vec![43, 38, 33, 28];
    track.program = 33;
    let one = |&(string, fret): &(u8, u8)| {
        let mut n = note(1, fret);
        n.pitch = track.tuning[string as usize - 1] + fret;
        n.play.string = string;
        beat(4, &[n])
    };
    let beats: Vec<Beat> = bass.iter().map(one).collect();
    track.bars = beats.chunks(4).map(|b| vec![b.to_vec()]).collect();
    s.tracks.push(track);
    s
}

/// What a track plays as `(string, pitch)`.
fn strings(song: &NativeSong, track: usize) -> Vec<(u8, u8)> {
    let clips = song.patterns.iter().map(|p| p.tracks[track].clip.clone());
    let notes = clips.flatten().flat_map(|c| c.notes.clone());
    notes.map(|n| (n.play.string, n.pitch)).collect()
}

#[test]
fn a_bass_far_over_the_guitars_comes_down_to_them() {
    let mut s = band(&[(4, 0); 16]);
    s.tracks[1].bars[2][0][0].changes = vec![Change::Volume(0.5)];
    let volume =
        |song: &NativeSong, t: usize| song.studio.as_ref().unwrap().tracks[t].unwrap().volume;
    (s.tracks[0].volume, s.tracks[1].volume) = (0.5, 1.0);
    let Imported { song, report } = made(&s);
    let [(name, by)] = &report.softer[..] else {
        panic!("{:?}", report.softer);
    };
    assert_eq!(name, "Low");
    // Only the bass, by what is said, and its later volume by the same.
    assert!((5.0..=12.0).contains(by), "{by}");
    assert_eq!(volume(&song, 0), 0.25);
    let factor = 10f32.powf(-by / 20.0);
    assert!((volume(&song, 1) - factor).abs() < 1e-3);
    let lanes = song.patterns.iter().flat_map(|p| p.tracks[1].lanes.clone());
    let lanes = lanes.flat_map(|l| l.list.clone());
    let values = lanes
        .filter(|l| l.target.to_string() == "volume")
        .flat_map(|l| l.points);
    let least = values.map(|p| p.value).fold(1.0, f32::min);
    assert!((least - 0.25 * factor).abs() < 1e-3, "{least} {factor}");
    // As loud as the guitars, or alone, or silent, it is left as it is.
    for (guitar, bass, mute) in [(1.0, 0.5, false), (0.0, 1.0, false), (0.5, 1.0, true)] {
        (s.tracks[0].volume, s.tracks[1].volume, s.tracks[1].mute) = (guitar, bass, mute);
        assert_eq!(made(&s).report.softer, []);
    }
    (s.tracks[0].volume, s.tracks[1].volume, s.tracks[1].mute) = (0.5, 1.0, false);
    let alone = ImportOptions {
        tracks: Some(vec![1]),
        ..ImportOptions::default()
    };
    assert_eq!(song_from_score(&s, &alone).unwrap().report.softer, []);
}

#[test]
fn a_bass_goes_an_octave_down_where_it_has_the_notes() {
    // E2 and D3 high on the neck; A1 and E1 have nothing under them.
    let high = [
        (3, 7),
        (1, 7),
        (1, 6),
        (3, 0),
        (3, 7),
        (4, 0),
        (1, 4),
        (2, 6),
    ];
    let s = band(&high);
    let as_written = made(&s).song;
    let before: Vec<u8> = strings(&as_written, 1).iter().map(|n| n.1).collect();
    assert_eq!(before, [40, 50, 49, 33, 40, 28, 47, 44]);
    let options = ImportOptions {
        octave_down: vec![1],
        ..ImportOptions::default()
    };
    let Imported { song, .. } = song_from_score(&s, &options).unwrap();
    let after = strings(&song, 1);
    let pitches: Vec<u8> = after.iter().map(|n| n.1).collect();
    assert_eq!(pitches, [28, 38, 37, 33, 28, 28, 35, 32]);
    let open = [43, 38, 33, 28];
    for (string, pitch) in after {
        let fret = pitch as i32 - open[string as usize - 1];
        assert!((0..=5).contains(&fret), "string {string} fret {fret}");
    }
    assert_eq!(strings(&song, 0), strings(&as_written, 0));
    // An octave that is played as two notes is not doubled on one of them.
    let mut pair = s.clone();
    let low = pair.tracks[1].bars[1][0][1].notes[0].clone();
    pair.tracks[1].bars[0][0][0].notes.push(low);
    let song = song_from_score(&pair, &options).unwrap().song;
    let mut first = strings(&song, 1)[..2].to_vec();
    first.sort();
    assert_eq!(first, [(3, 40), (4, 28)]);
    let none = ImportOptions {
        octave_down: vec![2],
        ..ImportOptions::default()
    };
    assert!(song_from_score(&s, &none).is_err());
}

#[test]
fn drums_are_a_kit_and_a_piano_has_no_strings() {
    let mut s = score(2);
    let mut piano = s.tracks[0].clone();
    (piano.name, piano.kind, piano.program) = (String::new(), Kind::Other, 0);
    piano.tuning.clear();
    for bar in &mut piano.bars {
        bar[0][0].notes[0].play.string = 0;
    }
    let mut drums = piano.clone();
    (drums.name, drums.kind) = ("Drums".to_owned(), Kind::Drums);
    drums.bars[0][0][0].notes[0].pitch = 38;
    let empty = Track {
        name: "Nothing".to_owned(),
        bars: vec![vec![]; 2],
        ..s.tracks[0].clone()
    };
    s.tracks.extend([empty, piano, drums]);
    let Imported { song, report } = made(&s);
    assert_eq!((song.track_count(), report.fretboards), (3, 1));
    let boards: Vec<bool> = (0..3).map(|t| song.fretboard(t).is_some()).collect();
    assert_eq!(boards, [true, false, false]);
    // The track without a name is called by its sound.
    assert_eq!(report.names[2], "Drums");
    assert_eq!(report.names[1], song.slots[1].patch_name);
    assert!(song.slot_patch(3).unwrap().contains("\"kit\""));
    // Chosen tracks only.
    let options = ImportOptions {
        tracks: Some(vec![3]),
        ..ImportOptions::default()
    };
    let one = song_from_score(&s, &options).unwrap();
    assert_eq!(one.report.names, ["Drums"]);
    assert!(one.song.tab.is_none());
}

#[test]
fn another_sound_begins_a_pattern() {
    let mut s = score(4);
    s.tracks[0].bars[2][0][0].changes = vec![Change::Program(25)];
    let song = made(&s).song;
    let of: Vec<(u32, u8)> = song
        .patterns
        .iter()
        .map(|p| (p.rows, p.tracks[0].clip.as_ref().unwrap().instrument))
        .collect();
    assert_eq!(of, [(32, 1), (32, 2)]);
}

#[test]
fn what_is_left_out_is_told() {
    // Before an import too.
    let text = "bar 1: q 6:0  h. r";
    let v = tab_info(text.as_bytes()).unwrap().to_json();
    assert_eq!((&v["lost"], &v["louder"]), (&json!([]), &json!(0.0)));
    let mut s = score(6);
    for bar in [1, 2, 4] {
        let full = &mut s.tracks[0].bars[bar][0];
        full.push(beat(4, &[note(2, 1), note(3, 1)]));
    }
    s.tracks[0].bars[3][0][0].chord = "Am7".to_owned();
    let report = made(&s).report;
    assert_eq!(
        report.warnings,
        ["Bars 2-3 and 5 of Lead are longer than their metre: 6 notes were left out."]
    );
    assert_eq!((report.import.notes, report.import.dropped), (6, 6));
    let lost = &report.import.lost[0];
    assert_eq!(
        (lost.what.as_str(), lost.at),
        ("the name of a chord", Some((0, 48)))
    );
    let mut s = score(1);
    s.tracks[0].bars[0][0].push(beat(4, &[note(2, 1)]));
    let report = made(&s).report;
    assert_eq!(
        report.warnings,
        ["Bar 1 of Lead is longer than its metre: 1 note was left out."]
    );
}

/// A string that is bent up to the one beside it, and two voices on one note.
#[test]
fn a_unison_stays_two_notes_and_a_doubled_one_is_one() {
    let mut s = score(1);
    let mut bent = note(2, 5);
    let points = [(0, 0), (60, 200)].map(|(at, cents)| BendPoint { at, cents });
    bent.play.bend = Bend::new(&points).unwrap();
    s.tracks[0].bars[0] = vec![
        vec![beat(2, &[bent, note(1, 0)]), beat(2, &[note(3, 7)])],
        vec![beat(1, &[note(6, 0)]), beat(4, &[])],
        vec![beat(2, &[]), beat(4, &[note(3, 7)])],
    ];
    let Imported { song, report } = made(&s);
    let clip = song.patterns[0].tracks[0].clip.as_ref().unwrap();
    let notes: Vec<(u16, u8, u8, u16)> = clip
        .notes
        .iter()
        .map(|n| (n.tick, n.pitch, n.play.string, n.len))
        .collect();
    assert_eq!(
        notes,
        [
            (0, 40, 6, 3840),
            (0, 64, 1, 1920),
            (0, 64, 2, 1920),
            (1920, 62, 3, 1920)
        ]
    );
    assert_eq!(clip.notes[2].play.bend.points().len(), 2);
    // (The score has made one of them already, which is no loss.)
    assert_eq!(report.import.dropped, 0);
}

#[test]
fn a_text_is_a_song_too() {
    let text = "bar 1 4/4: q 6:0(palm) *2  h 5:2(slide vibrato)\nbar 2: w 5:2(tie)";
    let info = tab_info(text.as_bytes()).unwrap();
    assert_eq!((info.bars, info.tracks[0].notes, info.sure), (2, 3, 1.0));
    assert_eq!((info.tracks[0].lowest, info.tracks[0].highest), (40, 47));
    let options = ImportOptions {
        name: "Riff".to_owned(),
        program: Some(30),
        ..ImportOptions::default()
    };
    let Imported { song, report } = import_tab(text.as_bytes(), &options).unwrap();
    sound(&song);
    assert_eq!((song.title.as_str(), report.import.notes), ("Riff", 3));
    // What the sheet shows is read again as the same song.
    let again = import_tab(info.text.unwrap().as_bytes(), &options).unwrap();
    assert_eq!(again.song, song);
    let clip = song.patterns[0].tracks[0].clip.as_ref().unwrap();
    assert_eq!(
        (clip.notes[2].play.reach, clip.notes[2].len),
        (Reach::Slide, 5760)
    );
    let v = report.to_json();
    assert_eq!((&v["channels"], &v["notes"]), (&json!([0]), &json!(3)));
    assert!(import_tab(b"\0\0\0", &options).is_err());
    assert!(import_tab(b"bar 1: r", &options)
        .unwrap_err()
        .contains("no notes"));
}

/// What people paste from the web: a drawn tab, whose lengths are guessed. What was read of it
/// comes as exact text, and that text is the same song.
#[test]
fn a_drawn_tab_is_a_song_too() {
    let text = "A small riff by Nobody\r\n90 bpm\r\n\r\n\
                e|-----------------|-----------------|\r\n\
                B|-----------------|-8b10---5---5h8--|\r\n\
                G|---------2---2---|-----------------|\r\n\
                D|-----2-------2---|-----------------|\r\n\
                A|-----2-------0---|-----------------|\r\n\
                E|-0-0-----3-------|-----------------|\r\n";
    let info = tab_info(text.as_bytes()).unwrap();
    assert_eq!((info.bars, info.tempo, info.tracks[0].notes), (2, 90.0, 13));
    assert_eq!(info.guessed[0], "It is in 4/4");
    assert_eq!(info.drawn[0].columns, [3, 5, 7, 11, 15]);
    assert_eq!((info.drawn[1].line, info.drawn[1].columns.len()), (4, 4));
    let v = info.to_json();
    assert_eq!(v["drawn"][0]["columns"], json!([3, 5, 7, 11, 15]));

    let options = ImportOptions::default();
    let drawn = import_tab(text.as_bytes(), &options).unwrap();
    sound(&drawn.song);
    let notes = played(&drawn.song, 0);
    let starts: Vec<u32> = notes.iter().map(|n| n.0).take(7).collect();
    assert_eq!(starts, [0, 2, 4, 4, 8, 8, 12]);
    assert!(drawn.report.sure > 0.5 && drawn.report.sure < 1.0);
    let exact = import_tab(info.text.unwrap().as_bytes(), &options).unwrap();
    assert_eq!(played(&exact.song, 0), notes);
    assert_eq!(exact.song.bpm, drawn.song.bpm);
    assert_eq!(
        (exact.song.title.as_str(), &drawn.song.title),
        ("A small riff", &exact.song.title)
    );
    assert_eq!(exact.report.sure, 1.0);
}

#[test]
fn a_tab_goes_into_an_open_song() {
    let doc = |song: &NativeSong| NativeDoc::from_song(song.clone()).unwrap();
    let base = made(&score(3)).song;
    let mut s = score(4);
    (s.bars[0].repeat_open, s.bars[1].repeat_times) = (true, 2);
    for bar in &mut s.tracks[0].bars {
        bar[0][0].notes[0].pitch += 1;
        bar[0][0].notes[0].fret += 1;
    }
    s.tracks[0].name = "Second".to_owned();
    // On a track of its own from bar 2 on: the song grows, and the repeat is written out.
    let options = ImportOptions::default();
    let (batch, report) = score_into(&base, &s, (0, 16), &options).unwrap();
    let mut d = doc(&base);
    d.apply(&batch).unwrap();
    let song = &d.song();
    sound(song);
    assert_eq!(played(song, 0), played(&base, 0));
    let found = played(song, 1);
    assert_eq!(
        found,
        [(16, 65), (32, 66), (48, 65), (64, 66), (80, 67), (96, 68)]
    );
    assert_eq!(
        (report.tracks.clone(), report.names.clone()),
        (vec![1], vec!["Second".to_owned()])
    );
    assert!(report.warnings[0].contains("written out"));
    assert_eq!(song.fretboard(1).unwrap().tuning.len(), 6);
    assert_eq!(report.import.notes, 6);
    d.apply(&json!({ "op": "undo" })).unwrap();
    assert_eq!(d.song(), base);

    // Over the notes of a track: what is before and after stays.
    let over = ImportOptions {
        channel: Some(0),
        ..ImportOptions::default()
    };
    let text = "bar 1: h 1:9  h 1:10";
    let (batch, report) = import_tab_into(&base, text.as_bytes(), (0, 8), &over).unwrap();
    let mut d = doc(&base);
    d.apply(&batch).unwrap();
    sound(&d.song());
    let clip = d.song().patterns[0].tracks[0].clip.clone().unwrap();
    let notes: Vec<(u16, u16, u8)> = clip
        .notes
        .iter()
        .map(|n| (n.tick, n.len, n.pitch))
        .collect();
    assert_eq!(
        notes,
        [
            (0, 1920, 64),
            (1920, 1920, 73),
            (3840, 1920, 74),
            (7680, 3840, 66)
        ]
    );
    assert_eq!((report.tracks, clip.instrument), (vec![0], 1));
    assert_eq!(d.song().slots, base.slots);

    // With its tempo, and at the end of the order.
    s.bars[2].tempos = vec![TempoChange {
        at: Frac::ZERO,
        bpm: 200.0,
        glides: false,
    }];
    let with = ImportOptions {
        tempo: true,
        ..ImportOptions::default()
    };
    let (batch, _) = score_into(&base, &s, (1, 0), &with).unwrap();
    let mut d = doc(&base);
    d.apply(&batch).unwrap();
    sound(&d.song());
    let found = cells(&d.song());
    assert_eq!(
        found.iter().map(|c| c.2.as_str()).collect::<Vec<_>>(),
        ["F78", "FC8"]
    );
    assert_eq!(played(&d.song(), 0), played(&base, 0));
    let err = score_into(&base, &s, (3, 0), &with).unwrap_err();
    assert!(err.contains("positions"), "{err}");
}

/// Numbers that look random and are the same every time.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % below.max(1)
    }

    fn of<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.next(list.len() as u64) as usize]
    }
}

/// A score that no musician would write, as a damaged file can ask for it.
fn wild(dice: &mut Dice) -> Score {
    let count = dice.of(&[1, 3, 40, 700]);
    let mut s = score(count.min(100));
    s.bars.resize(count, s.bars[0].clone());
    s.tempo = dice.of(&[0.0, 1.0, 120.0, 1e9, f64::NAN]);
    for bar in &mut s.bars {
        if dice.next(3) == 0 {
            bar.beats = dice.of(&[0, 1, 3, 255, 65535]);
            bar.unit = dice.of(&[0, 1, 4, 7, 32, 65535]);
        }
        bar.repeat_open = dice.next(4) == 0;
        bar.repeat_times = dice.of(&[0, 0, 1, 2, 255]);
        bar.endings = dice.of(&[0, 0, 1, 0x81, u32::MAX]);
        let until = dice.of(&[Until::End, Until::Fine, Until::Coda]);
        let to = dice.of(&[Target::Start, Target::Segno]);
        let back = Sign::Back { to, until };
        bar.signs = vec![dice.of(&[Sign::Coda, Sign::Segno, Sign::Fine, Sign::DaCoda, back])];
        if dice.next(4) == 0 {
            bar.short = Some(dice.of(&[Frac::ZERO, Frac::new(1, 97), Frac::whole(300)]));
        }
        for _ in 0..dice.next(3) {
            bar.tempos.push(TempoChange {
                at: dice.of(&[Frac::ZERO, Frac::new(-1, 3), Frac::whole(1 << 40)]),
                bpm: dice.of(&[0.0, 33.0, 1e30, f64::INFINITY, -5.0]),
                glides: dice.next(2) == 0,
            });
        }
    }
    let track = &mut s.tracks[0];
    track.tuning = dice
        .of(&[&[64u8, 59, 55][..], &[0, 127], &[64; 40]])
        .to_vec();
    (track.capo, track.frets) = (dice.of(&[0, 200]), dice.of(&[0, 24, 255]));
    (track.volume, track.pan) = (dice.of(&[0.0, f32::NAN, 1e9]), dice.of(&[0.0, -99.0]));
    (track.program, track.bank) = (dice.of(&[0, 127, 255]), dice.of(&[0, 255]));
    for beat in track.bars.iter_mut().flatten().flatten() {
        beat.value.part = dice.of(&[0, 1, 4, 64, 65535]);
        beat.value.tuplet = dice.of(&[(1, 1), (0, 0), (255, 1), (1, 255)]);
        beat.whammy = vec![(dice.of(&[0.0, 9e9, f32::NAN]), dice.of(&[0.0, 1e9, -300.0])); 3];
        beat.changes = vec![
            Change::Program(dice.of(&[0, 7, 255])),
            Change::Volume(dice.of(&[0.5, f32::NAN, -3.0])),
        ];
        for note in &mut beat.notes {
            note.pitch = dice.of(&[0, 60, 127, 255]);
            note.vel = dice.of(&[0, 1, 255]);
            note.play.string = dice.of(&[0, 1, 12, 255]);
            note.tie = dice.next(2) == 0;
        }
    }
    track.bars.resize(count, vec![vec![]]);
    s
}

#[test]
fn a_wild_score_does_no_harm() {
    let base = made(&score(3)).song;
    let mut dice = Dice(0x5eed);
    for i in 0..if cfg!(debug_assertions) { 60 } else { 3000 } {
        let s = wild(&mut dice);
        let start = std::time::Instant::now();
        if let Ok(made) = song_from_score(&s, &ImportOptions::default()) {
            sound(&made.song);
        }
        let options = ImportOptions {
            tempo: i % 2 == 0,
            channel: (i % 3 == 0).then_some(0),
            ..ImportOptions::default()
        };
        if let Ok((batch, _)) = score_into(&base, &s, (0, 5), &options) {
            let mut d = NativeDoc::from_song(base.clone()).unwrap();
            d.apply(&batch).unwrap();
            sound(&d.song());
        }
        assert!(
            start.elapsed().as_secs() < 20,
            "score {i} took {:?}",
            start.elapsed()
        );
    }
}

/// `TAB_FILES=folder cargo test -p cubed-mixer --features songs --release --test tab_songs real
/// -- --ignored` makes songs of the files in a folder.
#[test]
#[ignore = "needs a folder of files"]
fn real_files_are_songs() {
    let folder = std::env::var("TAB_FILES").unwrap();
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    let (mut songs, mut none) = (0, 0);
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        let info = tab_info(&bytes).unwrap();
        let made = match import_tab(&bytes, &ImportOptions::default()) {
            Ok(made) => made,
            Err(e) => {
                assert!(info.tracks.iter().all(|t| t.notes == 0), "{path:?}: {e}");
                none += 1;
                continue;
            }
        };
        sound(&made.song);
        // Damaged ones become a song or an error.
        let mut dice = Dice(bytes.len() as u64 + 1);
        for _ in 0..if bytes.len() < 100_000 { 40 } else { 4 } {
            let mut bytes = bytes.clone();
            for _ in 0..1 + dice.next(4) {
                let at = dice.next(bytes.len() as u64) as usize;
                bytes[at] = dice.next(256) as u8;
            }
            let start = std::time::Instant::now();
            if let Ok(made) = import_tab(&bytes, &ImportOptions::default()) {
                sound(&made.song);
            }
            assert!(
                start.elapsed().as_secs() < 5,
                "{path:?}: {:?}",
                start.elapsed()
            );
        }
        let there: usize = info.tracks.iter().map(|t| t.notes).sum();
        let r = &made.report;
        let left_out: usize = r.import.dropped;
        println!(
            "{}: {} of {there} notes, {} tracks, {} patterns, {} orders, {} s, {} shortened, {left_out} dropped {:?} {:?}",
            path.file_name().unwrap().to_string_lossy(),
            r.import.notes,
            r.import.tracks,
            r.import.patterns,
            made.song.sequence.len(),
            r.import.seconds,
            r.import.shortened,
            r.warnings,
            r.import.lost.iter().map(|l| (&l.what, l.count, l.at)).collect::<Vec<_>>(),
        );
        songs += 1;
    }
    println!("{songs} songs, {none} files without notes");
}
