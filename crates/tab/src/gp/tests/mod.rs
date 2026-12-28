//! Scores by chance written as each version writes them, read again; and damaged ones.

mod write;

#[path = "../../../tests/common/mod.rs"]
mod common;

use common::Rng;
use cubed_tracker::native::tab::*;

use super::packed::tests::{filed, packed};
use super::{binary, read, shape};
use crate::score::*;

const TUNING: [u8; 6] = [64, 59, 55, 50, 45, 40];

/// A score with whatever a version has a word for: 300, 400, 406, 500, 510, 600 or 700.
fn any_score(rng: &mut Rng, version: u32) -> Score {
    let (five, six) = (version >= 500, version >= 600);
    let count = 1 + rng.below(6);
    let mut score = Score {
        format: match version {
            300 => Format::GuitarPro3,
            400 | 406 => Format::GuitarPro4,
            500 | 510 => Format::GuitarPro5,
            600 => Format::GuitarPro6,
            _ => Format::GuitarPro7,
        },
        title: "A <title> & more".to_owned(),
        artist: "Nobody".to_owned(),
        copyright: "None".to_owned(),
        tempo: 60.0 + rng.below(120) as f64,
        sure: 1.0,
        ..Score::default()
    };
    let feels = [
        Feel::Straight,
        Feel::Triplet(Pair::Eighths),
        Feel::Triplet(Pair::Sixteenths),
        Feel::Dotted(Pair::Eighths),
        Feel::Scottish(Pair::Sixteenths),
    ];
    let one_feel = feels[rng.below(2)];
    for i in 0..count {
        let mut bar = MasterBar {
            beats: [4, 3, 6][rng.below(3)],
            unit: 4,
            repeat_open: rng.one_in(3),
            repeat_times: [0, 0, 2, 3][rng.below(4)],
            feel: match version {
                300..500 => one_feel,
                500..600 => feels[rng.below(3)],
                _ => feels[rng.below(5)],
            },
            ..MasterBar::default()
        };
        if bar.beats == 6 {
            bar.unit = 8;
        }
        if rng.one_in(3) {
            bar.section = format!("Part {i}");
        }
        if five && rng.one_in(3) {
            bar.endings = 1 + rng.below(7) as u32;
        }
        // (Each sign has one bar.)
        if five && i < binary::SIGNS.len() && rng.one_in(3) {
            bar.signs.push(binary::SIGNS[(i * 5) % binary::SIGNS.len()]);
        }
        score.bars.push(bar);
    }
    let guitar = Track {
        name: "Guitar".to_owned(),
        kind: Kind::Strings,
        tuning: TUNING.to_vec(),
        capo: rng.below(4) as u8,
        frets: 24,
        program: rng.below(128) as u8,
        volume: rng.below(17) as f32 / 16.0,
        pan: rng.below(17) as f32 / 8.0 - 1.0,
        ..Track::default()
    };
    let drums = Track {
        name: "Drums".to_owned(),
        kind: Kind::Drums,
        tuning: vec![0; 6],
        frets: 36,
        channel: 9,
        volume: 0.5,
        ..Track::default()
    };
    for mut track in [guitar, drums] {
        for i in 0..count {
            let voices = if five { 1 + rng.below(2) } else { 1 };
            let bar = &mut score.bars[i];
            let voices = (0..voices).map(|v| any_voice(rng, version, &track, v, bar));
            let voices = voices.collect();
            track.bars.push(voices);
        }
        if six {
            // The first beat's sound is where the track starts.
            track.program = track.program.min(127);
        }
        score.tracks.push(track);
    }
    score
}

