//! What a view reads.

use super::*;

#[test]
fn revs_say_what_changed() {
    let mut d = doc();
    assert_eq!(d.revs(0).unwrap(), [0; 8]);
    add(&mut d, 0, 1, &[[0, 10, 60, 100]]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 1, "target": "pan", "add": [[0, 0]]}),
    );
    let one = d.revs(0).unwrap();
    assert!(one[2] > 0 && one[3] > 0 && one[2] != one[3]);
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 1, "add": [[50, 10, 60]]}),
    );
    let two = d.revs(0).unwrap();
    assert_eq!(one[3], two[3]);
    assert_ne!(one[2], two[2]);
    d.undo();
    assert_eq!(
        d.revs(0).unwrap(),
        one,
        "undo brings the content and its number back"
    );
    d.redo();
    assert_eq!(d.revs(0).unwrap(), two);
    assert!(d.revs(3).is_err());
}

#[test]
fn a_tracks_notes_come_flat() {
    let mut d = doc();
    let ids = add(&mut d, 0, 2, &[[240, 120, 64, 90], [0, 240, 60, 100]]);
    let v = ok(
        &mut d,
        json!({"op": "track_notes", "pattern": 0, "channel": 2}),
    );
    assert_eq!(v["kind"], json!("clip"));
    assert_eq!(
        (&v["stride"], &v["count"], &v["ticks"], &v["beyond"]),
        (&json!(6), &json!(2), &json!(15360), &json!(0))
    );
    assert_eq!(
        v["notes"],
        json!([ids[1], 0, 240, 60, 100, 0, ids[0], 240, 120, 64, 90, 0])
    );
    assert_eq!(v["rev"], json!(d.revs(0).unwrap()[4]));
    let v = ok(
        &mut d,
        json!({"op": "track_notes", "pattern": 0, "channel": 1}),
    );
    assert_eq!(
        (&v["kind"], &v["count"], &v["instrument"]),
        (&json!("empty"), &json!(0), &Value::Null)
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 2, "channel": 1, "note": 65, "instrument": 2}),
    );
    let v = ok(
        &mut d,
        json!({"op": "track_notes", "pattern": 0, "channel": 1}),
    );
    assert_eq!((&v["kind"], &v["instrument"]), (&json!("cells"), &json!(2)));
    assert_eq!(v["notes"], json!([0, 480, 14880, 65, 127, 0]));
}

#[test]
fn lanes_come_with_a_scale() {
    let mut d = doc();
    let filter = node(&d, 1, "filter");
    add(&mut d, 0, 0, &[[0, 10, 60, 100]]);
    let target = format!("1/{filter}/cutoff");
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": target, "add": [[0, 400], [960, 4000, "hold"]]}),
    );
    let v = ok(&mut d, json!({"op": "lanes", "pattern": 0, "channel": 0}));
    assert_eq!(v["rev"], json!(d.revs(0).unwrap()[1]));
    let l = &v["lanes"][0];
    let name = l["name"].as_str().unwrap();
    assert!(name.contains(" · Cutoff"), "{name}");
    assert_eq!(
        (&l["target"], &l["unit"], &l["curve"], &l["step"], &l["off"]),
        (
            &json!(target),
            &json!("Hz"),
            &json!("log"),
            &json!(false),
            &json!(false)
        )
    );
    assert!(l["min"].as_f64().unwrap() < l["base"].as_f64().unwrap());
    assert!(l["base"].as_f64().unwrap() <= l["max"].as_f64().unwrap());
    assert!(l.get("problem").is_none());
    let p = l["points"].as_array().unwrap();
    assert_eq!((p.len(), &l["stride"]), (10, &json!(5)));
    assert_eq!(p[1..5], [json!(0), json!(400), json!(0), json!(0)]);
    assert_eq!(p[6..], [json!(960), json!(4000), json!(1), json!(0)]);
    // The strip is where a track's lane goes back to.
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 0, "volume": 0.25}),
    );
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 1]]}),
    );
    let v = ok(&mut d, json!({"op": "lanes", "pattern": 0, "channel": 0}));
    let volume = v["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["target"] == "volume")
        .unwrap();
    assert_eq!(
        (&volume["base"], &volume["default"], &volume["max"]),
        (&json!(0.25), &json!(1), &json!(2))
    );
}

