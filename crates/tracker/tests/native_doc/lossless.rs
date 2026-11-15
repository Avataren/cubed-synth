//! Lossless: unknown keys, spellings, patch text, the loader's rules, refusals.

use super::*;
use cubed_tracker::native::edit::MAX_PATTERNS;

fn rich_patch() -> (Value, Value) {
    let mut a = PatchDoc::new("Rich").into_value();
    a["extraPatchKey"] = json!({"x": [1, 2, {"y": null}]});
    a["metadata"]["extraMeta"] = json!(7);
    a["synthState"]["extraState"] = json!(true);
    let mut b = PatchDoc::new("Orphan").into_value();
    b["metadata"]["id"] = json!("orphan");
    (a, b)
}

fn rich_file() -> String {
    let (a, b) = rich_patch();
    let mut a = a;
    a["metadata"]["id"] = json!("px");
    serde_json::to_string_pretty(&json!({
        "version": 4,
        "fileExtra": {"deep": [1, {"x": 2}]},
        "data": {
            "currentSong": {"title": "Rich", "author": "Me", "bpm": 120.0, "songExtra": "s"},
            "moduleFormat": "native",
            "initialSpeed": 6,
            "linearFrequency": true,
            "patternRows": 16,
            "stepSize": 1,
            "patterns": [{
                "id": "pa", "name": "A", "rows": 16, "patExtra": 1,
                "tracks": [
                    {"id": "T01", "name": "One", "color": "#fff", "trackExtra": {"k": 1},
                     "entries": [
                        {"row": 5, "note": "E-4", "instrument": "01", "entryExtra": "e"},
                        {"row": 1, "note": "C-4", "instrument": "01"},
                        {"row": 5, "note": "G-4", "instrument": "01"}],
                     "interpolations": [{"startRow": 1, "endRow": 5, "macroIndex": 0, "startValue": 0, "endValue": 1,
                                         "interpolation": "linear", "rangeExtra": 3.0}]},
                    {"id": "T02", "name": "Two", "entries": []}
                ]
            }],
            "sequence": ["pa", "gone", "pa"],
            "currentPatternId": "pa",
            "instrumentSlots": [{"slot": 1, "bankName": "Song", "patchId": "px", "patchName": "Rich",
                                 "instrumentName": "Rich", "source": "song", "instrumentType": "synth",
                                 "instrumentFormat": "native", "slotExtra": 9}],
            "activeInstrumentId": "01",
            "currentInstrumentPage": 0,
            "songPatches": {"px": a, "orphan": b},
            "dataExtra": [1, 2, 3]
        }
    }))
    .unwrap()
}

fn open_rich() -> NativeDoc {
    NativeDoc::from_bytes(rich_file().as_bytes()).unwrap()
}

#[test]
fn nothing_is_sorted_deduplicated_or_injected_on_load() {
    let d = open_rich();
    let t = &d.model().patterns[0].tracks[0];
    let rows: Vec<_> = t.entries.iter().map(|e| e.row_index().unwrap()).collect();
    assert_eq!(rows, [5, 1, 5], "file order and the duplicate stay");
    assert_eq!(
        d.model().patterns[0].tracks[1].interpolations,
        None,
        "no `interpolations: []` is injected"
    );
    assert_eq!(
        d.model().patterns[0].tracks[0]
            .interpolations
            .as_ref()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        d.song().orphan_patch_ids(),
        ["orphan"],
        "the orphan patch is kept"
    );
    // The loader's own rules: ids that name no pattern are dropped, 130 slots, the number kept.
    assert_eq!(d.model().sequence, ["pa", "pa"]);
    assert_eq!(d.model().slots.len(), 130);
    assert_eq!(d.model().slots[129].slot, 130);
    // The last entry of a row plays.
    assert_eq!(cell(&d, 0, 5, 0)[0], 67);
    // A DAW load and save keeps everything but the orphan, and writes only what it read.
    let canonical = to_json(&d.song(), WriteMode::DawCanonical).unwrap();
    let v: Value = serde_json::from_str(&canonical).unwrap();
    assert!(v["data"]["songPatches"].get("orphan").is_none());
    assert!(v["data"]["patterns"][0]["tracks"][1]
        .get("interpolations")
        .is_none());
}

