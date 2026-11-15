//! Cells: set_cell, clear_range, insert/delete rows, transpose, copy and paste.

use super::*;

#[test]
fn set_cell_takes_named_fields_and_keeps_the_rest() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 2, "note": 60}),
    );
    assert_eq!(cell(&d, 0, 4, 2), [60, 0, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 2, "instrument": 3, "volume": 0x40}),
    );
    assert_eq!(cell(&d, 0, 4, 2), [60, 3, 0x40, 0, 0, 0, 0]);
    // Effects: a number or the letter; the second column too.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 2, "effect": "C", "param": 0x20, "effect2": 10, "param2": 3}),
    );
    assert_eq!(cell(&d, 0, 4, 2), [60, 3, 0x40, 12, 0x20, 10, 3]);
    assert_eq!(text(&d, 0, 4, 2).macro_.as_deref(), Some("C20"));
    assert_eq!(text(&d, 0, 4, 2).macro2.as_deref(), Some("A03"));
    // The note as text; key off; no note.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 2, "note": "C#5"}),
    );
    assert_eq!(cell(&d, 0, 4, 2)[0], 73);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 2, "note": "off"}),
    );
    assert_eq!(cell(&d, 0, 4, 2)[0], 255);
    assert_eq!(text(&d, 0, 4, 2).note.as_deref(), Some("###"));
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 2, "note": 0}),
    );
    assert_eq!(text(&d, 0, 4, 2).note, None);
    assert_eq!(cell(&d, 0, 4, 2), [0, 3, 0x40, 12, 0x20, 10, 3]);
}

#[test]
fn set_cell_with_a_cell_array_replaces_the_whole_cell() {
    let mut d = doc();
    set(&mut d, 0, 1, 0, [60, 1, 0x40, 12, 0x20, 10, 3]);
    // Seven numbers: everything is rewritten.
    set(&mut d, 0, 1, 0, [62, 2, 0, 0, 0, 0, 0]);
    assert_eq!(cell(&d, 0, 1, 0), [62, 2, 0, 0, 0, 0, 0]);
    assert_eq!(text(&d, 0, 1, 0).volume, None);
    // Five numbers: the second effect column is cleared.
    set(&mut d, 0, 1, 0, [62, 2, 0x10, 7, 0x44, 10, 3]);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "cell": [64, 4, 0, 5, 5]}),
    );
    assert_eq!(cell(&d, 0, 1, 0), [64, 4, 0, 5, 5, 0, 0]);
    // An all-zero cell removes the entry: nothing is left in the song.
    set(&mut d, 0, 1, 0, [0; 7]);
    assert!(d.model().patterns[0].tracks[0].entries.is_empty());
}

#[test]
fn an_effect_without_a_param_clears_the_old_param_per_column() {
    let mut d = doc();
    set(&mut d, 0, 0, 0, [60, 1, 0, 10, 0x40, 11, 0x50]);
    // Column 1 only: its parameter goes, column 2 stays.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "effect": 12}),
    );
    assert_eq!(cell(&d, 0, 0, 0), [60, 1, 0, 12, 0, 11, 0x50]);
    // A param alone changes the parameter and keeps the letter.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "param2": 0x77}),
    );
    assert_eq!(cell(&d, 0, 0, 0), [60, 1, 0, 12, 0, 11, 0x77]);
    // The letter 0 with no parameter is the empty column.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "effect": 0}),
    );
    assert_eq!(text(&d, 0, 0, 0).macro_, None);
}

#[test]
fn volume_256_is_the_text_00_and_zero_is_no_column() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 60, "volume": 256}),
    );
    assert_eq!(text(&d, 0, 0, 0).volume.as_deref(), Some("00"));
    assert_eq!(cell(&d, 0, 0, 0)[2], 256);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "volume": 255}),
    );
    assert_eq!(text(&d, 0, 0, 0).volume.as_deref(), Some("FF"));
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "volume": 0}),
    );
    assert_eq!(text(&d, 0, 0, 0).volume, None);
    assert!(err(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "volume": 257})
    )
    .contains("volume"));
}

