//! The committed fixtures, real DAW songs (env-gated) and files for the DAW check.

use super::*;
use std::collections::BTreeMap;

/// Every `.cmod` of the committed positive fixtures, as (label, path parts).
fn positive_files() -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = songs()
        .into_iter()
        .map(|n| (n.clone(), vec![format!("{n}.cmod")]))
        .collect();
    for dir in ["containers", "versions"] {
        let mut names: Vec<String> = std::fs::read_dir(fixture(&[dir]))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".cmod"))
            .collect();
        names.sort();
        for n in names {
            out.push((format!("{dir}/{n}"), vec![dir.to_owned(), n]));
        }
    }
    out.push((
        "unknown_keys".to_owned(),
        vec!["unknown_keys.cmod".to_owned()],
    ));
    out
}

/// The DAW's re-save of a fixture, as the file `<name>.canonical.json` says.
fn canonical_target(label: &str) -> Option<Value> {
    if label.starts_with("containers/") && label.contains("utf8_title") {
        return Some(json_of(&["containers", "utf8_title.canonical.json"]));
    }
    if label.starts_with("containers/") || label.starts_with("versions/") {
        return Some(json_of(&["n04_cxx.canonical.json"]));
    }
    Some(json_of(&[&format!("{label}.canonical.json")]))
}

#[test]
fn every_committed_fixture_opens_takes_a_no_op_edit_and_writes_what_the_model_writes() {
    let files = positive_files();
    assert!(files.len() >= 76 + 14 + 6, "{}", files.len());
    for (label, parts) in &files {
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let bytes = bytes_of(&parts);
        let model = read_cmod(&bytes).unwrap_or_else(|e| panic!("{label}: {e}"));
        let mut d = NativeDoc::from_bytes(&bytes).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(
            d.song(),
            model,
            "{label}: the document holds the song as read"
        );
        assert_eq!(d.refusal(), None, "{label}");
        d.validate(); // runs on every fixture, whatever it finds
        d.info();
        d.instruments();
        // No-op edits: nothing changes, nothing is logged, nothing is rebuilt.
        let info = d.info();
        let (title, author) = (
            info["title"].as_str().unwrap().to_owned(),
            info["author"].as_str().unwrap().to_owned(),
        );
        let has_ranges = d.model().patterns[0].tracks[0]
            .interpolations
            .as_ref()
            .is_some_and(|l| !l.is_empty());
        let mut noops = vec![
            json!({"op": "set_title", "title": title}),
            json!({"op": "set_author", "author": author}),
            json!({"op": "set_speed", "speed": info["speed"]}),
            json!({"op": "set_pattern_rows", "pattern": 0, "rows": d.pattern_rows(0).unwrap()}),
            json!({"op": "set_pattern_name", "pattern": 0, "name": d.model().patterns[0].name.clone()}),
            json!({"op": "begin_group"}),
            json!({"op": "end_group"}),
            json!({"op": "batch", "ops": []}),
        ];
        // A tempo outside 32-255 (n35 has 20) is the file's; setting it is refused like any other.
        if (32.0..=255.0).contains(&info["tempo"].as_f64().unwrap()) {
            noops.push(json!({"op": "set_tempo", "tempo": info["tempo"]}));
        }
        if !has_ranges {
            noops.push(json!({"op": "clear_interpolations", "pattern": 0, "channel": 0}));
        }
        for op in noops {
            let r = d.apply(&op).unwrap_or_else(|e| panic!("{label} {op}: {e}"));
            if let Some(c) = r.get("changed") {
                assert_eq!(c, &json!({}), "{label} {op}");
            }
        }
        assert_eq!(d.revision(), 0, "{label}: no-op edits are not changes");
        assert!(!d.can_undo(), "{label}");
        d.clear_history();
        // Written: exactly what the model writer writes.
        assert_eq!(
            d.to_bytes().unwrap(),
            write_cmod(&model).unwrap(),
            "{label}"
        );
        // What the DAW would write back.
        if let Some(want) = canonical_target(label) {
            let got: Value =
                serde_json::from_str(&to_json(&d.song(), WriteMode::DawCanonical).unwrap())
                    .unwrap();
            if let Err(e) = same_json(&got, &want, "$") {
                panic!("{label}: DawCanonical differs from the DAW's re-save: {e}");
            }
        }
        // A real edit and its undo leave the bytes as they were.
        let before = d.to_bytes().unwrap();
        let now = d.cell_numbers(0, 0, 0).unwrap();
        let note = if now[0] == 61 { 62 } else { 61 };
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "cell": [note, 1, 0, 0, 0, 0, 0]}),
        );
        ok(&mut d, json!({"op": "add_instrument", "name": "probe"}));
        ok(
            &mut d,
            json!({"op": "set_title", "title": "an other title"}),
        );
        for _ in 0..3 {
            ok(&mut d, json!({"op": "undo"}));
        }
        assert_eq!(d.to_bytes().unwrap(), before, "{label}: undone to the byte");
    }
}

