//! The effects of tracks and of the song: in the file and in the edit layer (feature
//! `native-edit`).
//!
//! Modules (each a file under `native_chains/`): `file` (what is written and read), `damage`
//! (files that lie, and those that say more than is known here), `edits` (the operations),
//! `tracks` (moved, doubled and taken out under their effects), `steps` (undo and long sessions).
#![cfg(feature = "native-edit")]

use std::path::Path;

use cubed_tracker::native::edit::{NativeDoc, NewSong};
use cubed_tracker::native::{read_cmod, to_json, NativeSong, WriteMode};
use serde_json::{json, Value};

#[path = "native_chains/damage.rs"]
mod damage;
#[path = "native_chains/edits.rs"]
mod edits;
#[path = "native_chains/file.rs"]
mod file;
#[path = "native_chains/steps.rs"]
mod steps;
#[path = "native_chains/tracks.rs"]
mod tracks;

/// An empty song of four tracks.
fn doc() -> NativeDoc {
    NativeDoc::new(&NewSong {
        tracks: 4,
        ..NewSong::default()
    })
    .unwrap()
}

/// Four tracks with faders and effects: a chain on 1 and 3 and one at the end, where 3 listens
/// to 0 and the song to 1.
fn full() -> NativeDoc {
    let mut d = doc();
    for op in [
        json!({"op": "set_strip", "channel": 1, "volume": 0.5}),
        json!({"op": "set_strip", "channel": 3, "volume": 0.25, "pan": -0.5}),
        json!({"op": "set_chain", "channel": 1, "effects": [{"kind": "delay", "params": {"feedback": 0.25}}]}),
        json!({"op": "set_chain", "channel": 3, "input_db": -6.5, "off": true, "effects": [
            {"kind": "equalizer", "params": {"mid1_gain": -3}},
            {"kind": "compressor", "off": true, "key": 0}]}),
        json!({"op": "set_chain", "song": true, "input_db": 2.1, "effects": [
            {"kind": "compressor", "key": 1}, {"kind": "limiter"}]}),
    ] {
        ok(&mut d, op);
    }
    d.clear_history();
    d
}

fn ok(d: &mut NativeDoc, op: Value) -> Value {
    d.apply(&op).unwrap_or_else(|e| panic!("{op}: {e}"))
}

/// The message of a refused op, which must have changed nothing.
fn err(d: &mut NativeDoc, op: Value) -> String {
    let (before, song) = (d.revision(), text(d.model()));
    let e = match d.apply(&op) {
        Err(e) => e,
        Ok(v) => panic!("{op} should have been refused, it gave {v}"),
    };
    assert_eq!(d.revision(), before, "a refused op changes nothing: {op}");
    assert_eq!(text(d.model()), song, "a refused op changed: {op}");
    assert!(!e.is_empty() && !e.contains('!'), "a message is plain: {e}");
    e
}

fn text(song: &NativeSong) -> String {
    to_json(song, WriteMode::Lossless).unwrap()
}

fn json_of(song: &NativeSong) -> Value {
    serde_json::from_str(&text(song)).unwrap()
}

fn open(v: &Value) -> NativeDoc {
    let song = read_cmod(v.to_string().as_bytes()).unwrap_or_else(|e| panic!("not read: {e}"));
    NativeDoc::from_song(song).unwrap_or_else(|e| panic!("does not open: {e}"))
}

/// The song as it is after it was saved and opened.
fn reopened(d: &NativeDoc) -> NativeDoc {
    let song = read_cmod(text(d.model()).as_bytes()).unwrap_or_else(|e| panic!("not read: {e}"));
    NativeDoc::from_song(song).unwrap_or_else(|e| panic!("does not open: {e}"))
}

/// The song of [`full`] with these `chains` in its file.
fn with_chains(chains: Value) -> NativeDoc {
    let mut v = json_of(full().model());
    v["data"]["studio"]["chains"] = chains;
    open(&v)
}

/// The `chains` a song is written with.
fn written(d: &NativeDoc) -> Value {
    json_of(d.model())["data"]["studio"]["chains"].clone()
}

/// The effects of a chain as `mix` has them: a track's, or with `None` the song's.
fn effects(d: &NativeDoc, track: Option<usize>) -> Vec<Value> {
    chain(d, track)["effects"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn chain(d: &NativeDoc, track: Option<usize>) -> Value {
    let mix = d.mix();
    match track {
        Some(t) => mix["tracks"][t]["chain"].clone(),
        None => mix["chain"].clone(),
    }
}

fn kinds(d: &NativeDoc, track: Option<usize>) -> Vec<String> {
    let of = |e: &Value| e["kind"].as_str().unwrap().to_owned();
    effects(d, track).iter().map(of).collect()
}

fn ids(d: &NativeDoc, track: Option<usize>) -> Vec<u64> {
    let of = |e: &Value| e["id"].as_u64().unwrap();
    effects(d, track).iter().map(of).collect()
}

/// The faders of [`full`].
fn faders_hold(d: &NativeDoc, what: &str) {
    let volume = |t| d.model().strip(t).volume;
    assert_eq!((volume(1), volume(3)), (0.5, 0.25), "{what}: the faders");
    assert_eq!(d.model().strip(3).pan, -0.5, "{what}: the faders");
}

/// The committed songs that open for editing.
fn songs() -> Vec<(String, Vec<u8>)> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native");
    let mut out = Vec::new();
    for dir in [fixtures.clone(), fixtures.join("extra")] {
        for f in std::fs::read_dir(dir).unwrap() {
            let path = f.unwrap().path();
            if path.extension().is_some_and(|e| e == "cmod") {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                out.push((name, std::fs::read(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}