fn any_voice(
    rng: &mut Rng,
    version: u32,
    track: &Track,
    voice: usize,
    bar: &mut MasterBar,
) -> Vec<Beat> {
    let mut out = Vec::new();
    let mut at = crate::Frac::ZERO;
    loop {
        let mut value = Value {
            part: 1 << rng.below(6),
            dots: rng.one_in(5) as u8,
            ..Value::default()
        };
        if rng.one_in(6) {
            value.tuplet = [(3, 2), (5, 4), (6, 4), (7, 4), (9, 8)][rng.below(5)];
        }
        let next = at + value.length();
        if next > bar.length() || out.len() > 12 {
            break;
        }
        let first = out.is_empty();
        let mut beat = any_beat(rng, version, track, value);
        if track.channel == 0 && voice == 0 && !first {
            if rng.one_in(8) {
                let bpm = 50.0 + rng.below(100) as f64;
                let glides = false;
                bar.tempos.push(TempoChange { at, bpm, glides });
            }
            if rng.one_in(8) {
                beat.changes.push(Change::Program(rng.below(128) as u8));
            }
            if version < 600 && rng.one_in(8) {
                beat.changes
                    .insert(0, Change::Volume(rng.below(17) as f32 / 16.0));
            }
        }
        if version != 300 && rng.one_in(6) && !beat.notes.is_empty() {
            out.extend(any_grace(rng, version, track, &beat));
        }
        out.push(beat);
        at = next;
    }
    if out.is_empty() {
        out.push(Beat {
            value: Value::default(),
            ..Beat::default()
        });
    }
    out
}

/// The key of a fret; of a drum itself.
fn key(track: &Track, string: usize, fret: u8) -> u8 {
    match track.kind {
        Kind::Drums => fret,
        _ => track.tuning[string] + track.capo + fret,
    }
}

fn any_beat(rng: &mut Rng, version: u32, track: &Track, value: Value) -> Beat {
    let (four, five, six) = (version >= 400, version >= 500, version >= 600);
    let drums = track.kind == Kind::Drums;
    let mut beat = Beat {
        value,
        ..Beat::default()
    };
    if rng.one_in(8) {
        beat.text = "slowly & <softly>".to_owned();
    }
    if rng.one_in(8) {
        beat.chord = ["Am7", "C", "F#m"][rng.below(3)].to_owned();
    }
    if rng.one_in(5) {
        return beat;
    }
    // What is of the beat is of all its notes.
    let mut of = Play::default();
    let dynamic = 3 + rng.below(4) as i32;
    if !drums {
        if rng.one_in(8) {
            of.strike = [Strike::Tap, Strike::Slap, Strike::Pop][rng.below(3)];
        }
        if rng.one_in(8) {
            of.vibrato = Shake::Wide;
        } else if !four && rng.one_in(8) {
            of.vibrato = Shake::Slight;
        }
        if four && rng.one_in(8) {
            of.stroke = [Stroke::Down, Stroke::Up][rng.below(2)];
        }
        if four && rng.one_in(8) {
            beat.whammy = [
                vec![(0.0, 0.0), (0.5, -200.0), (1.0, 0.0)],
                vec![(0.0, -100.0), (0.25, 50.0), (0.75, 50.0), (1.0, 0.0)],
            ][rng.below(2)]
            .clone();
        }
        if six && rng.one_in(8) {
            of.tremolo = [480, 240, 120][rng.below(3)];
        }
        if !four && rng.one_in(8) {
            // (Of Guitar Pro 3 these are the beat's.)
            of.harmonic = [Harmonic::Natural, Harmonic::Artificial][rng.below(2)];
        }
    }
    for string in 0..6 {
        if !rng.one_in(3) {
            continue;
        }
        let mut note = Note {
            fret: match drums {
                true => 35 + rng.below(40) as u8,
                false => rng.below(20) as u8,
            },
            play: of,
            ..Note::default()
        };
        note.play.string = string as u8 + 1;
        note.pitch = key(track, string, note.fret);
        if !drums {
            any_play(rng, version, &mut note);
        } else if rng.one_in(6) {
            note.play.mark = Mark::Ghost;
        }
        if note.play.harmonic != Harmonic::None {
            let kind = note.play.harmonic;
            let mut partial = 2 + rng.below(if five { 4 } else { 3 }) as u8;
            if kind == Harmonic::Pinch || kind == Harmonic::Tapped && !five || !four {
                partial = 2;
            }
            if kind == Harmonic::Natural {
                note.play
                    .touch([12, 7, 5, 4, 3, 2, 19, 24, 9, 16][rng.below(10)]);
                partial = note.play.partial;
                note.fret = 0;
            }
            note.play.partial = partial;
            note.pitch = key(track, string, note.fret) + overtone(partial);
        }
        note.vel = shape::marked(shape::dynamic(dynamic), note.play.mark);
        beat.notes.push(note);
    }
    let many = beat.notes.len() > 1;
    if !drums && of.stroke == Stroke::None && many && rng.one_in(4) {
        let way = [Stroke::Down, Stroke::Up][rng.below(2)];
        binary::strum(&mut beat.notes, way, 30 << rng.below(5));
    }
    beat
}