#[test]
fn the_synthetic_songs_survive_random_sessions() {
    let mut songs = songs();
    songs.truncate(76);
    let mut sessions = 0;
    for (i, name) in songs.iter().enumerate() {
        let bytes = bytes_of(&[&format!("{name}.cmod")]);
        let mut d = NativeDoc::from_bytes(&bytes).unwrap();
        let mut rng = Rng((i as u64 + 1).wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
        let (start, start_bytes) = (d.song(), d.to_bytes().unwrap());
        fuzz::session(
            &mut d,
            &mut rng,
            40,
            &fuzz::Options {
                compare_every: 1,
                patch_percent: 5,
                deep_refusals: true,
                rich: true,
                step_undo: true,
                uses_slots: 8,
            },
        );
        fuzz::finish(&mut d, &start, &start_bytes, name);
        sessions += 1;
    }
    assert_eq!(sessions, 76);
}

/// Walks `dir` for `.cmod` files (paths built with `Path::join`).
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = dir.join(e.file_name());
        if path.is_dir() {
            walk(&path, out);
        } else if path.extension().is_some_and(|x| x == "cmod") {
            out.push(path);
        }
    }
}

fn real_files() -> Option<Vec<PathBuf>> {
    let dir = std::env::var_os("CUBED_DAW_CMODS")?;
    let mut out = Vec::new();
    walk(Path::new(&dir), &mut out);
    Some(out)
}

/// A seed from a file name (stable across runs and platforms).
fn seed_of(path: &Path) -> u64 {
    path.file_name()
        .unwrap()
        .to_string_lossy()
        .bytes()
        .fold(0xCBF2_9CE4_8422_2325u64, |h, b| {
            (h ^ b as u64).wrapping_mul(0x100_0000_01B3)
        })
        | 1
}

/// `CUBED_DAW_CMODS=<dir>` (walked recursively): every real DAW song opens, takes random edits,
/// is undone completely and writes the very bytes the model writer writes for the file it read.
#[test]
fn real_daw_songs_take_random_edits_and_undo_to_the_byte() {
    let Some(files) = real_files() else {
        eprintln!("CUBED_DAW_CMODS is not set: skipping the real songs");
        return;
    };
    assert!(!files.is_empty(), "no .cmod under CUBED_DAW_CMODS");
    let (mut native, mut refused) = (0, 0);
    let mut refused_names: Vec<String> = Vec::new();
    let mut ops = 0;
    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut d = match NativeDoc::from_bytes(&bytes) {
            Ok(d) => d,
            Err(e) => {
                // A song the layer cannot play is refused by name: the format it holds
                // (a SID song, a sampler or an AHX instrument, ...) or its size (tracks).
                let format = peek_cmod(&bytes)
                    .map(|i| i.module_format)
                    .unwrap_or_default();
                if format != "native" {
                    assert!(
                        e.contains(&format!("holds a {format} song (moduleFormat '{format}')")),
                        "{name}: {e}"
                    );
                } else {
                    assert!(
                        e.contains("instrument") || e.contains("tracks"),
                        "{name}: {e}"
                    );
                }
                if name.to_ascii_lowercase().contains("sid") {
                    assert_eq!(format, "sid", "{name}: a SID song says so: {e}");
                }
                refused += 1;
                refused_names.push(format!("{name}: {e}"));
                continue;
            }
        };
        native += 1;
        let model = read_cmod(&bytes).unwrap();
        assert_eq!(d.song(), model, "{name}");
        // Untouched: the writer's bytes for what was read.
        let start_bytes = d.to_bytes().unwrap();
        assert_eq!(start_bytes, write_cmod(&model).unwrap(), "{name}");
        d.validate();
        d.instruments();
        // No-op edits.
        let info = d.info();
        ok(
            &mut d,
            json!({"op": "set_title", "title": info["title"].clone()}),
        );
        ok(
            &mut d,
            json!({"op": "set_tempo", "tempo": info["tempo"].clone()}),
        );
        assert_eq!(d.revision(), 0, "{name}");
        // Random edits, then everything undone.
        let start = d.song();
        let mut rng = Rng(seed_of(path));
        let s = fuzz::session(
            &mut d,
            &mut rng,
            60,
            &fuzz::Options {
                compare_every: 6,
                patch_percent: 4,
                deep_refusals: false,
                rich: true,
                step_undo: false,
                uses_slots: 0,
            },
        );
        ops += s.ok + s.refused;
        fuzz::finish(&mut d, &start, &start_bytes, &name);
        eprintln!(
            "{name}: {} ok, {} refused, {} live, {} rebuilt",
            s.ok, s.refused, s.live, s.rebuilt
        );
    }
    eprintln!("real songs: {native} native, {refused} refused, {ops} ops");
    for r in &refused_names {
        eprintln!("refused: {r}");
    }
    assert!(native > 0, "no native real song");
}

