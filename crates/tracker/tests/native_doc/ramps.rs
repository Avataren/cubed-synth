//! The DAW's interpolation gesture (`toggleInterpolationRangeAt`,
//! TrackerPage.vue:2241) and the ranges' own operations.

use super::*;

const NO_RAMP: &str =
    "a ramp needs a macro cell above and below on this track, with the same letter";

/// Macro cells on track 0: M40 at row 2, M80 at row 6, N20 at row 10.
fn ramp_song() -> NativeDoc {
    let mut d = doc();
    for (row, text) in [(2, "M40"), (6, "M80"), (10, "N20")] {
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": row, "channel": 0, "note": 60, "instrument": 1, "text": {"macro": text}}),
        );
    }
    d
}

fn ranges(d: &NativeDoc) -> Vec<Value> {
    d.interpolations(0, Some(0)).unwrap()["interpolations"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn a_blank_row_between_two_macro_cells_of_one_letter_makes_a_linear_range() {
    let mut d = ramp_song();
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 4}),
    );
    assert_eq!(r["action"], "created");
    assert_eq!(
        (r["row0"].as_u64(), r["row1"].as_u64(), r["macro"].as_u64()),
        (Some(2), Some(6), Some(0))
    );
    assert_eq!(r["curve"], "linear");
    assert_eq!(r["index"], 0);
    assert_eq!(
        r["changed"]["interpolations"],
        json!([{"pattern": 0, "channel": 0}])
    );
    let list = ranges(&d);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["start"].as_f64().unwrap(), 0x40 as f64 / 255.0);
    assert_eq!(list[0]["end"].as_f64().unwrap(), 0x80 as f64 / 255.0);
    assert_eq!(list[0]["curve"], "linear");
    // The model holds what the DAW would: startRow/endRow/macroIndex/values/interpolation.
    let model = &d.model().patterns[0].tracks[0]
        .interpolations
        .as_ref()
        .unwrap()[0];
    assert_eq!(
        (
            model.start_row_index(),
            model.end_row_index(),
            model.macro_slot()
        ),
        (Some(2), Some(6), Some(0))
    );
    assert_eq!(model.interpolation, Some(InterpKind::Linear));
    assert!(d.live_edits().is_none(), "ranges are a rebuild");
    // Toggling inside the range: linear -> exponential (the same index) -> removed.
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 3}),
    );
    assert_eq!(
        (
            r["action"].as_str(),
            r["curve"].as_str(),
            r["index"].as_u64()
        ),
        (Some("curve"), Some("exponential"), Some(0))
    );
    assert_eq!(ranges(&d)[0]["curve"], "exponential");
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 6}),
    );
    assert_eq!(
        r["action"], "removed",
        "the end row is inside the range, and so is the start"
    );
    assert_eq!((r["row0"].as_u64(), r["row1"].as_u64()), (Some(2), Some(6)));
    assert!(ranges(&d).is_empty());
    assert_eq!(
        d.model().patterns[0].tracks[0].interpolations,
        Some(vec![]),
        "the list stays, empty"
    );
    // Every step undoes.
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(ranges(&d)[0]["curve"], "exponential");
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(ranges(&d)[0]["curve"], "linear");
    ok(&mut d, json!({"op": "undo"}));
    assert!(ranges(&d).is_empty());
    assert_eq!(
        d.model().patterns[0].tracks[0].interpolations,
        Some(vec![]),
        "an untouched track is not given a list... it had one: the editor made it"
    );
}

#[test]
fn the_gesture_is_refused_without_a_macro_cell_on_each_side_of_one_letter() {
    let mut d = ramp_song();
    // Row 8 has M80 above and N20 below: different macros.
    assert_eq!(
        err(
            &mut d,
            json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 8})
        ),
        NO_RAMP
    );
    // Row 1: nothing above. Row 12: nothing below.
    assert_eq!(
        err(
            &mut d,
            json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 1})
        ),
        NO_RAMP
    );
    assert_eq!(
        err(
            &mut d,
            json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 12})
        ),
        NO_RAMP
    );
    // The row's own macro text is not blank: refused whatever its neighbours.
    assert_eq!(
        err(
            &mut d,
            json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 6})
        ),
        NO_RAMP
    );
    // Another track has no cells at all.
    assert_eq!(
        err(
            &mut d,
            json!({"op": "toggle_interpolation", "pattern": 0, "channel": 3, "row": 4})
        ),
        NO_RAMP
    );
    // Cells without a macro in the column do not count (a plain effect is no macro).
    let mut d = doc();
    for (row, text) in [(2, "M40"), (3, "A10"), (6, "M80")] {
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": row, "channel": 0, "note": 60, "text": {"macro": text}}),
        );
    }
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 4}),
    );
    assert_eq!(
        (r["row0"].as_u64(), r["row1"].as_u64()),
        (Some(2), Some(6)),
        "A10 is skipped"
    );
    // The row and the track must exist.
    assert!(err(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 64})
    )
    .contains("row 64"));
    assert!(err(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 8, "row": 4})
    )
    .contains("track 8"));
}

