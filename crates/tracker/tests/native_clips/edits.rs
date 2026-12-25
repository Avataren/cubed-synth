//! The operations on notes, clips, lanes and the mix.

use super::*;

#[test]
fn edit_notes_makes_a_clip_and_says_what_it_did() {
    let mut d = doc();
    let r = ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 2, "instrument": 2,
            "add": [{"tick": 0, "len": 240, "pitch": 60, "vel": 100}, [240, 120, 64], [480.0, 1, 67, 1, 1]]}),
    );
    assert_eq!(
        notes(&d, 0, 2),
        [[0, 240, 60, 100], [240, 120, 64, 100], [480, 1, 67, 1]]
    );
    let c = clip(&d, 0, 2);
    assert_eq!(c.instrument, 2);
    assert!(c.notes[2].mute && !c.notes[1].mute);
    let ids: Vec<u32> = serde_json::from_value(r["ids"].clone()).unwrap();
    assert_eq!(ids, c.notes.iter().map(|n| n.id).collect::<Vec<_>>());
    assert!(ids.iter().all(|id| *id > 0));
    assert_eq!(
        (&r["count"], &r["trimmed"], &r["removed"]),
        (&json!(3), &json!(0), &json!(0))
    );
    let place = json!({"pattern": 0, "channel": 2, "rev": c.rev});
    assert_eq!(r["clip"], place);
    assert_eq!(r["changed"]["clips"], json!([place]));
    // Change and remove in one go: only the fields named.
    let r = ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 2,
            "set": [{"id": ids[0], "tick": 960}, {"id": ids[1], "vel": 80, "mute": true}], "remove": [ids[2]]}),
    );
    assert_eq!(notes(&d, 0, 2), [[240, 120, 64, 80], [960, 240, 60, 100]]);
    assert_eq!(
        clip(&d, 0, 2).notes[1].id,
        ids[0],
        "a moved note keeps its id"
    );
    assert_eq!(r["count"], json!(2));
    // The last note goes, the clip stays.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 2, "remove": [ids[0], ids[1]]}),
    );
    assert!(clip(&d, 0, 2).notes.is_empty());
}

#[test]
fn edit_notes_refuses_by_name() {
    let mut d = doc();
    let ids = add(&mut d, 0, 0, &[[0, 240, 60, 100]]);
    let op = |more: Value| {
        let mut op = json!({"op": "edit_notes", "pattern": 0, "channel": 0});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        op
    };
    for (more, says) in [
        (json!({"add": [[15360, 1, 60]]}), "15360"),
        (json!({"add": [[0, 0, 60]]}), "len"),
        (json!({"add": [[0, 10, 128]]}), "pitch"),
        (json!({"add": [[0, 10, 60, 0]]}), "vel"),
        (json!({"add": [[0, 10, 60, 128]]}), "vel"),
        (json!({"add": [[0, 10]]}), "note 0"),
        (json!({"add": [[0.5, 10, 60]]}), "whole"),
        (
            json!({"add": [{"tick": 0, "len": 10, "pitch": 60, "velocity": 3}]}),
            "velocity",
        ),
        (json!({"add": [{"tick": 0, "len": 10}]}), "pitch"),
        (json!({"set": [{"id": 999, "tick": 0}]}), "999"),
        (json!({"set": [{"tick": 0}]}), "id"),
        (json!({"set": [{"id": ids[0], "tick": 15360}]}), "15360"),
        (json!({"remove": [999]}), "999"),
        (
            json!({"instrument": 2, "add": [[0, 10, 60]]}),
            "instrument 1",
        ),
        (json!({"notes": []}), "notes"),
        (json!({"channel": 4}), "track 4"),
        (json!({"pattern": 1}), "pattern 1"),
        (json!({"add": "x"}), "add"),
        (json!({"label": ""}), "label"),
        (json!({"label": "x".repeat(81)}), "label"),
    ] {
        let e = err(&mut d, op(more.clone()));
        assert!(e.contains(says), "{more}: {e}");
    }
    let e = err(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 1, "add": [[0, 1, 60]]}),
    );
    assert!(e.contains("instrument"), "{e}");
    // The rest of a good edit does not happen either.
    err(
        &mut d,
        op(json!({"add": [[480, 10, 60]], "remove": [ids[0], 77]})),
    );
    assert_eq!(notes(&d, 0, 0), [[0, 240, 60, 100]]);
}

#[test]
fn notes_of_one_pitch_never_overlap_and_the_named_ones_win() {
    let mut d = doc();
    let ids = add(
        &mut d,
        0,
        0,
        &[[0, 480, 60, 100], [600, 100, 60, 90], [0, 480, 61, 80]],
    );
    let r = ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "add": [[240, 400, 60, 70]]}),
    );
    // The one that ran into it is shorter, the one under it is gone, another pitch is free.
    assert_eq!(
        notes(&d, 0, 0),
        [[0, 240, 60, 100], [0, 480, 61, 80], [240, 400, 60, 70]]
    );
    assert_eq!((&r["trimmed"], &r["removed"]), (&json!(1), &json!(1)));
    // Among those named the later one wins, on one tick the last named.
    let mut d = doc();
    let r = ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1,
            "add": [[0, 480, 60, 1], [240, 480, 60, 2], [240, 10, 60, 3]]}),
    );
    assert_eq!(notes(&d, 0, 0), [[0, 240, 60, 1], [240, 10, 60, 3]]);
    assert_eq!(r["ids"][1], json!(0), "it was replaced by the one after");
    // A length may reach over the end.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "add": [[15359, 61440, 90]]}),
    );
    let _ = ids;
}

#[test]
fn a_clip_holds_4096_notes() {
    let mut d = doc();
    let many: Vec<Value> = (0..4096)
        .map(|i| json!([i % 128 * 100, 10, i / 128]))
        .collect();
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1, "add": many}),
    );
    let e = err(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "add": [[5, 1, 127]]}),
    );
    assert!(e.contains("4096"), "{e}");
    let first = clip(&d, 0, 0).notes[0].id;
    // One out, one in fits.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "remove": [first], "add": [[5, 1, 127]]}),
    );
    assert_eq!(clip(&d, 0, 0).notes.len(), 4096);
}

