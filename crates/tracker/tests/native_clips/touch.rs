//! `touch`: how much of its velocities a clip tells its patch.

use super::*;
use cubed_tracker::native::edit::Region;

/// The patch of an instrument with a `playing` of its own.
fn voiced(name: &str) -> String {
    let mut patch: Value = serde_json::from_str(&patch(name)).unwrap();
    patch["playing"] = json!({"gain": 1.5});
    patch.to_string()
}

fn text(d: &NativeDoc, pattern: usize) -> String {
    json_of(&d.song())["data"]["patterns"][pattern]["tracks"][0]["clip"].to_string()
}

fn touch(d: &NativeDoc, pattern: usize, channel: usize) -> f32 {
    clip(d, pattern, channel).touch
}

#[test]
fn a_clip_has_all_of_it_and_does_not_say_so() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 240, 60, 100]]);
    assert_eq!(touch(&d, 0, 0), 1.0);
    assert_eq!(text(&d, 0), r#"{"instrument":1,"notes":[[0,240,60,100]]}"#);
    let said = ok(
        &mut d,
        json!({"op": "track_notes", "pattern": 0, "channel": 0}),
    );
    assert_eq!(said["touch"], json!(1));
    // Neither do the notes of cells, nor a track without any.
    let none = ok(
        &mut d,
        json!({"op": "track_notes", "pattern": 0, "channel": 1}),
    );
    assert_eq!(none["touch"], Value::Null);
}

#[test]
fn it_is_written_read_and_kept_by_edits() {
    let mut d = doc();
    let op = json!({"op": "set_clip", "pattern": 0, "channel": 0, "instrument": 1, "touch": 0});
    ok(&mut d, op);
    add(&mut d, 0, 0, &[[0, 240, 60, 100]]);
    let zero = r#"{"instrument":1,"touch":0,"notes":[[0,240,60,100]]}"#;
    let parsed = |s: &str| serde_json::from_str::<Value>(s).unwrap().to_string();
    assert_eq!(text(&d, 0), parsed(zero));
    // Alone, without the instrument; and any part of it.
    ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 0, "touch": 0.3}),
    );
    assert_eq!(touch(&d, 0, 0), 0.3);
    let song = d.song();
    let bytes = write_cmod_with(&song, WriteMode::Lossless).unwrap();
    let back = read_cmod(&bytes).unwrap();
    assert!(back == song, "the file has it");
    assert_eq!(write_cmod_with(&back, WriteMode::Lossless).unwrap(), bytes);
    // The program this format comes from keeps it, as it keeps the clip.
    let daw = write_cmod_with(&song, WriteMode::DawCanonical).unwrap();
    let daw = read_cmod(&daw).unwrap();
    assert_eq!(daw.patterns[0].tracks[0].clip.as_ref().unwrap().touch, 0.3);
    // A player gets it with the snapshot.
    let snapshot = read_cmod(&d.to_snapshot().unwrap()).unwrap();
    assert!(same_song(&snapshot, &song) || snapshot == song);

    let id = clip(&d, 0, 0).notes[0].id;
    let edit =
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": id, "vel": 50}]});
    ok(&mut d, edit);
    assert_eq!(touch(&d, 0, 0), 0.3);
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(touch(&d, 0, 0), 0.0);
    ok(&mut d, json!({"op": "redo"}));
    assert_eq!(touch(&d, 0, 0), 0.3);
    // The same again is no edit.
    let rev = d.revision();
    ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 0, "touch": 0.3, "instrument": 1}),
    );
    assert_eq!(d.revision(), rev);
    let changed = d.last_changes().clone();
    assert!(changed.to_json().to_string().len() < 40, "{changed:?}");
}

#[test]
fn what_is_no_touch_is_refused_and_kept_in_a_file() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 240, 60, 100]]);
    for bad in [json!(-0.1), json!(1.01), json!("1"), json!([0])] {
        let op = json!({"op": "set_clip", "pattern": 0, "channel": 0, "touch": bad});
        let e = err(&mut d, op);
        assert!(e.contains("'touch'"), "{e}");
        let mut v = json_of(&d.song());
        v["data"]["patterns"][0]["tracks"][0]["clip"]["touch"] = bad.clone();
        let song = read(&v);
        assert!(song.patterns[0].tracks[0].clip.is_none(), "{bad}");
        assert_eq!(json_of(&song), v, "it is written back as it was");
    }
    let e = err(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 0}),
    );
    assert!(e.contains("'instrument'") && e.contains("'touch'"), "{e}");
    let e = err(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 1, "touch": 0}),
    );
    assert!(e.contains("no clip yet"), "{e}");
}

