//! Undo steps: groups, labels, cancelling, and whether the song is saved.

use super::*;

fn label(d: &NativeDoc) -> Option<String> {
    let i = d.info();
    i["undo_label"].as_str().map(str::to_owned)
}

#[test]
fn a_drag_of_200_edits_is_one_step() {
    let mut d = doc();
    let ids = add(&mut d, 0, 0, &[[0, 100, 60, 100], [600, 100, 60, 100]]);
    let before = d.song();
    let steps = d.info()["undo_steps"].clone();
    let bytes = d.info()["history_bytes"].as_u64().unwrap();
    for i in 1..=200 {
        ok(
            &mut d,
            json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": ids[0], "tick": i * 5}], "group": "drag:1", "label": "Move 1 note"}),
        );
    }
    assert_eq!(
        notes(&d, 0, 0),
        [[1000, 100, 60, 100]],
        "the drag ends on top of the other"
    );
    assert_eq!(
        d.info()["undo_steps"].as_u64().unwrap(),
        steps.as_u64().unwrap() + 1
    );
    assert_eq!(label(&d).as_deref(), Some("Move 1 note"));
    let more = d.info()["history_bytes"].as_u64().unwrap() - bytes;
    assert!(
        more < 2000,
        "a drag keeps one old clip, not 200: {more} bytes"
    );
    d.undo();
    assert!(same_song(&d.song(), &before));
    assert_eq!(d.info()["redo_label"], json!("Move 1 note"));
    d.redo();
    assert_eq!(notes(&d, 0, 0), [[1000, 100, 60, 100]]);
}

#[test]
fn a_group_ends_when_something_else_comes_between() {
    let mut d = doc();
    let strip = |d: &mut NativeDoc, v: f64, g: &str| {
        ok(
            d,
            json!({"op": "set_strip", "channel": 0, "volume": v, "group": g}),
        )
    };
    strip(&mut d, 0.1, "a");
    strip(&mut d, 0.2, "a");
    ok(&mut d, json!({"op": "set_title", "title": "x"}));
    strip(&mut d, 0.3, "a");
    strip(&mut d, 0.4, "b");
    assert_eq!(d.info()["undo_steps"], json!(4));
    // Any operations and a batch may share a group.
    ok(
        &mut d,
        json!({"op": "batch", "group": "b", "ops": [{"op": "set_tempo", "tempo": 99}, {"op": "set_strip", "channel": 1, "pan": 1}]}),
    );
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "pan", "add": [[0, 1]], "group": "b"}),
    );
    assert_eq!(d.info()["undo_steps"], json!(4));
    d.undo();
    let m = d.mix();
    assert_eq!(
        (&m["tracks"][0]["volume"], &m["tracks"][1]["pan"]),
        (&json!(0.3), &json!(0))
    );
    assert_eq!(d.info()["tempo"], json!(120));
    // After an undo a group starts anew.
    strip(&mut d, 0.5, "b");
    assert_eq!(d.info()["undo_steps"], json!(4));
    // A failed edit of a drag leaves the drag as it was.
    let was = d.song();
    err(
        &mut d,
        json!({"op": "set_strip", "channel": 0, "volume": 9, "group": "b"}),
    );
    strip(&mut d, 0.6, "b");
    assert_eq!(d.info()["undo_steps"], json!(4));
    d.undo();
    assert_ne!(d.song(), was);
    assert_eq!(d.mix()["tracks"][0]["volume"], json!(0.3));
}

#[test]
fn cancel_group_leaves_no_trace() {
    let mut d = doc();
    let ids = add(&mut d, 0, 0, &[[0, 100, 60, 100]]);
    let before = d.song();
    for i in 1..5 {
        ok(
            &mut d,
            json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": ids[0], "tick": i}], "group": "drag:1"}),
        );
    }
    let r = ok(&mut d, json!({"op": "cancel_group", "group": "drag:1"}));
    assert_eq!(r["changed"]["clips"][0]["channel"], json!(0), "{r}");
    assert!(same_song(&d.song(), &before));
    assert_eq!(
        (d.info()["undo_steps"].clone(), d.can_redo()),
        (json!(1), false)
    );
    assert_eq!(label(&d).as_deref(), Some("Edit notes"));
    // A second time, or for another group: nothing.
    let rev = d.revision();
    for g in ["drag:1", "drag:2"] {
        let r = ok(&mut d, json!({"op": "cancel_group", "group": g}));
        assert_eq!(
            r["changed"],
            cubed_tracker::native::edit::Changes::default().to_json()
        );
    }
    assert_eq!(d.revision(), rev);
}