#[test]
fn raw_text_is_kept_after_a_syntax_check() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 60, "text": {"macro": "M.5", "volume": "4."}}),
    );
    let t = text(&d, 0, 0, 0);
    assert_eq!(t.macro_.as_deref(), Some("M.5"));
    assert_eq!(t.volume.as_deref(), Some("4."));
    // The numbers are a view of it.
    assert_eq!(cell(&d, 0, 0, 0), [60, 0, 4, 22, 5, 0, 0]);
    // An empty text clears a column.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "text": {"macro": ""}}),
    );
    assert_eq!(text(&d, 0, 0, 0).macro_, None);
    // Text that does not fit its column is refused.
    for bad in [
        json!({"note": "Db4"}),
        json!({"instrument": "1x"}),
        json!({"volume": "123"}),
        json!({"macro": "M5"}),
        json!({"macro": "M5G"}),
        json!({"nope": "x"}),
    ] {
        let e = err(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "text": bad}),
        );
        assert!(!e.is_empty());
    }
}

#[test]
fn a_cell_that_does_not_fit_is_refused_and_changes_nothing() {
    let mut d = doc();
    for bad in [
        json!({"note": 132}),
        json!({"note": 254}),
        json!({"note": "Db4"}),
        json!({"note": "H-3"}),
        json!({"instrument": 131}),
        json!({"effect": 36}),
        json!({"effect": "ZZ"}),
        json!({"param": 256}),
        json!({"param2": 256}),
        json!({"cell": [60, 1, 0]}),
        json!({"cell": [60, 1, 0, 0, 0, 0, 0, 0]}),
    ] {
        let mut op = json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0});
        for (k, v) in bad.as_object().unwrap() {
            op[k] = v.clone();
        }
        err(&mut d, op);
    }
    assert!(err(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 64, "channel": 0, "note": 60})
    )
    .contains("row 64"));
    assert!(err(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 8, "note": 60})
    )
    .contains("track 8"));
    assert!(err(
        &mut d,
        json!({"op": "set_cell", "pattern": 3, "row": 0, "channel": 0, "note": 60})
    )
    .contains("pattern 3"));
}

#[test]
fn the_same_cell_again_is_not_a_change() {
    let mut d = doc();
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    let rev = d.revision();
    let r = ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "cell": [60, 1, 0, 0, 0, 0, 0]}),
    );
    assert_eq!(r["changed"], json!({}));
    assert_eq!(d.revision(), rev);
    assert_eq!(d.last_changes(), &Changes::default());
}

#[test]
fn editing_a_row_with_duplicate_entries_leaves_one_where_the_last_was() {
    let mut d = song_with(&[
        (2, "C-4", "01", "", "", ""),
        (5, "E-4", "01", "", "", ""),
        (2, "D-4", "02", "", "", ""),
    ]);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 2, "channel": 0, "volume": 0x20}),
    );
    let entries = &d.model().patterns[0].tracks[0].entries;
    assert_eq!(entries.len(), 2, "the first duplicate went");
    assert_eq!(entries[0].row_index(), Some(5));
    assert_eq!(entries[1].note.as_deref(), Some("D-4"));
    assert_eq!(entries[1].volume.as_deref(), Some("20"));
    // A clear takes every duplicate.
    let mut d = song_with(&[(2, "C-4", "01", "", "", ""), (2, "D-4", "02", "", "", "")]);
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 2, "row1": 2}),
    );
    assert!(d.model().patterns[0].tracks[0].entries.is_empty());
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(
        d.model().patterns[0].tracks[0].entries.len(),
        2,
        "undo brings both back"
    );
}