#[test]
fn a_dead_lane_says_why() {
    let d = doc();
    let filter = node(&d, 1, "filter");
    let mut v = json_of(&d.song());
    let track = &mut v["data"]["patterns"][0]["tracks"][0];
    track["clip"] = json!({"instrument": 1, "notes": []});
    track["lanes"] = json!([
        {"target": "1/nope/cutoff", "points": [[0, 5], [9, 80]]},
        {"target": format!("1/{filter}/nope"), "points": [[0, 5]]},
        {"target": format!("2/{filter}/cutoff"), "points": [[0, 500]]},
        {"target": "7/x/y", "points": [[0, 1]]},
        {"target": "volume", "points": [[0, "x"]]},
        {"target": "pan", "points": [[0, 1]]},
    ]);
    let mut d = NativeDoc::from_song(read(&v)).unwrap();
    let lanes = d.lanes(0, 0).unwrap().1;
    let why = |i: usize| lanes[i].problem.clone().unwrap_or_default();
    assert_eq!(lanes.len(), 6);
    assert!(why(0).contains("nope"), "{}", why(0));
    assert_eq!(
        (lanes[0].about.min, lanes[0].about.max),
        (0.0, 80.0),
        "a scale from its points"
    );
    assert!(why(1).contains("nope"), "{}", why(1));
    assert!(!why(2).is_empty());
    assert!(why(3).contains("instrument 7 is empty"), "{}", why(3));
    let bad = lanes.iter().find(|l| l.unreadable).unwrap();
    assert_eq!(bad.about.target, "volume");
    assert!(bad.points.is_empty() && bad.problem.is_some());
    assert_eq!(
        lanes
            .iter()
            .find(|l| l.about.target == "pan")
            .unwrap()
            .problem,
        None
    );
    let problems = d.validate();
    assert_eq!(problems.len(), 5, "{problems:?}");
    // The unreadable one can be taken away by its name.
    ok(
        &mut d,
        json!({"op": "clear_lane", "pattern": 0, "channel": 0, "target": "volume"}),
    );
    assert_eq!(d.lanes(0, 0).unwrap().1.len(), 5);
    d.undo();
    assert_eq!(json_of(&d.song()), v);
}

#[test]
fn targets_are_grouped_and_all_of_them_can_be_automated() {
    let mut d = doc();
    let g = ok(
        &mut d,
        json!({"op": "targets", "channel": 2, "instrument": 1}),
    );
    let names: Vec<&str> = g[0]["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["target"].as_str().unwrap())
        .collect();
    assert_eq!(
        (&g[0]["group"], names),
        (
            &json!("Track"),
            vec!["volume", "pan", "pitch", "reverb", "chorus"]
        )
    );
    assert_eq!(g[1]["group"], json!("Macros"));
    assert_eq!(g[1]["targets"][0]["target"], json!("macro1"));
    assert_eq!(g[1]["targets"].as_array().unwrap().len(), 4);
    let filter = g
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["type"] == "filter")
        .unwrap();
    assert_eq!(filter["node"], json!(node(&d, 1, "filter")));
    assert!(filter["targets"][0].get("used").is_some());
    // Each one takes a point at its own resting value.
    let mut n = 0;
    for t in d
        .targets(2, Some(1))
        .unwrap()
        .iter()
        .flat_map(|g| &g.targets)
    {
        assert!(t.min < t.max && (t.min..=t.max).contains(&t.base), "{t:?}");
        ok(
            &mut d,
            json!({"op": "edit_lane", "pattern": 0, "channel": 2, "target": t.target, "add": [[0, t.base]]}),
        );
        d.undo();
        n += 1;
    }
    assert!(n > 40, "{n}");
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 2, "target": "pan", "add": [[0, 0]]}),
    );
    let g = d.targets(2, None).unwrap();
    assert_eq!(g[0].targets[1].used, 1);
    assert_eq!(g.len(), 2, "no instrument is known here yet");
    add(&mut d, 0, 2, &[[0, 1, 60, 1]]);
    assert!(d.targets(2, None).unwrap().len() > 2);
    assert!(
        d.targets(2, Some(5)).unwrap().len() == 2,
        "an empty slot has nothing of its own"
    );
    assert!(d.targets(2, Some(131)).is_err() && d.targets(9, None).is_err());
}