/// Cells of a patch without a `playing` tell it no velocity, and a clip made of them does not
/// either; one with a `playing` hears it from both.
#[test]
fn a_track_of_cells_keeps_what_its_patch_was_told() {
    let mut d = doc();
    let op = json!({"op": "add_instrument", "name": "Voiced", "patch_json": voiced("Voiced")});
    ok(&mut d, op);
    for (channel, instrument, told) in [(0, 1, 0.0), (1, 3, 1.0)] {
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": channel, "note": 49, "instrument": instrument}),
        );
        ok(
            &mut d,
            json!({"op": "convert_track", "pattern": 0, "channel": channel, "to": "notes"}),
        );
        assert_eq!(touch(&d, 0, channel), told, "instrument {instrument}");
        assert_eq!(d.cells_tell_velocity(instrument), told > 0.0);
    }
    // Cells written beside a clip that is there join it as it is.
    ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 0, "touch": 1}),
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 8, "channel": 0, "note": 52, "instrument": 1}),
    );
    ok(
        &mut d,
        json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "notes"}),
    );
    assert_eq!((touch(&d, 0, 0), notes(&d, 0, 0).len()), (1.0, 2));
}

/// A key by hand is told what the notes of its track are.
#[test]
fn a_key_is_told_what_the_track_is() {
    let mut d = doc();
    let op = json!({"op": "add_instrument", "name": "Voiced", "patch_json": voiced("Voiced")});
    ok(&mut d, op);
    assert_eq!(d.key_touch(0, 0, 1), 1.0, "an empty track");
    ok(&mut d, json!({"op": "duplicate_pattern", "pattern": 0}));
    for (pattern, touch) in [(0, 0.0), (1, 0.5)] {
        ok(
            &mut d,
            json!({"op": "set_clip", "pattern": pattern, "channel": 0, "instrument": 1, "touch": touch}),
        );
        assert_eq!(d.key_touch(pattern, 0, 1), touch);
    }
    assert_eq!(
        d.key_touch(7, 0, 1),
        0.0,
        "another pattern's, if this has none"
    );
    assert_eq!(d.key_touch(0, 0, 3), 1.0, "no clip of the instrument");
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 1, "note": 49, "instrument": 1}),
    );
    assert_eq!((d.key_touch(0, 1, 1), d.key_touch(0, 1, 3)), (0.0, 1.0));
}

/// Another instrument that listens is told again; what somebody chose stays.
#[test]
fn another_instrument_may_listen_again() {
    let mut d = doc();
    for name in ["Voiced", "Voiced too"] {
        ok(
            &mut d,
            json!({"op": "add_instrument", "name": name, "patch_json": voiced(name)}),
        );
    }
    let set = |d: &mut NativeDoc, what: Value| {
        let mut op = json!({"op": "set_clip", "pattern": 0, "channel": 0});
        for (key, value) in what.as_object().unwrap() {
            op[key] = value.clone();
        }
        ok(d, op);
        touch(d, 0, 0)
    };
    assert_eq!(set(&mut d, json!({"instrument": 1, "touch": 0})), 0.0);
    assert_eq!(set(&mut d, json!({"instrument": 2})), 0.0, "the like of it");
    assert_eq!(
        set(&mut d, json!({"instrument": 3})),
        1.0,
        "one that listens"
    );
    assert_eq!(set(&mut d, json!({"touch": 0})), 0.0);
    assert_eq!(
        set(&mut d, json!({"instrument": 4})),
        0.0,
        "chosen for one that does"
    );
    assert_eq!(set(&mut d, json!({"instrument": 1, "touch": 0.5})), 0.5);
    assert_eq!(
        set(&mut d, json!({"instrument": 3})),
        0.5,
        "a part of it is chosen"
    );
}

#[test]
fn a_copy_brings_it_to_an_empty_track_only() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 240, 60, 100]]);
    ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 0, "touch": 0}),
    );
    add(&mut d, 0, 2, &[[960, 240, 62, 100]]);
    let region = Region {
        pattern: 0,
        row0: 0,
        row1: 7,
        channel0: 0,
        channel1: 0,
    };
    let block = d.copy_block(region).unwrap().to_json();
    assert_eq!(block["notes"][0]["touch"], json!(0));
    for (channel, told) in [(1, 0.0), (2, 1.0)] {
        ok(
            &mut d,
            json!({"op": "paste", "pattern": 0, "row": 0, "channel": channel, "clip": block, "mode": "mix"}),
        );
        assert_eq!(touch(&d, 0, channel), told, "track {channel}");
    }
    // One that says nothing of it has all.
    let mut plain = block.clone();
    plain["notes"][0].as_object_mut().unwrap().remove("touch");
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 0, "channel": 3, "clip": plain, "mode": "mix"}),
    );
    assert_eq!(touch(&d, 0, 3), 1.0);
}