#[test]
fn new_entries_go_in_row_order_and_extras_survive_an_edit() {
    let mut song = NativeSong::empty();
    let mut p = (*song.patterns[0]).clone();
    for r in [1u32, 9] {
        let mut e = NativeEntry::new(r);
        e.note = Some("C-4".into());
        e.extras.insert("modCell".into(), json!({"keep": r}));
        e.extras.insert("effectCommand".into(), json!(12));
        e.extras.insert("effectParam".into(), json!(32));
        p.tracks[0].entries.push(e);
    }
    song.patterns[0] = Arc::new(p);
    let mut d = NativeDoc::from_song(song).unwrap();
    // Raw effect bytes beside no text: the cell plays C20 (SetVolume).
    let e = &d.model().patterns[0].tracks[0].entries[0];
    assert!(e.cell().columns[0].is_some());
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 5, "channel": 0, "note": 62}),
    );
    let rows: Vec<_> = d.model().patterns[0].tracks[0]
        .entries
        .iter()
        .map(|e| e.row_index().unwrap())
        .collect();
    assert_eq!(rows, [1, 5, 9]);
    // Editing the effect column drops the raw bytes that would beat the text.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "effect": "A", "param": 1}),
    );
    let e = &d.model().patterns[0].tracks[0].entries[0];
    assert!(e.extras.get("effectCommand").is_none() && e.extras.get("effectParam").is_none());
    assert_eq!(e.extras["modCell"], json!({"keep": 1}), "unknown keys stay");
    // Editing another column does not touch them.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 9, "channel": 0, "volume": 5}),
    );
    let e = &d.model().patterns[0].tracks[0].entries[2];
    assert_eq!(e.extras["effectCommand"], json!(12));
}

#[test]
fn an_entry_whose_effect_is_its_raw_bytes_is_not_empty() {
    // Converted by another tool: the effect is `effectCommand`/`effectParam`, the
    // text columns hold the note only. It still plays C20 (SetVolume) with the
    // note gone.
    let build = || {
        let mut song = NativeSong::empty();
        let mut p = (*song.patterns[0]).clone();
        let mut e = NativeEntry::new(2);
        e.note = Some("C-4".into());
        e.extras.insert("effectCommand".into(), json!(12));
        e.extras.insert("effectParam".into(), json!(32));
        p.tracks[0].entries.push(e);
        let mut late = NativeEntry::new(20);
        late.extras.insert("effectCommand".into(), json!(12));
        late.extras.insert("effectParam".into(), json!(16));
        p.tracks[1].entries.push(late);
        song.patterns[0] = Arc::new(p);
        NativeDoc::from_song(song).unwrap()
    };
    let mut d = build();
    let played = d.model().patterns[0].tracks[0].entries[0].cell();
    assert!(played.columns[0].is_some(), "the raw effect is read");
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 5, "channel0": 0, "channel1": 0, "columns": ["note"]}),
    );
    let entries = &d.model().patterns[0].tracks[0].entries;
    assert_eq!(entries.len(), 1, "the effect that played is not dropped");
    assert_eq!(entries[0].cell().columns, played.columns);
    assert_eq!(entries[0].cell().note, NativeNote::None);
    // Clearing the effect column clears the raw bytes with it, and then it is empty.
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 5, "channel0": 0, "channel1": 0, "columns": ["effect"]}),
    );
    assert!(d.model().patterns[0].tracks[0].entries.is_empty());
    // A row that would be cut off, and a track that would go, hold data.
    let mut d = build();
    let e = err(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16}),
    );
    assert!(e.contains("row 20"), "{e}");
    let e = err(&mut d, json!({"op": "set_channels", "count": 1}));
    assert!(e.contains("track 1"), "{e}");
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16, "force": true}),
    );
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.model().patterns[0].rows, 64);
    // Raw bytes that say nothing (command 0) are no content.
    let mut song = NativeSong::empty();
    let mut p = (*song.patterns[0]).clone();
    let mut e = NativeEntry::new(3);
    e.note = Some("D-4".into());
    e.extras.insert("effectCommand".into(), json!(0));
    e.extras.insert("effectParam".into(), json!(0));
    p.tracks[0].entries.push(e);
    song.patterns[0] = Arc::new(p);
    let mut d = NativeDoc::from_song(song).unwrap();
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 5, "channel0": 0, "channel1": 0, "columns": ["note"]}),
    );
    assert!(d.model().patterns[0].tracks[0].entries.is_empty());
}