#[test]
fn set_clip_and_clear_clip() {
    let mut d = doc();
    let r = ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 3, "instrument": 2}),
    );
    assert_eq!(clip(&d, 0, 3).instrument, 2);
    assert!(r["clip"]["rev"].as_u64().unwrap() > 0);
    add_to(&mut d, 3, &[[0, 10, 60, 100]]);
    ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 3, "instrument": 1}),
    );
    assert_eq!((clip(&d, 0, 3).instrument, notes(&d, 0, 3).len()), (1, 1));
    let r = ok(
        &mut d,
        json!({"op": "clear_clip", "pattern": 0, "channel": 3}),
    );
    assert_eq!(r["removed"], json!(1));
    assert_eq!(
        r["changed"]["clips"],
        json!([{"pattern": 0, "channel": 3, "rev": 0}])
    );
    assert!(d.model().patterns[0].tracks[3].clip.is_none());
    let rev = d.revision();
    ok(
        &mut d,
        json!({"op": "clear_clip", "pattern": 0, "channel": 3}),
    );
    assert_eq!(d.revision(), rev, "nothing to clear is no edit");
    err(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 3, "instrument": 131}),
    );
    err(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 3}),
    );
}

fn add_to(d: &mut NativeDoc, channel: usize, notes: &[[u32; 4]]) {
    ok(
        d,
        json!({"op": "edit_notes", "pattern": 0, "channel": channel, "add": notes}),
    );
}

/// Runs a command on fresh notes and returns the notes after it.
fn after(start: &[[u32; 4]], command: Value) -> Vec<[u32; 4]> {
    let mut d = doc();
    add(&mut d, 0, 0, start);
    let mut op = json!({"op": "transform_notes", "pattern": 0, "channel": 0});
    op.as_object_mut()
        .unwrap()
        .extend(command.as_object().unwrap().clone());
    ok(&mut d, op);
    notes(&d, 0, 0)
}

#[test]
fn the_commands_on_notes() {
    let start = [[10, 100, 60, 100], [250, 200, 64, 50]];
    for (command, want) in [
        (
            json!({"action": "move", "ticks": 240, "pitch": -2}),
            vec![[250, 100, 58, 100], [490, 200, 62, 50]],
        ),
        (
            json!({"action": "length", "add": -150}),
            vec![[10, 1, 60, 100], [250, 50, 64, 50]],
        ),
        (
            json!({"action": "length", "factor": 0.5}),
            vec![[10, 50, 60, 100], [250, 100, 64, 50]],
        ),
        (
            json!({"action": "length", "set": 30}),
            vec![[10, 30, 60, 100], [250, 30, 64, 50]],
        ),
        (
            json!({"action": "velocity", "add": 40}),
            vec![[10, 100, 60, 127], [250, 200, 64, 90]],
        ),
        (
            json!({"action": "velocity", "factor": 0}),
            vec![[10, 100, 60, 1], [250, 200, 64, 1]],
        ),
        (
            json!({"action": "velocity", "from": 10, "to": 20}),
            vec![[10, 100, 60, 10], [250, 200, 64, 20]],
        ),
        (
            json!({"action": "quantise", "grid": 240}),
            vec![[0, 100, 60, 100], [240, 200, 64, 50]],
        ),
        (
            json!({"action": "quantise", "grid": 240, "strength": 0.5}),
            vec![[5, 100, 60, 100], [245, 200, 64, 50]],
        ),
        // Every other line is a third of the grid late.
        (
            json!({"action": "quantise", "grid": 240, "swing": 1}),
            vec![[0, 100, 60, 100], [320, 200, 64, 50]],
        ),
        (
            json!({"action": "legato"}),
            vec![[10, 240, 60, 100], [250, 200, 64, 50]],
        ),
        (
            json!({"action": "duplicate", "ticks": 480}),
            vec![
                [10, 100, 60, 100],
                [250, 200, 64, 50],
                [490, 100, 60, 100],
                [730, 200, 64, 50],
            ],
        ),
        (
            json!({"action": "stretch", "factor": 2}),
            vec![[10, 200, 60, 100], [490, 400, 64, 50]],
        ),
        (
            json!({"action": "split", "tick": 60}),
            vec![[10, 50, 60, 100], [60, 50, 60, 100], [250, 200, 64, 50]],
        ),
        (
            json!({"action": "move", "ticks": 240, "tick0": 0, "tick1": 250}),
            vec![[250, 200, 64, 50], [250, 100, 60, 100]],
        ),
    ] {
        let mut want = want.clone();
        want.sort_by_key(|n| (n[0], n[2]));
        assert_eq!(after(&start, command.clone()), want, "{command}");
    }
    // Joined: from the first start to the last end, for each pitch.
    assert_eq!(
        after(
            &[[0, 100, 60, 90], [240, 100, 60, 70]],
            json!({"action": "join"})
        ),
        [[0, 340, 60, 90]]
    );
    let mut d = doc();
    let ids = add(&mut d, 0, 0, &start);
    for (command, says) in [
        (json!({"action": "move", "ticks": -11}), "leave"),
        (json!({"action": "move", "ticks": 15200}), ""),
        (json!({"action": "move", "pitch": 64}), ""),
        (
            json!({"action": "duplicate", "ticks": 8000, "copies": 2}),
            "",
        ),
        (json!({"action": "quantise"}), "grid"),
        (json!({"action": "shuffle"}), "shuffle"),
        (json!({"action": "move", "tick": 4}), "tick"),
        (json!({"action": "legato", "ids": [ids[0], 4000]}), "4000"),
        (json!({"action": "stretch", "factor": -1}), ""),
        (json!({"action": "length"}), "add"),
    ] {
        let mut op = json!({"op": "transform_notes", "pattern": 0, "channel": 0});
        op.as_object_mut()
            .unwrap()
            .extend(command.as_object().unwrap().clone());
        let e = err(&mut d, op);
        assert!(e.contains(says), "{command}: {e}");
    }
    // Only the notes named, and they are what is returned.
    let r = ok(
        &mut d,
        json!({"op": "transform_notes", "pattern": 0, "channel": 0, "action": "mute", "ids": [ids[1]]}),
    );
    assert_eq!(r["ids"], json!([ids[1]]));
    assert!(clip(&d, 0, 0).notes[1].mute && !clip(&d, 0, 0).notes[0].mute);
}

