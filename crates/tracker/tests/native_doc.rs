//! The native song's edit layer (`NativeDoc`): feature `native-edit`.
//!
//! Modules (each a file under `native_doc/`): `views` (a cell as numbers and
//! text), `cells`, `patterns`, `instruments`, `history`, `groups` (open groups,
//! batches and rollback), `live`, `lossless`,
//! `ramps` (the DAW's interpolation gesture), `limits`, `fixtures` (the
//! committed songs and, env-gated, real ones), `fuzz` and `hostile` (ids that collide, rows near
//! `u32::MAX`, a model of odd values, what an edit reports).

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cubed_dsp::live::{ParamEdit, PATCH, PATCH_GAIN, PATCH_MACRO0};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_tracker::native::edit::{
    CellUpdate, Changes, ClearMask, Clip, ClipCell, LiveEdit, NativeDoc, NewSong, Numbers,
    PasteMode, Region, TextCols,
};
use cubed_tracker::native::{
    peek_cmod, read_cmod, to_json, write_cmod, InterpKind, Interpolation, LiveCell, NativeEntry,
    NativeNote, NativePattern, NativeProgram, NativeSong, WriteMode,
};
use serde_json::{json, Value};

#[path = "native_doc/cells.rs"]
mod cells;
#[path = "native_doc/fixtures.rs"]
mod fixtures;
#[path = "native_doc/fuzz.rs"]
mod fuzz;
#[path = "native_doc/groups.rs"]
mod groups;
#[path = "native_doc/history.rs"]
mod history;
#[path = "native_doc/hostile.rs"]
mod hostile;
#[path = "native_doc/instruments.rs"]
mod instruments;
#[path = "native_doc/limits.rs"]
mod limits;
#[path = "native_doc/live.rs"]
mod live;
#[path = "native_doc/lossless.rs"]
mod lossless;
#[path = "native_doc/patterns.rs"]
mod patterns;
#[path = "native_doc/ramps.rs"]
mod ramps;
#[path = "native_doc/views.rs"]
mod views;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn doc() -> NativeDoc {
    NativeDoc::new(&NewSong::default()).unwrap()
}

fn ok(d: &mut NativeDoc, op: Value) -> Value {
    d.apply(&op).unwrap_or_else(|e| panic!("{op}: {e}"))
}

/// The message of a refused op; the document is as it was.
fn err(d: &mut NativeDoc, op: Value) -> String {
    let before = d.revision();
    let song = d.song();
    let last = d.last_changes().clone();
    let e = d
        .apply(&op)
        .expect_err(&format!("{op} should have been refused"));
    assert_eq!(d.revision(), before, "a refused op changes nothing: {op}");
    assert_eq!(d.song(), song, "a refused op changes nothing: {op}");
    assert_eq!(
        d.last_changes(),
        &last,
        "a refused op leaves what the last edit changed: {op}"
    );
    e
}

fn cell(d: &NativeDoc, p: usize, r: usize, t: usize) -> Numbers {
    d.cell_numbers(p, r, t).unwrap()
}

fn text(d: &NativeDoc, p: usize, r: usize, t: usize) -> TextCols {
    d.cell_text(p, r, t).unwrap_or_default()
}

fn set(d: &mut NativeDoc, p: usize, r: usize, t: usize, c: Numbers) {
    ok(
        d,
        json!({"op": "set_cell", "pattern": p, "row": r, "channel": t, "cell": c}),
    );
}

fn patch(name: &str) -> String {
    PatchDoc::new(name).to_json()
}