#[test]
fn unknown_keys_and_spellings_survive_edits_and_a_write() {
    let mut d = open_rich();
    // Edits all over: a cell, the other cell of the duplicate row, a range, a patch parameter, the header.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 9, "channel": 0, "note": 60}),
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "volume": 0x20}),
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 1, "row1": 4, "macro": 0, "start": 0, "end": 1}),
    );
    let osc = node_of(&d, 1, "oscillator");
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.4}}),
    );
    ok(&mut d, json!({"op": "set_title", "title": "Rich 2"}));
    let bytes = d.to_bytes().unwrap();
    let back = NativeDoc::from_bytes(&bytes).unwrap();
    let m = back.model();
    assert_eq!(m.file_extras["fileExtra"], json!({"deep": [1, {"x": 2}]}));
    assert_eq!(m.data_extras["dataExtra"], json!([1, 2, 3]));
    assert_eq!(m.song_extras["songExtra"], json!("s"));
    assert_eq!(m.slots[0].extras["slotExtra"], json!(9));
    assert_eq!(m.patterns[0].extras["patExtra"], json!(1));
    assert_eq!(
        m.patterns[0].tracks[0].extras["trackExtra"],
        json!({"k": 1})
    );
    // Row 5 holds two entries in the file and nothing edited it: both are still there.
    let on_row5: Vec<_> = m.patterns[0].tracks[0]
        .entries
        .iter()
        .filter(|e| e.row_index() == Some(5))
        .collect();
    assert_eq!(on_row5.len(), 2);
    assert_eq!(on_row5[0].extras["entryExtra"], json!("e"));
    let range = &m.patterns[0].tracks[0].interpolations.as_ref().unwrap()[0];
    assert_eq!(range.extras["rangeExtra"], json!(3.0));
    // The edited patch keeps its unknown keys at every level, and has the edit.
    let patch: Value = serde_json::from_str(&back.patch_json(1).unwrap()).unwrap();
    assert_eq!(patch["extraPatchKey"], json!({"x": [1, 2, {"y": null}]}));
    assert_eq!(patch["metadata"]["extraMeta"], 7);
    assert_eq!(patch["synthState"]["extraState"], true);
    assert_eq!(
        PatchDoc::from_value(patch)
            .unwrap()
            .get_param(&osc, "gain")
            .unwrap()
            .as_f64(),
        Some(0.4)
    );
    // The orphan stays; the header edit and the new cells are there.
    assert_eq!(back.song().orphan_patch_ids(), ["orphan"]);
    assert_eq!(back.info()["title"], "Rich 2");
    assert_eq!(cell(&back, 0, 9, 0)[0], 60);
    assert_eq!(cell(&back, 0, 1, 0)[2], 0x20);
    // The whole song is what the document held (the file version is the one it was written as).
    let mut held = d.song();
    held.version = 5;
    assert_eq!(
        back.song(),
        held,
        "{}",
        first_difference(&back.song(), &held)
    );
}

#[test]
fn an_untouched_patch_is_the_same_text_and_number_spellings_are_kept() {
    let mut d = open_rich();
    let original = d.song().patches[0].1.clone();
    assert!(
        original.contains("\n"),
        "kept as the file spelled it (pretty)"
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 9, "channel": 0, "note": 60}),
    );
    ok(&mut d, json!({"op": "add_instrument", "name": "second"}));
    let now = d.song();
    assert!(
        Arc::ptr_eq(&original, &now.patches[0].1),
        "the very allocation, never re-serialised"
    );
    let json_text = String::from_utf8(d.to_json_bytes().unwrap()).unwrap();
    assert!(json_text.contains("\"bpm\": 120.0"), "120.0 stays 120.0");
    assert!(json_text.contains("\"rangeExtra\": 3.0"));
    assert!(
        json_text.contains(&*original),
        "the patch text sits in the file verbatim"
    );
    // The same value is no change: the spelling stays. A different one is written as JavaScript would.
    let r = ok(&mut d, json!({"op": "set_tempo", "tempo": 120}));
    assert_eq!(r["changed"], json!({}));
    assert!(String::from_utf8(d.to_json_bytes().unwrap())
        .unwrap()
        .contains("\"bpm\": 120.0"));
    ok(&mut d, json!({"op": "set_tempo", "tempo": 121}));
    assert!(
        String::from_utf8(d.to_json_bytes().unwrap())
            .unwrap()
            .contains("\"bpm\": 121,"),
        "an edited number is written as JavaScript would"
    );
    ok(&mut d, json!({"op": "undo"}));
    assert!(
        String::from_utf8(d.to_json_bytes().unwrap())
            .unwrap()
            .contains("\"bpm\": 120.0"),
        "and undo brings the spelling back"
    );
}