#[test]
fn edit_lane_adds_changes_and_replaces() {
    let mut d = doc();
    let target = format!("1/{}/cutoff", node(&d, 1, "filter"));
    add(&mut d, 0, 0, &[[0, 10, 60, 100]]);
    let lane = |more: Value| {
        let mut op = json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": target});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        op
    };
    let r = ok(
        &mut d,
        lane(
            json!({"add": [{"tick": 0, "value": 400}, [960, 4000, "hold"], {"tick": 1920, "value": 800, "curve": 0.5}]}),
        ),
    );
    assert_eq!(
        points(&d, 0, 0, &target),
        [(0, 400.0, false), (960, 4000.0, true), (1920, 800.0, false)]
    );
    assert_eq!(r["count"], json!(3));
    assert_eq!(r["changed"]["lanes"], json!([r["lane"]]));
    let ids: Vec<u32> = serde_json::from_value(r["ids"].clone()).unwrap();
    ok(
        &mut d,
        lane(
            json!({"set": [{"id": ids[0], "value": 900}, {"id": ids[1], "shape": "line"}], "remove": [ids[2]]}),
        ),
    );
    assert_eq!(
        points(&d, 0, 0, &target),
        [(0, 900.0, false), (960, 4000.0, false)]
    );
    // On one tick the last named stays; a stroke drops what was under it.
    ok(&mut d, lane(json!({"add": [[10, 500], [10, 600]]})));
    assert_eq!(points(&d, 0, 0, &target)[1], (10, 600.0, false));
    ok(
        &mut d,
        lane(json!({"replace": [0, 960], "add": [[100, 700]]})),
    );
    assert_eq!(
        points(&d, 0, 0, &target),
        [(100, 700.0, false), (960, 4000.0, false)]
    );
    ok(&mut d, lane(json!({"off": true})));
    assert!(d.model().patterns[0].tracks[0].lanes.as_ref().unwrap().list[0].off);
    for (more, says) in [
        (json!({"add": [[0, 1e9]]}), "value"),
        (json!({"add": [[0, "x"]]}), "value"),
        (json!({"add": [[15360, 500]]}), "15360"),
        (json!({"add": [[0, 500, 2]]}), "curve"),
        (json!({"set": [{"id": 9999, "value": 500}]}), "9999"),
        (json!({"remove": [9999]}), "9999"),
        (json!({"target": "1/nope/cutoff", "add": [[0, 1]]}), "nope"),
        (json!({"target": "speed", "add": [[0, 1]]}), "speed"),
        (json!({"target": "1/x", "add": [[0, 1]]}), "1/x"),
        (json!({"points": []}), "points"),
        (json!({"replace": [5]}), "replace"),
    ] {
        let e = err(&mut d, lane(more.clone()));
        assert!(e.contains(says), "{more}: {e}");
    }
    // Without points it is gone, and nothing is written.
    ok(&mut d, lane(json!({"replace": [0, 15360]})));
    assert!(d.model().patterns[0].tracks[0].lanes.is_none());
    assert!(json_of(&d.song())["data"]["patterns"][0]["tracks"][0]
        .get("lanes")
        .is_none());
}

#[test]
fn clear_lane_works_on_a_pattern_or_on_the_whole_track() {
    let mut d = doc();
    for _ in 0..2 {
        ok(&mut d, json!({"op": "duplicate_pattern", "pattern": 0}));
    }
    for p in 0..3 {
        for target in ["volume", "pan"] {
            ok(
                &mut d,
                json!({"op": "edit_lane", "pattern": p, "channel": 1, "target": target, "add": [[0, 0.5]]}),
            );
        }
    }
    let r = ok(
        &mut d,
        json!({"op": "clear_lane", "pattern": 1, "channel": 1, "target": "volume"}),
    );
    assert_eq!(r["removed"], json!(1));
    let r = ok(
        &mut d,
        json!({"op": "clear_lane", "channel": 1, "target": "volume"}),
    );
    assert_eq!(r["removed"], json!(2));
    assert_eq!(points(&d, 2, 1, "pan").len(), 1);
    d.undo();
    assert_eq!(points(&d, 2, 1, "volume").len(), 1);
}

#[test]
fn a_track_moves_64_parameters_of_an_instrument_at_most() {
    let mut d = doc();
    // An instrument with more parameters than that.
    let r = d.targets(0, Some(1)).unwrap();
    let all: Vec<String> = r
        .iter()
        .flat_map(|g| &g.targets)
        .map(|t| t.target.clone())
        .filter(|t| t.starts_with("1/"))
        .collect();
    assert!(all.len() > 64, "{} parameters", all.len());
    ok(&mut d, json!({"op": "new_pattern"}));
    ok(&mut d, json!({"op": "new_pattern"}));
    for (i, t) in all.iter().enumerate().take(64) {
        let op = json!({"op": "edit_lane", "pattern": i / 32, "channel": 0, "target": t, "add": [[0, value_of(&d, t)]]});
        ok(&mut d, op);
    }
    let v = value_of(&d, &all[64]);
    let e = err(
        &mut d,
        json!({"op": "edit_lane", "pattern": 2, "channel": 0, "target": all[64], "add": [[0, v]]}),
    );
    assert!(e.contains("64"), "{e}");
    // One that is there already may go into another pattern.
    let v = value_of(&d, &all[0]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 2, "channel": 0, "target": all[0], "add": [[0, v]]}),
    );
    let e = err(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 1]]}),
    );
    assert!(e.contains("32"), "{e}");
}

fn value_of(d: &NativeDoc, target: &str) -> f32 {
    d.targets(0, Some(1))
        .unwrap()
        .iter()
        .flat_map(|g| &g.targets)
        .find(|t| t.target == target)
        .unwrap()
        .base
}

