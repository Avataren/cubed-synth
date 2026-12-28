//! Who never touches a tab has the notes of before them: every committed song through a long
//! session of edits, with the same answers and the same bytes at the end as on the code from
//! before notes could say how they are played (`fixtures/native_edited.txt`: file, hash of the
//! answers, hash of the lossless JSON, hash of the DAW's), and by undo the bytes of its start.
//!
//! The song's own ids of patterns are random: they are masked. `CUBED_BLESS_EDITED=1` writes the
//! table again: only right after a deliberate change of what an edit does.
#![cfg(feature = "native-edit")]

use std::path::Path;

use cubed_tracker::native::edit::NativeDoc;
use cubed_tracker::native::{to_json, NativeSong, WriteMode};
use serde_json::{json, Value};

/// FNV-1a, 64 bit, going on from `h`.
fn hash(h: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(h, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

const START: u64 = 0xcbf2_9ce4_8422_2325;

/// `text` with every UUID as zeros.
fn masked(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    let is = |b: &[u8]| {
        b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
    };
    let mut i = 0;
    while i + 36 <= out.len() {
        if is(&out[i..i + 36]) {
            out[i..i + 36].fill(b'0');
            i += 36;
        } else {
            i += 1;
        }
    }
    out
}

fn text(song: &NativeSong, mode: WriteMode) -> String {
    to_json(song, mode).unwrap()
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n.max(1)
    }

    fn of<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }
}

/// What somebody at a piano roll does.
fn an_edit(d: &NativeDoc, r: &mut Rng) -> Value {
    let (p, c) = (r.below(d.pattern_count()), r.below(d.tracks()));
    let ticks = d.model().patterns[p].rows as usize * 240;
    let ids: Vec<u32> = d.track_notes(p, c).map_or_else(
        |_| Vec::new(),
        |t| {
            let flat: Vec<f64> = t.flat().flatten().map(|v| v as f64).collect();
            flat.chunks(6).map(|n| n[0] as u32).collect()
        },
    );
    let some = |r: &mut Rng| -> Vec<u32> {
        let every = 1 + r.below(4);
        let mut list = ids.clone();
        list.retain(|_| r.below(every) == 0);
        list
    };
    let note = |r: &mut Rng| {
        json!([
            r.below(ticks) / 60 * 60,
            r.of(&[60, 120, 240, 480, 960]),
            40 + r.below(30),
            1 + r.below(127)
        ])
    };
    let mut op = match r.below(20) {
        0 | 1 => json!({"op": "convert_track", "to": "notes"}),
        2 => json!({"op": "convert_track", "to": "cells", "force": true}),
        3..=6 => {
            let n = 1 + r.below(12);
            let add: Vec<Value> = (0..n).map(|_| note(r)).collect();
            json!({"op": "edit_notes", "instrument": 1 + r.below(3), "add": add})
        }
        7..=9 => {
            let set: Vec<Value> = some(r)
                .into_iter()
                .map(|id| {
                    let n = note(r);
                    match r.below(3) {
                        0 => json!({"id": id, "tick": n[0], "pitch": n[2]}),
                        1 => json!({"id": id, "len": n[1], "vel": n[3]}),
                        _ => json!({"id": id, "mute": r.below(2) == 0}),
                    }
                })
                .collect();
            json!({"op": "edit_notes", "set": set, "remove": []})
        }
        10 => json!({"op": "edit_notes", "remove": some(r)}),
        11..=14 => {
            let mut op = match r.below(9) {
                0 => {
                    json!({"action": "move", "ticks": 60 * (r.below(9) as i64 - 4), "pitch": r.below(25) as i64 - 12})
                }
                1 => json!({"action": "split", "tick": r.below(ticks)}),
                2 => json!({"action": "join"}),
                3 => json!({"action": "legato"}),
                4 => json!({"action": "duplicate", "ticks": 240 * (1 + r.below(4))}),
                5 => json!({"action": "stretch", "factor": r.of(&[0.5, 2.0])}),
                6 => json!({"action": "quantise", "grid": r.of(&[120, 240]), "strength": 1.0}),
                7 => json!({"action": "length", "ticks": 30 * (r.below(9) as i64 - 4)}),
                _ => json!({"action": "mute"}),
            };
            op["op"] = json!("transform_notes");
            if r.below(2) == 0 {
                op["ids"] = json!(some(r));
            }
            op
        }
        15 => json!({"op": "duplicate_pattern"}),
        16 => json!({"op": "transpose", "semitones": r.below(9) as i64 - 4}),
        17 => json!({"op": "move_track", "to": r.below(d.tracks())}),
        18 => json!({"op": "duplicate_track"}),
        _ => {
            json!({"op": "set_pattern_rows", "rows": r.of(&[16, 48, 64, 96]), "scale": r.below(2) == 0})
        }
    };
    op["pattern"] = json!(p);
    if !matches!(
        op["op"].as_str(),
        Some("duplicate_pattern" | "set_pattern_rows")
    ) {
        op["channel"] = json!(c);
    }
    if matches!(op["op"].as_str(), Some("move_track" | "duplicate_track")) {
        op.as_object_mut().unwrap().remove("pattern");
    }
    op
}

fn table() -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native");
    let mut files = Vec::new();
    for dir in [dir.clone(), dir.join("extra")] {
        let list = std::fs::read_dir(dir).unwrap();
        files.extend(list.flatten().map(|e| e.path()));
    }
    files.retain(|p| p.extension().is_some_and(|e| e == "cmod"));
    files.sort();
    let mut lines = Vec::new();
    let mut done = std::collections::BTreeMap::new();
    for (i, path) in files.iter().enumerate() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(mut d) = NativeDoc::from_bytes(&std::fs::read(path).unwrap()) else {
            continue;
        };
        let start = text(d.model(), WriteMode::Lossless);
        let mut r = Rng(0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1));
        let mut answers = START;
        for _ in 0..60 {
            let op = an_edit(&d, &mut r);
            let what = op["op"].as_str().unwrap().to_owned();
            // (That it is refused counts, not in which words.)
            let answer = match d.apply(&op) {
                Ok(v) => {
                    *done.entry(what).or_insert(0) += 1;
                    v.to_string()
                }
                Err(_) => "refused".to_owned(),
            };
            answers = hash(answers, &masked(&answer));
        }
        let end = |mode| hash(START, &masked(&text(d.model(), mode)));
        lines.push(format!(
            "{name} {answers:016x} {:016x} {:016x}",
            end(WriteMode::Lossless),
            end(WriteMode::DawCanonical)
        ));
        while d.undo().is_some() {}
        assert!(
            text(d.model(), WriteMode::Lossless) == start,
            "{name}: by undo it is the song it was"
        );
    }
    for (what, least) in [
        ("edit_notes", 200),
        ("transform_notes", 100),
        ("convert_track", 50),
    ] {
        assert!(done.get(what).is_some_and(|n| *n > least), "{done:?}");
    }
    lines.join("\n") + "\n"
}

#[test]
fn songs_without_tabs_are_edited_as_they_always_were() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native_edited.txt");
    let now = table();
    if std::env::var_os("CUBED_BLESS_EDITED").is_some() {
        std::fs::write(&path, &now).unwrap();
        return;
    }
    let was = std::fs::read_to_string(&path).unwrap();
    assert!(was.lines().count() > 20);
    let differ: Vec<&str> = was
        .lines()
        .filter(|line| !now.lines().any(|l| l == *line))
        .collect();
    assert!(differ.is_empty(), "{} differ: {differ:#?}", differ.len());
}