#[test]
fn a_written_file_is_a_fixed_point_and_every_container_reads_back() {
    let mut d = open_rich();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 9, "channel": 0, "note": 60}),
    );
    ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": patch("x")}),
    );
    let a = d.to_bytes().unwrap();
    let b = NativeDoc::from_bytes(&a).unwrap().to_bytes().unwrap();
    assert_eq!(a, b, "to_bytes(from_bytes(to_bytes(x))) == to_bytes(x)");
    let mut held = d.song();
    held.version = 5;
    let stored = d.to_bytes_stored().unwrap();
    assert_eq!(NativeDoc::from_bytes(&stored).unwrap().song(), held);
    let plain = d.to_json_bytes().unwrap();
    assert_eq!(plain[0], b'{');
    assert_eq!(NativeDoc::from_bytes(&plain).unwrap().song(), held);
    let canonical = d.to_bytes_with(WriteMode::DawCanonical).unwrap();
    let c = NativeDoc::from_bytes(&canonical).unwrap();
    assert!(
        c.song().orphan_patch_ids().is_empty(),
        "the DAW's form has no orphans"
    );
}

#[test]
fn the_zip_has_one_entry_song_json_deflated() {
    let d = open_rich();
    let zip = d.to_bytes().unwrap();
    assert_eq!(&zip[..4], b"PK\x03\x04");
    let le16 = |at: usize| u16::from_le_bytes([zip[at], zip[at + 1]]);
    let le32 = |at: usize| u32::from_le_bytes([zip[at], zip[at + 1], zip[at + 2], zip[at + 3]]);
    assert_eq!(
        le16(6) & !0x0800,
        0,
        "no encryption, no descriptor, only the UTF-8 name flag"
    );
    assert_eq!(le16(8), 8, "DEFLATE");
    let name_len = le16(26) as usize;
    assert_eq!(&zip[30..30 + name_len], b"song.json");
    let eocd = (0..=zip.len() - 22)
        .rev()
        .find(|&i| &zip[i..i + 4] == b"PK\x05\x06")
        .unwrap();
    assert_eq!(le16(eocd + 10), 1, "one entry");
    assert_eq!(
        le32(eocd + 12) as usize + le32(eocd + 16) as usize,
        eocd,
        "the directory ends where the end record starts"
    );
    assert_eq!(le16(eocd + 20), 0, "no comment");
    // The same song, the same bytes.
    assert_eq!(zip, d.to_bytes().unwrap());
}

