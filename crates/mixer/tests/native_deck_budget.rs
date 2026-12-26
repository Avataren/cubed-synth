//! What clips and lanes cost, as tests with stated limits: an imported song beside its MIDI
//! file, many lanes that move at once, a large clip exchanged while it sounds, a seek into a
//! crowd of notes, and the time a song takes to be built. Each prints what it measured.
//! And, since the two are played side by side here: when the notes of an import start.
//!
//! The limits hold for a release build only (see `native_budget.rs`); a debug build checks
//! that everything plays.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use clip_song::*;
use cubed_midi::{Message, MidiFile, Track};
use cubed_mixer::midi::{MidiBank, MidiSongPlayer, SynthOptions};
use cubed_mixer::songs::{
    import_midi, ClipPlay, ImportOptions, NativeBuild, NativeSongPlayer, SongData, SongOptions,
    SongPlayer,
};
use cubed_mixer::SongControl;
use cubed_tracker::native::NativeSong;

/// The tests measure time, so they take turns.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

const CHECKED: bool = !cfg!(debug_assertions);

fn turn() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// The seconds a player takes for each block, over these many blocks.
fn blocks(player: &mut dyn SongPlayer, count: usize) -> Vec<f64> {
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let one = |_| {
        let start = Instant::now();
        player.render(&mut l, &mut r);
        start.elapsed().as_secs_f64()
    };
    (0..count).map(one).collect()
}

type Build<'a> = &'a dyn Fn() -> Box<dyn SongPlayer>;

/// The time of the same blocks played several times: of each the shortest, which the rest of
/// the computer disturbed least. As a share of real time, and of the worst block its share.
/// The players take turns, so that what slows the computer down for a while slows them all.
fn shares<const N: usize>(rounds: usize, seconds: f64, players: [Build; N]) -> [[f64; 2]; N] {
    let count = (seconds * RATE as f64) as usize / BLOCK;
    let mut best = [(); N].map(|_| vec![f64::MAX; count]);
    for _ in 0..rounds {
        for (best, player) in best.iter_mut().zip(players) {
            let mut player = player();
            player.control(SongControl::Play);
            let times = blocks(&mut *player, count);
            best.iter_mut().zip(times).for_each(|(b, t)| *b = b.min(t));
        }
    }
    let block = BLOCK as f64 / RATE as f64;
    best.map(|best| {
        let worst = best.iter().fold(0.0f64, |a, b| a.max(*b));
        [
            best.iter().sum::<f64>() / (count as f64 * block),
            worst / block,
        ]
    })
}

fn native(song: &NativeSong) -> Box<dyn SongPlayer> {
    let options = SongOptions::default();
    let build = NativeBuild::default();
    Box::new(NativeSongPlayer::new(song.clone(), RATE, options, true, &build).unwrap())
}

fn midi(bytes: &[u8]) -> Box<dyn SongPlayer> {
    let bank = MidiBank::general_midi();
    let options = SynthOptions::default();
    Box::new(MidiSongPlayer::open(bytes, bank, RATE, 0, &options).unwrap())
}

#[test]
fn an_imported_song_costs_hardly_more_than_its_file() {
    let _turn = turn();
    let bytes = midi_songs::dense(8).write();
    let song = import_midi(&bytes, "", &ImportOptions::default())
        .unwrap()
        .song;
    let seconds = if CHECKED { 12.0 } else { 1.0 };
    let [file, import] = shares(3, seconds, [&|| midi(&bytes), &|| native(&song)]);
    let ratio = import[0] / file[0];
    println!(
        "imported song: {:.1} % of real time (worst block {:.0} %), its file {:.1} % ({:.0} %): {ratio:.2} times",
        100.0 * import[0],
        100.0 * import[1],
        100.0 * file[0],
        100.0 * file[1],
    );
    assert!(!CHECKED || ratio < 1.3, "{ratio:.2} times");
}

#[test]
fn an_imported_song_of_twelve_instruments_is_built_soon() {
    let _turn = turn();
    let bytes = midi_songs::dense(8).write();
    let options = ImportOptions {
        tracks: Some((0..12).collect()),
        ..ImportOptions::default()
    };
    let song = import_midi(&bytes, "", &options).unwrap().song;
    // (The first build loads what all share.)
    drop(native(&song));
    let build = || {
        let start = Instant::now();
        let player = native(&song);
        let took = 1e3 * start.elapsed().as_secs_f64();
        drop(player);
        took
    };
    let took = (0..3).map(|_| build()).fold(f64::MAX, f64::min);
    println!("an imported song of twelve tracks: built in {took:.0} ms");
    assert!(!CHECKED || took < 150.0, "{took:.0} ms");
}