#[test]
fn clear_range_clears_the_columns_named() {
    let mut d = doc();
    for r in 0..4 {
        for t in 0..3 {
            set(
                &mut d,
                0,
                r,
                t,
                [60 + r as u32, 1 + t as u32, 0x30, 10, 5, 11, 6],
            );
        }
    }
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 1, "row1": 2, "channel0": 0, "channel1": 1, "columns": ["note"]}),
    );
    assert_eq!(cell(&d, 0, 1, 0), [0, 1, 0x30, 10, 5, 11, 6]);
    assert_eq!(cell(&d, 0, 2, 1), [0, 2, 0x30, 10, 5, 11, 6]);
    assert_eq!(cell(&d, 0, 1, 2)[0], 61, "other tracks stay");
    assert_eq!(cell(&d, 0, 0, 0)[0], 60, "other rows stay");
    // `param` aliases the effect; `effect2` is its own column.
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 0, "channel0": 0, "channel1": 0, "columns": ["param", "volume"]}),
    );
    assert_eq!(cell(&d, 0, 0, 0), [60, 1, 0, 0, 0, 11, 6]);
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 0, "channel0": 0, "channel1": 0, "columns": ["effect2", "instrument"]}),
    );
    assert_eq!(cell(&d, 0, 0, 0), [60, 0, 0, 0, 0, 0, 0]);
    // Everything, without channels: all tracks.
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 3}),
    );
    assert!(d.model().patterns[0]
        .tracks
        .iter()
        .all(|t| t.entries.is_empty()));
    assert!(err(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "columns": ["bogus"]})
    )
    .contains("bogus"));
}

fn rows_song() -> NativeDoc {
    let mut d = doc();
    for (r, n) in [(2u32, 60u32), (5, 62), (8, 64), (12, 65)] {
        set(&mut d, 0, r as usize, 0, [n, 1, 0, 0, 0, 0, 0]);
        set(&mut d, 0, r as usize, 1, [n + 12, 2, 0, 0, 0, 0, 0]);
    }
    d
}

#[test]
fn insert_row_shifts_cells_and_stretches_ranges_on_the_tracks_asked() {
    let mut d = rows_song();
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 2, "row1": 8, "macro": 0, "start": 0.25, "end": 0.75}),
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 2, "row1": 8, "macro": 1, "start": 0.0, "end": 1.0}),
    );
    ok(
        &mut d,
        json!({"op": "insert_row", "pattern": 0, "row": 4, "count": 2, "channel": 0}),
    );
    assert_eq!(cell(&d, 0, 2, 0)[0], 60);
    assert_eq!(cell(&d, 0, 5, 0)[0], 0);
    assert_eq!(cell(&d, 0, 7, 0)[0], 62);
    assert_eq!(cell(&d, 0, 10, 0)[0], 64);
    assert_eq!(cell(&d, 0, 14, 0)[0], 65);
    assert_eq!(cell(&d, 0, 5, 1)[0], 74, "track 1 did not move");
    // The range spans the insertion: its end moved, its start did not.
    let r = d.interpolations(0, Some(0)).unwrap();
    assert_eq!(
        (
            r["interpolations"][0]["row0"].as_u64(),
            r["interpolations"][0]["row1"].as_u64()
        ),
        (Some(2), Some(10))
    );
    let other = d.interpolations(0, Some(1)).unwrap();
    assert_eq!(
        other["interpolations"][0]["row1"], 8,
        "other tracks' ranges stay"
    );
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(cell(&d, 0, 5, 0)[0], 62);
    assert_eq!(
        d.interpolations(0, Some(0)).unwrap()["interpolations"][0]["row1"],
        8
    );
    ok(&mut d, json!({"op": "redo"}));
    assert_eq!(cell(&d, 0, 7, 0)[0], 62);
    assert_eq!(
        d.interpolations(0, Some(0)).unwrap()["interpolations"][0]["row1"],
        10
    );
}