/// A v1-shaped file by hand: no tags, no per-pattern rows, a short slot list.
#[test]
fn a_hand_made_old_file_gets_the_loaders_rules_one_by_one() {
    let (a, _) = rich_patch();
    let mut a = a;
    a["metadata"]["id"] = json!("p1");
    let text = json!({
        "version": 1,
        "data": {
            "currentSong": {"title": "Old", "bpm": 140},
            "initialSpeed": 40,
            "patternRows": 500,
            "patterns": [
                {"id": "a", "tracks": [{"id": "T01", "entries": [{"row": 0, "note": "C-4"}]}]},
                {"id": "b", "rows": 8, "tracks": [{"id": "T01", "entries": []}]}
            ],
            "sequence": ["b", "nope", "a"],
            "instrumentSlots": [
                {"slot": 1, "patchId": "p1", "patchName": "Rich"},
                null,
                {"slot": 3}
            ],
            "songPatches": {"p1": a}
        }
    });
    let d = NativeDoc::from_bytes(text.to_string().as_bytes()).unwrap();
    let m = d.model();
    assert_eq!(m.initial_speed, 31, "held to 1-31");
    assert_eq!(m.pattern_rows, 256, "held to 1-256");
    assert_eq!(
        m.patterns[0].rows, 256,
        "a pattern without rows takes the song's"
    );
    assert_eq!(m.patterns[1].rows, 8);
    assert_eq!(
        m.sequence,
        ["b", "a"],
        "an id that names no pattern is dropped"
    );
    assert_eq!(m.slots.len(), 130, "padded to 130");
    assert_eq!(
        m.slots[1].slot, 2,
        "a null element is a default slot at its index"
    );
    assert_eq!(
        m.slots[0].instrument_type.as_deref(),
        Some("synth"),
        "a slot with a patch is a synth"
    );
    assert_eq!(m.slots[0].instrument_format.as_deref(), Some("native"));
    assert_eq!(
        m.slots[2].instrument_type, None,
        "an empty slot gets no tags"
    );
    assert_eq!(m.title, "Old");
    assert_eq!(m.author, "Unknown");
    assert_eq!(d.info()["loaded_version"], 1);
    assert_eq!(d.info()["file_version"], 5);
    assert_eq!(d.info()["tempo"], 140);
    // Written as version 5, and it is what the loader's rules make of it: the same song.
    let back = NativeDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
    assert_eq!(back.info()["loaded_version"], 5);
    assert_eq!(back.model().patterns, d.model().patterns);
    assert_eq!(back.model().slots, d.model().slots);
}

fn negative(name: &str) -> Vec<u8> {
    bytes_of(&["negative", name])
}

#[test]
fn what_cannot_play_here_is_refused_with_the_loaders_message() {
    for (file, format) in [
        ("format_xm.cmod", "xm"),
        ("format_protracker.cmod", "protracker"),
        ("format_s3m.cmod", "s3m"),
        ("format_ahx.cmod", "ahx"),
        ("format_sid.cmod", "sid"),
        ("format_a2m.cmod", "a2m"),
    ] {
        let e = NativeDoc::from_bytes(&negative(file)).unwrap_err();
        assert_eq!(e, format!("This .cmod holds a {format} song (moduleFormat '{format}'); only native synth songs play here for now."), "{file}");
    }
    let e = NativeDoc::from_bytes(&negative("sampler_slot.cmod")).unwrap_err();
    assert!(
        e.starts_with("This .cmod's instrument ")
            && e.contains("is a sampler instrument; only synth instruments play here for now."),
        "{e}"
    );
    for (file, needle) in [
        ("version_6.cmod", "version"),
        ("version_0.cmod", "version"),
        ("version_string.cmod", "version"),
        ("no_data.cmod", "\"data\""),
        ("not_json.cmod", "not JSON text"),
        ("empty_file.cmod", "empty"),
    ] {
        let e = NativeDoc::from_bytes(&negative(file)).unwrap_err();
        assert!(e.contains(needle), "{file}: {e}");
    }
    // A patch file or a bank is not a song.
    let bank = json!({"metadata": {"name": "Bank"}, "patches": []}).to_string();
    let e = NativeDoc::from_bytes(bank.as_bytes()).unwrap_err();
    assert!(e.contains("\"data\""), "{e}");
    let patch_file = patch("p");
    assert!(NativeDoc::from_bytes(patch_file.as_bytes()).is_err());
}