#[test]
fn the_mix_is_edited_field_by_field() {
    let mut d = doc();
    let r = ok(
        &mut d,
        json!({"op": "set_strip", "channel": 1, "volume": 0.5}),
    );
    assert_eq!(r["changed"]["strips"], json!([1]));
    ok(&mut d, json!({"op": "set_strip", "channel": 1, "pan": -1}));
    ok(
        &mut d,
        json!({"op": "set_output", "level": 0.5, "limiter": true}),
    );
    ok(
        &mut d,
        json!({"op": "set_meter", "rows_per_beat": 6, "rows_per_bar": 18}),
    );
    let usual = json!({"reverb": 1, "chorus": 1, "style": "hall", "decay": 1.9, "predelay": 14, "tone": 9000});
    assert_eq!(d.mix()["returns"], usual);
    let r = ok(
        &mut d,
        json!({"op": "set_returns", "reverb": 0.25, "style": "plate"}),
    );
    assert_eq!(r["changed"]["mix"], json!(true));
    ok(&mut d, json!({"op": "set_returns", "decay": 4}));
    let m = d.mix();
    let set = json!({"reverb": 0.25, "chorus": 1, "style": "plate", "decay": 4, "predelay": 14, "tone": 9000});
    assert_eq!(m["returns"], set);
    // It is in the file, and read from it.
    let file = json_of(&d.song());
    assert_eq!(file["data"]["studio"]["returns"], set);
    assert_eq!(
        m["tracks"][1],
        json!({"volume": 0.5, "pan": -1, "reverb": 0, "chorus": 0})
    );
    assert_eq!(
        m["tracks"][0],
        json!({"volume": 1, "pan": 0, "reverb": 0, "chorus": 0})
    );
    assert_eq!(m["output"], json!({"level": 0.5, "limiter": true}));
    assert_eq!(
        (&m["rows_per_beat"], &m["rows_per_bar"]),
        (&json!(6), &json!(18))
    );
    assert_eq!(d.info()["rows_per_beat"], json!(6));
    // Back to what it was: nothing is left in the file.
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 1, "volume": 1, "pan": 0}),
    );
    ok(&mut d, json!({"op": "set_output", "off": true}));
    ok(&mut d, json!({"op": "set_returns", "off": true}));
    assert_eq!(d.mix()["returns"], usual);
    ok(
        &mut d,
        json!({"op": "set_meter", "rows_per_beat": 4, "rows_per_bar": 16}),
    );
    assert!(json_of(&d.song())["data"].get("studio").is_none());
    for (op, says) in [
        (
            json!({"op": "set_strip", "channel": 1, "volume": 2.1}),
            "volume",
        ),
        (
            json!({"op": "set_strip", "channel": 9, "volume": 1}),
            "track 9",
        ),
        (
            json!({"op": "set_strip", "channel": 1, "width": 1}),
            "width",
        ),
        (
            json!({"op": "set_strip", "channel": 1, "volume": "loud"}),
            "volume",
        ),
        (json!({"op": "set_output", "level": 5}), "level"),
        (json!({"op": "set_returns", "reverb": 2.5}), "reverb"),
        (json!({"op": "set_returns", "style": "cave"}), "plate"),
        (json!({"op": "set_returns", "wet": 1}), "wet"),
        (json!({"op": "set_returns"}), "set_returns needs"),
        (
            json!({"op": "set_meter", "rows_per_beat": 0, "rows_per_bar": 4}),
            "rows_per_beat",
        ),
        (
            json!({"op": "set_meter", "rows_per_beat": 4, "rows_per_bar": 257}),
            "rows_per_bar",
        ),
    ] {
        let e = err(&mut d, op.clone());
        assert!(e.contains(says), "{op}: {e}");
    }
    // A pattern's own meter, and back to the song's.
    ok(
        &mut d,
        json!({"op": "set_meter", "pattern": 0, "rows_per_beat": 4, "rows_per_bar": 12}),
    );
    let p = &d.patterns()["patterns"][0];
    assert_eq!(
        (&p["rows_per_bar"], &p["own_meter"]),
        (&json!(12), &json!(true))
    );
    ok(&mut d, json!({"op": "set_meter", "pattern": 0}));
    assert_eq!(d.patterns()["patterns"][0]["own_meter"], json!(false));
}

#[test]
fn how_an_instrument_is_played() {
    let mut d = doc();
    let none = d.play_settings(1).unwrap();
    assert!(!none.own);
    assert_eq!((none.playing.gain, none.playing.dynamics), (1.0, 0.5));
    let voices = PatchDoc::from_json(&patch("Lead")).unwrap().voice_count();
    assert_eq!(none.playing.polyphony, voices);
    let r = ok(
        &mut d,
        json!({"op": "set_playing", "instrument": 1, "gain": 0.7}),
    );
    assert!(r["changed"].is_object());
    let own = d.play_settings(1).unwrap();
    assert!(own.own);
    assert_eq!(own.playing.gain, 0.7);
    // What was not named stays what it was.
    assert_eq!(own.playing.dynamics, none.playing.dynamics);
    assert_eq!(own.playing.polyphony, none.playing.polyphony);
    ok(
        &mut d,
        json!({"op": "set_playing", "instrument": 1, "mono": true, "vibrato": {"depth": 0.3}}),
    );
    let own = d.play_settings(1).unwrap();
    assert!(own.playing.mono);
    assert_eq!((own.playing.gain, own.playing.vibrato.depth), (0.7, 0.3));
    // The patch around it is the same.
    let text = d.patch_json(1).unwrap();
    let doc = PatchDoc::from_json(&text).unwrap();
    assert_eq!(
        doc.validate(),
        PatchDoc::from_json(&patch("Lead")).unwrap().validate()
    );
    ok(
        &mut d,
        json!({"op": "set_playing", "instrument": 1, "off": true}),
    );
    assert!(!d.play_settings(1).unwrap().own);
    for (more, says) in [
        (json!({"gain": 17}), "gain"),
        (json!({"polyphony": 33}), "polyphony"),
        (json!({"polyphony": 0}), "polyphony"),
        (json!({"volume": 1}), "volume"),
        (json!({"glide": 11}), "glide"),
        (json!({"transpose": 49}), "transpose"),
        (json!({"vibrato": {"rat": 1}}), "rat"),
        (json!({"mono": 3}), "mono"),
    ] {
        let mut op = json!({"op": "set_playing", "instrument": 1});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let e = err(&mut d, op);
        assert!(e.contains(says), "{more}: {e}");
    }
    let e = err(
        &mut d,
        json!({"op": "set_playing", "instrument": 9, "gain": 1}),
    );
    assert!(e.contains("has no patch"), "{e}");
}

#[test]
fn a_views_state_is_no_edit() {
    let mut d = doc();
    let (rev, modified) = (d.revision(), d.is_modified());
    ok(
        &mut d,
        json!({"op": "set_ui", "key": "roll", "value": {"x": [1, 2.5, null]}}),
    );
    assert_eq!(
        (d.revision(), d.is_modified(), d.can_undo()),
        (rev, modified, false)
    );
    assert_eq!(d.ui("roll").unwrap()["x"][1], json!(2.5));
    assert_eq!(
        ok(&mut d, json!({"op": "ui", "key": "roll"}))["x"][0],
        json!(1)
    );
    assert_eq!(ok(&mut d, json!({"op": "ui", "key": "other"})), Value::Null);
    // Undo of something else does not take it away.
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 0, "volume": 0.5}),
    );
    ok(&mut d, json!({"op": "set_ui", "key": "roll", "value": 7}));
    d.undo();
    assert_eq!(d.ui("roll"), Some(&json!(7)));
    err(
        &mut d,
        json!({"op": "set_ui", "key": "big", "value": "x".repeat(70_000)}),
    );
    ok(&mut d, json!({"op": "set_ui", "key": "roll"}));
    assert_eq!(d.ui("roll"), None);
    assert!(json_of(&d.song())["data"].get("studio").is_none());
}

