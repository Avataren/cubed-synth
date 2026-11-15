//! Open groups, batches and rollback: an op that is refused changes nothing
//! whatever group is open, one undo takes a whole group back (the text of every
//! patch to the byte), and a batch cannot open, close or undo a group.

use super::*;

fn doc_with(n: usize) -> NativeDoc {
    let mut d = doc();
    for i in 1..=n {
        ok(
            &mut d,
            json!({"op": "add_instrument", "name": format!("i{i}")}),
        );
    }
    d.clear_history();
    d
}

fn text_of(d: &NativeDoc, n: usize) -> Arc<str> {
    d.patch_json(n).unwrap()
}

fn param(n: usize, node: &str, key: &str, value: f64) -> Value {
    json!({"op": "patch_op", "instrument": n, "patch_edit": {"op": "set_param", "id": node, "key": key, "value": value}})
}

fn gain_of(d: &NativeDoc, n: usize, node: &str) -> f64 {
    PatchDoc::from_json(&text_of(d, n))
        .unwrap()
        .get_param(node, "gain")
        .unwrap()
        .as_f64()
        .unwrap()
}

#[test]
fn a_refused_batch_in_an_open_group_puts_the_patch_back() {
    let mut d = doc_with(1);
    let osc = node_of(&d, 1, "oscillator");
    let start = d.song();
    let start_bytes = d.to_bytes().unwrap();
    ok(&mut d, json!({"op": "begin_group"}));
    ok(&mut d, param(1, &osc, "gain", 0.25));
    let text = text_of(&d, 1);
    // The second op of the batch is refused: the first one is undone, the
    // patch is the text it was before the batch (the first edit stands).
    let e = err(
        &mut d,
        json!({"op": "batch", "ops": [param(1, &osc, "gain", 0.9), {"op": "nope"}]}),
    );
    assert!(e.contains("operation 1"), "{e}");
    assert_eq!(text_of(&d, 1), text);
    assert_eq!(gain_of(&d, 1, &osc), 0.25);
    // The same with structure edits and a slot that goes.
    let e = err(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "lfo"}},
            {"op": "remove_instrument", "instrument": 1, "force": true},
            {"op": "copy_instrument", "from": 2},
        ]}),
    );
    assert!(e.contains("operation 2"), "{e}");
    assert_eq!(text_of(&d, 1), text);
    // The group is still open and still one step.
    ok(&mut d, json!({"op": "end_group"}));
    assert_eq!(d.info()["undo_steps"], 1);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), start);
    assert_eq!(d.to_bytes().unwrap(), start_bytes, "undone to the byte");
}

#[test]
fn undo_of_a_group_gives_back_the_patch_after_slot_edits_and_reads() {
    let mut d = doc_with(1);
    let start = d.song();
    let start_bytes = d.to_bytes().unwrap();
    ok(&mut d, json!({"op": "begin_group"}));
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": 0.5}),
    );
    // Reading a patch opens a working copy of it, even when the question is refused.
    assert!(d.patch_query(1, &json!({"query": "nope"})).is_err());
    ok(
        &mut d,
        json!({"op": "patch_query", "instrument": 1, "question": {"query": "history"}}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_name", "name": "Renamed"}}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "lfo"}}),
    );
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "name": "Other"}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_macro", "index": 1, "value": 0.4}}),
    );
    ok(&mut d, json!({"op": "end_group"}));
    assert_eq!(d.model().slots[0].patch_name, "Renamed");
    let end = d.song();
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), start);
    assert_eq!(text_of(&d, 1), start.slot_patch(1).unwrap().clone());
    assert_eq!(d.to_bytes().unwrap(), start_bytes, "undone to the byte");
    ok(&mut d, json!({"op": "redo"}));
    assert_eq!(d.song(), end, "and redone");
}