#[test]
fn a_curve_is_what_the_lane_does() {
    let mut d = doc();
    let curve = |d: &mut NativeDoc, target: &str, count: usize| -> Vec<f64> {
        let v = ok(
            d,
            json!({"op": "lane_curve", "pattern": 0, "channel": 0, "target": target, "tick0": 0, "tick1": 960, "count": count}),
        );
        serde_json::from_value(v).unwrap()
    };
    assert_eq!(curve(&mut d, "volume", 3), [1.0; 3], "no lane: the strip");
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[240, 0], [480, 1, "hold"], [960, 0.5]]}),
    );
    assert_eq!(
        curve(&mut d, "volume", 9),
        [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0, 0.5]
    );
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "off": true}),
    );
    assert_eq!(curve(&mut d, "volume", 2), [1.0; 2]);
    // A frequency runs on its own scale: half way is the geometric middle.
    let target = format!("1/{}/cutoff", node(&d, 1, "filter"));
    add(&mut d, 0, 0, &[[0, 1, 60, 1]]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": target, "add": [[0, 100], [960, 10000]]}),
    );
    let c = curve(&mut d, &target, 3);
    assert!(
        (c[0] - 100.0).abs() < 0.1 && (c[1] - 1000.0).abs() < 5.0 && (c[2] - 10000.0).abs() < 5.0,
        "{c:?}"
    );
    err(
        &mut d,
        json!({"op": "lane_curve", "pattern": 0, "channel": 0, "target": "volume", "tick0": 9, "tick1": 1, "count": 4}),
    );
    err(
        &mut d,
        json!({"op": "lane_curve", "pattern": 0, "channel": 0, "target": "volume", "tick0": 0, "tick1": 1, "count": 1000000}),
    );
}

#[test]
fn an_overview_is_a_picture_of_what_sounds() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 960, 60, 100], [7680, 240, 62, 50]]);
    for (row, note, volume) in [
        (0, json!(60), 0),
        (32, json!("off"), 0),
        (48, json!(62), 128),
    ] {
        ok(
            &mut d,
            json!({"op": "set_cell", "pattern": 0, "row": row, "channel": 1, "note": note, "instrument": 1, "volume": volume}),
        );
    }
    let o = d.overview(0, 16).unwrap();
    assert_eq!((o.tracks, o.columns, o.cells.len()), (4, 16, 64));
    let row = |t: usize| &o.cells[t * 16..][..16];
    assert_eq!(row(0)[0], 0x80 | 100);
    assert_eq!(&row(0)[1..8], [0; 7]);
    assert_eq!(row(0)[8], 0x80 | 50);
    assert_eq!(row(1)[0], 0x80 | 127);
    assert_eq!(&row(1)[1..8], [127; 7]);
    assert_eq!(&row(1)[8..12], [0; 4]);
    assert_eq!(row(1)[12], 0x80 | 63);
    assert_eq!(&row(1)[13..], [63; 3]);
    assert_eq!(row(2), [0; 16]);
    // The number says when to draw it again.
    assert_eq!(o.rev, d.pattern_revisions()[0]);
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "add": [[0, 5, 80]]}),
    );
    assert_ne!(o.rev, d.pattern_revisions()[0]);
    assert!(
        d.overview(0, 0).is_err() && d.overview(0, 5000).is_err() && d.overview(9, 16).is_err()
    );
    // A picture narrower or wider than the pattern has ticks to a column.
    for columns in [1, 3, 777, 1024] {
        assert_eq!(d.overview(0, columns).unwrap().cells.len(), 4 * columns);
    }
}

fn kit_patch() -> String {
    let mut p: Value = serde_json::from_str(&patch("Kit")).unwrap();
    let inner: Value = serde_json::from_str(&patch("Snare")).unwrap();
    p["kit"] = json!({"name": "Small Kit", "program": 0, "patches": {"snare": inner},
    "keys": [
        {"key": 38, "patch": "snare", "name": "Snare", "gain": 0.8, "pan": 0.1},
        {"key": 42, "patch": "snare", "group": 1, "gain": 0.5},
        {"key": 44, "patch": "snare", "group": 1, "gain": 0.5}
    ]});
    p.to_string()
}