fn node_of(d: &NativeDoc, n: usize, ty: &str) -> String {
    d.instrument(n).unwrap()["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["type"] == ty)
        .unwrap_or_else(|| panic!("no {ty} node"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A song with `entries` on track 0 of pattern 0 (`(row, note, instrument,
/// volume, macro, macro2)`, empty text is no column).
fn song_with(entries: &[(u32, &str, &str, &str, &str, &str)]) -> NativeDoc {
    let mut song = NativeSong::empty();
    let mut p = (*song.patterns[0]).clone();
    for &(row, note, instrument, volume, mac, mac2) in entries {
        let mut e = NativeEntry::new(row);
        let s = |x: &str| (!x.is_empty()).then(|| x.to_owned());
        e.note = s(note);
        e.instrument = s(instrument);
        e.volume = s(volume);
        e.macro_ = s(mac);
        e.macro2 = s(mac2);
        p.tracks[0].entries.push(e);
    }
    song.patterns[0] = Arc::new(p);
    NativeDoc::from_song(song).unwrap()
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("native")
}

fn fixture(parts: &[&str]) -> PathBuf {
    parts.iter().fold(fixtures_dir(), |p, part| p.join(part))
}

fn bytes_of(parts: &[&str]) -> Vec<u8> {
    let path = fixture(parts);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn json_of(parts: &[&str]) -> Value {
    serde_json::from_slice(&bytes_of(parts)).unwrap()
}

/// `n01_*.cmod .. n76_*.cmod`, sorted.
fn songs() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fixtures_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('n') && n.ends_with(".cmod"))
        .map(|n| n.trim_end_matches(".cmod").to_owned())
        .collect();
    names.sort();
    assert!(names.len() >= 76, "the 76 synthetic songs: {}", names.len());
    names
}

/// Compares two JSON values, numbers as f64 (JS prints `1` where serde keeps
/// `1.0`), key order ignored. `Err` names the first difference.
fn same_json(a: &Value, b: &Value, path: &str) -> Result<(), String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if x == y || x.as_f64() == y.as_f64() {
                Ok(())
            } else {
                Err(format!("{path}: {x} != {y}"))
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Err(format!("{path}: array length {} != {}", x.len(), y.len()));
            }
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                same_json(p, q, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        (Value::Object(x), Value::Object(y)) => {
            let kx: Vec<_> = x.keys().collect();
            let ky: Vec<_> = y.keys().collect();
            if kx != ky {
                let only_a: Vec<_> = kx.iter().filter(|k| !y.contains_key(**k)).collect();
                let only_b: Vec<_> = ky.iter().filter(|k| !x.contains_key(**k)).collect();
                return Err(format!(
                    "{path}: keys differ, only left {only_a:?}, only right {only_b:?}"
                ));
            }
            for (k, v) in x {
                same_json(v, &y[k], &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        _ if a == b => Ok(()),
        _ => Err(format!("{path}: {a} != {b}")),
    }
}

/// A seeded generator (xorshift64*): the fuzz runs are the same every time.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

/// Where two songs first differ (for assertion messages).
fn first_difference(a: &NativeSong, b: &NativeSong) -> String {
    if a == b {
        return "equal".into();
    }
    if a.patterns.len() != b.patterns.len() {
        return format!("pattern count {} != {}", a.patterns.len(), b.patterns.len());
    }
    for (i, (p, q)) in a.patterns.iter().zip(&b.patterns).enumerate() {
        if p != q {
            if (p.id.as_str(), p.name.as_str(), p.rows) != (q.id.as_str(), q.name.as_str(), q.rows)
            {
                return format!(
                    "pattern {i} header: {} {} {} != {} {} {}",
                    p.id, p.name, p.rows, q.id, q.name, q.rows
                );
            }
            if p.tracks.len() != q.tracks.len() {
                return format!(
                    "pattern {i}: {} tracks != {}",
                    p.tracks.len(),
                    q.tracks.len()
                );
            }
            for (t, (x, y)) in p.tracks.iter().zip(&q.tracks).enumerate() {
                if x != y {
                    if x.entries != y.entries {
                        for (k, (e, f)) in x.entries.iter().zip(&y.entries).enumerate() {
                            if e != f {
                                return format!("pattern {i} track {t} entry {k}: {e:?} != {f:?}");
                            }
                        }
                        return format!(
                            "pattern {i} track {t}: {} entries != {}",
                            x.entries.len(),
                            y.entries.len()
                        );
                    }
                    return format!("pattern {i} track {t}: {x:?} != {y:?}");
                }
            }
            return format!("pattern {i} extras");
        }
    }
    if a.slots != b.slots {
        for (i, (s, t)) in a.slots.iter().zip(&b.slots).enumerate() {
            if s != t {
                return format!("slot {i}: {s:?} != {t:?}");
            }
        }
    }
    if a.patches != b.patches {
        let ka: Vec<_> = a
            .patches
            .iter()
            .map(|(k, t)| (k.clone(), t.len()))
            .collect();
        let kb: Vec<_> = b
            .patches
            .iter()
            .map(|(k, t)| (k.clone(), t.len()))
            .collect();
        return format!("patches {ka:?} != {kb:?}");
    }
    if a.sequence != b.sequence {
        return format!("sequence {:?} != {:?}", a.sequence, b.sequence);
    }
    format!(
        "header: {:?} {:?} {:?} {} {:?} / {:?} {:?} {:?} {} {:?}",
        a.title,
        a.author,
        a.bpm,
        a.initial_speed,
        a.current_pattern_id,
        b.title,
        b.author,
        b.bpm,
        b.initial_speed,
        b.current_pattern_id
    )
}

/// The live edits of the document's last change applied to `program` (the
/// player's own `NativeProgram`): afterwards it must be the program a fresh
/// build of the edited song gives. Returns whether there were live edits.
fn apply_live(program: &mut NativeProgram, d: &NativeDoc) -> bool {
    let Some(edits) = d.live_edits() else {
        return false;
    };
    for e in edits {
        if let LiveEdit::Cell {
            pattern,
            track,
            row,
            cell,
        } = e
        {
            assert!(
                program.set_cell(
                    pattern as usize,
                    track as usize,
                    row as usize,
                    cell.to_cell()
                ),
                "the player refused a live cell {pattern}/{row}/{track}"
            );
        }
    }
    true
}

/// Where two programs first differ (for assertion messages).
fn program_difference(a: &NativeProgram, b: &NativeProgram) -> String {
    if a == b {
        return "equal".into();
    }
    if (a.tracks(), a.order_count(), a.pattern_count())
        != (b.tracks(), b.order_count(), b.pattern_count())
    {
        return "shape".into();
    }
    for p in 0..a.pattern_count() {
        for r in 0..a.pattern_rows(p).unwrap_or(0) {
            for t in 0..a.tracks() {
                if a.cell(p, r, t) != b.cell(p, r, t) || a.step(p, r, t) != b.step(p, r, t) {
                    return format!(
                        "pattern {p} row {r} track {t}: {:?} {:?} != {:?} {:?}",
                        a.cell(p, r, t),
                        a.step(p, r, t),
                        b.cell(p, r, t),
                        b.step(p, r, t)
                    );
                }
            }
        }
        if a.summary(p) != b.summary(p) {
            return format!(
                "pattern {p} summary: {:?} != {:?}",
                a.summary(p),
                b.summary(p)
            );
        }
    }
    "header (bpm, speed, order)".into()
}

fn fresh_program(d: &NativeDoc) -> NativeProgram {
    NativeProgram::build(&d.song()).unwrap()
}

#[test]
fn the_document_can_move_to_another_thread() {
    fn assert_send<T: Send>() {}
    assert_send::<NativeDoc>();
    assert_send::<Changes>();
    assert_send::<LiveEdit>();
}
