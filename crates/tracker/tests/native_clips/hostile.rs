//! Files that lie: they open, what can play is there, and nothing is lost of the rest.

use super::*;

/// A song file with every new key, as text and as JSON.
fn base() -> Value {
    let mut d = doc();
    let filter = node(&d, 1, "filter");
    add(&mut d, 0, 0, &[[0, 240, 60, 100], [240, 120, 64, 90]]);
    add(&mut d, 0, 1, &[[0, 240, 60, 100]]);
    for op in [
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 1], [960, 0.5, "hold"], [1920, 0.8, -0.4]]}),
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": format!("1/{filter}/cutoff"), "add": [[0, 800]]}),
        json!({"op": "set_meter", "pattern": 0, "rows_per_beat": 4, "rows_per_bar": 12}),
        json!({"op": "set_strip", "channel": 0, "volume": 0.8}),
        json!({"op": "set_output", "level": 0.99, "limiter": true}),
        json!({"op": "set_returns", "style": "room", "decay": 0.5}),
        json!({"op": "set_ui", "key": "roll", "value": {"zoom": 1.5}}),
        json!({"op": "set_playing", "instrument": 1, "gain": 1.2, "polyphony": 10}),
        json!({"op": "set_cell", "pattern": 0, "row": 3, "channel": 2, "note": 60, "instrument": 1}),
    ] {
        ok(&mut d, op);
    }
    json_of(&d.song())
}

/// Opens, asks everything, edits something and writes it: no panic, nothing lost.
fn survives(v: &Value, what: &str) {
    let song = match read_cmod(v.to_string().as_bytes()) {
        Ok(s) => s,
        Err(e) => panic!("{what}: it must open: {e}"),
    };
    assert_eq!(json_of(&song), *v, "{what}: the file comes back");
    let mut d = NativeDoc::from_song(song).unwrap_or_else(|e| panic!("{what}: {e}"));
    let problems = d.validate();
    assert!(!problems.is_empty(), "{what}: validate names it");
    super::random::ask(&d);
    assert_eq!(
        d.cell_numbers(0, 3, 2).unwrap()[0],
        60,
        "{what}: the rest plays"
    );
    ok(&mut d, json!({"op": "set_title", "title": "t"}));
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 1, "volume": 0.5}),
    );
    ok(&mut d, json!({"op": "insert_row", "pattern": 0, "row": 1}));
    d.undo();
    d.undo();
    d.undo();
    assert_eq!(json_of(&d.song()), *v, "{what}: undone");
}

#[test]
fn every_new_key_with_every_wrong_value() {
    let base = base();
    let track = "/data/patterns/0/tracks/0";
    let patch = {
        let id = base["data"]["songPatches"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(_, p)| p.get("playing").is_some())
            .unwrap()
            .0
            .clone();
        format!("/data/songPatches/{id}")
    };
    let wrong = [
        json!("text"),
        json!(-1),
        json!(1e300),
        json!(-1e300),
        json!(true),
        json!([]),
        json!({"a": 1}),
        json!([[[[]]]]),
        json!(0.5),
    ];
    let mut n = 0;
    for path in [
        "clip",
        "clip/instrument",
        "clip/notes",
        "clip/notes/0",
        "clip/notes/0/0",
        "clip/notes/0/1",
        "clip/notes/0/2",
        "clip/notes/0/3",
        "lanes",
        "lanes/0",
        "lanes/0/target",
        "lanes/0/points",
        "lanes/0/points/0",
        "lanes/0/points/1/0",
        "lanes/0/points/1/1",
        "lanes/0/points/1/2",
    ]
    .iter()
    .map(|p| format!("{track}/{p}"))
    .chain(
        ["meter", "meter/rowsPerBeat", "meter/rowsPerBar"]
            .iter()
            .map(|p| format!("/data/patterns/0/{p}")),
    )
    .chain(
        [
            "",
            "/tracks",
            "/tracks/0",
            "/tracks/0/volume",
            "/output",
            "/output/level",
            "/output/limiter",
            "/ui",
        ]
        .iter()
        .map(|p| format!("/data/studio{p}")),
    )
    .chain(
        ["playing", "playing/gain", "playing/polyphony"]
            .iter()
            .map(|p| format!("{patch}/{p}")),
    ) {
        for w in &wrong {
            let mut v = base.clone();
            let at = v.pointer_mut(&path).unwrap_or_else(|| panic!("no {path}"));
            if at == w {
                continue;
            }
            *at = w.clone();
            // Some of these are right for some places.
            let fine = {
                let d = NativeDoc::from_song(read(&v)).unwrap();
                super::random::ask(&d);
                d.validate().is_empty()
            };
            if !fine {
                survives(&v, &format!("{path} = {w}"));
                n += 1;
            }
        }
    }
    assert!(n > 200, "{n} wrong values");
}