/// 32 tracks with a held note each, played by a patch of the bank.
fn crowd(program: u8) -> NativeSong {
    let bank = MidiBank::general_midi();
    let patch = bank
        .song_patch(bank.program(0, 0, program).unwrap())
        .to_string();
    let mut song = song(&[patch], &[64], 32);
    for track in 0..32 {
        let pitch = 40 + track as u8;
        put(&mut song, 0, track, clip(1, &[(0, 64 * 240, pitch, 90)]));
    }
    song
}

#[test]
fn a_hundred_lanes_that_move_at_once_cost_little() {
    let _turn = turn();
    let program = 81;
    let plain = crowd(program);
    let patch = plain.patches[0].1.clone();
    let doc = cubed_dsp::patch_edit::PatchDoc::from_json(&patch).unwrap();
    let points = |low: f32, high: f32| -> Vec<(u16, f32, bool)> {
        (0..32)
            .map(|i| (i * 480, if i % 2 == 0 { low } else { high }, false))
            .collect()
    };
    let seconds = if CHECKED { 5.0 } else { 0.5 };
    // What people move; and what costs the most, a setting of an envelope, which each voice
    // has for itself.
    for (kind, params) in [
        ("zdf_filter", ["cutoff", "resonance"]),
        ("envelope", ["attack", "decay"]),
    ] {
        let node = doc.nodes().into_iter().find(|n| n.type_name == kind);
        let node = node.expect(kind).id.clone();
        let mut with = plain.clone();
        for track in 0..32 {
            let strip = ["volume", "pan", "pitch", "macro1"][track % 4];
            let mut lanes = vec![lane(strip, &points(0.2, 0.9))];
            for param in params {
                let (low, high) = if param == "cutoff" {
                    (300.0, 9_000.0)
                } else {
                    (0.3, 0.6)
                };
                lanes.push(lane(&format!("1/{node}/{param}"), &points(low, high)));
            }
            put_lanes(&mut with, 0, track, lanes);
        }
        let [base, with] = shares(4, seconds, [&|| native(&plain), &|| native(&with)]);
        let more = with[0] / base[0] - 1.0;
        println!(
            "32 lanes of tracks and 64 of parameters ({params:?} of a {kind}): {:.2} % of real time over {:.1} %, {:.0} % more",
            100.0 * (with[0] - base[0]),
            100.0 * base[0],
            100.0 * more
        );
        // (An eighth more instructions.)
        assert!(!CHECKED || more < 0.25, "{:.0} % more", 100.0 * more);
    }
}

/// Four tracks that hold sixteen notes each, all an engine has voices for, and the clip of the
/// first has thousands more.
#[test]
fn a_large_clip_is_exchanged_within_a_block() {
    let _turn = turn();
    let bank = MidiBank::general_midi();
    let patch = bank.song_patch(bank.program(0, 0, 48).unwrap()).to_string();
    let mut patch: serde_json::Value = serde_json::from_str(&patch).unwrap();
    patch["playing"]["polyphony"] = 16.into();
    let mut song = song(&[patch.to_string()], &[256], 4);
    let held = |track: usize| (0..16).map(move |i| (0, 61_000, 30 + 16 * track as u8 + i, 80));
    let mut list: Vec<_> = held(0).collect();
    for i in 0..4_080u32 {
        let tick = 24_000 + (i / 32 * 280) as u16;
        list.push((tick, 200, 95 + (i % 32) as u8, 80));
    }
    put(&mut song, 0, 0, clip(1, &list));
    for track in 1..4 {
        put(
            &mut song,
            0,
            track,
            clip(1, &held(track).collect::<Vec<_>>()),
        );
    }
    let build = NativeBuild {
        note_limit: 64,
        ..NativeBuild::default()
    };
    let mut rig = Rig::with(&song, true, &build);
    rig.player.control(SongControl::Play);
    rig.run(4_800);
    let sounding = rig.player.deck_load().1;
    assert_eq!(sounding, 64);
    // Each time every held note of the clip is a little longer or shorter, louder or softer.
    let other = |i: usize| {
        let mut notes = notes(&list);
        for note in &mut notes[..16] {
            note.len = 60_000 + 10 * (i % 7) as u16;
            note.vel = 60 + (i % 40) as u8;
        }
        Arc::new(ClipPlay::of_notes(1, notes))
    };
    let mut took = Vec::new();
    for i in 0..100 {
        let mut data = SongData::Clip {
            pattern: 0,
            track: 0,
            clip: Some(other(i)),
        };
        let start = Instant::now();
        rig.player.deliver(&mut data);
        let deliver = start.elapsed().as_secs_f64();
        let next = blocks(&mut rig.player, 6);
        let usual = next[3..].iter().fold(f64::MAX, |a, b| a.min(*b));
        took.push([1e6 * deliver, 1e6 * (next[0] - usual), 1e6 * usual]);
        drop(data);
    }
    let middle = |what: usize| {
        let mut x: Vec<_> = took.iter().map(|t| t[what]).collect();
        x.sort_by(f64::total_cmp);
        x[x.len() / 2]
    };
    let [deliver, more, usual] = [middle(0), middle(1), middle(2)];
    println!(
        "a clip of {} notes exchanged while {sounding} sound: {deliver:.1} us, and the block after it takes {more:.1} us more than the {usual:.0} us of a usual one",
        list.len()
    );
    assert_eq!(rig.player.deck_load().1, sounding);
    assert!(
        !CHECKED || deliver + more < 50.0,
        "{:.1} us",
        deliver + more
    );
}

