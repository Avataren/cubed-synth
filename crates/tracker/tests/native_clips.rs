//! Clips, automation lanes, the mix and how an instrument is played: in the file and in the
//! edit layer (feature `native-edit`).
//!
//! Modules (each a file under `native_clips/`): `file` (what is written, read, kept),
//! `edits` (the operations), `convert` (cells to notes and back), `reads` (what a view asks),
//! `steps` (undo, groups, labels), `touch` (what a patch is told of a velocity), `tracks` (moved,
//! doubled, taken out), `tab` (how notes are played on strings, and fretboards), `fingering` (which
//! strings are found for them), `hostile` (files that lie) and `random` (long sessions).
#![cfg(feature = "native-edit")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cubed_dsp::patch_edit::PatchDoc;
use cubed_tracker::native::edit::{NativeDoc, NewSong};
use cubed_tracker::native::{
    read_cmod, to_json, write_cmod_with, NativeSong, Note, NoteClip, WriteMode,
};
use serde_json::{json, Value};

#[path = "native_clips/convert.rs"]
mod convert;
#[path = "native_clips/edits.rs"]
mod edits;
#[path = "native_clips/file.rs"]
mod file;
#[path = "native_clips/fingering.rs"]
mod fingering;
#[path = "native_clips/hostile.rs"]
mod hostile;
#[path = "native_clips/limits.rs"]
mod limits;
#[path = "native_clips/random.rs"]
mod random;
#[path = "native_clips/reads.rs"]
mod reads;
#[path = "native_clips/steps.rs"]
mod steps;
#[path = "native_clips/tab.rs"]
mod tab;
#[path = "native_clips/touch.rs"]
mod touch;
#[path = "native_clips/tracks.rs"]
mod tracks;

/// Four tracks of 64 rows; instruments 1 and 2 are patches with a filter and more.
fn doc() -> NativeDoc {
    let mut d = NativeDoc::new(&NewSong {
        tracks: 4,
        ..NewSong::default()
    })
    .unwrap();
    for name in ["Lead", "Bass"] {
        ok(
            &mut d,
            json!({"op": "add_instrument", "name": name, "patch_json": patch(name)}),
        );
    }
    d.clear_history();
    d
}

fn patch(name: &str) -> String {
    let mut p = PatchDoc::new(name);
    for kind in ["filter", "lfo", "envelope", "filter"] {
        p.apply(&json!({"op": "add_node", "type": kind})).unwrap();
    }
    p.to_json()
}

fn ok(d: &mut NativeDoc, op: Value) -> Value {
    d.apply(&op).unwrap_or_else(|e| panic!("{op}: {e}"))
}

/// The message of a refused op, which must have changed nothing.
fn err(d: &mut NativeDoc, op: Value) -> String {
    let (before, song, last) = (d.revision(), d.song(), d.last_changes().clone());
    let marks = (d.can_undo(), d.undo_label().map(str::to_owned));
    let e = match d.apply(&op) {
        Err(e) => e,
        Ok(v) => panic!("{op} should have been refused, it gave {v}"),
    };
    assert_eq!(d.revision(), before, "a refused op changes nothing: {op}");
    assert!(same_song(&d.song(), &song), "a refused op changed: {op}");
    assert_eq!(
        *d.last_changes(),
        last,
        "a refused op says it changed: {op}"
    );
    assert_eq!(marks, (d.can_undo(), d.undo_label().map(str::to_owned)));
    assert!(!e.is_empty() && !e.contains('!'), "a message is plain: {e}");
    e
}

/// Equal with the ids and revs of clips and lanes too.
fn same_song(a: &NativeSong, b: &NativeSong) -> bool {
    a == b && numbers_of(a) == numbers_of(b)
}

