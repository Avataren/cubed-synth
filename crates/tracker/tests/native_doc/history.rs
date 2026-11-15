//! Undo and redo: groups, batches, bounds.

use super::*;

#[test]
fn undo_and_redo_walk_the_log_and_a_new_edit_ends_the_redo_line() {
    let mut d = doc();
    assert!(!d.can_undo() && !d.can_redo());
    assert!(d.undo().is_none() && d.redo().is_none());
    assert!(err(&mut d, json!({"op": "undo"})).contains("nothing to undo"));
    assert!(err(&mut d, json!({"op": "redo"})).contains("nothing to redo"));
    let start = d.song();
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    let one = d.song();
    set(&mut d, 0, 1, 0, [62, 1, 0, 0, 0, 0, 0]);
    let two = d.song();
    assert_eq!(d.info()["undo_steps"], 2);
    let c = d.undo().unwrap();
    assert_eq!(c.cells, vec![(0, 1, 0)], "undo says what moved");
    assert_eq!(d.song(), one);
    assert!(d.can_redo());
    d.undo().unwrap();
    assert_eq!(d.song(), start);
    d.redo().unwrap();
    d.redo().unwrap();
    assert_eq!(d.song(), two);
    // A new edit after an undo drops what could have been redone.
    d.undo().unwrap();
    set(&mut d, 0, 5, 0, [64, 1, 0, 0, 0, 0, 0]);
    assert!(!d.can_redo());
    assert_eq!(d.info()["redo_steps"], 0);
    // Undo and redo are changes too: the revision moves.
    let r = d.revision();
    d.undo().unwrap();
    assert_eq!(d.revision(), r + 1);
    d.redo().unwrap();
    assert_eq!(d.revision(), r + 2);
}

#[test]
fn begin_group_and_end_group_make_one_step_and_nest() {
    let mut d = doc();
    d.begin_group();
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    d.begin_group();
    set(&mut d, 0, 1, 0, [62, 1, 0, 0, 0, 0, 0]);
    d.end_group();
    assert!(!d.can_undo(), "no step until the outermost group closes");
    set(&mut d, 0, 2, 0, [64, 1, 0, 0, 0, 0, 0]);
    d.end_group();
    assert_eq!(d.info()["undo_steps"], 1);
    d.undo().unwrap();
    assert!(d.model().patterns[0].tracks[0].entries.is_empty());
    d.redo().unwrap();
    assert_eq!(d.model().patterns[0].tracks[0].entries.len(), 3);
    // An unmatched end_group does nothing.
    d.end_group();
    assert_eq!(d.info()["undo_steps"], 1);
}

#[test]
fn a_batch_is_all_or_none_and_one_step() {
    let mut d = doc();
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    let before = d.song();
    let e = err(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "note": 62},
            {"op": "set_title", "title": "New"},
            {"op": "new_pattern"},
            {"op": "set_cell", "pattern": 0, "row": 99, "channel": 0, "note": 62},
        ]}),
    );
    assert!(e.contains("operation 3 (set_cell) failed"), "{e}");
    assert_eq!(d.song(), before);
    let steps = d.info()["undo_steps"].as_u64().unwrap();
    let r = ok(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "note": 62},
            {"op": "set_title", "title": "New"},
            {"op": "new_pattern", "name": "X"},
        ]}),
    );
    assert_eq!(r["results"].as_array().unwrap().len(), 3);
    assert_eq!(r["results"][2]["pattern"], 1);
    assert_eq!(d.info()["undo_steps"].as_u64().unwrap(), steps + 1);
    // The batch reports everything it touched, merged.
    assert_eq!(r["changed"]["header"], true);
    assert_eq!(r["changed"]["layout"], true);
    assert_eq!(r["changed"]["patterns"][0]["pattern"], 0);
    assert!(err(&mut d, json!({"op": "batch"})).contains("'ops'"));
    d.undo().unwrap();
    assert_eq!(d.song(), before);
    // A batch inside a group joins the group's step.
    d.begin_group();
    ok(
        &mut d,
        json!({"op": "batch", "ops": [{"op": "set_title", "title": "a"}]}),
    );
    ok(&mut d, json!({"op": "set_title", "title": "b"}));
    d.end_group();
    d.undo().unwrap();
    assert_eq!(d.song(), before);
}

#[test]
fn the_log_is_bounded_in_steps_and_the_newest_step_stays() {
    let mut d = doc();
    d.set_history_limits(3, usize::MAX);
    for r in 0..6 {
        set(&mut d, 0, r, 0, [60 + r as u32, 1, 0, 0, 0, 0, 0]);
    }
    assert_eq!(d.info()["undo_steps"], 3);
    d.undo().unwrap();
    d.undo().unwrap();
    d.undo().unwrap();
    assert!(!d.can_undo());
    assert_eq!(
        d.model().patterns[0].tracks[0].entries.len(),
        3,
        "the oldest three are not undoable any more"
    );
    // Bytes: a bound smaller than a step still keeps the newest one.
    let mut d = doc();
    d.set_history_limits(1000, 1);
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 1, 0, [60, 1, 0, 0, 0, 0, 0]);
    assert_eq!(d.info()["undo_steps"], 1);
    assert!(d.can_undo());
    d.clear_history();
    assert!(!d.can_undo() && !d.can_redo());
    assert_eq!(d.info()["history_bytes"], 0);
}

#[test]
fn undo_is_refused_while_a_group_is_open() {
    let mut d = doc();
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    d.begin_group();
    assert!(!d.can_undo());
    assert!(d.undo().is_none());
    d.end_group();
    assert!(d.can_undo());
}