#[test]
fn a_seek_looks_for_the_notes_under_way_in_time() {
    let _turn = turn();
    let bank = MidiBank::general_midi();
    let patch = bank.song_patch(bank.program(0, 0, 48).unwrap()).to_string();
    // 64 patterns of four rows with 256 notes on each of 8 tracks, one of which goes on to
    // the end.
    let mut song = song(&[patch], &[4; 64], 8);
    for pattern in 0..64 {
        for track in 0..8 {
            let mut list: Vec<_> = (0..31)
                .map(|i| (i * 30, 25, 20 + (i % 90) as u8, 80))
                .collect();
            list.push((1, 60_000, 30 + pattern as u8, 80));
            put(&mut song, pattern, track, clip(1, &list));
        }
    }
    let mut rig = Rig::new(&song);
    rig.player.control(SongControl::Play);
    rig.run(4_800);
    let mut took = Vec::new();
    for _ in 0..40 {
        rig.player.control(SongControl::Seek { order: 0, row: 0 });
        blocks(&mut rig.player, 40);
        rig.player.control(SongControl::Seek { order: 62, row: 2 });
        // The block that looks for them and starts them, and some that only play them.
        let after = blocks(&mut rig.player, 6);
        let usual = after[3..].iter().fold(f64::MAX, |a, b| a.min(*b));
        took.push(1e3 * (after[0] - usual));
        assert!(rig.player.deck_load().1 > 8);
    }
    took.sort_by(f64::total_cmp);
    let more = took[took.len() / 2];
    println!(
        "a seek over {} notes: {more:.3} ms more than a usual block",
        64 * 8 * 32
    );
    assert!(!CHECKED || more < 0.5, "{more:.3} ms");
}

// ----- when the notes start -------------------------------------------------

/// Notes that begin out of silence, on no grid, played by drums and a plucked string.
fn scattered() -> (MidiFile, Vec<u64>) {
    let mut track = Track::new();
    track.add(0, cubed_midi::Meta::bpm(113.0));
    track.add(0, midi_songs::program(0, 0));
    let mut starts = Vec::new();
    let mut at = 0;
    for i in 0..40u64 {
        // (480 ticks a quarter note are 960 of a song's.)
        at += 700 + i * 137 % 311;
        starts.push(at);
        track.note(at, 90, 9, [36, 38, 42, 37][i as usize % 4], 110);
    }
    track.add(
        at + 960,
        Message::NoteOff {
            channel: 9,
            key: 36,
            velocity: 0,
        },
    );
    (MidiFile::parallel(480, vec![track]), starts)
}

#[test]
fn an_imported_note_starts_where_the_file_has_it() {
    let _turn = turn();
    let (file, starts) = scattered();
    let bytes = file.write();
    let song = import_midi(&bytes, "", &ImportOptions::default())
        .unwrap()
        .song;
    let render = |mut player: Box<dyn SongPlayer>| {
        player.set_looped(false);
        player.control(SongControl::Play);
        let mut sound = Vec::new();
        while sound.len() < 40 * RATE as usize {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            player.render(&mut l, &mut r);
            sound.extend(l.iter().zip(&r).map(|(l, r)| l + r));
        }
        sound
    };
    let (file, import) = (render(midi(&bytes)), render(native(&song)));
    // Where it gets loud: ten times what the 10 ms before had.
    let attack = |sound: &[f32], near: usize| {
        let before = sound[near - 1_000..near - 480].iter();
        let before = before.fold(1e-5f32, |a, b| a.max(b.abs()));
        let after = sound[near - 480..near + 2_400].iter();
        let loud = after.clone().fold(0.0f32, |a, b| a.max(b.abs()));
        let start = sound[near - 480..]
            .iter()
            .position(|x| x.abs() > before * 4.0);
        (loud > 20.0 * before).then(|| start.unwrap() + near - 480)
    };
    let mut apart = Vec::new();
    for tick in starts {
        let near = (tick as f64 * 60.0 / 113.0 / 480.0 * RATE as f64) as usize;
        if let (Some(a), Some(b)) = (attack(&file, near), attack(&import, near)) {
            apart.push(b as i64 - a as i64);
        }
    }
    println!("notes of an import start {apart:?} frames after the file's");
    assert!(apart.len() >= 30, "{}", apart.len());
    assert!(apart.iter().all(|a| a.abs() <= BLOCK as i64));
}
