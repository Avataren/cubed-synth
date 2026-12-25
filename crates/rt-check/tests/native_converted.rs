//! A song of cells whose tracks were turned to notes plays as loud as it did: each track,
//! converted, beside its own cells. (Here since this crate has both the editor of a song and
//! its player.)
//!
//! (A patch without a `playing` of its own is told no velocity by cells, and by the clip made of
//! them neither: its `touch` is 0. With 1 the electric piano here would be 2 dB softer and another
//! sound.)
//!
//! Three things do differ, and are taken out of the instruments before the levels are held
//! against each other; what the song as it is gives is printed beside it:
//! - A chorus runs with the song in cells, and from the first note on in a clip: it takes
//!   other partials out of a note, up to 15 dB for a while.
//! - Voices and oscillators out of tune with each other beat from wherever they are, which is not
//!   the same place in the two: a note of a clip starts on a voice at rest, all of them together,
//!   and one of a cell on a voice as the last note left it.
//! - Slides, vibrato and arpeggios of cells are not turned into anything yet (the conversion
//!   tells of each as lost).

use std::sync::Arc;

use cubed_mixer::songs::{NativeBuild, NativeSongPlayer, SongOptions, SongPlayer};
use cubed_mixer::SongControl;
use cubed_tracker::native::edit::{Chords, NativeDoc};
use cubed_tracker::native::{read_cmod, NativeSong};

const RATE: usize = 48_000;
const BLOCK: usize = 128;
const SECONDS: usize = 20;

/// The level of one track over the time both are played.
fn level(song: &NativeSong, track: usize) -> f64 {
    let options = SongOptions {
        looped: false,
        ..SongOptions::default()
    };
    let build = NativeBuild::default();
    let mut player =
        NativeSongPlayer::new(song.clone(), RATE as f32, options, true, &build).unwrap();
    player.control(SongControl::Solo {
        channel: track as u8,
        on: true,
    });
    player.control(SongControl::Play);
    let mut power = 0.0f64;
    for _ in 0..SECONDS * RATE / BLOCK {
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        player.render(&mut l, &mut r);
        power += l.iter().chain(&r).map(|x| (*x as f64).powi(2)).sum::<f64>();
    }
    (power / (2 * SECONDS * RATE) as f64).sqrt()
}

/// What makes a converted track differ by its nature, taken out of a patch.
fn plain(patch: &str) -> String {
    let mut value: serde_json::Value = serde_json::from_str(patch).unwrap();
    for (kind, key, to) in [
        ("choruses", "active", serde_json::json!(false)),
        ("oscillators", "spread", serde_json::json!(0.0)),
        ("oscillators", "detune_cents", serde_json::json!(0.0)),
    ] {
        let nodes = value["synthState"][kind].as_object_mut();
        for node in nodes.into_iter().flat_map(|n| n.values_mut()) {
            node[key] = to.clone();
            if let Some(cents) = node.get("detune").and_then(|d| d.as_f64()) {
                node["detune"] = serde_json::json!((cents / 100.0).round() * 100.0);
            }
        }
    }
    value.to_string()
}

/// Every track converted, against its cells: the instrument, the notes and the difference of
/// the whole in decibels.
fn compare(song: &NativeSong) -> Vec<(u32, usize, f64)> {
    let mut all = Vec::new();
    for track in 0..song.track_count() {
        // Alone in the song: tracks of cells share the voices of a slot's engine, and take them
        // from each other, muted or not.
        let mut cells = song.clone();
        for pattern in &mut cells.patterns {
            let tracks = &mut Arc::make_mut(pattern).tracks;
            let others = tracks.iter_mut().enumerate().filter(|(t, _)| *t != track);
            others.for_each(|(_, track)| track.entries.clear());
        }
        let mut doc = NativeDoc::from_song(cells.clone()).unwrap();
        let (report, _) = doc
            .convert_track(None, track, false, Chords::default(), false)
            .unwrap();
        let apart = 20.0 * (level(&doc.song(), track) / level(&cells, track)).log10();
        all.push((report.instruments[0] as u32, report.notes, apart));
    }
    all
}

#[test]
fn a_converted_song_is_as_loud_as_it_was() {
    let path = "/../worklet/test/fixtures/native_demo.cmod";
    let bytes = std::fs::read(format!("{}{path}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let demo = read_cmod(&bytes).unwrap();
    let mut without = demo.clone();
    for (_, patch) in &mut without.patches {
        *patch = Arc::from(plain(patch));
    }
    let of_pitch = |text: &String| text.starts_with(['0', '1', '2', '3', '4']);
    for pattern in &mut without.patterns {
        let tracks = &mut Arc::make_mut(pattern).tracks;
        for entry in tracks.iter_mut().flat_map(|t| &mut t.entries) {
            for effect in [&mut entry.macro_, &mut entry.macro2] {
                *effect = effect.take().filter(|text| !of_pitch(text));
            }
        }
    }
    let (plain, as_it_is) = (compare(&without), compare(&demo));
    assert_eq!(plain.len(), 16);
    for (track, (p, a)) in plain.iter().zip(&as_it_is).enumerate() {
        let (instrument, notes, apart) = *p;
        println!(
            "track {track}: instrument {instrument}, {notes} notes, {apart:+.2} dB, as it is {:+.2}",
            a.2
        );
    }
    for (track, &(_, notes, apart)) in plain.iter().enumerate() {
        assert!(notes > 0 && apart.abs() < 0.5, "track {track}: {apart} dB");
    }
}
