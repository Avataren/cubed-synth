//! Tracks that are moved, doubled and taken out, and the effects on them and that listen to them.

use super::*;

#[test]
fn a_track_moves_with_its_effects_and_is_still_heard() {
    let mut d = full();
    let was = text(d.model());
    let r = ok(&mut d, json!({"op": "move_track", "channel": 0, "to": 3}));
    assert!(!r["changed"]["chains"].is_null());
    assert_eq!((ids(&d, Some(0)), ids(&d, Some(2))), (vec![1], vec![2, 3]));
    assert_eq!(effects(&d, Some(2))[1]["key"], 3);
    assert_eq!(effects(&d, None)[0]["key"], 0);
    assert_eq!(chain(&d, Some(2))["input_db"], -6.5);
    ok(&mut d, json!({"op": "move_track", "channel": 3, "to": 0}));
    assert_eq!(text(d.model()), was);
    ok(&mut d, json!({"op": "move_track", "channel": 3, "to": 1}));
    assert_eq!((ids(&d, Some(1)), ids(&d, Some(2))), (vec![2, 3], vec![1]));
    assert_eq!(effects(&d, None)[0]["key"], 2);
}

#[test]
fn a_copy_of_a_track_has_effects_of_its_own() {
    let mut d = full();
    ok(&mut d, json!({"op": "duplicate_track", "channel": 3}));
    assert_eq!(ids(&d, Some(3)), [2, 3]);
    assert_eq!(ids(&d, Some(4)), [6, 7]);
    let (a, b) = (chain(&d, Some(3)), chain(&d, Some(4)));
    assert_eq!((&a["input_db"], &a["off"]), (&b["input_db"], &b["off"]));
    assert_eq!((kinds(&d, Some(3)), 0), (kinds(&d, Some(4)), 0));
    assert_eq!(effects(&d, Some(4))[1]["key"], 0);
    ok(
        &mut d,
        json!({"op": "set_effect", "id": 6, "params": {"mid1_gain": 9}}),
    );
    assert_eq!(effects(&d, Some(3))[0]["params"]["mid1_gain"], -3);
    // Who listened to the first still does.
    ok(&mut d, json!({"op": "duplicate_track", "channel": 0}));
    assert_eq!(effects(&d, Some(4))[1]["key"], 0);
    assert_eq!(effects(&d, None)[0]["key"], 2);
}

#[test]
fn who_listened_to_a_track_that_is_gone_hears_nothing_from_then_on() {
    let mut d = full();
    let was = text(d.model());
    ok(
        &mut d,
        json!({"op": "remove_track", "channel": 0, "force": true}),
    );
    assert_eq!(effects(&d, Some(2))[1]["key"], -1);
    assert_eq!(effects(&d, None)[0]["key"], 0);
    assert_eq!(written(&d)[1]["effects"][1]["key"], json!({"id": "T01"}));
    // A new track is not taken for it: it would get the id of its place.
    ok(&mut d, json!({"op": "set_channels", "count": 4}));
    ok(&mut d, json!({"op": "move_track", "channel": 3, "to": 0}));
    assert_eq!(effects(&d, Some(3))[1]["key"], -1);
    let again = open(&json_of(d.model()));
    assert_eq!(effects(&again, Some(3))[1]["key"], -1);
    for _ in 0..3 {
        d.undo().unwrap();
    }
    assert_eq!(text(d.model()), was);
}

#[test]
fn fewer_tracks_have_fewer_chains() {
    let mut d = full();
    let was = text(d.model());
    ok(&mut d, json!({"op": "set_effect", "id": 3, "key": false}));
    ok(&mut d, json!({"op": "set_effect", "id": 4, "key": 3}));
    ok(
        &mut d,
        json!({"op": "set_channels", "count": 2, "force": true}),
    );
    assert_eq!(ids(&d, Some(1)), [1]);
    assert_eq!(effects(&d, None)[0]["key"], -1);
    assert_eq!(written(&d).as_array().unwrap().len(), 2);
    ok(&mut d, json!({"op": "set_channels", "count": 4}));
    assert!(chain(&d, Some(3)).is_null());
    assert_eq!(effects(&d, None)[0]["key"], -1);
    for _ in 0..4 {
        d.undo().unwrap();
    }
    assert_eq!(text(d.model()), was);
}