#[test]
fn the_minimal_repros_of_the_review() {
    // A patch edit, then a batch that edits the patch, removes the slot, and fails.
    let mut d = doc_with(2);
    let start = d.song();
    ok(&mut d, json!({"op": "begin_group"}));
    let lfo = ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "lfo"}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "remove_node", "id": lfo}}),
    );
    let e = err(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "filter"}},
            {"op": "remove_instrument", "instrument": 1, "force": true},
            {"op": "copy_instrument", "from": 5},
        ]}),
    );
    assert!(e.contains("operation 2"), "{e}");
    ok(&mut d, json!({"op": "end_group"}));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), start);

    // A batch of slot edits that do not hold the text, then reads and patch edits of
    // another slot, in one group: undoing it all must give the start back.
    let mut d = doc_with(4);
    let start = d.song();
    ok(&mut d, json!({"op": "begin_group"}));
    ok(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "clear_instrument", "instrument": 1},
            {"op": "set_instrument", "instrument": 4, "volume": 0.3},
            {"op": "set_instrument", "instrument": 3, "name": "x"},
        ]}),
    );
    ok(
        &mut d,
        json!({"op": "patch_query", "instrument": 3, "question": {"query": "history"}}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 3, "patch_edit": {"op": "set_macro", "index": 0, "value": 0.7}}),
    );
    ok(&mut d, json!({"op": "end_group"}));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), start);
}

#[test]
fn a_batch_cannot_open_close_or_walk_a_group() {
    let mut d = doc_with(1);
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    // Closing a group the batch did not open.
    for op in ["end_group", "begin_group", "undo", "redo"] {
        let e = err(
            &mut d,
            json!({"op": "batch", "ops": [{"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "note": 62}, {"op": op}]}),
        );
        assert!(e.contains("batch") && e.contains(op), "{op}: {e}");
    }
    // The history works as before: this set_cell is a step of its own and can be undone.
    assert!(d.can_undo());
    set(&mut d, 0, 2, 0, [64, 1, 0, 0, 0, 0, 0]);
    assert_eq!(d.info()["undo_steps"], 2);
    ok(&mut d, json!({"op": "undo"}));
    assert!(d.cell_numbers(0, 2, 0).unwrap()[0] == 0);
    // Inside a group the batch is refused the same way, and the group is still open.
    ok(&mut d, json!({"op": "begin_group"}));
    set(&mut d, 0, 3, 0, [65, 1, 0, 0, 0, 0, 0]);
    err(&mut d, json!({"op": "batch", "ops": [{"op": "end_group"}]}));
    assert!(!d.can_undo(), "the group is still open");
    set(&mut d, 0, 4, 0, [67, 1, 0, 0, 0, 0, 0]);
    ok(&mut d, json!({"op": "end_group"}));
    assert!(d.can_undo());
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(
        d.cell_numbers(0, 3, 0).unwrap()[0],
        0,
        "both cells, one step"
    );
    assert_eq!(d.cell_numbers(0, 4, 0).unwrap()[0], 0);
    // A batch in a batch still works (it is one step too).
    ok(
        &mut d,
        json!({"op": "batch", "ops": [{"op": "batch", "ops": [
            {"op": "set_cell", "pattern": 0, "row": 5, "channel": 0, "note": 60}]},
            {"op": "set_cell", "pattern": 0, "row": 6, "channel": 0, "note": 61}]}),
    );
    let steps = d.info()["undo_steps"].as_u64().unwrap();
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.info()["undo_steps"].as_u64().unwrap(), steps - 1);
    assert_eq!(d.cell_numbers(0, 6, 0).unwrap()[0], 0);
    // The typed calls: a group the caller did not open is no group.
    d.end_group();
    assert!(d.can_undo());
}

#[test]
fn a_drag_in_an_open_group_keeps_one_copy_of_the_patch() {
    // The text a step holds counts at its size: fifty edits of a 2 MB patch in
    // one group are one swap, not fifty copies.
    let mut d = doc();
    let mut v = PatchDoc::new("Big").into_value();
    v["audioAssets"]["blob"] = json!({"data": "A".repeat(2_000_000)});
    ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": PatchDoc::from_value(v).unwrap().to_json()}),
    );
    d.clear_history();
    let osc = node_of(&d, 1, "oscillator");
    let gain0 = gain_of(&d, 1, &osc);
    ok(&mut d, json!({"op": "begin_group"}));
    for i in 0..50 {
        ok(&mut d, param(1, &osc, "detune_cents", i as f64 - 25.0));
    }
    // Inside a batch the first edit takes one more swap (a refused batch is
    // undone to where it began), the others in it none.
    ok(
        &mut d,
        json!({"op": "batch", "ops": (0..20).map(|i| param(1, &osc, "gain", i as f64 / 40.0)).collect::<Vec<_>>()}),
    );
    ok(&mut d, json!({"op": "end_group"}));
    let held = d.info()["history_bytes"].as_u64().unwrap();
    assert!(
        held < 2 * 2_100_000 + 100_000,
        "two swaps of the text at most, not seventy: {held}"
    );
    assert_eq!(d.info()["undo_steps"], 1);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(gain_of(&d, 1, &osc), gain0);
}

#[test]
fn undo_after_a_refused_edit_in_a_group_of_patch_ops_is_still_exact() {
    // A longer scripted session: edits of two patches, refused ops, a slot swap.
    let mut d = doc_with(2);
    let start = d.song();
    let a = node_of(&d, 1, "oscillator");
    let b = node_of(&d, 2, "oscillator");
    ok(&mut d, json!({"op": "begin_group"}));
    ok(&mut d, param(1, &a, "gain", 0.1));
    err(&mut d, param(1, "nope", "gain", 0.1));
    ok(&mut d, param(2, &b, "gain", 0.2));
    err(
        &mut d,
        json!({"op": "patch_op", "instrument": 2, "patch_edit": {"op": "set_param", "id": b, "key": "no_such_key", "value": 1}}),
    );
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": patch("Swapped")}),
    );
    let swapped = node_of(&d, 1, "oscillator");
    ok(&mut d, param(1, &swapped, "gain", 0.3));
    ok(&mut d, json!({"op": "copy_instrument", "from": 1, "to": 7}));
    let copy = node_of(&d, 7, "oscillator");
    ok(&mut d, param(7, &copy, "gain", 0.4));
    ok(&mut d, json!({"op": "end_group"}));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), start);
}