fn any_play(rng: &mut Rng, version: u32, note: &mut Note) {
    let four = version >= 400;
    let play = &mut note.play;
    if rng.one_in(6) {
        let up = [50.0, 100.0, 200.0, 400.0][rng.below(4)];
        play.bend = shape::bend(
            &[
                vec![(0.0, 0.0), (0.5, up)],
                vec![(0.0, up)],
                vec![(0.0, 0.0), (0.25, up), (0.75, up), (1.0, 0.0)],
                vec![(0.0, up), (0.5, up), (1.0, 0.0)],
            ][rng.below(4)],
        );
    }
    play.ring = rng.one_in(8);
    if rng.one_in(8) {
        play.damp = Damp::Dead;
    }
    note.leads = match rng.below(8) {
        0 => Reach::Hammer,
        1 => Reach::Shift,
        2 if four => Reach::Slide,
        _ => Reach::Struck,
    };
    if !four {
        if rng.one_in(8) {
            play.mark = Mark::Ghost;
        }
        return;
    }
    if rng.one_in(6) {
        let marks = [Mark::Ghost, Mark::Accent, Mark::Heavy];
        play.mark = marks[rng.below(3)];
    }
    if play.vibrato == Shake::None && rng.one_in(8) {
        play.vibrato = Shake::Slight;
    }
    play.staccato = rng.one_in(8);
    if play.damp == Damp::Open && rng.one_in(6) {
        play.damp = Damp::Palm;
    }
    if matches!(note.leads, Reach::Struck) && rng.one_in(8) {
        play.slide_out = [SlideOut::Down, SlideOut::Up][rng.below(2)];
    }
    let slides = matches!(note.leads, Reach::Shift | Reach::Slide);
    let free = version >= 500 || !slides && play.slide_out == SlideOut::None;
    if free && rng.one_in(8) {
        play.slide_in = [SlideIn::Below, SlideIn::Above][rng.below(2)];
    }
    if version < 600 && rng.one_in(8) {
        play.tremolo = [480, 240, 120][rng.below(3)];
    }
    if rng.one_in(8) {
        play.trill = [1, 2, 3][rng.below(3)];
        play.trill_ticks = [240, 120, 60][rng.below(3)];
    } else if rng.one_in(5) {
        let kinds = [
            Harmonic::Natural,
            Harmonic::Artificial,
            Harmonic::Pinch,
            Harmonic::Tapped,
        ];
        play.harmonic = kinds[rng.below(4)];
    }
}

/// A grace note before some of a beat's notes.
fn any_grace(rng: &mut Rng, version: u32, track: &Track, beat: &Beat) -> Option<Beat> {
    let main = &beat.notes[rng.below(beat.notes.len())];
    // (A note that sounds somewhere else than it is stopped is no place to bend to.)
    if main.play.harmonic != Harmonic::None {
        return None;
    }
    let string = main.play.string;
    let mut note = Note {
        fret: match track.kind {
            Kind::Drums => main.fret,
            _ => rng.below(19) as u8,
        },
        vel: shape::dynamic(1 + rng.below(8) as i32),
        leads: [Reach::Struck, Reach::Slide, Reach::Hammer][rng.below(3)],
        ..Note::default()
    };
    note.play.string = string;
    note.pitch = key(track, string as usize - 1, note.fret);
    if version >= 500 && track.kind != Kind::Drums {
        note.play.damp = [Damp::Open, Damp::Dead][rng.below(2)];
    }
    let mut grace = Grace::Before;
    if version >= 500 && rng.one_in(3) {
        grace = Grace::OnBeat;
    }
    Some(Beat {
        value: Value {
            part: [16, 32, 64][rng.below(3)],
            ..Value::default()
        },
        grace,
        notes: vec![note],
        ..Beat::default()
    })
}

