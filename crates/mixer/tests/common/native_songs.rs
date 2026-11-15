//! Songs built in code for the cost measurements (`examples/native_bench.rs`, `tests/native_budget.rs`):
//! the worst cases a native song can be, from the DAW's own patches (`dsp/tests/fixtures/daw_patches.json`)
//! and the worklet's demo song. Included with `#[path]` by both, so it is not a test of its own.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cubed_tracker::native::{read_cmod, NativeEntry, NativePattern, NativeSong, Number};
use serde_json::Value;

/// The names `synthetic` knows.
pub const SYNTHETIC: [&str; 5] = [
    "tracks32-1voice",
    "pads8-1engine",
    "pads8-6engines",
    "mixed16-6engines",
    "demo",
];

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The DAW's eight patches (1 to 8 voices, wavetables, pads with chorus and reverb).
pub fn daw_patches() -> Result<Vec<Value>, String> {
    let path = crates_dir()
        .join("dsp")
        .join("tests")
        .join("fixtures")
        .join("daw_patches.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bank: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(bank["patches"].as_array().ok_or("no patches")?.to_vec())
}

fn patch_named(patches: &[Value], name: &str) -> Result<Value, String> {
    patches
        .iter()
        .find(|p| p["metadata"]["name"] == name)
        .cloned()
        .ok_or_else(|| format!("no patch {name}"))
}

/// A song of `patches` (slot `i + 1` holds `patches[i]`) and the given patterns.
pub fn song_of(
    patches: &[Value],
    patterns: Vec<NativePattern>,
    bpm: u32,
    speed: u32,
) -> NativeSong {
    let mut song = NativeSong::empty();
    for (i, p) in patches.iter().enumerate() {
        let id = format!("p{}", i + 1);
        song.patches.push((id.clone(), Arc::from(p.to_string())));
        song.slots[i].patch_id = Some(id);
    }
    song.bpm = Number::from(bpm);
    song.initial_speed = speed;
    song.sequence = patterns.iter().map(|p| p.id.clone()).collect();
    song.current_pattern_id = song.sequence.first().cloned();
    song.patterns = patterns.into_iter().map(Arc::new).collect();
    song
}

fn put(pattern: &mut NativePattern, track: usize, row: u32, note: &str, instrument: usize) {
    let mut entry = NativeEntry::new(row);
    entry.note = Some(note.to_string());
    entry.instrument = Some(format!("{instrument:02}"));
    entry.volume = Some("90".to_string());
    pattern.tracks[track].entries.push(entry);
}

/// One of [`SYNTHETIC`]:
/// * `tracks32-1voice`: 32 tracks, each on an engine of its own of a one-voice patch (a bass, a
///   drum, an FM bass, a flute in turn), a note on every row at 255 bpm and speed 3 (a row every
///   19.6 ms): the most engines a song can have, every one of them gated all the time.
/// * `pads8-1engine`: one engine of an 8-voice pad with chorus and reverb, 16 tracks holding long notes
///   so every voice sounds and the oldest are stolen.
/// * `pads8-6engines`: six such engines (48 voices, six reverbs).
/// * `mixed16-6engines`: 16 tracks on the DAW's six different instruments, a note every other row.
/// * `demo`: the worklet's demo (16 tracks, 6 instruments, two with wavetables).
pub fn synthetic(name: &str) -> Result<NativeSong, String> {
    let patches = daw_patches()?;
    let notes = ["C-3", "E-3", "G-3", "A#3", "D-3", "F#3", "B-2", "C-4"];
    match name {
        "tracks32-1voice" => {
            let ones = ["SawBass1", "Snare1", "FMBass 1", "Flutey"]
                .iter()
                .map(|n| patch_named(&patches, n))
                .collect::<Result<Vec<_>, _>>()?;
            let slots: Vec<Value> = (0..32).map(|i| ones[i % ones.len()].clone()).collect();
            let mut pattern = NativePattern::new("pattern-1", "A", 64, 32);
            for t in 0..32 {
                for row in 0..64u32 {
                    put(
                        &mut pattern,
                        t,
                        row,
                        notes[(row as usize + t) % notes.len()],
                        t + 1,
                    );
                }
            }
            Ok(song_of(&slots, vec![pattern], 255, 3))
        }
        "pads8-1engine" | "pads8-6engines" => {
            let mut pad = patch_named(&patches, "Pad 1")?;
            pad["synthState"]["layout"]["voiceCount"] = Value::from(8);
            let engines = if name == "pads8-1engine" { 1 } else { 6 };
            let slots: Vec<Value> = (0..engines).map(|_| pad.clone()).collect();
            let mut pattern = NativePattern::new("pattern-1", "A", 64, 16);
            for t in 0..16 {
                for row in (t as u32 % 4..64).step_by(8) {
                    put(
                        &mut pattern,
                        t,
                        row,
                        notes[(row as usize / 8 + t) % notes.len()],
                        t % engines + 1,
                    );
                }
            }
            Ok(song_of(&slots, vec![pattern], 120, 6))
        }
        "mixed16-6engines" => {
            let names = [
                "SawBass1",
                "E. Piano 1",
                "Pad 1",
                "Flutey",
                "Organ1",
                "Snare1",
            ];
            let slots = names
                .iter()
                .map(|n| patch_named(&patches, n))
                .collect::<Result<Vec<_>, _>>()?;
            let mut pattern = NativePattern::new("pattern-1", "A", 64, 16);
            for t in 0..16 {
                for row in (t as u32 % 2..64).step_by(2) {
                    put(
                        &mut pattern,
                        t,
                        row,
                        notes[(row as usize / 2 + t) % notes.len()],
                        t % names.len() + 1,
                    );
                }
            }
            Ok(song_of(&slots, vec![pattern], 140, 6))
        }
        "demo" => {
            let path = crates_dir()
                .join("worklet")
                .join("test")
                .join("fixtures")
                .join("native_demo.cmod");
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            read_cmod(&bytes)
        }
        other => Err(format!("no synthetic song {other}")),
    }
}