// ----- the operations there were before -------------------------------------------------------

#[test]
fn rows_move_notes_and_points_with_them() {
    let mut d = doc();
    add(
        &mut d,
        0,
        0,
        &[
            [0, 2400, 60, 100],
            [480, 10, 62, 100],
            [500, 10, 64, 100],
            [15200, 10, 65, 100],
        ],
    );
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 1], [490, 0.5], [15300, 0.2]]}),
    );
    let before = d.song();
    let r = ok(
        &mut d,
        json!({"op": "insert_row", "pattern": 0, "row": 2, "count": 1}),
    );
    assert_eq!(
        notes(&d, 0, 0),
        [[0, 2400, 60, 100], [720, 10, 62, 100], [740, 10, 64, 100]]
    );
    assert_eq!(
        points(&d, 0, 0, "volume"),
        [(0, 1.0, false), (730, 0.5, false)]
    );
    assert_eq!((&r["notes"], &r["points"]), (&json!(1), &json!(1)));
    d.undo();
    assert!(same_song(&d.song(), &before));
    let r = ok(
        &mut d,
        json!({"op": "delete_row", "pattern": 0, "row": 2, "count": 1}),
    );
    assert_eq!(notes(&d, 0, 0), [[0, 2400, 60, 100], [14960, 10, 65, 100]]);
    assert_eq!((&r["notes"], &r["points"]), (&json!(2), &json!(1)));
    // Another track is not touched.
    let rev = clip(&d, 0, 0).rev;
    ok(
        &mut d,
        json!({"op": "delete_row", "pattern": 0, "row": 0, "count": 4, "channel": 1}),
    );
    assert_eq!(clip(&d, 0, 0).rev, rev);
    // Rows taken from under a long note bring the next one of its pitch into it.
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 480, 60, 100], [960, 100, 60, 90]]);
    ok(
        &mut d,
        json!({"op": "delete_row", "pattern": 0, "row": 1, "count": 3}),
    );
    assert_eq!(notes(&d, 0, 0), [[0, 240, 60, 100], [240, 100, 60, 90]]);
}

#[test]
fn transpose_counts_cells_and_notes() {
    let mut d = doc();
    add(
        &mut d,
        0,
        1,
        &[[0, 10, 60, 100], [240, 10, 127, 100], [480, 10, 60, 100]],
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 60, "instrument": 1}),
    );
    let r = ok(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "row0": 0, "row1": 0, "semitones": 2}),
    );
    assert_eq!(r["count"], json!(2));
    assert_eq!(notes(&d, 0, 1)[0][2], 62);
    let e = err(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "semitones": 1}),
    );
    assert!(e.contains("G-9") && e.contains("tick 240"), "{e}");
    let r = ok(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "semitones": 1, "clamp": true}),
    );
    assert_eq!(r["count"], json!(3));
    let r = ok(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "semitones": 1, "clamp": true, "instrument": 2}),
    );
    assert_eq!(r["count"], json!(0));
}

#[test]
fn clear_range_takes_the_notes_and_leaves_the_lanes() {
    let mut d = doc();
    let fill = |d: &mut NativeDoc| {
        add(
            d,
            0,
            0,
            &[[0, 1000, 60, 100], [240, 10, 62, 100], [480, 10, 64, 100]],
        );
        ok(
            d,
            json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 1], [250, 0.5]]}),
        );
    };
    fill(&mut d);
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 1, "row1": 1}),
    );
    assert_eq!(notes(&d, 0, 0), [[0, 1000, 60, 100], [480, 10, 64, 100]]);
    assert_eq!(points(&d, 0, 0, "volume").len(), 2);
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 1, "row1": 63, "columns": ["lanes"]}),
    );
    assert_eq!(
        (notes(&d, 0, 0).len(), points(&d, 0, 0, "volume").len()),
        (2, 1)
    );
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "columns": ["note"]}),
    );
    assert_eq!(notes(&d, 0, 0).len(), 2, "only the cells' notes");
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "columns": ["clip", "lanes"]}),
    );
    assert!(clip(&d, 0, 0).notes.is_empty(), "the clip stays");
    assert!(d.model().patterns[0].tracks[0].lanes.is_none());
    err(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "columns": ["clips"]}),
    );
}

#[test]
fn a_shorter_pattern_asks_first() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 15360, 60, 100], [4000, 10, 62, 100]]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 1, "target": "pan", "add": [[0, 1], [5000, 0.5], [5001, 0]]}),
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 20, "channel": 2, "note": 60, "instrument": 1}),
    );
    let rev = d.revision();
    let r = ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16, "dry": true}),
    );
    assert_eq!(
        r["would_cut"],
        json!({"cells": 1, "notes": 1, "points": 2, "tracks": 3})
    );
    assert_eq!(d.revision(), rev);
    err(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16}),
    );
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "channel": 2}),
    );
    let e = err(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16}),
    );
    assert!(e.contains("1 note and 2 points on 2 tracks"), "{e}");
    let before = d.song();
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16, "force": true}),
    );
    assert_eq!(notes(&d, 0, 0), [[0, 15360, 60, 100]]);
    assert_eq!(points(&d, 0, 1, "pan").len(), 1);
    d.undo();
    assert!(same_song(&d.song(), &before));
    // Nothing behind the end: no question. (The long note only rings over it.)
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 32}),
    );
}