#[test]
fn delete_row_drops_the_cells_in_the_deleted_rows_and_collapses_ranges() {
    let mut d = rows_song();
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 5, "row1": 8, "macro": 0, "start": 0.0, "end": 1.0}),
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 0, "row1": 12, "macro": 1, "start": 0.0, "end": 1.0}),
    );
    // Delete rows 5-8: the cells on 5 and 8 go, the 12 moves to 8; the first
    // range is empty and goes, the second shrinks.
    ok(
        &mut d,
        json!({"op": "delete_row", "pattern": 0, "row": 5, "count": 4}),
    );
    assert_eq!(cell(&d, 0, 5, 0)[0], 0);
    assert_eq!(cell(&d, 0, 8, 0)[0], 65);
    assert_eq!(cell(&d, 0, 12, 0)[0], 0);
    let r = d.interpolations(0, Some(0)).unwrap();
    assert_eq!(r["interpolations"].as_array().unwrap().len(), 1);
    assert_eq!(r["interpolations"][0]["macro"], 1);
    assert_eq!(r["interpolations"][0]["row1"], 8);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(cell(&d, 0, 5, 0)[0], 62);
    assert_eq!(
        d.interpolations(0, Some(0)).unwrap()["interpolations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // A shorter delete pulls the rows below up.
    let mut d = rows_song();
    ok(
        &mut d,
        json!({"op": "delete_row", "pattern": 0, "row": 3, "count": 1}),
    );
    assert_eq!(cell(&d, 0, 4, 0)[0], 62, "row 5 moved up one");
    assert_eq!(cell(&d, 0, 2, 0)[0], 60);
}

#[test]
fn insert_row_loses_the_cells_pushed_past_the_end_and_undo_brings_them_back() {
    let mut d = rows_song();
    let before = d.song();
    ok(
        &mut d,
        json!({"op": "insert_row", "pattern": 0, "row": 0, "count": 60}),
    );
    assert_eq!(cell(&d, 0, 62, 0)[0], 60);
    assert_eq!(cell(&d, 0, 63, 0)[0], 0, "row 5 would be row 65");
    assert_eq!(d.model().patterns[0].tracks[0].entries.len(), 1);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), before);
    assert!(err(
        &mut d,
        json!({"op": "insert_row", "pattern": 0, "row": 0, "count": 0})
    )
    .contains("count"));
}

#[test]
fn transpose_refuses_clamps_filters_and_leaves_high_notes_alone() {
    // A flat is no note to the DAW: a file can hold one, an edit cannot write one.
    let mut d = song_with(&[(5, "Db4", "01", "", "", "")]);
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 1, 0, [125, 2, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 2, 0, [255, 0, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 3, 0, [256, 1, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 4, 0, [129, 1, 0, 0, 0, 0, 0]);
    let r = ok(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "row0": 0, "row1": 5, "channel0": 0, "channel1": 0, "semitones": 2, "clamp": true}),
    );
    // 60 -> 62, 125 -> 127 (held), 256 (MIDI 0) -> 2; off, 129 and Db4 stay.
    assert_eq!(r["count"], 3);
    assert_eq!(cell(&d, 0, 0, 0)[0], 62);
    assert_eq!(cell(&d, 0, 1, 0)[0], 127);
    assert_eq!(cell(&d, 0, 2, 0)[0], 255);
    assert_eq!(cell(&d, 0, 3, 0)[0], 2);
    assert_eq!(cell(&d, 0, 4, 0)[0], 129);
    assert_eq!(text(&d, 0, 5, 0).note.as_deref(), Some("Db4"));
    // Without clamp, leaving 0-127 refuses the whole edit.
    let e = err(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "row0": 0, "row1": 4, "channel0": 0, "channel1": 0, "semitones": 3}),
    );
    assert!(e.contains("leaves the range"), "{e}");
    // Only the instrument asked for.
    ok(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "row0": 0, "row1": 0, "channel0": 0, "channel1": 0, "semitones": -12, "instrument": 2}),
    );
    assert_eq!(cell(&d, 0, 0, 0)[0], 62, "instrument 1 did not move");
    ok(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "row0": 0, "row1": 0, "channel0": 0, "channel1": 0, "semitones": -12, "instrument": 1}),
    );
    assert_eq!(cell(&d, 0, 0, 0)[0], 50);
    // Down to MIDI 0 is the note 256.
    set(&mut d, 0, 6, 0, [12, 0, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "row0": 6, "row1": 6, "channel0": 0, "channel1": 0, "semitones": -12}),
    );
    assert_eq!(cell(&d, 0, 6, 0)[0], 256);
    assert_eq!(text(&d, 0, 6, 0).note.as_deref(), Some("C--1"));
}