fn written(score: &Score, version: u32) -> Vec<u8> {
    match version {
        600 => packed(&filed("score.gpif", write::gpif(score).as_bytes())),
        700 => write::zipped(&write::gpif(score)),
        version => write::binary(score, version),
    }
}

const VERSIONS: [u32; 7] = [300, 400, 406, 500, 510, 600, 700];

#[test]
fn every_version_reads_what_it_can_say() {
    for seed in 1..=if cfg!(debug_assertions) { 25 } else { 2000 } {
        for version in VERSIONS {
            let mut rng = Rng(seed * 7919);
            let mut score = any_score(&mut rng, version);
            let mut read = read(&written(&score, version)).unwrap();
            assert_eq!(read.lost, Lost::default(), "{version}, seed {seed}");
            for score in [&mut score, &mut read] {
                for track in &mut score.tracks {
                    if track.kind == Kind::Drums {
                        track.tuning.clear();
                    }
                    let beats = track.bars.iter_mut().flatten().flatten();
                    for beat in beats {
                        beat.notes.sort_by_key(|n| n.play.string);
                        if track.kind == Kind::Drums && version >= 600 {
                            // (Their strings and frets are nobody's.)
                            for note in &mut beat.notes {
                                (note.fret, note.play.string) = (0, 0);
                            }
                            beat.notes.sort_by_key(|n| n.pitch);
                        }
                    }
                }
            }
            for (t, (a, b)) in score.tracks.iter().zip(&read.tracks).enumerate() {
                for (i, (a, b)) in a.bars.iter().zip(&b.bars).enumerate() {
                    for (v, (a, b)) in a.iter().zip(b).enumerate() {
                        for (n, (a, b)) in a.iter().zip(b).enumerate() {
                            let place = format!(
                                "{version}, seed {seed}, track {t}, bar {i}, voice {v}, beat {n}"
                            );
                            assert_eq!(a, b, "{place}");
                        }
                    }
                }
            }
            let (a, b) = (format!("{score:?}"), format!("{read:?}"));
            let same = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
            let part = |s: &str| -> String {
                s.chars().skip(same.saturating_sub(120)).take(240).collect()
            };
            assert!(
                score == read,
                "{version}, seed {seed}:\n{}\n{}",
                part(&a),
                part(&b)
            );
        }
    }
}

/// Seed 421 of the scores above: 1039/1008 of a quarter, which six digits of a bar do not tell
/// from 637/618.
#[test]
fn a_tempo_is_on_its_beat_among_tuplets() {
    let value = |part, tuplet| Value {
        part,
        tuplet,
        ..Value::default()
    };
    let before = [
        value(4, (9, 8)),
        value(32, (1, 1)),
        value(64, (7, 4)),
        value(64, (6, 4)),
        value(64, (1, 1)),
    ];
    let rest = |value| Beat {
        value,
        ..Beat::default()
    };
    let mut beats: Vec<Beat> = before.into_iter().map(rest).collect();
    let at = beats
        .iter()
        .fold(crate::Frac::ZERO, |at, b| at + b.value.length());
    assert!(at.denominator() > 960, "{at:?}");
    beats.push(rest(value(8, (1, 1))));
    let bar = MasterBar {
        beats: 4,
        unit: 4,
        tempos: vec![TempoChange {
            at,
            bpm: 130.0,
            glides: false,
        }],
        ..MasterBar::default()
    };
    let track = Track {
        tuning: TUNING.to_vec(),
        bars: vec![vec![beats]],
        ..Track::default()
    };
    let score = Score {
        tempo: 75.0,
        bars: vec![bar],
        tracks: vec![track],
        ..Score::default()
    };
    for version in [600, 700] {
        let read = read(&written(&score, version)).unwrap();
        assert_eq!(read.bars, score.bars, "{version}");
    }
}

