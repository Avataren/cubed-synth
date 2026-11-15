//! Limits and small contracts of the document.

use super::*;

#[test]
fn info_has_the_shape_the_hosts_read() {
    let d = doc();
    let i = d.info();
    for key in [
        "format",
        "module_format",
        "file_version",
        "loaded_version",
        "title",
        "author",
        "channels",
        "tracks",
        "patterns",
        "orders",
        "restart",
        "speed",
        "tempo",
        "bpm",
        "rows_per_beat",
        "instruments",
        "used_instruments",
        "step_size",
        "pattern_rows",
        "limits",
        "patch_bytes",
        "decoded_patches",
        "playable",
        "revision",
        "can_undo",
        "can_redo",
        "undo_steps",
        "redo_steps",
        "history_bytes",
    ] {
        assert!(i.get(key).is_some(), "info has no {key}");
    }
    assert!(
        i.get("options").is_none() && i.get("daw_quirks").is_none(),
        "no daw_quirks surface (R1)"
    );
    assert_eq!(i["format"], "cmod");
    assert_eq!(i["module_format"], "native");
    assert_eq!(i["file_version"], 5);
    assert_eq!(i["channels"], i["tracks"]);
    assert_eq!(i["restart"], 0);
    assert_eq!(i["rows_per_beat"], 4);
    assert_eq!(i["instruments"], 130);
    let l = &i["limits"];
    assert_eq!(l["tracks"], json!([1, 32]));
    assert_eq!(l["rows"], json!([1, 256]));
    assert_eq!(l["speed"], json!([1, 31]));
    assert_eq!(l["tempo"], json!([32, 255]));
    assert_eq!(l["slot_volume"], json!([0, 2]));
    assert_eq!(
        l["volume"],
        json!({"none": 0, "min": 1, "max": 255, "silent": 256})
    );
    assert_eq!(l["macros"], 4);
    assert_eq!(l["patterns"], 4096);
    assert_eq!(l["orders"], 4096);
    assert_eq!(i["revision"], 0);
    assert_eq!(i["can_undo"], false);
    let mut d = d;
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    assert_eq!(d.info()["revision"], 1);
    assert_eq!(d.info()["can_undo"], true);
}

#[test]
fn reads_never_change_anything() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    let rev = d.revision();
    let song = d.song();
    for op in [
        json!({"op": "info"}),
        json!({"op": "order"}),
        json!({"op": "patterns"}),
        json!({"op": "tracks"}),
        json!({"op": "rows", "pattern": 0}),
        json!({"op": "copy_range", "pattern": 0}),
        json!({"op": "instruments"}),
        json!({"op": "instrument", "n": 1}),
        json!({"op": "patch", "instrument": 1}),
        json!({"op": "validate"}),
        json!({"op": "live_edits"}),
        json!({"op": "interpolations", "pattern": 0}),
    ] {
        ok(&mut d, op);
    }
    assert_eq!(d.revision(), rev);
    assert_eq!(d.song(), song);
    // The patterns and tracks reads.
    let p = ok(&mut d, json!({"op": "patterns"}));
    assert_eq!(p["patterns"][0]["rows"], 64);
    assert_eq!(p["patterns"][0]["tracks"], 8);
    assert_eq!(p["patterns"][0]["entries"], 1);
    let t = ok(&mut d, json!({"op": "tracks", "pattern": 0}));
    assert_eq!(t["tracks"][1]["id"], "T02");
    assert_eq!(t["tracks"][1]["name"], "Track 2");
    assert!(d.track_info(5).is_err());
}

#[test]
fn the_instrument_argument_may_be_called_n_and_errors_are_clear() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    assert_eq!(ok(&mut d, json!({"op": "instrument", "n": 1}))["n"], 1);
    ok(
        &mut d,
        json!({"op": "set_instrument", "n": 1, "volume": 0.5}),
    );
    assert!(err(&mut d, json!({"op": "instrument"})).contains("'instrument' is needed"));
    assert!(err(&mut d, json!({"op": "instrument", "instrument": "x"})).contains("whole number"));
    assert!(err(
        &mut d,
        json!({"op": "set_cell", "pattern": "0", "row": 0, "channel": 0})
    )
    .contains("pattern"));
    assert!(err(
        &mut d,
        json!({"op": "set_cell", "pattern": -1, "row": 0, "channel": 0})
    )
    .contains("pattern"));
    assert!(err(&mut d, json!({"op": "set_cell", "row": 0, "channel": 0})).contains("pattern"));
    assert!(err(&mut d, json!({"op": "set_speed"})).contains("speed"));
    assert!(err(&mut d, json!({"op": "set_tempo", "tempo": "fast"})).contains("tempo"));
}