#[test]
fn patterns_and_tracks_carry_clips() {
    let mut d = doc();
    let ids = add(&mut d, 0, 3, &[[0, 10, 60, 100]]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 3, "target": "volume", "add": [[0, 1]]}),
    );
    ok(&mut d, json!({"op": "duplicate_pattern", "pattern": 0}));
    assert_eq!(notes(&d, 1, 3), notes(&d, 0, 3));
    let copy = clip(&d, 1, 3);
    assert!(copy.notes[0].id != ids[0] && copy.rev != clip(&d, 0, 3).rev);
    let mut all = numbers_of(&d.song());
    let count = all.len();
    all.sort_unstable();
    all.dedup();
    // (Ids and revs count apart: the notes' and points' must differ among themselves.)
    assert!(all.len() + 2 >= count);
    let e = err(&mut d, json!({"op": "set_channels", "count": 3}));
    assert!(!e.is_empty());
    ok(
        &mut d,
        json!({"op": "set_channels", "count": 3, "force": true}),
    );
    d.undo();
    assert_eq!(notes(&d, 1, 3).len(), 1);
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 1, "pattern": 1}),
    );
    ok(&mut d, json!({"op": "delete_pattern", "pattern": 0}));
    d.undo();
    assert_eq!(clip(&d, 0, 3).notes[0].id, ids[0]);
}

#[test]
fn a_clip_is_a_use_of_its_instrument() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 10, 60, 100], [10, 10, 62, 100]]);
    let uses = |d: &NativeDoc| d.instruments()["instruments"][0]["uses"].clone();
    assert_eq!(uses(&d), json!(1));
    let e = err(&mut d, json!({"op": "remove_instrument", "instrument": 1}));
    assert!(e.contains("used by 1 clip ("), "{e}");
    ok(
        &mut d,
        json!({"op": "remove_instrument", "instrument": 1, "force": true}),
    );
    let problems = d.validate().join("\n");
    assert!(
        problems.contains("plays instrument 1, an empty slot"),
        "{problems}"
    );
}

#[test]
fn lanes_follow_to_the_matching_nodes_of_another_instrument() {
    let mut d = doc();
    // The same patch with other node ids.
    let from = node(&d, 1, "filter");
    let text = patch("Other").replace(&from, "0c0c0c0c-1111-4222-8333-444455556666");
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 2, "patch_json": text}),
    );
    let to = node(&d, 2, "filter");
    assert_ne!(from, to);
    add(&mut d, 0, 0, &[[0, 10, 60, 100]]);
    let lane = |d: &mut NativeDoc, t: String, v: f32| {
        ok(
            d,
            json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": t, "add": [[0, v]]}),
        );
    };
    lane(&mut d, format!("1/{from}/cutoff"), 500.0);
    lane(&mut d, "volume".to_owned(), 0.5);
    let r = ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 0, "instrument": 2}),
    );
    assert_eq!(
        points(&d, 0, 0, &format!("2/{to}/cutoff")),
        [(0, 500.0, false)],
        "{r}"
    );
    assert_eq!(points(&d, 0, 0, "volume").len(), 1);
    assert_eq!(r["lanes"]["moved"].as_array().unwrap().len(), 1, "{r}");
    assert!(d.validate().is_empty(), "{:?}", d.validate());
    d.undo();
    assert_eq!(points(&d, 0, 0, &format!("1/{from}/cutoff")).len(), 1);
    // Another patch in the same slot.
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": text}),
    );
    assert_eq!(points(&d, 0, 0, &format!("1/{to}/cutoff")).len(), 1, "{r}");
    assert_eq!(r["lanes"]["moved"].as_array().unwrap().len(), 1, "{r}");
    d.undo();
    assert_eq!(points(&d, 0, 0, &format!("1/{from}/cutoff")).len(), 1);
}

#[test]
fn a_lane_that_finds_no_place_stays_and_says_so() {
    let mut d = doc();
    let filters: Vec<String> = d.instrument(1).unwrap()["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["type"] == "filter")
        .map(|n| n["id"].as_str().unwrap().to_owned())
        .collect();
    let [a, b] = &filters[..] else {
        panic!("{filters:?}")
    };
    add(&mut d, 0, 0, &[[0, 10, 60, 100]]);
    for (id, v) in [(a, 500), (b, 600)] {
        ok(
            &mut d,
            json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": format!("1/{id}/cutoff"), "add": [[0, v]]}),
        );
    }
    // A patch whose first filter is the old second one, and one with a single filter.
    let ids = |list: &[&str]| {
        let mut p = PatchDoc::from_json(&d.patch_json(1).unwrap()).unwrap();
        for id in [a, b] {
            p.apply(&json!({"op": "remove_node", "id": id})).unwrap();
        }
        let mut text = p.to_json();
        for id in list {
            let mut p = PatchDoc::from_json(&text).unwrap();
            let new = p
                .apply(&json!({"op": "add_node", "type": "filter"}))
                .unwrap();
            text = p.to_json().replace(new["id"].as_str().unwrap(), id);
        }
        text
    };
    let other = "0c0c0c0c-1111-4222-8333-444455556666";
    let (two, one) = (ids(&[b, other]), ids(&[other]));
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": two}),
    );
    assert_eq!(
        r["lanes"]["left"][0]["target"],
        json!(format!("1/{a}/cutoff")),
        "{r}"
    );
    assert_eq!(
        points(&d, 0, 0, &format!("1/{b}/cutoff")),
        [(0, 600.0, false)]
    );
    assert_eq!(points(&d, 0, 0, &format!("1/{a}/cutoff")).len(), 1);
    assert_eq!(d.validate().len(), 1, "{:?}", d.validate());
    d.undo();
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": one}),
    );
    assert_eq!(
        points(&d, 0, 0, &format!("1/{other}/cutoff")),
        [(0, 500.0, false)],
        "{r}"
    );
    assert_eq!(r["lanes"]["left"].as_array().unwrap().len(), 1, "{r}");
}