/// Version 6 names a drum by two numbers, and does not say how many frets there are.
#[test]
fn drums_of_version_6_have_their_keys_or_are_missed() {
    let note = |pitch| Note {
        pitch,
        vel: 95,
        play: Play {
            string: 1,
            ..Play::default()
        },
        ..Note::default()
    };
    let score = Score {
        tempo: 120.0,
        bars: vec![MasterBar {
            beats: 4,
            unit: 4,
            ..MasterBar::default()
        }],
        tracks: vec![Track {
            tuning: TUNING.to_vec(),
            kind: Kind::Drums,
            bars: vec![vec![vec![Beat {
                notes: [36, 38, 46, 54].map(note).to_vec(),
                ..Beat::default()
            }]]],
            ..Track::default()
        }],
        ..Score::default()
    };
    let mut text = write::gpif(&score);
    // (Of the last nothing is known.)
    for (key, element, variation) in [(36, 0, 0), (38, 1, 2), (46, 10, 2), (54, 40, 0)] {
        let from = format!("<InstrumentArticulation>{key}</InstrumentArticulation>");
        let to = format!(
            "<Properties><Property name=\"Element\"><Element>{element}</Element></Property>\
             <Property name=\"Variation\"><Variation>{variation}</Variation></Property></Properties>"
        );
        assert!(text.contains(&from));
        text = text.replace(&from, &to);
    }
    let from = text.find("<Property name=\"FretCount\">").unwrap();
    let to = from + text[from..].find("</Property>").unwrap() + "</Property>".len();
    text.replace_range(from..to, "");
    let read = read(&packed(&filed("score.gpif", text.as_bytes()))).unwrap();
    let keys: Vec<u8> = read.tracks[0].bars[0][0][0]
        .notes
        .iter()
        .map(|n| n.pitch)
        .collect();
    assert_eq!(keys, [36, 37, 46]);
    assert_eq!(
        read.lost.0,
        [("a drum that no key is known for".to_owned(), 1, 0)]
    );
    assert_eq!(read.tracks[0].frets, 24);
}

/// Reads a damaged file and makes the most of what comes of it.
fn try_all(bytes: &[u8]) {
    let Ok(score) = read(bytes) else {
        return;
    };
    assert!(!score.bars.is_empty() && !score.tracks.is_empty());
    for (i, track) in score.tracks.iter().enumerate() {
        assert_eq!(track.bars.len(), score.bars.len());
        let sound = score.sound(i, 960);
        if let Some(frame) = score.frame(i, 960) {
            crate::exact_text(&sound.notes, &frame);
        }
    }
}

/// Changes some of a file.
fn damage(rng: &mut Rng, bytes: &mut Vec<u8>) {
    let len = bytes.len();
    match rng.below(5) {
        // Its end is missing.
        0 => bytes.truncate(rng.below(len)),
        // A size is very large, or less than nothing.
        1 | 2 => {
            let at = rng.below(len.saturating_sub(4));
            let huge = [u32::MAX, i32::MAX as u32, 1 << 24, 70_000, 0][rng.below(5)];
            for (b, n) in bytes[at..].iter_mut().zip(huge.to_le_bytes()) {
                *b = n;
            }
        }
        3 => {
            for _ in 0..1 + rng.below(8) {
                bytes[rng.below(len)] = rng.next() as u8;
            }
        }
        // A part is there twice, or not at all.
        _ => {
            let (a, b) = (rng.below(len), rng.below(len));
            let part = bytes[a.min(b)..a.max(b)].to_vec();
            match rng.below(2) {
                0 => drop(bytes.drain(a.min(b)..a.max(b))),
                _ => drop(bytes.splice(a.min(b)..a.min(b), part)),
            }
        }
    }
}