/// `CUBED_CMOD_OUT=<dir>`: writes what this layer makes, for `native_daw_check.py` (the DAW's own
/// loader must open it). `CUBED_DAW_CMODS` adds the real songs, edited and undone. Run:
/// `CUBED_CMOD_OUT=<dir> cargo test -p cubed-tracker --features native-edit --test native_doc write_files_for_the_daw_check -- --nocapture`
/// then `python3 -I daw-harness/native_daw_check.py <dir>/*.cmod` (`--strict` for `*.canonical.cmod`).
#[test]
fn write_files_for_the_daw_check() {
    let Some(out) = std::env::var_os("CUBED_CMOD_OUT") else {
        eprintln!("CUBED_CMOD_OUT is not set: no files written");
        return;
    };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let write = |name: &str, d: &NativeDoc| {
        std::fs::write(out.join(format!("{name}.cmod")), d.to_bytes().unwrap()).unwrap();
        std::fs::write(
            out.join(format!("{name}.canonical.cmod")),
            d.to_bytes_with(WriteMode::DawCanonical).unwrap(),
        )
        .unwrap();
    };
    // A song made with the tools: two instruments, notes, a ramp, macros, an edited patch, a volume.
    let mut d = NativeDoc::new(&NewSong {
        title: "Edit layer".into(),
        author: "tests".into(),
        tracks: 4,
        rows: 32,
        tempo: 125.0,
        speed: 6,
    })
    .unwrap();
    ok(&mut d, json!({"op": "add_instrument", "name": "Lead"}));
    ok(
        &mut d,
        json!({"op": "add_instrument", "name": "Bass", "volume": 0.8}),
    );
    let osc = node_of(&d, 1, "oscillator");
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.4}}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_macro", "index": 0, "value": 0.5}}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "macro_route", "macro": 0, "target": osc, "port": "GainMod", "amount": 0.5}}),
    );
    for (r, n) in [
        (0, 60),
        (4, 62),
        (8, 64),
        (12, 67),
        (16, 64),
        (20, 62),
        (24, 60),
    ] {
        set(&mut d, 0, r, 0, [n, 1, 0, 0, 0, 0, 0]);
        set(&mut d, 0, r, 1, [n - 24, 2, 0x60, 0, 0, 0, 0]);
    }
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 2, "note": 72, "instrument": 1, "text": {"macro": "M00"}}),
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 16, "channel": 2, "note": 72, "instrument": 1, "text": {"macro": "M80"}}),
    );
    ok(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 2, "row0": 0, "row1": 16}),
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 2, "channel": 3, "cell": [60, 1, 0, 4, 0x37, 10, 0x04]}),
    );
    ok(&mut d, json!({"op": "new_pattern", "rows": 16}));
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 1, "pattern": 1}),
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 1, "row": 0, "channel": 0, "cell": [67, 1, 0, 0, 0, 0, 0]}),
    );
    write("edit_layer_made", &d);
    // A fixture edited: every n-song gets a few edits.
    for name in songs().iter().step_by(6) {
        let mut d = NativeDoc::from_bytes(&bytes_of(&[&format!("{name}.cmod")])).unwrap();
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "cell": [64, 1, 0x40, 0, 0, 0, 0]}),
        );
        ok(
            &mut d,
            json!({"op": "insert_row", "pattern": 0, "row": 0, "count": 2}),
        );
        ok(&mut d, json!({"op": "set_tempo", "tempo": 133}));
        ok(&mut d, json!({"op": "add_instrument", "name": "added"}));
        write(&format!("{name}_edited"), &d);
    }
    // The real songs: edited, and undone (which must equal the original's write).
    if let Some(files) = real_files() {
        for path in files {
            let bytes = std::fs::read(&path).unwrap();
            let Ok(mut d) = NativeDoc::from_bytes(&bytes) else {
                continue;
            };
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            let start = d.to_bytes().unwrap();
            let mut rng = Rng(seed_of(&path));
            fuzz::session(
                &mut d,
                &mut rng,
                30,
                &fuzz::Options {
                    compare_every: 10,
                    patch_percent: 3,
                    deep_refusals: false,
                    rich: true,
                    step_undo: false,
                    uses_slots: 0,
                },
            );
            write(&format!("real_{stem}_edited"), &d);
            while d.can_undo() {
                d.undo().unwrap();
            }
            assert_eq!(d.to_bytes().unwrap(), start);
            write(&format!("real_{stem}_undone"), &d);
        }
    }
    let _ = BTreeMap::<u8, u8>::new();
}

