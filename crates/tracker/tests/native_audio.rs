//! The operations on recorded sound (feature `native-edit`): tracks, recordings and clips, what
//! the order list and whole tracks take along, undo, and where every piece of sound is after a
//! cut.
//!
//! Modules (each a file under `native_audio/`): `clips` (adding and changing them, and what is
//! refused), `cuts` (splits, trims, joins and what lies under another clip, by what is heard),
//! `places` (order list, patterns and tracks) and `steps` (undo, groups, files, limits).
#![cfg(feature = "native-edit")]

use std::sync::Arc;

use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::wav;
use cubed_tracker::native::edit::NativeDoc;
use cubed_tracker::native::*;
use serde_json::{json, Value};

#[path = "native_audio/clips.rs"]
mod clips;
#[path = "native_audio/cuts.rs"]
mod cuts;
#[path = "native_audio/places.rs"]
mod places;
#[path = "native_audio/steps.rs"]
mod steps;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize) % n.max(1)
    }
    fn of<T: Clone>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())].clone()
    }
}

/// Four tracks, patterns of 16, 8 and 24 rows in the order 0 1 0 2, of which the second and the
/// last change speed and tempo; an instrument that hears the input (1) and one that does not
/// (2). Tracks 1 and 2 play recordings through instrument 1.
fn doc() -> NativeDoc {
    let mut song = NativeSong::empty();
    song.patterns = [(16, ""), (8, "F03"), (24, "F87")]
        .iter()
        .enumerate()
        .map(|(i, (rows, text))| {
            let mut p = NativePattern::new(format!("p{i}"), "P", *rows, 4);
            if !text.is_empty() {
                let mut e = NativeEntry::new(5);
                e.macro_ = Some((*text).to_owned());
                p.tracks[0].entries.push(e);
            }
            Arc::new(p)
        })
        .collect();
    song.sequence = ["p0", "p1", "p0", "p2"].map(str::to_owned).to_vec();
    song.normalize();
    let mut d = NativeDoc::from_song(song).unwrap();
    let mut heard = PatchDoc::new("Amp");
    heard
        .apply(&json!({"op": "add_node", "type": "audio_input"}))
        .unwrap();
    for patch in [heard.to_json(), PatchDoc::new("Lead").to_json()] {
        ok(&mut d, json!({"op": "add_instrument", "patch_json": patch}));
    }
    for channel in [1, 2] {
        ok(
            &mut d,
            json!({"op": "set_audio_track", "channel": channel, "instrument": 1}),
        );
    }
    d
}

/// The same with recordings of 3, 5 and 0.5 seconds: r1, r2, r3.
fn recorded() -> NativeDoc {
    let mut d = doc();
    for seconds in [3.0, 5.0, 0.5] {
        ok(&mut d, recording(seconds));
    }
    d
}

/// The operation that adds a recording of a second's 8,000 frames.
fn recording(seconds: f64) -> Value {
    let frames = (seconds * 8000.0) as usize;
    let sound: Vec<f32> = (0..frames)
        .map(|i| ((i * i + frames) % 20_011) as f32 / 40_000.0 - 0.25)
        .collect();
    let data = wav::base64_encode(&wav::encode_wav_i16(&sound, 1, 8000));
    json!({"op": "add_recording", "name": format!("{seconds} s"), "data": data})
}

fn ok(d: &mut NativeDoc, op: Value) -> Value {
    let done = d.apply(&op);
    done.unwrap_or_else(|e| {
        panic!(
            "{e}: {}",
            op.to_string()
                .split_at_checked(300)
                .map_or(op.to_string(), |s| s.0.to_owned())
        )
    })
}

/// It is refused with these words, and nothing has changed.
#[track_caller]
fn refused(d: &mut NativeDoc, op: Value, words: &str) {
    let was = (d.song(), d.audio_rev(), d.revision());
    let e = d.apply(&op).unwrap_err();
    assert!(e.contains(words), "{op}: {e}");
    assert!(was == (d.song(), d.audio_rev(), d.revision()), "{op}");
}

/// Adds a clip and returns its id.
fn add(d: &mut NativeDoc, clip: Value) -> u32 {
    let added = ok(d, json!({"op": "edit_audio", "add": [clip]}));
    added["ids"][0].as_u64().unwrap() as u32
}

fn clip(d: &NativeDoc, id: u32) -> AudioClip {
    let audio = d.audio().unwrap();
    let found = audio.clips.iter().find(|c| c.id == id);
    found.unwrap_or_else(|| panic!("no clip {id}")).clone()
}

/// All clips as `(id, track, order, tick)`.
fn all(d: &NativeDoc) -> Vec<(u32, u8, u16, u32)> {
    let clips = d.audio().into_iter().flat_map(|a| &a.clips);
    clips.map(|c| (c.id, c.track, c.order, c.tick)).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}
