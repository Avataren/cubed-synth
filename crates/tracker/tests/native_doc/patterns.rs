//! Patterns, tracks, the order list and the header.

use super::*;

fn ids(d: &NativeDoc) -> Vec<String> {
    d.model().patterns.iter().map(|p| p.id.clone()).collect()
}

#[test]
fn new_duplicate_and_delete_keep_the_order_and_the_current_pattern_valid() {
    let mut d = doc();
    set(&mut d, 0, 3, 1, [60, 1, 0, 0, 0, 0, 0]);
    let first = ids(&d)[0].clone();
    let r = ok(&mut d, json!({"op": "new_pattern"}));
    assert_eq!(r["pattern"], 1);
    assert_eq!(d.pattern_rows(1), Some(64), "the last pattern's length");
    assert_eq!(d.model().patterns[1].tracks.len(), 8);
    assert_eq!(d.model().patterns[1].name, "Pattern 2");
    assert_eq!(d.orders(), [0], "a new pattern is not in the order list");
    let r = ok(
        &mut d,
        json!({"op": "new_pattern", "rows": 16, "name": "Bridge"}),
    );
    assert_eq!(r["pattern"], 2);
    assert_eq!(d.pattern_rows(2), Some(16));
    assert_eq!(d.model().patterns[2].name, "Bridge");
    let r = ok(&mut d, json!({"op": "duplicate_pattern", "pattern": 0}));
    assert_eq!(r["pattern"], 3);
    assert_eq!(cell(&d, 3, 3, 1)[0], 60, "the copy has the cells");
    assert_ne!(ids(&d)[3], first, "and its own id");
    let all = ids(&d);
    let mut sorted = all.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 4, "ids are unique: {all:?}");
    // The ids look like the DAW's (version 4 UUIDs).
    for id in &all {
        assert_eq!(id.len(), 36, "{id}");
        assert_eq!(&id[14..15], "4", "{id}");
    }
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 1, "pattern": 1}),
    );
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 2, "pattern": 3}),
    );
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 3, "pattern": 1}),
    );
    assert_eq!(d.orders(), [0, 1, 3, 1]);
    // Deleting a pattern takes its order entries; the others keep their ids.
    let keep = (ids(&d)[0].clone(), ids(&d)[3].clone());
    ok(&mut d, json!({"op": "delete_pattern", "pattern": 1}));
    assert_eq!(d.pattern_count(), 3);
    assert_eq!(d.orders(), [0, 2], "pattern 3 is number 2 now");
    assert_eq!((ids(&d)[0].clone(), ids(&d)[2].clone()), keep);
    let cur = d.model().current_pattern_id.clone().unwrap();
    assert!(ids(&d).contains(&cur));
    // Undo puts it all back, redo takes it away again.
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.orders(), [0, 1, 3, 1]);
    assert_eq!(d.pattern_count(), 4);
    ok(&mut d, json!({"op": "redo"}));
    assert_eq!(d.orders(), [0, 2]);
}

#[test]
fn the_current_pattern_follows_a_deleted_one() {
    let mut d = doc();
    ok(&mut d, json!({"op": "new_pattern"}));
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 1, "pattern": 1}),
    );
    // Make the second pattern the current one, as the editor would.
    let mut song = d.song();
    song.current_pattern_id = Some(song.patterns[1].id.clone());
    let mut d2 = NativeDoc::from_song(song).unwrap();
    ok(&mut d2, json!({"op": "delete_pattern", "pattern": 1}));
    assert_eq!(
        d2.model().current_pattern_id.as_deref(),
        Some(d2.model().patterns[0].id.as_str())
    );
}