/// Prints what the edits cost on a big song (a real one when `CUBED_DAW_CMODS` has one, else a
/// synthetic song with a 2 MB patch). Numbers only: the debug build's, run with `--nocapture`;
/// the asserts are the ones that matter in any build (nothing a drag does is proportional to the
/// size of the patch except the serialisation a snapshot asks for).
#[test]
fn what_the_edits_cost() {
    use std::time::Instant;
    let (name, bytes) = match real_files().and_then(|files| {
        files
            .into_iter()
            .max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
    }) {
        Some(path) => (
            path.file_name().unwrap().to_string_lossy().into_owned(),
            std::fs::read(path).unwrap(),
        ),
        None => {
            let mut d = doc();
            let mut v = PatchDoc::new("Big").into_value();
            v["audioAssets"]["blob"] = json!({"data": "A".repeat(2_000_000)});
            ok(
                &mut d,
                json!({"op": "add_instrument", "patch_json": PatchDoc::from_value(v).unwrap().to_json()}),
            );
            set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
            ("synthetic (2 MB patch)".to_owned(), d.to_bytes().unwrap())
        }
    };
    let time = |what: &str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        let us = t.elapsed().as_micros();
        println!("  {what}: {us} us");
        us
    };
    println!("edit costs on {name} ({} bytes), debug build:", bytes.len());
    let mut d = None;
    time("open (read + normalise)", &mut || {
        d = Some(NativeDoc::from_bytes(&bytes).unwrap())
    });
    let mut d = d.unwrap();
    time("song() snapshot", &mut || {
        std::hint::black_box(d.song());
    });
    time("info()", &mut || {
        std::hint::black_box(d.info());
    });
    time("instruments() first call", &mut || {
        std::hint::black_box(d.instruments());
    });
    time("instruments() second call", &mut || {
        std::hint::black_box(d.instruments());
    });
    time("set_cell", &mut || {
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "cell": [61, 1, 0x20, 0, 0, 0, 0]}),
        );
    });
    time("live_edits()", &mut || {
        std::hint::black_box(d.live_edits());
    });
    time("undo of a cell", &mut || {
        ok(&mut d, json!({"op": "undo"}));
    });
    let slots: Vec<usize> = d.instruments()["instruments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["n"].as_u64().unwrap() as usize)
        .collect();
    if let Some(&n) = slots.first() {
        let info = d.instrument(n).unwrap();
        if let Some(osc) = info["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["type"] == "oscillator")
        {
            let osc = osc["id"].as_str().unwrap().to_owned();
            let op = |v: f64| json!({"op": "patch_op", "instrument": n, "group": "drag", "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": v}});
            let first = time("first move of a knob (opens the patch)", &mut || {
                ok(&mut d, op(0.3));
            });
            let mut later = 0;
            for i in 0..20 {
                later += time("a later move of the drag", &mut || {
                    ok(&mut d, op(0.3 + i as f64 / 100.0));
                });
            }
            println!(
                "  mean of 20 later moves: {} us (first: {first} us)",
                later / 20
            );
            time(
                "song() after the drag (serialises the patch once)",
                &mut || {
                    std::hint::black_box(d.song());
                },
            );
            time("song() again (cached)", &mut || {
                std::hint::black_box(d.song());
            });
            time("undo of the whole drag", &mut || {
                ok(&mut d, json!({"op": "undo"}));
            });
        }
    }
    time("to_bytes() (DEFLATE)", &mut || {
        std::hint::black_box(d.to_bytes().unwrap());
    });
    time("to_bytes_stored()", &mut || {
        std::hint::black_box(d.to_bytes_stored().unwrap());
    });
}