#[test]
fn copy_range_and_paste_overwrite_and_mix_with_the_raw_text_carried() {
    let mut d = doc();
    set(&mut d, 0, 0, 0, [60, 1, 0x40, 10, 0x20, 0, 0]);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "note": 62, "text": {"macro": "M.5", "volume": "4."}}),
    );
    let clip = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "row0": 0, "row1": 2, "channel0": 0, "channel1": 1}),
    );
    assert_eq!(clip["format"], "cmod");
    assert_eq!(
        (clip["rows"].as_u64(), clip["channels"].as_u64()),
        (Some(3), Some(2))
    );
    // The cell with `M.5` carries its raw text as an 8th element.
    let c = &clip["cells"][1][0];
    assert_eq!(c.as_array().unwrap().len(), 8);
    assert_eq!(c[7]["macro"], "M.5");
    assert_eq!(c[7]["volume"], "4.");
    // A canonical cell carries only numbers.
    assert_eq!(clip["cells"][0][0].as_array().unwrap().len(), 7);
    // Paste at row 10: the text comes back as it was.
    let r = ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 10, "channel": 3, "cells": clip.clone()}),
    );
    assert_eq!(r["rows"], 3);
    assert_eq!(r["clipped"], false);
    assert_eq!(text(&d, 0, 11, 3).macro_.as_deref(), Some("M.5"));
    assert_eq!(text(&d, 0, 11, 3).volume.as_deref(), Some("4."));
    assert_eq!(cell(&d, 0, 10, 3), [60, 1, 0x40, 10, 0x20, 0, 0]);
    // Mix fills only empty columns.
    set(&mut d, 0, 20, 0, [70, 0, 0, 0, 0, 12, 7]);
    let one = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "row0": 0, "row1": 0, "channel0": 0, "channel1": 0}),
    );
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 20, "channel": 0, "cells": one.clone(), "mode": "mix"}),
    );
    assert_eq!(cell(&d, 0, 20, 0), [70, 1, 0x40, 10, 0x20, 12, 7]);
    // Overwrite replaces everything.
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 20, "channel": 0, "cells": one}),
    );
    assert_eq!(cell(&d, 0, 20, 0), [60, 1, 0x40, 10, 0x20, 0, 0]);
}

#[test]
fn paste_clips_at_the_pattern_and_refuses_bad_cells() {
    let mut d = doc();
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    let clip = Clip::from_json(&ok(&mut d, json!({"op": "copy_range", "pattern": 0, "row0": 0, "row1": 3, "channel0": 0, "channel1": 1}))).unwrap();
    let (p, _) = d.paste(0, 62, 7, &clip, PasteMode::Overwrite).unwrap();
    assert_eq!((p.rows, p.channels, p.clipped), (2, 1, true));
    let e = err(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 0, "channel": 0, "cells": [[[60, 1, 0, 0, 0, 0, 0], [60, 200, 0, 0, 0, 0, 0]]]}),
    );
    assert!(e.contains("instrument"), "{e}");
    assert!(err(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 0, "channel": 0, "cells": []})
    )
    .contains("empty"));
    assert!(err(&mut d, json!({"op": "paste", "pattern": 0, "row": 0, "channel": 0, "cells": [[[0,0,0,0,0,0,0]]], "mode": "x"})).contains("paste mode"));
    let region = Region {
        pattern: 0,
        row0: 0,
        row1: 0,
        channel0: 0,
        channel1: 0,
    };
    let c = d.copy_range(region).unwrap();
    assert_eq!(
        Clip::from_json(&c.to_json()).unwrap(),
        c,
        "a clip survives its JSON"
    );
    let _ = ClearMask::ALL;
}