#[test]
fn every_edit_kind_undoes_to_the_exact_song_and_redoes_to_the_exact_result() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "a"}));
    ok(&mut d, json!({"op": "add_instrument", "name": "b"}));
    set(&mut d, 0, 0, 0, [60, 1, 0x40, 10, 0x20, 11, 5]);
    set(&mut d, 0, 8, 1, [62, 2, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 0, "row1": 8, "macro": 0, "start": 0.0, "end": 1.0}),
    );
    let osc = node_of(&d, 1, "oscillator");
    let ops = [
        json!({"op": "set_cell", "pattern": 0, "row": 3, "channel": 2, "cell": [65, 2, 0, 0, 0, 0, 0]}),
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 8, "channel0": 0, "channel1": 1}),
        json!({"op": "insert_row", "pattern": 0, "row": 2, "count": 3}),
        json!({"op": "delete_row", "pattern": 0, "row": 2, "count": 3}),
        json!({"op": "transpose", "pattern": 0, "row0": 0, "row1": 63, "semitones": 5, "clamp": true}),
        json!({"op": "paste", "pattern": 0, "row": 20, "channel": 0, "cells": [[[60, 1, 0, 0, 0, 0, 0]]]}),
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 8, "force": true}),
        json!({"op": "new_pattern", "rows": 16}),
        json!({"op": "duplicate_pattern", "pattern": 0}),
        json!({"op": "set_pattern_name", "pattern": 0, "name": "n"}),
        json!({"op": "set_channels", "count": 12}),
        json!({"op": "set_channel", "channel": 1, "name": "z", "color": "#000000"}),
        json!({"op": "insert_order", "index": 1, "pattern": 1}),
        json!({"op": "move_order", "from": 0, "to": 1}),
        json!({"op": "set_title", "title": "T"}),
        json!({"op": "set_author", "author": "A"}),
        json!({"op": "set_speed", "speed": 3}),
        json!({"op": "set_tempo", "tempo": 99.5}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 1, "row0": 1, "row1": 5, "macro": 2, "start": 0.5, "end": 0.5, "curve": "exponential"}),
        json!({"op": "remove_interpolation", "pattern": 0, "channel": 0, "index": 0}),
        json!({"op": "set_instrument", "instrument": 2, "name": "q", "volume": 0.3}),
        json!({"op": "set_instrument", "instrument": 2, "patch_json": patch("new")}),
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.8}}),
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "lfo"}}),
        json!({"op": "copy_instrument", "from": 1}),
        json!({"op": "clear_instrument", "instrument": 2}),
    ];
    for op in ops {
        let before = d.song();
        let rev = d.revision();
        ok(&mut d, op.clone());
        let after = d.song();
        assert_ne!(after, before, "{op} changed something");
        ok(&mut d, json!({"op": "undo"}));
        assert_eq!(d.song(), before, "undo of {op}");
        assert_eq!(
            d.to_bytes().unwrap(),
            {
                let again = NativeDoc::from_song(before.clone()).unwrap();
                again.to_bytes().unwrap()
            },
            "bytes after undo of {op}"
        );
        ok(&mut d, json!({"op": "redo"}));
        assert_eq!(d.song(), after, "redo of {op}");
        assert_eq!(d.revision(), rev + 3);
    }
}

#[test]
fn lowering_the_limits_trims_the_log_at_once() {
    let mut d = doc();
    for r in 0..10 {
        set(&mut d, 0, r, 0, [60, 1, 0, 0, 0, 0, 0]);
    }
    assert_eq!(d.info()["undo_steps"], 10);
    // The steps: the log shrinks when the limit does, not at the next edit.
    d.set_history_limits(2, usize::MAX);
    assert_eq!(d.info()["undo_steps"], 2, "steps trimmed at once");
    let kept = d.song();
    d.undo().unwrap();
    d.undo().unwrap();
    assert!(!d.can_undo(), "two steps could be undone, no more");
    d.redo().unwrap();
    d.redo().unwrap();
    assert!(d.song() == kept);
    // The bytes: a budget of nothing keeps the newest step and frees the rest.
    d.set_history_limits(1000, usize::MAX);
    for r in 10..20 {
        set(&mut d, 0, r, 0, [62, 1, 0, 0, 0, 0, 0]);
    }
    let before = d.info()["history_bytes"].as_u64().unwrap();
    assert!(before > 0 && d.info()["undo_steps"].as_u64().unwrap() > 10);
    d.set_history_limits(1000, 0);
    assert_eq!(d.info()["undo_steps"], 1, "the newest step always stays");
    assert!(d.info()["history_bytes"].as_u64().unwrap() < before);
    // Raising the limits again brings nothing back, and the log still works.
    d.set_history_limits(1000, usize::MAX);
    assert_eq!(d.info()["undo_steps"], 1);
    d.undo().unwrap();
    assert!(cell(&d, 0, 19, 0)[0] == 0 && cell(&d, 0, 18, 0)[0] == 62);
}

#[test]
fn lowering_the_limits_inside_a_group_keeps_the_group() {
    let mut d = doc();
    for r in 0..5 {
        set(&mut d, 0, r, 0, [60, 1, 0, 0, 0, 0, 0]);
    }
    d.begin_group();
    set(&mut d, 0, 6, 0, [64, 1, 0, 0, 0, 0, 0]);
    d.set_history_limits(1, 0);
    assert_eq!(d.info()["undo_steps"], 1);
    set(&mut d, 0, 7, 0, [65, 1, 0, 0, 0, 0, 0]);
    d.end_group();
    d.undo().unwrap();
    assert_eq!(cell(&d, 0, 6, 0)[0], 0, "the group is one step");
    assert_eq!(cell(&d, 0, 7, 0)[0], 0);
}
