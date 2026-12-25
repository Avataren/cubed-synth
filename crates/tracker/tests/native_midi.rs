//! A MIDI file put into an open song: `cubed-mixer`'s `import_midi_into` makes the edits (it
//! has the sounds), and here a document takes them. The edits are in
//! `fixtures/midi_into.json`, which the mixer's `midi_files` test keeps as they are made.

#![cfg(feature = "native-edit")]

use cubed_tracker::native::edit::NativeDoc;
use cubed_tracker::native::{read_cmod_json, to_json, NativeSong, Target, WriteMode};
use serde_json::{json, Value};

/// The song and the edits of a case.
fn case(name: &str) -> (NativeSong, Value, Value) {
    let text = include_str!("fixtures/midi_into.json");
    let mut all: Value = serde_json::from_str(text).unwrap();
    let mut case = all[name].take();
    let song = read_cmod_json(&case["song"].to_string()).unwrap();
    (song, case["batch"].take(), case["report"].take())
}

/// `(tick from the start of the song, length, pitch, velocity)`.
fn notes(song: &NativeSong, track: usize) -> Vec<(u32, u16, u8, u8)> {
    let mut out = Vec::new();
    let mut start = 0;
    for id in &song.sequence {
        let p = &song.patterns[song.pattern_index(id).unwrap()];
        if let Some(clip) = &p.tracks[track].clip {
            let notes = clip.notes.iter();
            out.extend(notes.map(|n| (start + n.tick as u32, n.len, n.pitch, n.vel)));
        }
        start += p.rows * 240;
    }
    out
}

fn text(song: &NativeSong) -> String {
    to_json(song, WriteMode::Lossless).unwrap()
}

/// Applies the edits, and holds that they are one step that can be taken back.
fn applied(song: NativeSong, batch: &Value) -> NativeSong {
    let before = text(&song);
    let mut doc = NativeDoc::from_song(song).unwrap();
    doc.apply(batch).unwrap();
    assert_eq!(doc.undo_label(), Some("Import MIDI"));
    let after = doc.song();
    assert_eq!(read_cmod_json(&text(&after)).unwrap(), after);
    doc.apply(&json!({ "op": "undo" })).unwrap();
    assert_eq!(text(&doc.song()), before, "one undo takes it all back");
    assert!(doc.apply(&json!({ "op": "undo" })).is_err());
    doc.apply(&json!({ "op": "redo" })).unwrap();
    assert_eq!(text(&doc.song()), text(&after));
    after
}

#[test]
fn a_file_fills_an_empty_song() {
    let (song, batch, report) = case("empty");
    let song = applied(song, &batch);
    assert_eq!(report["notes"], 34);
    assert_eq!(song.tracks_named(), ["Low", "High"]);
    let low = notes(&song, 0);
    assert_eq!(low.len(), 32);
    assert!(low.iter().enumerate().all(|(i, n)| n.0 == i as u32 * 960));
    assert_eq!(
        notes(&song, 1),
        [(0, 3840, 72, 100), (15 * 1920, 1920, 74, 100)]
    );
    assert_eq!(song.slots[0].instrument_name, "Harmonica");
    assert_eq!(song.slots[1].instrument_name, "Harpsichord");
    assert!((song.strip(0).pan + 1.0).abs() < 1e-5);
    // The first pattern was there; the second is new, of whole bars.
    let rows: Vec<u32> = song.patterns.iter().map(|p| p.rows).collect();
    assert_eq!(rows, [64, 64]);
    // The file's tempo, asked for.
    let cell = song.patterns[0].tracks[0].entry_at(0).unwrap();
    assert_eq!(cell.macro_.as_deref(), Some("F64"));
    let lanes = song.patterns[1].tracks[0].lanes.as_ref().unwrap();
    let volume = lanes.lane(&Target::Volume).unwrap();
    assert_eq!(
        volume.value_at(0.0, |v| v, |v| v),
        Some(song.strip(0).volume)
    );
    assert!(volume.value_at(14_000.0, |v| v, |v| v).unwrap() < 0.1);
}

#[test]
fn a_file_goes_beside_what_a_song_has() {
    let (song, batch, _) = case("beside");
    let before = song.clone();
    let song = applied(song, &batch);
    // The song's own tracks are as they were, in every place of the order list.
    for t in 0..2 {
        let own = notes(&song, t);
        assert_eq!(own[..notes(&before, t).len()], notes(&before, t));
        assert_eq!(own.len(), notes(&before, t).len());
    }
    // Row 4 of the second position on; it plays the first's pattern, so it has its own now.
    let start = (64 + 4) * 240;
    let low = notes(&song, 2);
    assert_eq!(low.len(), 32);
    assert!(low
        .iter()
        .enumerate()
        .all(|(i, n)| n.0 == start + i as u32 * 960));
    assert_eq!(song.sequence.len(), 4);
    assert_ne!(song.sequence[0], song.sequence[1]);
    assert_eq!(song.sequence[0], before.sequence[0]);
    // Both sounds were there.
    assert_eq!(song.patches, before.patches);
    assert_eq!(song.bpm, before.bpm);
}

trait Named {
    fn tracks_named(&self) -> Vec<&str>;
}

impl Named for NativeSong {
    /// The names of the tracks that have something, and no others.
    fn tracks_named(&self) -> Vec<&str> {
        let p = &self.patterns[0];
        let used = |t: &usize| self.patterns.iter().any(|p| p.tracks[*t].clip.is_some());
        let used = (0..p.tracks.len()).filter(used);
        used.map(|t| p.tracks[t].name.as_str()).collect()
    }
}