#[test]
fn a_clone_of_the_song_shares_what_it_does_not_change() {
    let mut d = doc();
    for t in 0..8 {
        set(&mut d, 0, 0, t, [60, 1, 0, 0, 0, 0, 0]);
    }
    let a = d.song();
    set(&mut d, 0, 1, 0, [62, 1, 0, 0, 0, 0, 0]);
    // The snapshot is untouched by the edit...
    assert_eq!(a.patterns[0].tracks[0].entries.len(), 1);
    assert_eq!(d.model().patterns[0].tracks[0].entries.len(), 2);
    // ... and two snapshots without an edit between share the pattern.
    let b = d.song();
    let c = d.song();
    assert!(Arc::ptr_eq(&b.patterns[0], &c.patterns[0]));
    ok(&mut d, json!({"op": "new_pattern"}));
    let e = d.song();
    assert!(
        Arc::ptr_eq(&b.patterns[0], &e.patterns[0]),
        "a new pattern does not copy the others"
    );
}

#[test]
fn a_snapshot_shares_the_unknown_keys_of_the_file_it_holds() {
    // A file can carry a large unknown key (kept so that a save loses nothing): a snapshot
    // for a player or a writer must not copy it every time (E10: pointers, not megabytes).
    let blob = || Value::String("x".repeat(2 << 20));
    let mut song = NativeSong::empty();
    song.file_extras.insert("fileBlob".into(), blob());
    song.data_extras.insert("dataBlob".into(), blob());
    song.song_extras.insert("songBlob".into(), blob());
    song.slots[0].extras.insert("slotBlob".into(), blob());
    let mut d = NativeDoc::from_song(song).unwrap();
    let a = d.song();
    let b = d.song();
    assert!(a.file_extras.ptr_eq(&b.file_extras));
    assert!(a.data_extras.ptr_eq(&b.data_extras));
    assert!(a.song_extras.ptr_eq(&b.song_extras));
    for (x, y) in a.slots.iter().zip(&b.slots) {
        assert!(x.extras.ptr_eq(&y.extras), "slot {}", x.slot);
    }
    // Edits of something else (a cell, a title, a patch) share them with the first snapshot.
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    ok(&mut d, json!({"op": "set_title", "title": "t"}));
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    let c = d.song();
    assert!(a.data_extras.ptr_eq(&c.data_extras));
    assert!(a.slots[0].extras.ptr_eq(&c.slots[0].extras));
    // A change in a copy leaves the others as they were (copy on write), and a song that is
    // written and read back has the same keys.
    let mut changed = a.clone();
    changed.data_extras.insert("more".into(), json!(1));
    changed.slots[0].extras.remove("slotBlob");
    assert!(!changed.data_extras.ptr_eq(&a.data_extras));
    assert!(!a.data_extras.contains_key("more"));
    assert!(a.slots[0].extras.contains_key("slotBlob"));
    assert!(d.song().data_extras.get("more").is_none());
    let back = NativeDoc::from_bytes(&d.to_bytes().unwrap())
        .unwrap()
        .song();
    assert_eq!(back.data_extras["dataBlob"], blob());
    assert_eq!(back.slots[0].extras["slotBlob"], blob());
}

#[test]
fn edits_stop_at_4096_patterns_and_order_entries() {
    let mut song = NativeSong::empty();
    song.patterns = (0..4096)
        .map(|i| Arc::new(NativePattern::new(format!("p{i}"), "P", 1, 1)))
        .collect();
    song.sequence = vec!["p0".into(); 4095];
    song.current_pattern_id = Some("p0".into());
    let mut d = NativeDoc::from_song(song).unwrap();
    assert!(err(&mut d, json!({"op": "new_pattern"})).contains("4096"));
    assert!(err(&mut d, json!({"op": "duplicate_pattern", "pattern": 0})).contains("4096"));
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 0, "pattern": 7}),
    );
    assert_eq!(d.orders().len(), 4096);
    assert!(err(
        &mut d,
        json!({"op": "insert_order", "index": 0, "pattern": 7})
    )
    .contains("4096"));
    // Deleting makes room again.
    ok(&mut d, json!({"op": "delete_order", "index": 0}));
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 0, "pattern": 8}),
    );
    assert_eq!(d.refusal(), None);
}

#[test]
fn timing_is_the_starting_speed_and_tempo() {
    let mut d = doc();
    assert_eq!(d.timing(), (6, 120.0));
    ok(&mut d, json!({"op": "set_speed", "speed": 3}));
    ok(&mut d, json!({"op": "set_tempo", "tempo": 150.5}));
    assert_eq!(d.timing(), (3, 150.5));
}