#[test]
fn damaged_files_do_no_harm() {
    let rounds = if cfg!(debug_assertions) { 150 } else { 20_000 };
    for version in VERSIONS {
        let mut rng = Rng(version as u64 + 1);
        for round in 0..rounds {
            let mut score = any_score(&mut Rng(1 + round / 50), version);
            score.bars.truncate(3);
            // (What is damaged of the later ones is their text: a container says itself that
            // it is damaged.)
            let mut bytes = match version {
                600.. => write::gpif(&score).into_bytes(),
                version => write::binary(&score, version),
            };
            damage(&mut rng, &mut bytes);
            match version {
                600.. => try_all(&write::zipped(&String::from_utf8_lossy(&bytes))),
                _ => try_all(&bytes),
            }
        }
        let mut bytes = written(&any_score(&mut rng, version), version);
        for _ in 0..rounds / 10 {
            damage(&mut rng, &mut bytes);
            try_all(&bytes);
            if bytes.len() < 100 || rng.one_in(4) {
                bytes = written(&any_score(&mut rng, version), version);
            }
        }
    }
}

/// `TAB_FILES=folder cargo test -p cubed-tab --release real -- --ignored` damages the files in
/// a folder.
#[test]
#[ignore]
fn real_files_damaged_do_no_harm() {
    let folder = std::env::var("TAB_FILES").unwrap();
    let mut slowest = (std::time::Duration::ZERO, String::new());
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        let whole = std::fs::read(&path).unwrap();
        let mut rng = Rng(whole.len() as u64 + 1);
        for round in 0..200 {
            let mut bytes = whole.clone();
            // Of the later versions the text, half of the time.
            let gpif = super::gpif(&bytes).ok().filter(|_| round % 2 == 0);
            if let Some(text) = gpif {
                bytes = text.into_bytes();
                damage(&mut rng, &mut bytes);
                bytes = write::zipped(&String::from_utf8_lossy(&bytes));
            } else {
                damage(&mut rng, &mut bytes);
            }
            let start = std::time::Instant::now();
            try_all(&bytes);
            let time = start.elapsed();
            if time > slowest.0 {
                slowest = (time, format!("{} {round}", path.display()));
            }
        }
    }
    println!("the slowest: {slowest:?}");
}

#[test]
fn a_small_file_cannot_ask_for_much() {
    // A bar that is named a million times, with a voice that is; beats with the same notes.
    let many = |id: &str, count| vec![id; count].join(" ");
    let gpif = format!(
        "<GPIF><MasterTrack><Tracks>0</Tracks></MasterTrack><Tracks><Track id='0'/></Tracks>\
         <MasterBars>{}</MasterBars><Bars><Bar id='0'><Voices>{}</Voices></Bar></Bars>\
         <Voices><Voice id='0'><Beats>{}</Beats></Voice></Voices>\
         <Beats><Beat id='0'><Notes>{}</Notes></Beat></Beats></GPIF>",
        "<MasterBar><Bars>0</Bars></MasterBar>".repeat(4000),
        many("0", 3000),
        many("0", 3000),
        many("0", 3000),
    );
    let start = std::time::Instant::now();
    assert!(read(&write::zipped(&gpif)).is_err());
    let deep = format!("<GPIF><MasterBars>{}", "<MasterBar><Bars>".repeat(100_000));
    assert!(read(&write::zipped(&deep)).is_err());
    assert!(start.elapsed().as_secs() < 20);
}

#[test]
fn what_is_no_guitar_pro_file_is_said_so() {
    for bytes in [
        &b""[..],
        b"MThd",
        b"PK\x03\x04",
        b"BCFZ",
        b"\x05hello",
        &[0; 5000],
    ] {
        assert!(read(bytes).is_err());
    }
    let mut old = b"\x18FICHE GUITAR PRO v2.21".to_vec();
    old.resize(200, 0);
    let error = read(&old).unwrap_err();
    assert!(error.contains("Guitar Pro 2"), "{error}");
}