#[test]
fn a_new_range_drops_the_ranges_it_overlaps_and_keeps_the_touching_ones() {
    let mut d = doc();
    for (row, text) in [(2, "M40"), (6, "M80")] {
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": row, "channel": 0, "note": 60, "text": {"macro": text}}),
        );
    }
    for (a, b, mac) in [(0, 3, 1), (0, 2, 2), (6, 9, 3), (4, 5, 0), (20, 30, 1)] {
        ok(
            &mut d,
            json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": a, "row1": b, "macro": mac, "start": 0.0, "end": 1.0}),
        );
    }
    // (0,3) overlaps 2..6 (it ends after the new start): dropped. (0,2) ends at the new start: kept.
    // (6,9) starts at the new end: kept. (4,5) is inside: dropped. (20,30) is clear: kept.
    // Row 4 is inside (4,5): the toggle there is the existing-range branch, so go through row 3's range first.
    let r = ok(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 0, "row0": 2, "row1": 6}),
    );
    assert_eq!(r["action"], "created");
    let kept: Vec<(u64, u64)> = ranges(&d)
        .iter()
        .map(|r| (r["row0"].as_u64().unwrap(), r["row1"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        kept,
        [(0, 2), (6, 9), (20, 30), (2, 6)],
        "the new one goes last"
    );
    assert_eq!(r["index"], 3);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(ranges(&d).len(), 5);
}

#[test]
fn a_range_without_an_interpolation_key_is_removed_not_curved() {
    // The DAW tests `interpolation === 'linear'`: absent is not linear, so it goes.
    let mut song = NativeSong::empty();
    let mut p = (*song.patterns[0]).clone();
    let mut r = Interpolation::new(2, 8, 0, 0.0, 1.0, InterpKind::Linear);
    r.interpolation = None;
    p.tracks[0].interpolations = Some(vec![r]);
    song.patterns[0] = Arc::new(p);
    let mut d = NativeDoc::from_song(song).unwrap();
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 5}),
    );
    assert_eq!(r["action"], "removed");
    assert_eq!(r["curve"], "linear", "an absent curve reads as linear");
    assert!(ranges(&d).is_empty());
}

#[test]
fn removing_takes_every_range_that_holds_the_row() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 0, "row1": 5, "macro": 0, "start": 0.0, "end": 1.0, "curve": "exponential"}),
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 3, "row1": 8, "macro": 1, "start": 0.0, "end": 1.0}),
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 9, "row1": 12, "macro": 2, "start": 0.0, "end": 1.0}),
    );
    // The first range holding row 4 is exponential: removal, and the second goes too.
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 4}),
    );
    assert_eq!(r["action"], "removed");
    assert_eq!(
        (r["row0"].as_u64(), r["row1"].as_u64(), r["curve"].as_str()),
        (Some(0), Some(5), Some("exponential"))
    );
    let left = ranges(&d);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["macro"], 2);
}

#[test]
fn interpolate_needs_macro_cells_of_one_letter_at_both_rows() {
    let mut d = ramp_song();
    let r = ok(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 0, "row0": 6, "row1": 2}),
    );
    assert_eq!(
        (
            r["action"].as_str(),
            r["row0"].as_u64(),
            r["row1"].as_u64(),
            r["macro"].as_u64()
        ),
        (Some("created"), Some(2), Some(6), Some(0))
    );
    assert_eq!(r["curve"], "linear");
    assert_eq!(r["index"], 0);
    let e = err(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 0, "row0": 6, "row1": 10}),
    );
    assert!(e.contains("different macros"), "{e}");
    let e = err(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 0, "row0": 2, "row1": 3}),
    );
    assert!(e.contains("need effect cells"), "{e}");
    assert!(err(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 0, "row0": 2, "row1": 2})
    )
    .contains("between two rows"));
    assert!(err(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 0, "row0": 2, "row1": 64})
    )
    .contains("between two rows"));
    // A cell of the same macro in between: ramp between neighbours.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 0, "note": 60, "text": {"macro": "M60"}}),
    );
    let e = err(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 0, "row0": 2, "row1": 6}),
    );
    assert!(e.contains("row 4"), "{e}");
    // A cell of another macro in between is fine: two macros ramp on one track.
    let mut d = ramp_song();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 0, "note": 60, "text": {"macro": "N10"}}),
    );
    ok(
        &mut d,
        json!({"op": "interpolate", "pattern": 0, "channel": 0, "row0": 2, "row1": 6}),
    );
}