#[test]
fn the_edges_of_a_shift_move_with_the_rows_they_name() {
    // A range ending on the row an insert is made at stretches over the new rows; one starting there moves.
    let mut d = doc();
    set(&mut d, 0, 4, 0, [60, 1, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 9, 0, [62, 1, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 2, "row1": 4, "macro": 0, "start": 0.0, "end": 1.0}),
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 4, "row1": 8, "macro": 1, "start": 0.0, "end": 1.0}),
    );
    ok(
        &mut d,
        json!({"op": "insert_row", "pattern": 0, "row": 4, "count": 2}),
    );
    assert_eq!(cell(&d, 0, 6, 0)[0], 60, "the cell on the row moved");
    let r = d.interpolations(0, Some(0)).unwrap();
    assert_eq!(
        (
            r["interpolations"][0]["row0"].as_u64(),
            r["interpolations"][0]["row1"].as_u64()
        ),
        (Some(2), Some(6))
    );
    assert_eq!(
        (
            r["interpolations"][1]["row0"].as_u64(),
            r["interpolations"][1]["row1"].as_u64()
        ),
        (Some(6), Some(10))
    );
    // A delete takes exactly the rows named: the cell on the row after them survives and moves up.
    let mut d = doc();
    for (r, n) in [(5, 60), (6, 61), (8, 62), (9, 63), (10, 64)] {
        set(&mut d, 0, r, 0, [n, 1, 0, 0, 0, 0, 0]);
    }
    ok(
        &mut d,
        json!({"op": "delete_row", "pattern": 0, "row": 5, "count": 4}),
    );
    assert_eq!(
        cell(&d, 0, 5, 0)[0],
        63,
        "row 9 is the first row after rows 5-8"
    );
    assert_eq!(cell(&d, 0, 6, 0)[0], 64);
    assert_eq!(d.model().patterns[0].tracks[0].entries.len(), 2);
}

#[test]
fn a_hand_built_clip_that_is_short_is_refused_not_a_panic() {
    use cubed_tracker::native::edit::ClipCell;
    let mut d = doc();
    let cell = ClipCell {
        numbers: [60, 1, 0, 0, 0, 0, 0],
        text: None,
    };
    let short = Clip {
        rows: 2,
        channels: 2,
        cells: vec![cell.clone()],
    };
    let before = d.song();
    let e = d
        .paste(0, 0, 0, &short, PasteMode::Overwrite)
        .expect_err("a clip of 2x2 cells with one cell");
    assert!(e.contains("clip"), "{e}");
    assert_eq!(d.song(), before);
    assert_eq!(d.revision(), 0);
    // Reading such a clip as JSON does not panic either: the missing cells are empty.
    let v = short.to_json();
    assert_eq!(v["cells"][1][1], json!([0, 0, 0, 0, 0, 0, 0]));
    // A clip with too many cells is refused the same way; a whole one pastes.
    let long = Clip {
        rows: 1,
        channels: 1,
        cells: vec![cell.clone(), cell.clone()],
    };
    assert!(d.paste(0, 0, 0, &long, PasteMode::Overwrite).is_err());
    let whole = Clip {
        rows: 1,
        channels: 2,
        cells: vec![cell.clone(), cell],
    };
    d.paste(0, 0, 0, &whole, PasteMode::Overwrite).unwrap();
    assert_eq!(d.cell_numbers(0, 0, 1).unwrap()[0], 60);
}

// ---------------------------------------------------------------------------
// No-ops are no changes (the third review): writing nothing to a track a short
// pattern lacks does not pad it, and an edit that changes nothing says so.

/// Pattern 0 has 3 tracks, pattern 1 has 5: the song has 5 and pattern 0 is short.
fn short_song() -> NativeDoc {
    let mut song = NativeSong::empty();
    song.patterns[0] = Arc::new(NativePattern::new("first", "First", 16, 3));
    song.patterns
        .push(Arc::new(NativePattern::new("second", "Second", 16, 5)));
    NativeDoc::from_song(song).unwrap()
}