#[test]
fn a_million_notes_do_not_fill_the_memory() {
    let mut v = base();
    let many = "[0,1,60,100],".repeat(1_000_000);
    let text = {
        v["data"]["patterns"][0]["tracks"][0]["clip"]["notes"] = json!("HERE");
        v.to_string()
            .replace("\"HERE\"", &format!("[{}]", &many[..many.len() - 1]))
    };
    let t = std::time::Instant::now();
    let song = read_cmod(text.as_bytes()).unwrap();
    assert!(song.patterns[0].tracks[0].clip.is_none());
    let back = to_json(&song, WriteMode::Lossless).unwrap();
    assert!(back.contains(&many[..many.len() - 1]), "kept as it is");
    let d = NativeDoc::from_song(song).unwrap();
    assert!(
        d.validate().join("\n").contains("4096"),
        "{:?}",
        d.validate()
    );
    assert!(t.elapsed().as_secs() < 20);
}

#[test]
fn a_song_of_too_many_notes_keeps_what_does_not_fit() {
    // 70 clips of 4,000 notes are more than a song holds.
    let mut v = base();
    let clip =
        json!({"instrument": 1, "notes": (0..4000).map(|i| [i, 1, 60, 100]).collect::<Vec<_>>()});
    let mut pattern = v["data"]["patterns"][0].clone();
    pattern["tracks"] = json!([{"id": "T01", "name": "T01", "entries": [], "clip": clip}]);
    let list: Vec<Value> = (0..70)
        .map(|i| {
            let mut p = pattern.clone();
            p["id"] = json!(format!("p{i}"));
            p
        })
        .collect();
    v["data"]["patterns"] = json!(list);
    v["data"]["sequence"] = json!(["p0"]);
    let song = read(&v);
    let (notes, _) = song.note_and_point_count();
    assert!(notes <= 262_144 && notes > 250_000, "{notes}");
    let d = NativeDoc::from_song(song).unwrap();
    assert!(!d.validate().is_empty());
    assert_eq!(
        json_of(&d.song())["data"]["patterns"],
        v["data"]["patterns"]
    );
}

#[test]
fn deep_nesting_is_no_stack_overflow() {
    for depth in [100, 2_000, 200_000] {
        let deep = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        for (path, key) in [
            ("/data/patterns/0/tracks/0/clip/notes", ""),
            ("/data/patterns/0/tracks/0/lanes", ""),
            ("/data/patterns/0/meter", ""),
            ("/data/studio/ui/roll", ""),
        ] {
            let mut v = base();
            *v.pointer_mut(path).unwrap() = json!("HERE");
            let text = v.to_string().replace("\"HERE\"", &deep);
            // It opens or it is refused with a message (JSON deeper than 128 is no song).
            if let Ok(song) = read_cmod(text.as_bytes()) {
                let _ = to_json(&song, WriteMode::Lossless);
                if let Ok(d) = NativeDoc::from_song(song) {
                    d.validate();
                }
            }
            let _ = key;
        }
    }
}

/// 10,000 files with a few bytes or values changed.
#[test]
fn ten_thousand_changed_files() {
    let base = base();
    let text = {
        // Without the patches (they are most of the bytes and not what is tried here), but
        // for a small one.
        let mut v = base.clone();
        v["data"]["songPatches"] = json!({});
        v.to_string()
    };
    let tokens = [
        "0",
        "-1",
        "1e300",
        "null",
        "[]",
        "{}",
        "\"\"",
        "true",
        "61440",
        "4294967296",
        "0.1",
        "[[0,1,60,100]]",
        "\"volume\"",
        ",",
        "]",
        "\"hold\"",
        "18446744073709551616",
        "-0",
        "1e-320",
    ];
    let t = std::time::Instant::now();
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let start = text.find("\"patterns\"").unwrap();
    let mut opened = 0;
    for _ in 0..10_000 {
        let mut bytes = text.clone().into_bytes();
        for _ in 0..1 + rng.below(3) {
            let at = start + rng.below(bytes.len() - start);
            match rng.below(4) {
                0 => bytes[at] = b"0123456789-.,[]{}\":truefalsn"[rng.below(28)],
                1 => {
                    bytes.remove(at);
                }
                2 => {
                    // A whole number, for another token.
                    if let Some(from) = (at..bytes.len()).find(|i| bytes[*i].is_ascii_digit()) {
                        let to = (from..bytes.len())
                            .find(|i| !b"0123456789.-e".contains(&bytes[*i]))
                            .unwrap_or(bytes.len());
                        let t = tokens[rng.below(tokens.len())];
                        bytes.splice(from..to, t.bytes());
                    }
                }
                _ => {
                    let t = tokens[rng.below(tokens.len())];
                    bytes.splice(at..at, t.bytes());
                }
            }
        }
        let Ok(song) = read_cmod(&bytes) else {
            continue;
        };
        opened += 1;
        let once = to_json(&song, WriteMode::Lossless).unwrap();
        let again = read_cmod(once.as_bytes())
            .unwrap_or_else(|e| panic!("it no longer opens: {e}\n{once}"));
        assert_eq!(to_json(&again, WriteMode::Lossless).unwrap(), once);
        if opened % 4 == 0 {
            if let Ok(mut d) = NativeDoc::from_song(song) {
                d.validate();
                super::random::ask(&d);
                let _ = d.apply(&json!({"op": "insert_row", "pattern": 0, "row": 1, "count": 2}));
                let _ = d.apply(
                    &json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "cells"}),
                );
                let _ = d.apply(
                    &json!({"op": "convert_track", "pattern": 0, "channel": 2, "to": "notes"}),
                );
                while d.undo().is_some() {}
                assert_eq!(to_json(&d.song(), WriteMode::Lossless).unwrap(), once);
            }
        }
    }
    println!(
        "{opened} of 10000 opened, {:.1} s",
        t.elapsed().as_secs_f64()
    );
    assert!(opened > 1000, "{opened}");
    if !cfg!(debug_assertions) {
        assert!(t.elapsed().as_secs() < 20);
    }
}