#[test]
fn a_kit_lists_its_keys() {
    let mut d = doc();
    assert_eq!(
        ok(&mut d, json!({"op": "kit", "instrument": 1})),
        Value::Null
    );
    ok(
        &mut d,
        json!({"op": "add_instrument", "name": "Kit", "patch_json": kit_patch()}),
    );
    let k = ok(&mut d, json!({"op": "kit", "instrument": 3}));
    assert_eq!(k["name"], json!("Small Kit"), "{k}");
    assert_eq!(k["keys"].as_array().unwrap().len(), 3);
    assert_eq!(
        (
            &k["keys"][0]["pitch"],
            &k["keys"][0]["name"],
            &k["keys"][0]["gain"]
        ),
        (&json!(38), &json!("Snare"), &json!(0.8))
    );
    assert_eq!(
        (&k["keys"][1]["name"], &k["keys"][1]["group"]),
        (&json!("snare"), &json!(1))
    );
    // Three keys of one sound are one engine; notes on a key without a sound none.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 3, "add": [[0, 1, 38], [0, 1, 42], [0, 1, 44], [0, 1, 90]]}),
    );
    let engines = d.info()["engines"].as_u64().unwrap();
    assert_eq!(engines, 1);
    add(&mut d, 0, 1, &[[0, 1, 60, 1]]);
    assert_eq!(d.info()["engines"], json!(2));
}

#[test]
fn info_counts() {
    let mut d = doc();
    add(&mut d, 0, 1, &[[0, 10, 60, 100], [10, 10, 60, 100]]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 1, "target": "pan", "add": [[0, 0]]}),
    );
    let i = d.info();
    assert_eq!(
        (&i["tpr"], &i["clips"], &i["notes"], &i["lanes"]),
        (&json!(240), &json!(1), &json!(2), &json!(1))
    );
    assert_eq!(i["limits"]["notes"], json!({"clip": 4096, "song": 262144}));
    assert_eq!(i["limits"]["lanes"], json!(32));
    let t = ok(&mut d, json!({"op": "tracks", "pattern": 0}));
    let kinds: Vec<&str> = t["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["empty", "clip", "empty", "empty"]);
    assert_eq!(
        (&t["tracks"][1]["instrument"], &t["tracks"][1]["notes"]),
        (&json!(1), &json!(2))
    );
}

/// The specification's budgets, checked in a release build (`--release`).
#[test]
fn the_reads_and_edits_are_quick() {
    let mut d = doc();
    let many: Vec<Value> = (0..2000)
        .map(|i| json!([i % 60 * 256, 200, i / 60 + 30, 100]))
        .collect();
    let r = ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1, "add": many}),
    );
    let set: Vec<Value> = r["ids"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, id)| json!({"id": id, "vel": 1 + i % 127}))
        .collect();
    let best = |f: &mut dyn FnMut()| {
        (0..7)
            .map(|_| {
                let t = std::time::Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .fold(f64::MAX, f64::min)
    };
    let op = json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": set});
    let edit = best(&mut || {
        ok(&mut d, op.clone());
    });
    let read = best(&mut || {
        let t = d.track_notes(0, 0).unwrap();
        assert_eq!(t.flat().flatten().count(), 12000);
    });
    let json = best(&mut || {
        d.track_notes(0, 0).unwrap().to_json();
    });
    let over = best(&mut || {
        d.overview(0, 64).unwrap();
    });
    let revs = best(&mut || {
        d.revs(0).unwrap();
    });
    let info = best(&mut || {
        d.info();
    });
    let (_, song) = songs()
        .into_iter()
        .max_by_key(|(_, d)| d.to_json_bytes().unwrap().len())
        .unwrap();
    let mut slowest = 0f64;
    for t in 0..song.tracks() {
        slowest = slowest.max(best(&mut || {
            song.track_notes(0, t).unwrap();
        }));
    }
    println!(
        "the notes of a track of cells ({} rows): {slowest:.3} ms",
        song.pattern_rows(0).unwrap()
    );
    println!("2000 notes: edit_notes {edit:.3} ms, track_notes {read:.3} ms, as JSON {json:.3} ms, overview {over:.3} ms, revs {revs:.4} ms, info {info:.3} ms");
    if !cfg!(debug_assertions) {
        assert!(edit < 3.0 && read < 0.4, "too slow");
    }
}