#[test]
fn a_song_with_more_than_32_tracks_or_4096_patterns_or_orders_is_refused_at_open() {
    let mut song = NativeSong::empty();
    song.patterns[0] = Arc::new(NativePattern::new("p", "P", 8, 33));
    song.sequence = vec!["p".into()];
    song.current_pattern_id = Some("p".into());
    let bytes = write_cmod(&song).unwrap();
    let e = NativeDoc::from_bytes(&bytes).unwrap_err();
    assert!(
        e.contains("33 tracks") && e.contains("tracks 33+ are not supported"),
        "{e}"
    );
    assert!(NativeDoc::from_song(song.clone()).is_err());
    // 32 is the most.
    song.patterns[0] = Arc::new(NativePattern::new("p", "P", 8, 32));
    assert_eq!(NativeDoc::from_song(song).unwrap().tracks(), 32);
    // Patterns.
    let mut song = NativeSong::empty();
    song.patterns = (0..MAX_PATTERNS + 1)
        .map(|i| Arc::new(NativePattern::new(format!("p{i}"), "P", 1, 1)))
        .collect();
    song.sequence = vec!["p0".into()];
    song.current_pattern_id = Some("p0".into());
    let e = NativeDoc::from_song(song.clone()).unwrap_err();
    assert!(e.contains("4097 patterns"), "{e}");
    song.patterns.truncate(MAX_PATTERNS);
    assert!(NativeDoc::from_song(song.clone()).is_ok());
    // Order entries.
    song.sequence = vec!["p0".into(); 4097];
    let e = NativeDoc::from_song(song.clone()).unwrap_err();
    assert!(e.contains("4097 order entries"), "{e}");
    song.sequence.truncate(4096);
    assert!(NativeDoc::from_song(song).is_ok());
    // And the edits stop at the same numbers.
    let mut d = doc();
    for _ in 0..7 {
        ok(
            &mut d,
            json!({"op": "insert_order", "index": 0, "pattern": 0}),
        );
    }
    assert!(err(&mut d, json!({"op": "set_channels", "count": 33})).contains("1-32"));
}

#[test]
fn the_refusal_says_why_a_song_cannot_play_and_an_empty_song_is_not_refused() {
    let d = doc();
    assert_eq!(d.refusal(), None);
    assert_eq!(d.info()["playable"], Value::Null);
    let mut song = d.song();
    song.slots[3].patch_id = Some("p".into());
    song.slots[3].instrument_type = Some("sampler".into());
    song.slots[3].instrument_name = "Kick".into();
    let d = NativeDoc::from_song(song).unwrap();
    let why = d.refusal().unwrap();
    assert!(why.contains("instrument 04 (Kick) is a sampler"), "{why}");
    assert_eq!(d.info()["playable"], why);
    // A song of more cells than the player holds.
    let mut song = NativeSong::empty();
    song.patterns = (0..520)
        .map(|i| Arc::new(NativePattern::new(format!("p{i}"), "P", 256, 32)))
        .collect();
    song.sequence = vec!["p0".into()];
    song.current_pattern_id = Some("p0".into());
    let d = NativeDoc::from_song(song).unwrap();
    assert!(d.refusal().unwrap().contains("too big to play"));
}

#[test]
fn validate_names_what_is_wrong_and_is_empty_for_a_clean_song() {
    assert_eq!(doc().validate(), Vec::<String>::new());
    let d = open_rich();
    let problems = d.validate();
    let joined = problems.join("\n");
    assert!(
        joined.contains("more than one entry on the row"),
        "{joined}"
    );
    assert!(!joined.contains("patchId"), "{joined}");
    // A song with junk text: it plays what the DAW plays, and says what is odd.
    let mut d = song_with(&[
        (1, "Db4", "01", "", "", ""),
        (2, "C-4", "01", "zz", "I40", ""),
        (70, "C-4", "01", "", "", ""),
        (3, "C-4", "05", "", "", ""),
    ]);
    let joined = d.validate().join("\n");
    assert!(joined.contains("note 'Db4' is no note"), "{joined}");
    assert!(joined.contains("volume 'zz' is no volume"), "{joined}");
    assert!(joined.contains("effect 'I40' is not an effect"), "{joined}");
    assert!(
        joined.contains("past the end of the pattern (64 rows)"),
        "{joined}"
    );
    assert!(
        joined.contains("instrument 05 is an empty slot"),
        "{joined}"
    );
    // 20 of a kind at most.
    let many: Vec<_> = (0..40).map(|r| (r as u32, "Db4", "", "", "", "")).collect();
    let d2 = song_with(&many);
    assert_eq!(
        d2.validate()
            .iter()
            .filter(|p| p.contains("is no note"))
            .count(),
        20
    );
    let _ = &mut d;
}