#[test]
fn the_floors_of_a_song_are_one_pattern_and_one_order_entry() {
    let mut d = doc();
    assert!(
        err(&mut d, json!({"op": "delete_pattern", "pattern": 0})).contains("at least one pattern")
    );
    assert!(err(&mut d, json!({"op": "delete_order", "index": 0})).contains("at least one order"));
    ok(&mut d, json!({"op": "new_pattern"}));
    // Pattern 0 is the whole song: refused until another is in the list.
    let e = err(&mut d, json!({"op": "delete_pattern", "pattern": 0}));
    assert!(e.contains("whole song"), "{e}");
    ok(&mut d, json!({"op": "set_order", "index": 0, "pattern": 1}));
    ok(&mut d, json!({"op": "delete_pattern", "pattern": 0}));
    assert_eq!(d.orders(), [0]);
    assert!(err(&mut d, json!({"op": "set_restart", "order": 0})).contains("no restart"));
    assert!(err(&mut d, json!({"op": "set_option", "daw_quirks": true})).contains("no options"));
}

#[test]
fn order_ops_work_on_pattern_numbers_and_say_what_is_wrong() {
    let mut d = doc();
    for _ in 0..3 {
        ok(&mut d, json!({"op": "new_pattern"}));
    }
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 1, "pattern": 2}),
    );
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 2, "pattern": 3}),
    );
    assert_eq!(d.orders(), [0, 2, 3]);
    ok(&mut d, json!({"op": "set_order", "index": 0, "pattern": 1}));
    assert_eq!(d.orders(), [1, 2, 3]);
    ok(&mut d, json!({"op": "move_order", "from": 0, "to": 2}));
    assert_eq!(d.orders(), [2, 3, 1]);
    ok(&mut d, json!({"op": "delete_order", "index": 1}));
    assert_eq!(d.orders(), [2, 1]);
    // The sequence is ids in the file.
    assert_eq!(d.model().sequence, [ids(&d)[2].clone(), ids(&d)[1].clone()]);
    assert!(err(&mut d, json!({"op": "set_order", "index": 9, "pattern": 0})).contains("order 9"));
    assert!(
        err(&mut d, json!({"op": "set_order", "index": 0, "pattern": 9})).contains("pattern 9")
    );
    assert!(err(
        &mut d,
        json!({"op": "insert_order", "index": 5, "pattern": 0})
    )
    .contains("past the end"));
    assert!(err(&mut d, json!({"op": "move_order", "from": 0, "to": 5})).contains("no order 5"));
    let o = d.order();
    assert_eq!(o["orders"], json!([2, 1]));
    assert_eq!(o["restart"], 0);
    assert_eq!(o["rows"], json!([64, 64]));
    assert_eq!(o["pattern_rows"].as_array().unwrap().len(), 4);
    assert_eq!(o["ids"].as_array().unwrap().len(), 4);
    assert_eq!(o["names"][1], "Pattern 2");
    assert_eq!(d.orders().len(), 2);
}

#[test]
fn set_pattern_rows_refuses_to_drop_data_unless_forced() {
    let mut d = doc();
    set(&mut d, 0, 40, 2, [60, 1, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 10, 2, [62, 1, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 2, "row0": 8, "row1": 50, "macro": 0, "start": 0.0, "end": 1.0}),
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 2, "row0": 45, "row1": 60, "macro": 1, "start": 0.0, "end": 1.0}),
    );
    let e = err(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 32}),
    );
    assert!(e.contains("row 40") && e.contains("force"), "{e}");
    // Growing never loses anything.
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 128}),
    );
    assert_eq!(d.pattern_rows(0), Some(128));
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 32, "force": true}),
    );
    assert_eq!(d.pattern_rows(0), Some(32));
    assert_eq!(cell(&d, 0, 10, 2)[0], 62);
    assert_eq!(
        d.model().patterns[0].tracks[2].entries.len(),
        1,
        "the cell on row 40 went"
    );
    // The range that spanned the new end is cut, the one past it is gone.
    let r = d.interpolations(0, Some(2)).unwrap();
    assert_eq!(r["interpolations"].as_array().unwrap().len(), 1);
    assert_eq!(r["interpolations"][0]["row1"], 31);
    // Undo: the length, the cell and both ranges are back.
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.pattern_rows(0), Some(128));
    assert_eq!(cell(&d, 0, 40, 2)[0], 60);
    assert_eq!(
        d.interpolations(0, Some(2)).unwrap()["interpolations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // Blank space past the new end is not data.
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16}),
    );
    assert!(err(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 0})
    )
    .contains("1-256"));
    assert!(err(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 257})
    )
    .contains("1-256"));
    let r = ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16}),
    );
    assert_eq!(r["changed"], json!({}), "the same length is no change");
}