/// Operations with random junk in them are refused or done; never more.
#[test]
fn junk_operations() {
    let mut d = NativeDoc::from_song(read(&base())).unwrap();
    let mut rng = Rng(77);
    let names = [
        "edit_notes",
        "set_clip",
        "clear_clip",
        "transform_notes",
        "convert_track",
        "edit_lane",
        "clear_lane",
        "set_strip",
        "set_output",
        "set_returns",
        "set_meter",
        "set_playing",
        "set_ui",
        "cancel_group",
        "paste",
        "clear_range",
        "set_pattern_rows",
        "track_notes",
        "lanes",
        "lane_curve",
        "targets",
        "overview",
        "kit",
        "play_settings",
        "ui",
        "revs",
        "transpose",
        "insert_row",
        "delete_row",
    ];
    let keys = [
        "pattern",
        "channel",
        "instrument",
        "add",
        "set",
        "remove",
        "action",
        "ticks",
        "pitch",
        "factor",
        "grid",
        "tick",
        "ids",
        "target",
        "replace",
        "off",
        "volume",
        "pan",
        "level",
        "rows_per_beat",
        "rows_per_bar",
        "gain",
        "vibrato",
        "key",
        "value",
        "group",
        "label",
        "to",
        "all",
        "dry",
        "chords",
        "cells",
        "columns",
        "rows",
        "row",
        "count",
        "tick0",
        "tick1",
        "semitones",
        "force",
        "copies",
        "from",
    ];
    let mut done = 0;
    for _ in 0..30_000 {
        let mut op = json!({"op": names[rng.below(names.len())]});
        if !rng.one(6) {
            op["pattern"] = json!(0);
            op["channel"] = json!(rng.below(4));
        }
        for _ in 0..rng.below(5) {
            op[keys[rng.below(keys.len())]] = junk(&mut rng, 0);
        }
        let (song, rev) = (d.model().clone(), d.revision());
        match d.apply(&op) {
            Ok(_) => done += 1,
            Err(e) => {
                assert_eq!(d.revision(), rev, "{op}: {e}");
                assert!(same_song(d.model(), &song), "{op}: {e}");
            }
        }
    }
    super::random::check(&d, "junk");
    assert!(done > 500, "{done}");
}

fn junk(rng: &mut Rng, depth: usize) -> Value {
    match rng.below(if depth > 2 { 9 } else { 12 }) {
        0 => Value::Null,
        1 => json!(true),
        2 => json!(-1),
        3 => json!(1e300),
        4 => json!(0.5),
        5 => json!(rng.below(300)),
        6 => json!(rng.next()),
        7 => json!(
            [
                "volume", "macro1", "1/x/y", "notes", "cells", "move", "quantise", "split", "mute",
                "clip", "", "drag"
            ][rng.below(12)]
        ),
        8 => json!(false),
        9 => (0..rng.below(4)).map(|_| junk(rng, depth + 1)).collect(),
        10 => json!([[
            rng.below(20_000),
            1 + rng.below(500),
            rng.below(130),
            rng.below(130)
        ]]),
        _ => json!({"tick": junk(rng, depth + 1), "len": 5, "pitch": 60, "id": rng.below(20)}),
    }
}