/// Every id and rev of a song in order.
fn numbers_of(song: &NativeSong) -> Vec<u64> {
    let mut out = Vec::new();
    for t in song.patterns.iter().flat_map(|p| &p.tracks) {
        if let Some(c) = &t.clip {
            out.push(c.rev);
            out.extend(c.notes.iter().map(|n| n.id as u64));
        }
        if let Some(l) = &t.lanes {
            out.push(l.rev);
            out.extend(l.list.iter().flat_map(|l| &l.points).map(|p| p.id as u64));
        }
    }
    out.extend(song.tab.iter().flat_map(|t| &t.tracks).map(|t| t.rev));
    out
}

fn clip(d: &NativeDoc, pattern: usize, channel: usize) -> Arc<NoteClip> {
    d.model().patterns[pattern].tracks[channel]
        .clip
        .clone()
        .expect("a clip")
}

/// `[tick, len, pitch, vel]` of a clip.
fn notes(d: &NativeDoc, pattern: usize, channel: usize) -> Vec<[u32; 4]> {
    clip(d, pattern, channel).notes.iter().map(four).collect()
}

fn four(n: &Note) -> [u32; 4] {
    [n.tick as u32, n.len as u32, n.pitch as u32, n.vel as u32]
}

/// Adds `[tick, len, pitch, vel]` notes for instrument 1 and returns their ids.
fn add(d: &mut NativeDoc, pattern: usize, channel: usize, notes: &[[u32; 4]]) -> Vec<u32> {
    let r = ok(
        d,
        json!({"op": "edit_notes", "pattern": pattern, "channel": channel, "instrument": 1, "add": notes}),
    );
    serde_json::from_value(r["ids"].clone()).unwrap()
}

/// The points of a lane as `[tick, value]`.
fn points(d: &NativeDoc, pattern: usize, channel: usize, target: &str) -> Vec<(u32, f32, bool)> {
    let track = &d.model().patterns[pattern].tracks[channel];
    let lanes = track.lanes.as_ref().map_or(&[][..], |l| &l.list);
    let lane = lanes.iter().find(|l| l.target.to_string() == target);
    lane.map_or_else(Vec::new, |l| {
        l.points
            .iter()
            .map(|p| (p.tick as u32, p.value, p.hold))
            .collect()
    })
}

/// The id of the first node of a type in an instrument's patch.
fn node(d: &NativeDoc, n: usize, kind: &str) -> String {
    d.instrument(n).unwrap()["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["type"] == kind)
        .unwrap_or_else(|| panic!("no {kind}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn json_of(song: &NativeSong) -> Value {
    serde_json::from_str(&to_json(song, WriteMode::Lossless).unwrap()).unwrap()
}

/// A song read from the JSON of its file.
fn read(v: &Value) -> NativeSong {
    read_cmod(v.to_string().as_bytes()).unwrap_or_else(|e| panic!("does not open: {e}"))
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native")
}

/// The committed songs that open for editing.
fn songs() -> Vec<(String, NativeDoc)> {
    let mut out = Vec::new();
    for dir in [fixtures_dir(), fixtures_dir().join("extra")] {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "cmod"))
            .collect();
        files.sort();
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            if let Ok(d) = NativeDoc::from_bytes(&std::fs::read(&f).unwrap()) {
                out.push((name, d));
            }
        }
    }
    assert!(out.len() > 20, "only {} songs", out.len());
    // Real songs of a folder, if one is named (read only; they are called by their number).
    if let Some(dir) = std::env::var_os("CUBED_DAW_CMODS") {
        let mut dirs = vec![PathBuf::from(dir)];
        let mut files = Vec::new();
        while let Some(dir) = dirs.pop() {
            for path in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = path.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "cmod") {
                    files.push(path);
                }
            }
        }
        files.sort();
        for (i, f) in files.iter().enumerate() {
            if let Ok(d) = NativeDoc::from_bytes(&std::fs::read(f).unwrap()) {
                out.push((format!("real song {i}"), d));
            }
        }
    }
    out
}

/// A small generator, so that a failure can be run again.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n.max(1)
    }

    fn one(&mut self, in_: usize) -> bool {
        self.below(in_) == 0
    }
}