#[test]
fn set_channels_pads_and_shrinks_every_pattern() {
    let mut d = doc();
    ok(&mut d, json!({"op": "new_pattern"}));
    set(&mut d, 0, 0, 6, [60, 1, 0, 0, 0, 0, 0]);
    ok(&mut d, json!({"op": "set_channels", "count": 10}));
    assert_eq!(d.tracks(), 10);
    for p in &d.model().patterns {
        assert_eq!(p.tracks.len(), 10);
        assert_eq!(p.tracks[9].id, "T10");
        assert_eq!(p.tracks[9].name, "Track 10");
        assert!(p.tracks[9].color.is_some());
        assert_eq!(
            p.tracks[9].interpolations,
            Some(vec![]),
            "a track the editor made has []"
        );
    }
    assert_eq!(d.rows(0, 0, 1, false).unwrap()["channels"], 10);
    // Shrinking over data is refused; over nothing it is fine.
    let e = err(&mut d, json!({"op": "set_channels", "count": 4}));
    assert!(e.contains("track 6") && e.contains("force"), "{e}");
    ok(&mut d, json!({"op": "set_channels", "count": 7}));
    assert_eq!(d.tracks(), 7);
    ok(
        &mut d,
        json!({"op": "set_channels", "count": 4, "force": true}),
    );
    assert_eq!(d.tracks(), 4);
    assert_eq!(d.model().patterns[0].tracks[0].entries.len(), 0);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.tracks(), 7);
    assert_eq!(cell(&d, 0, 0, 6)[0], 60);
    assert!(err(&mut d, json!({"op": "set_channels", "count": 0})).contains("1-32"));
    assert!(err(&mut d, json!({"op": "set_channels", "count": 33})).contains("1-32"));
    // Layout, not audio-neutral.
    let r = ok(&mut d, json!({"op": "set_channels", "count": 8}));
    assert_eq!(r["changed"]["layout"], true);
}

#[test]
fn set_channel_names_and_colours_a_track_in_every_pattern() {
    let mut d = doc();
    ok(&mut d, json!({"op": "new_pattern"}));
    let r = ok(
        &mut d,
        json!({"op": "set_channel", "channel": 2, "name": "Bass", "color": "#112233"}),
    );
    assert_eq!(r["changed"]["channels"], true);
    assert!(
        r["changed"].get("layout").is_none(),
        "names are not a layout change"
    );
    for p in &d.model().patterns {
        assert_eq!(p.tracks[2].name, "Bass");
        assert_eq!(p.tracks[2].color.as_deref(), Some("#112233"));
    }
    assert_eq!(d.track_info(1).unwrap()["tracks"][2]["name"], "Bass");
    ok(
        &mut d,
        json!({"op": "set_channel", "channel": 2, "color": ""}),
    );
    assert_eq!(d.model().patterns[1].tracks[2].color, None);
    assert_eq!(d.model().patterns[1].tracks[2].name, "Bass");
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(
        d.model().patterns[1].tracks[2].color.as_deref(),
        Some("#112233")
    );
    assert!(err(
        &mut d,
        json!({"op": "set_channel", "channel": 8, "name": "x"})
    )
    .contains("track 8"));
    // Audio-neutral: a playing song takes it live (with nothing to send).
    ok(
        &mut d,
        json!({"op": "set_channel", "channel": 0, "name": "Lead"}),
    );
    assert_eq!(d.live_edits(), Some(vec![]));
}