#[test]
fn every_edit_has_a_label() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 60}),
    );
    assert_eq!(label(&d).as_deref(), Some("Edit cell"));
    ok(
        &mut d,
        json!({"op": "batch", "ops": [{"op": "set_speed", "speed": 3}, {"op": "set_tempo", "tempo": 99}]}),
    );
    assert_eq!(
        label(&d).as_deref(),
        Some("Change speed"),
        "the first of a batch"
    );
    ok(
        &mut d,
        json!({"op": "batch", "label": "Faster", "ops": [{"op": "set_speed", "speed": 2, "label": "No"}]}),
    );
    assert_eq!(label(&d).as_deref(), Some("Faster"));
    ok(
        &mut d,
        json!({"op": "batch", "ops": [{"op": "set_speed", "speed": 4}, {"op": "set_tempo", "tempo": 98, "label": "Slower"}]}),
    );
    assert_eq!(
        label(&d).as_deref(),
        Some("Slower"),
        "a name that was given wins"
    );
    ok(&mut d, json!({"op": "begin_group", "label": "Two things"}));
    ok(&mut d, json!({"op": "set_title", "title": "a"}));
    ok(&mut d, json!({"op": "set_author", "author": "b"}));
    ok(&mut d, json!({"op": "end_group"}));
    assert_eq!(label(&d).as_deref(), Some("Two things"));
    d.undo();
    assert_eq!(label(&d).as_deref(), Some("Slower"));
    assert_eq!(d.info()["redo_label"], json!("Two things"));
    // A name that no step took is not the next step's.
    let title = d.info()["title"].clone();
    ok(
        &mut d,
        json!({"op": "set_title", "title": title, "label": "Nothing"}),
    );
    err(
        &mut d,
        json!({"op": "set_speed", "speed": 99, "label": "Refused"}),
    );
    ok(&mut d, json!({"op": "set_speed", "speed": 7}));
    assert_eq!(label(&d).as_deref(), Some("Change speed"));
    d.set_label("By hand").unwrap();
    d.set_title("typed").unwrap();
    assert_eq!(label(&d).as_deref(), Some("By hand"));
}

#[test]
fn modified_follows_the_state_that_was_saved() {
    let mut d = doc();
    // (The song was opened, two instruments came in: that is a change.)
    assert!(d.is_modified());
    d.saved();
    assert_eq!(d.info()["modified"], json!(false));
    ok(&mut d, json!({"op": "set_title", "title": "a"}));
    assert!(d.is_modified());
    d.undo();
    assert!(!d.is_modified(), "back to what was saved");
    d.redo();
    assert!(d.is_modified());
    d.saved();
    d.undo();
    assert!(d.is_modified(), "before what was saved");
    ok(&mut d, json!({"op": "set_title", "title": "b"}));
    assert!(d.is_modified());
    d.undo();
    assert!(d.is_modified(), "the saved state is gone for good");
    d.saved();
    // A drag that goes on after a save is a change too.
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 0, "volume": 0.5, "group": "g"}),
    );
    d.saved();
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 0, "volume": 0.6, "group": "g"}),
    );
    assert!(d.is_modified());
    assert!(!NativeDoc::from_song(d.song()).unwrap().is_modified());
}

#[test]
fn a_long_open_group_holds_a_clip_once() {
    let mut d = doc();
    let many: Vec<Value> = (0..2000)
        .map(|i| json!([i % 60 * 256, 200, i / 60 + 30, 100]))
        .collect();
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1, "add": many}),
    );
    let before = d.song();
    let bytes = d.info()["history_bytes"].as_u64().unwrap();
    let id = clip(&d, 0, 0).notes[0].id;
    ok(&mut d, json!({"op": "begin_group"}));
    for i in 0..300 {
        ok(
            &mut d,
            json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": id, "vel": 1 + i % 127}]}),
        );
    }
    ok(&mut d, json!({"op": "end_group"}));
    let more = d.info()["history_bytes"].as_u64().unwrap() - bytes;
    // (One clip of 2,000 notes, not 300 of them.)
    assert!(more < 200_000, "{more} bytes");
    d.undo();
    assert!(same_song(&d.song(), &before));
}

#[test]
fn a_batch_is_whole_or_not_at_all() {
    let mut d = doc();
    let ids = add(&mut d, 0, 0, &[[0, 100, 60, 100]]);
    let e = err(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "edit_notes", "pattern": 0, "channel": 0, "remove": [ids[0]]},
            {"op": "set_strip", "channel": 0, "volume": 0.5},
            {"op": "set_meter", "rows_per_beat": 3, "rows_per_bar": 12},
            {"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 3]]},
        ]}),
    );
    assert!(e.contains("operation 3 (edit_lane)"), "{e}");
    let e = err(
        &mut d,
        json!({"op": "batch", "ops": [{"op": "cancel_group", "group": "x"}]}),
    );
    assert!(e.contains("cancel_group"), "{e}");
}