#[test]
fn a_block_carries_notes_and_lanes() {
    let mut d = doc();
    add(
        &mut d,
        0,
        0,
        &[[0, 1000, 60, 100], [250, 10, 62, 90], [480, 10, 64, 80]],
    );
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 1], [250, 0.5, "hold"]]}),
    );
    let copy = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "row0": 1, "row1": 2, "channel0": 0, "channel1": 1}),
    );
    assert_eq!(
        copy["notes"],
        json!([{"channel": 0, "instrument": 1, "stride": 5, "notes": [10, 10, 62, 90, 0, 240, 10, 64, 80, 0]}])
    );
    assert_eq!(copy["lanes"][0]["points"], json!([10, 0.5, 1, 0]));
    // Cells alone look as they always did.
    let plain = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "channel": 2}),
    );
    assert!(plain.get("notes").is_none() && plain.get("lanes").is_none());
    // Onto an empty track: a clip.
    let r = ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 10, "channel": 2, "cells": copy}),
    );
    assert_eq!(notes(&d, 0, 2), [[2410, 10, 62, 90], [2640, 10, 64, 80]]);
    assert_eq!(points(&d, 0, 2, "volume"), [(2410, 0.5, true)]);
    assert_eq!(
        (&r["notes"], &r["rows"], &r["clipped"]),
        (&json!(2), &json!(2), &json!(false))
    );
    // Over a clip: what starts in the rows is replaced, with mix it stays.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 2, "add": [[2400, 5, 70, 1], [2700, 5, 71, 1]]}),
    );
    let mut mixed = NativeDoc::from_song(d.song()).unwrap();
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 10, "channel": 2, "cells": copy}),
    );
    assert_eq!(notes(&d, 0, 2), [[2410, 10, 62, 90], [2640, 10, 64, 80]]);
    ok(
        &mut mixed,
        json!({"op": "paste", "pattern": 0, "row": 10, "channel": 2, "cells": copy, "mode": "mix"}),
    );
    assert_eq!(notes(&mixed, 0, 2).len(), 4);
    // Over the end.
    let r = ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 63, "channel": 3, "cells": copy}),
    );
    assert_eq!(notes(&d, 0, 3).len(), 1);
    assert_eq!(r["clipped"], json!(true));
}

#[test]
fn a_block_becomes_what_the_track_is() {
    let mut d = doc();
    add(
        &mut d,
        0,
        0,
        &[
            [0, 240, 60, 127],
            [240, 240, 64, 64],
            [240, 240, 67, 64],
            [500, 100, 65, 127],
        ],
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 40, "channel": 1, "note": 50, "instrument": 2}),
    );
    let copy = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "row0": 0, "row1": 3, "channel": 0}),
    );
    // Notes on a track of cells.
    let r = ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 8, "channel": 1, "cells": copy}),
    );
    assert!(d.model().patterns[0].tracks[1].clip.is_none());
    let numbers = |d: &NativeDoc, r: usize| d.cell_numbers(0, r, 1).unwrap();
    assert_eq!(&numbers(&d, 8)[..3], [60, 1, 0]);
    assert_eq!(
        &numbers(&d, 9)[..3],
        [67, 1, 129],
        "the highest of a chord: {r}"
    );
    assert_eq!(r["dropped"], json!(1), "{r}");
    assert_eq!(numbers(&d, 40)[0], 50);
    // Cells on a clip: notes of the clip's instrument; the song's effects stay cells.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 41, "channel": 1, "note": "off", "effect": "F", "param": 3}),
    );
    let copy = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "row0": 40, "row1": 43, "channel": 1}),
    );
    let r = ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 20, "channel": 0, "cells": copy}),
    );
    assert!(
        notes(&d, 0, 0).contains(&[4800, 240, 50, 127]),
        "{:?} {r}",
        notes(&d, 0, 0)
    );
    assert_eq!(clip(&d, 0, 0).instrument, 1);
    assert_eq!(d.cell_numbers(0, 21, 0).unwrap(), [0, 0, 0, 15, 3, 0, 0]);
    assert_eq!(d.cell_numbers(0, 20, 0).unwrap(), [0; 7]);
}

#[test]
fn live_edits_say_rebuild_and_song_edits_say_what() {
    use cubed_tracker::native::edit::SongEdit;
    let mut d = doc();
    add(&mut d, 0, 1, &[[0, 10, 60, 100]]);
    assert!(
        d.live_edits().is_none(),
        "an old player builds the song again"
    );
    let edits = d.song_edits().unwrap();
    match &edits[..] {
        [SongEdit::Clip {
            pattern: 0,
            channel: 1,
            clip: Some(c),
        }] => {
            assert!(
                Arc::ptr_eq(c, &clip(&d, 0, 1)),
                "the same block, not a copy"
            )
        }
        other => panic!("{other:?}"),
    }
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 2, "volume": 0.5}),
    );
    assert!(matches!(
        &d.song_edits().unwrap()[..],
        [SongEdit::Strip { channel: 2, strip }] if strip.volume == 0.5
    ));
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 1, "target": "pan", "add": [[0, 1]]}),
    );
    assert!(matches!(
        &d.song_edits().unwrap()[..],
        [SongEdit::Lanes { lanes: Some(_), .. }]
    ));
    d.undo();
    assert!(matches!(
        &d.song_edits().unwrap()[..],
        [SongEdit::Lanes { lanes: None, .. }]
    ));
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 60}),
    );
    assert_eq!(d.live_edits().unwrap().len(), 1);
}

#[test]
fn how_it_plays_and_its_sound_are_edited_side_by_side() {
    let mut d = doc();
    let filter = node(&d, 1, "filter");
    let sound = |d: &mut NativeDoc, v: f64| {
        ok(
            d,
            json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": filter, "key": "cutoff", "value": v}}),
        );
    };
    let look = |d: &NativeDoc| {
        let text = d.patch_json(1).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        let p = PatchDoc::from_json(&text).unwrap();
        (
            p.get_param(&filter, "cutoff").unwrap().as_f64().unwrap(),
            v["playing"]["gain"].clone(),
        )
    };
    let start = look(&d);
    sound(&mut d, 700.0);
    ok(
        &mut d,
        json!({"op": "set_playing", "instrument": 1, "gain": 0.7}),
    );
    assert_eq!(look(&d), (700.0, json!(0.7)));
    sound(&mut d, 900.0);
    assert_eq!(
        look(&d),
        (900.0, json!(0.7)),
        "an edit of the sound keeps it"
    );
    assert_eq!(d.play_settings(1).unwrap().playing.gain, 0.7);
    ok(
        &mut d,
        json!({"op": "set_playing", "instrument": 1, "gain": 0.2}),
    );
    d.undo();
    assert_eq!(look(&d), (900.0, json!(0.7)));
    assert_eq!(d.play_settings(1).unwrap().playing.gain, 0.7);
    d.undo();
    assert_eq!(look(&d), (700.0, json!(0.7)));
    d.undo();
    assert_eq!(look(&d), (700.0, Value::Null));
    d.undo();
    assert_eq!(look(&d), start);
    for _ in 0..4 {
        d.redo();
    }
    assert_eq!(look(&d), (900.0, json!(0.2)));
    // A copy has its own.
    let r = ok(&mut d, json!({"op": "copy_instrument", "from": 1}));
    let n = r["instrument"].as_u64().unwrap() as usize;
    ok(
        &mut d,
        json!({"op": "set_playing", "instrument": n, "gain": 3}),
    );
    assert_eq!(d.play_settings(1).unwrap().playing.gain, 0.2);
    assert_eq!(d.play_settings(n).unwrap().playing.gain, 3.0);
}