/// What an edit that changes nothing leaves: the revision, the log, the
/// song, and what the last change says.
fn assert_no_change(d: &mut NativeDoc, op: Value) {
    let (rev, steps, song) = (d.revision(), d.info()["undo_steps"].clone(), d.song());
    let r = ok(d, op.clone());
    assert_eq!(d.revision(), rev, "{op}: no revision");
    assert_eq!(d.info()["undo_steps"], steps, "{op}: no step");
    assert_eq!(d.song(), song, "{op}: the song is as it was");
    assert!(d.last_changes().is_empty(), "{op}: {:?}", d.last_changes());
    assert_eq!(d.live_edits(), Some(Vec::new()), "{op}");
    assert!(
        r["changed"].as_object().is_none_or(|c| c.is_empty()),
        "{op}: {r}"
    );
}

#[test]
fn an_empty_cell_written_to_a_track_a_short_pattern_lacks_changes_nothing() {
    let mut d = short_song();
    assert_eq!(d.tracks(), 5);
    assert_eq!(d.model().patterns[0].tracks.len(), 3);
    // Clearing a cell of a track the pattern does not have: nothing to clear.
    assert_no_change(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 4, "cell": [0, 0, 0, 0, 0, 0, 0]}),
    );
    assert_no_change(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 4, "note": 0}),
    );
    assert_no_change(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 3, "text": {"note": ""}}),
    );
    assert_eq!(d.model().patterns[0].tracks.len(), 3, "not padded");
    // A paste of empty cells and a mix of nothing leave it alone too.
    let empty = Clip {
        rows: 2,
        channels: 2,
        cells: vec![
            ClipCell {
                numbers: [0; 7],
                text: None,
            };
            4
        ],
    };
    for mode in ["overwrite", "mix"] {
        assert_no_change(
            &mut d,
            json!({"op": "paste", "pattern": 0, "row": 0, "channel": 3, "cells": empty.to_json(), "mode": mode}),
        );
    }
    assert_eq!(d.model().patterns[0].tracks.len(), 3, "not padded");
    assert!(!d.can_undo());
    // A write that has something to say still pads it, and undo takes it back.
    set(&mut d, 0, 1, 4, [60, 1, 0, 0, 0, 0, 0]);
    assert_eq!(d.model().patterns[0].tracks.len(), 5);
    assert!(d.last_changes().layout);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.model().patterns[0].tracks.len(), 3);
}

#[test]
fn every_edit_that_changes_nothing_says_so() {
    let mut d = doc();
    set(&mut d, 0, 1, 0, [60, 1, 0, 0, 0, 0, 0]);
    d.clear_history();
    // The edit before reported a cell: a no-op after it must not leave it as the last change.
    assert_eq!(d.last_changes().cells.len(), 1);
    assert_eq!(d.live_edits().map(|v| v.len()), Some(1));
    for op in [
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 64}),
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 64, "force": true}),
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "note": 60}),
        json!({"op": "set_title", "title": "Untitled song"}),
        json!({"op": "set_tempo", "tempo": 120}),
        json!({"op": "set_channels", "count": 8}),
    ] {
        // Put a real change in front of it each time.
        set(&mut d, 0, 2, 0, [62, 1, 0, 0, 0, 0, 0]);
        assert_eq!(d.last_changes().cells.len(), 1);
        d.clear_history();
        assert_no_change(&mut d, op);
        assert!(!d.can_undo());
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": 2, "channel": 0, "cell": [0, 0, 0, 0, 0, 0, 0]}),
        );
    }
    // The same inside a batch: only the outermost edit says what the last change was.
    set(&mut d, 0, 2, 0, [62, 1, 0, 0, 0, 0, 0]);
    let last = d.last_changes().clone();
    ok(
        &mut d,
        json!({"op": "batch", "ops": [{"op": "set_pattern_rows", "pattern": 0, "rows": 64}]}),
    );
    assert!(d.last_changes().is_empty(), "{last:?}");
}