#[test]
fn a_patch_edit_in_a_later_group_is_not_covered_by_an_earlier_step() {
    // The first step leaves the patch open (edited); the cover it had is for that step only.
    let mut d = doc_with(1);
    let osc = node_of(&d, 1, "oscillator");
    ok(&mut d, param(1, &osc, "gain", 0.2));
    let after_first = d.song();
    // A group with more changes in it than the first step had, then a patch edit: a stale
    // position (0) would name one of the cells' changes.
    ok(&mut d, json!({"op": "begin_group"}));
    for row in 0..3 {
        set(&mut d, 0, row, 0, [60 + row as u32, 1, 0, 0, 0, 0, 0]);
    }
    ok(&mut d, param(1, &osc, "gain", 0.9));
    ok(&mut d, json!({"op": "end_group"}));
    assert_eq!(gain_of(&d, 1, &osc), 0.9);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), after_first);
    assert_eq!(gain_of(&d, 1, &osc), 0.2);
    ok(&mut d, json!({"op": "redo"}));
    assert_eq!(gain_of(&d, 1, &osc), 0.9);
    // Clearing the history ends the step too.
    ok(&mut d, json!({"op": "begin_group"}));
    ok(&mut d, param(1, &osc, "gain", 0.5));
    d.clear_history();
    ok(&mut d, json!({"op": "begin_group"}));
    set(&mut d, 0, 5, 0, [64, 1, 0, 0, 0, 0, 0]);
    ok(&mut d, param(1, &osc, "gain", 0.6));
    ok(&mut d, json!({"op": "end_group"}));
    let step = d.info()["undo_steps"].as_u64().unwrap();
    assert_eq!(step, 1);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(
        gain_of(&d, 1, &osc),
        0.5,
        "the edit of the second group is undone"
    );
}