#[test]
fn a_patch_that_says_how_loud_it_plays_leaves_the_slots_volume() {
    let mut p: Value = serde_json::from_str(&patch("Loud")).unwrap();
    p["synthState"]["instrumentGain"] = json!(0.25);
    let mut d = doc();
    let r = ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": p.to_string()}),
    );
    assert_eq!(r["volume"], json!(0.25), "{r}");
    p["playing"] = json!({"gain": 1.5});
    let r = ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": p.to_string()}),
    );
    assert_eq!(r["volume"], json!(1.0), "{r}");
    // One that cannot be read says so.
    p["playing"] = json!({"gain": "loud"});
    p["kit"] = json!([]);
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 2, "patch_json": p.to_string()}),
    );
    let warnings = r["warnings"].to_string();
    assert!(
        warnings.contains("playing") && warnings.contains("kit"),
        "{warnings}"
    );
    assert!(
        d.validate()
            .join("\n")
            .contains("instrument 2: its \"playing\" cannot be read"),
        "{:?}",
        d.validate()
    );
    assert!(!d.play_settings(2).unwrap().own);
    assert!(d.play_settings(2).unwrap().problem.is_some());
}

#[test]
fn a_choice_moves_in_steps() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 10, 60, 100]]);
    let all = d.targets(0, Some(1)).unwrap();
    let choice = all
        .iter()
        .flat_map(|g| &g.targets)
        .find(|t| t.step && t.options.len() > 1)
        .expect("a choice");
    let lane = |more: Value| {
        let mut op =
            json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": choice.target});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        op
    };
    ok(
        &mut d,
        lane(json!({"add": [[0, choice.options[1]], [240, 0]]})),
    );
    assert_eq!(
        points(&d, 0, 0, &choice.target),
        [(0, 1.0, true), (240, 0.0, true)]
    );
    assert!(err(&mut d, lane(json!({"add": [[0, 0.5]]}))).contains("whole"));
    assert!(err(&mut d, lane(json!({"add": [[0, "nonsense"]]}))).contains("nonsense"));
    assert!(err(&mut d, lane(json!({"add": [[0, 1, 0.5]]}))).contains("steps"));
    let curve = d
        .lane_curve((0, 0), &choice.target.parse_target(), (0, 480), 5)
        .unwrap();
    assert_eq!(curve, [1.0, 1.0, 0.0, 0.0, 0.0]);
}

trait ParseTarget {
    fn parse_target(&self) -> cubed_tracker::native::Target;
}

impl ParseTarget for String {
    fn parse_target(&self) -> cubed_tracker::native::Target {
        cubed_tracker::native::Target::parse(self).unwrap()
    }
}

#[test]
fn a_pasted_parameter_lane_finds_the_instrument_that_is_there() {
    let mut d = doc();
    let from = node(&d, 1, "filter");
    let text = patch("Other").replace(&from, "0c0c0c0c-1111-4222-8333-444455556666");
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 2, "patch_json": text}),
    );
    let to = node(&d, 2, "filter");
    add(&mut d, 0, 0, &[[0, 10, 60, 100]]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": format!("1/{from}/cutoff"), "add": [[0, 500], [250, 600]]}),
    );
    let copy = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "row0": 0, "row1": 3, "channel": 0}),
    );
    // Onto an empty track: the same instrument, the same lane.
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 4, "channel": 1, "cells": copy}),
    );
    assert_eq!(
        points(&d, 0, 1, &format!("1/{from}/cutoff")),
        [(960, 500.0, false), (1210, 600.0, false)]
    );
    // Onto a clip of another one: its own filter.
    ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 2, "instrument": 2}),
    );
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 0, "channel": 2, "cells": copy}),
    );
    assert_eq!(points(&d, 0, 2, &format!("2/{to}/cutoff")).len(), 2);
    assert_eq!(clip(&d, 0, 2).instrument, 2);
    // Onto cells: the notes as cells, the lane as it is.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 60, "channel": 3, "note": 60, "instrument": 1}),
    );
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 0, "channel": 3, "cells": copy}),
    );
    assert_eq!(points(&d, 0, 3, &format!("1/{from}/cutoff")).len(), 2);
    assert!(d.validate().is_empty(), "{:?}", d.validate());
    // A block from somewhere else with a parameter that is not here: it is counted.
    let mut other = copy.clone();
    other["lanes"][0]["target"] = json!("1/nope/cutoff");
    let r = ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 8, "channel": 1, "cells": other}),
    );
    assert_eq!(r["dropped"], json!(1), "{r}");
    // Junk is refused whole.
    for (path, junk) in [
        ("/notes/0/notes/0", json!(-1)),
        ("/notes/0/notes", json!([1, 2, 3])),
        ("/notes/0/channel", json!(5)),
        ("/notes/0/instrument", json!(0)),
        ("/lanes/0/target", json!("x")),
        ("/lanes/0/points/0", json!(1e300)),
        ("/lanes/0/points", json!([0, 1])),
    ] {
        let mut bad = copy.clone();
        *bad.pointer_mut(path).unwrap() = junk;
        err(
            &mut d,
            json!({"op": "paste", "pattern": 0, "row": 8, "channel": 1, "cells": bad}),
        );
    }
}

#[test]
fn an_open_group_can_be_refused_inside_and_undone_whole() {
    let mut d = doc();
    let ids = add(&mut d, 0, 0, &[[0, 100, 60, 100]]);
    let before = d.song();
    ok(&mut d, json!({"op": "begin_group"}));
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": ids[0], "vel": 5}]}),
    );
    ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 0, "instrument": 2}),
    );
    let middle = d.song();
    err(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": ids[0], "vel": 6}]},
            {"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": 12345, "vel": 6}]},
        ]}),
    );
    assert!(same_song(&d.song(), &middle));
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "remove": [ids[0]]}),
    );
    ok(&mut d, json!({"op": "end_group"}));
    let after = d.song();
    d.undo();
    assert!(same_song(&d.song(), &before));
    d.redo();
    assert!(same_song(&d.song(), &after));
}