#[test]
fn add_remove_and_clear_work_on_a_tracks_list() {
    let mut d = doc();
    assert_eq!(
        d.model().patterns[0].tracks[0].interpolations,
        Some(vec![]),
        "a new track has the empty list the DAW writes"
    );
    let r = ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 4, "row1": 20, "macro": 3, "start": 0.25, "end": 0.5, "curve": "exponential"}),
    );
    assert_eq!(r["index"], 0);
    let r = ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 30, "row1": 31, "macro": 0, "start": 1.0, "end": 0.0}),
    );
    assert_eq!(r["index"], 1);
    let all = d.interpolations(0, None).unwrap();
    assert_eq!(all["interpolations"].as_array().unwrap().len(), 2);
    assert_eq!(
        all["interpolations"][0],
        json!({"pattern": 0, "channel": 1, "index": 0, "row0": 4, "row1": 20, "macro": 3, "start": 0.25, "end": 0.5, "curve": "exponential"})
    );
    ok(
        &mut d,
        json!({"op": "remove_interpolation", "pattern": 0, "channel": 1, "index": 0}),
    );
    assert_eq!(
        d.interpolations(0, Some(1)).unwrap()["interpolations"][0]["row0"],
        30
    );
    ok(
        &mut d,
        json!({"op": "clear_interpolations", "pattern": 0, "channel": 1}),
    );
    assert!(d.interpolations(0, Some(1)).unwrap()["interpolations"]
        .as_array()
        .unwrap()
        .is_empty());
    let r = ok(
        &mut d,
        json!({"op": "clear_interpolations", "pattern": 0, "channel": 1}),
    );
    assert_eq!(r["changed"], json!({}), "clearing nothing changes nothing");
    for bad in [
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 5, "row1": 5, "macro": 0, "start": 0, "end": 1}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 9, "row1": 5, "macro": 0, "start": 0, "end": 1}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 5, "row1": 64, "macro": 0, "start": 0, "end": 1}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 1, "row1": 5, "macro": 4, "start": 0, "end": 1}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 1, "row1": 5, "macro": 0, "start": -0.1, "end": 1}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 1, "row1": 5, "macro": 0, "start": 0, "end": 1.5}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 1, "row1": 5, "macro": 0, "start": 0, "end": 1, "curve": "wobbly"}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 1, "row1": 5, "macro": 0, "end": 1}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 9, "row0": 1, "row1": 5, "macro": 0, "start": 0, "end": 1}),
        json!({"op": "remove_interpolation", "pattern": 0, "channel": 1, "index": 3}),
    ] {
        err(&mut d, bad);
    }
    // A track that had no list keeps having none until an edit makes one.
    let mut song = NativeSong::empty();
    let mut p = (*song.patterns[0]).clone();
    p.tracks[0].interpolations = None;
    song.patterns[0] = Arc::new(p);
    let mut d = NativeDoc::from_song(song).unwrap();
    ok(
        &mut d,
        json!({"op": "clear_interpolations", "pattern": 0, "channel": 0}),
    );
    assert_eq!(d.model().patterns[0].tracks[0].interpolations, None);
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 1, "row1": 5, "macro": 0, "start": 0, "end": 1}),
    );
    assert_eq!(
        d.model().patterns[0].tracks[0]
            .interpolations
            .as_ref()
            .unwrap()
            .len(),
        1
    );
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(
        d.model().patterns[0].tracks[0].interpolations,
        None,
        "undo gives the missing list back"
    );
}

#[test]
fn ranges_with_rows_the_file_spells_oddly_follow_javascripts_comparisons() {
    // A range whose startRow is the string "3" holds row 4 in JavaScript ("3" <= 4); one with no
    // startRow holds nothing (NaN); one with a null startRow starts at 0.
    let mut song = NativeSong::empty();
    let mut p = (*song.patterns[0]).clone();
    let mut a = Interpolation::new(0, 8, 0, 0.0, 1.0, InterpKind::Linear);
    a.start_row = None;
    a.extras.insert("startRow".into(), json!("3"));
    let mut b = Interpolation::new(0, 8, 1, 0.0, 1.0, InterpKind::Linear);
    b.start_row = None;
    let mut c = Interpolation::new(0, 8, 2, 0.0, 1.0, InterpKind::Linear);
    c.start_row = None;
    c.extras.insert("startRow".into(), Value::Null);
    p.tracks[0].interpolations = Some(vec![b.clone(), a.clone()]);
    p.tracks[1].interpolations = Some(vec![b, c]);
    song.patterns[0] = Arc::new(p);
    let mut d = NativeDoc::from_song(song).unwrap();
    // Track 0: b holds nothing, a holds 4: it is linear -> exponential.
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 4}),
    );
    assert_eq!(
        (r["action"].as_str(), r["index"].as_u64()),
        (Some("curve"), Some(1))
    );
    // Track 1: c's null starts at 0.
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 1, "row": 0}),
    );
    assert_eq!(
        (r["action"].as_str(), r["index"].as_u64()),
        (Some("curve"), Some(1))
    );
}