#[test]
fn pattern_names_and_the_header() {
    let mut d = doc();
    let r = ok(
        &mut d,
        json!({"op": "set_pattern_name", "pattern": 0, "name": "Intro"}),
    );
    assert_eq!(r["changed"]["names"], true);
    assert_eq!(d.model().patterns[0].name, "Intro");
    assert_eq!(d.live_edits(), Some(vec![]), "a name is nothing to hear");
    ok(&mut d, json!({"op": "set_title", "title": "Song"}));
    ok(&mut d, json!({"op": "set_author", "author": "Me"}));
    assert_eq!(d.info()["title"], "Song");
    assert_eq!(d.info()["author"], "Me");
    assert_eq!(d.live_edits(), Some(vec![]));
    let r = ok(&mut d, json!({"op": "set_title", "title": "Song"}));
    assert_eq!(r["changed"], json!({}), "the same title is no change");
    // Speed and tempo are rebuilds.
    let r = ok(&mut d, json!({"op": "set_speed", "speed": 4}));
    assert_eq!(r["changed"]["timing"], true);
    assert_eq!(d.live_edits(), None);
    ok(&mut d, json!({"op": "set_tempo", "tempo": 140}));
    assert_eq!(d.info()["tempo"], json!(140));
    assert!(
        d.info()["tempo"].is_i64() || d.info()["tempo"].is_u64(),
        "a whole tempo is an integer"
    );
    ok(&mut d, json!({"op": "set_tempo", "tempo": 120.5}));
    assert_eq!(d.info()["tempo"], json!(120.5));
    assert_eq!(d.info()["bpm"], d.info()["tempo"]);
    assert_eq!(d.info()["speed"], 4);
    for bad in [
        json!({"op": "set_speed", "speed": 0}),
        json!({"op": "set_speed", "speed": 32}),
        json!({"op": "set_tempo", "tempo": 31}),
        json!({"op": "set_tempo", "tempo": 256}),
    ] {
        err(&mut d, bad);
    }
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.info()["tempo"], json!(140));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.info()["speed"], 4);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.info()["speed"], 6);
}

#[test]
fn a_new_song_is_the_daws_and_respects_its_limits() {
    let d = doc();
    assert_eq!(d.tracks(), 8);
    assert_eq!(d.pattern_rows(0), Some(64));
    assert_eq!(d.model().slots.len(), 130);
    assert_eq!(d.model().patterns[0].tracks[0].id, "T01");
    assert_eq!(d.model().patterns[0].tracks[7].id, "T08");
    assert_eq!(d.info()["tempo"], 120);
    assert_eq!(d.info()["speed"], 6);
    let d = NativeDoc::new(&NewSong {
        title: "t".into(),
        author: "a".into(),
        tracks: 3,
        rows: 16,
        tempo: 90.0,
        speed: 4,
    })
    .unwrap();
    assert_eq!((d.tracks(), d.pattern_rows(0)), (3, Some(16)));
    assert_eq!(d.info()["title"], "t");
    assert_eq!(d.info()["tempo"], 90);
    for bad in [
        NewSong {
            tracks: 0,
            ..NewSong::default()
        },
        NewSong {
            tracks: 33,
            ..NewSong::default()
        },
        NewSong {
            rows: 0,
            ..NewSong::default()
        },
        NewSong {
            rows: 257,
            ..NewSong::default()
        },
        NewSong {
            tempo: 10.0,
            ..NewSong::default()
        },
        NewSong {
            speed: 32,
            ..NewSong::default()
        },
    ] {
        assert!(NativeDoc::new(&bad).is_err());
    }
    // It writes and reads back as the same song.
    let bytes = d.to_bytes().unwrap();
    let back = NativeDoc::from_bytes(&bytes).unwrap();
    assert_eq!(back.song(), d.song());
}
