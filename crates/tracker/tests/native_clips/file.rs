//! What a file holds: every key round trips, what cannot be read is kept, and the song an
//! old program writes back keeps what it can.

use super::*;

/// The JSON of a song with every new key.
fn full() -> Value {
    let mut d = doc();
    let filter = node(&d, 1, "filter");
    add(&mut d, 0, 0, &[[0, 240, 60, 100], [240, 120, 64, 90]]);
    let id = clip(&d, 0, 0).notes[1].id;
    for op in [
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": id, "mute": true}]}),
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume",
            "add": [[0, 1], [960, 0.5, "hold"], [1920, 0.8, -0.4]]}),
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "off": true,
            "target": format!("1/{filter}/cutoff"), "add": [[0, 800]]}),
        json!({"op": "set_meter", "pattern": 0, "rows_per_beat": 4, "rows_per_bar": 12}),
        json!({"op": "set_meter", "rows_per_beat": 3, "rows_per_bar": 24}),
        json!({"op": "set_strip", "channel": 0, "volume": 0.8, "pan": -0.2, "reverb": 0.3}),
        json!({"op": "set_output", "level": 0.99, "limiter": true}),
        json!({"op": "set_returns", "style": "vast", "reverb": 0.5, "chorus": 0, "decay": 6.5, "predelay": 30, "tone": 4000}),
        json!({"op": "set_ui", "key": "roll", "value": {"zoom": 1.5, "tools": ["pen"]}}),
        json!({"op": "set_playing", "instrument": 1, "gain": 1.2, "polyphony": 10,
            "vibrato": {"rate": 5.5}}),
    ] {
        ok(&mut d, op);
    }
    json_of(&d.song())
}

#[test]
fn the_keys_are_written_as_the_specification_says() {
    let v = full();
    let track = &v["data"]["patterns"][0]["tracks"][0];
    assert_eq!(
        track["clip"].to_string(),
        r#"{"instrument":1,"notes":[[0,240,60,100],[240,120,64,90,1]]}"#
    );
    assert_eq!(
        track["lanes"][0].to_string(),
        r#"{"points":[[0,1],[960,0.5,"hold"],[1920,0.8,-0.4]],"target":"volume"}"#
    );
    assert_eq!(track["lanes"][1]["off"], json!(true));
    assert_eq!(
        v["data"]["patterns"][0]["meter"],
        json!({"rowsPerBeat": 4, "rowsPerBar": 12})
    );
    let studio = &v["data"]["studio"];
    assert_eq!(studio["meter"], json!({"rowsPerBeat": 3, "rowsPerBar": 24}));
    assert_eq!(
        studio["tracks"][0].to_string(),
        r#"{"chorus":0,"pan":-0.2,"reverb":0.3,"volume":0.8}"#
    );
    assert_eq!(studio["output"], json!({"level": 0.99, "limiter": true}));
    assert_eq!(
        studio["returns"],
        json!({"style": "vast", "reverb": 0.5, "chorus": 0, "decay": 6.5, "predelay": 30, "tone": 4000})
    );
    assert_eq!(studio["ui"]["roll"]["zoom"], json!(1.5));
    assert_eq!(v["version"], json!(5));
}

#[test]
fn every_key_round_trips_to_the_same_bytes() {
    let song = read(&full());
    for mode in [WriteMode::Lossless, WriteMode::DawCanonical] {
        let once = to_json(&song, mode).unwrap();
        let again = to_json(&read_cmod(once.as_bytes()).unwrap(), mode).unwrap();
        assert_eq!(once, again, "{mode:?}");
    }
    let zip = write_cmod_with(&song, WriteMode::Lossless).unwrap();
    assert_eq!(read_cmod(&zip).unwrap(), song);
    // Through the edit layer too.
    let d = NativeDoc::from_bytes(&zip).unwrap();
    assert_eq!(d.to_bytes().unwrap(), zip);
    assert!(d.validate().is_empty(), "{:?}", d.validate());
}

#[test]
fn a_program_that_knows_no_clips_gives_back_all_but_the_studio() {
    let song = read(&full());
    let bytes = write_cmod_with(&song, WriteMode::DawCanonical).unwrap();
    let back = read_cmod(&bytes).unwrap();
    let (a, b) = (&song.patterns[0].tracks[0], &back.patterns[0].tracks[0]);
    assert_eq!((&a.clip, &a.lanes), (&b.clip, &b.lanes));
    assert!(a.clip.is_some() && a.lanes.is_some());
    assert_eq!(song.patterns[0].meter, back.patterns[0].meter);
    assert!(song.studio.is_some());
    assert!(back.studio.is_none(), "the DAW drops what it does not know");
    let playing = |s: &NativeSong| {
        let p: Value = serde_json::from_str(s.slot_patch(1).unwrap()).unwrap();
        p["playing"].clone()
    };
    assert_eq!(playing(&song), playing(&back));
    assert_eq!(playing(&back)["gain"], json!(1.2));
}

#[test]
fn a_value_is_written_as_the_shortest_that_reads_the_same() {
    let mut d = doc();
    let values = [
        0.1f32,
        0.3,
        1.0 / 3.0,
        1.9999999,
        1e-7,
        0.0,
        2.0,
        f32::MIN_POSITIVE,
    ];
    let add: Vec<Value> = values
        .iter()
        .enumerate()
        .map(|(i, v)| json!([i * 10, v]))
        .collect();
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 1, "target": "volume", "add": add}),
    );
    let text = to_json(&d.song(), WriteMode::Lossless).unwrap();
    assert!(text.contains("[0,0.1],[10,0.3],[20,0.33333334]"), "{text}");
    let back = read_cmod(text.as_bytes()).unwrap();
    let lane = &back.patterns[0].tracks[1].lanes.as_ref().unwrap().list[0];
    let read: Vec<f32> = lane.points.iter().map(|p| p.value).collect();
    assert_eq!(read, values);
    assert_eq!(to_json(&back, WriteMode::Lossless).unwrap(), text);
}

/// `full()` with one place changed; whether it was read, or kept with a reason.
fn with(path: &str, value: Value) -> (Value, NativeSong) {
    let mut v = full();
    *v.pointer_mut(path).unwrap_or_else(|| panic!("no {path}")) = value;
    let song = read(&v);
    // Whatever it is, the file is not changed by reading and writing it.
    let kept: Value = serde_json::from_str(&to_json(&song, WriteMode::Lossless).unwrap()).unwrap();
    assert_eq!(kept, v, "at {path}");
    (v, song)
}

const TRACK: &str = "/data/patterns/0/tracks/0";

#[test]
fn a_clip_is_read_up_to_its_limits_and_kept_past_them() {
    let clip_is = |notes: Value| {
        let (_, song) = with(&format!("{TRACK}/clip/notes"), notes);
        song.patterns[0].tracks[0].clip.is_some()
    };
    for good in [
        json!([]),
        json!([[0, 1, 0, 1]]),
        json!([[61439, 61440, 127, 127, 1]]),
        json!([[0, 1, 0, 1, 0]]),
        // (As another program may write a whole number.)
        json!([[0.0, 240.0, 60.0, 100.0]]),
        json!((0..4096).map(|i| [i, 1, 60, 100]).collect::<Vec<_>>()),
    ] {
        // What is not spelt as we do is read; those files are compared below.
        let read = if good == json!([[0, 1, 0, 1, 0]]) || good[0][0].is_f64() {
            let mut v = full();
            v["data"]["patterns"][0]["tracks"][0]["clip"]["notes"] = good.clone();
            super::read(&v).patterns[0].tracks[0].clip.is_some()
        } else {
            clip_is(good.clone())
        };
        assert!(
            read,
            "{}",
            &good.to_string()[..40.min(good.to_string().len())]
        );
    }
    for bad in [
        json!([[61440, 1, 60, 100]]),
        json!([[-1, 1, 60, 100]]),
        json!([[0, 0, 60, 100]]),
        json!([[0, 61441, 60, 100]]),
        json!([[0, 1, 128, 100]]),
        json!([[0, 1, 60, 0]]),
        json!([[0, 1, 60, 128]]),
        json!([[0, 1, 60, 100, 2]]),
        json!([[0, 1, 60]]),
        json!([[0, 1, 60, 100, 0, 0]]),
        json!([[0.5, 1, 60, 100]]),
        json!([[0, 1, 60, "100"]]),
        json!([{"tick": 0}]),
        json!({}),
        json!(null),
        json!([[1e300, 1, 60, 100]]),
        json!((0..4097).map(|i| [i, 1, 60, 100]).collect::<Vec<_>>()),
    ] {
        assert!(!clip_is(bad.clone()), "{}", brief(&bad));
    }
    for (path, bad) in [
        ("clip/instrument", json!(0)),
        ("clip/instrument", json!(131)),
        ("clip/instrument", json!("1")),
        ("clip", json!([])),
        ("clip", json!(7)),
    ] {
        let (_, song) = with(&format!("{TRACK}/{path}"), bad.clone());
        assert!(song.patterns[0].tracks[0].clip.is_none(), "{path} {bad}");
    }
}

fn brief(v: &Value) -> String {
    v.to_string().chars().take(60).collect()
}

#[test]
fn a_lane_is_read_up_to_its_limits_and_kept_past_them() {
    // How many of the two lanes are read.
    let read = |points: Value| {
        let (_, song) = with(&format!("{TRACK}/lanes/0/points"), points);
        song.patterns[0].tracks[0]
            .lanes
            .as_ref()
            .unwrap()
            .list
            .len()
    };
    for good in [
        json!([[0, 2]]),
        json!([[61439, 0]]),
        json!([[0, 1, 1], [1, 1, -1]]),
        json!((0..2048).map(|i| json!([i, 1])).collect::<Vec<_>>()),
    ] {
        assert_eq!(read(good.clone()), 2, "{}", brief(&good));
    }
    for bad in [
        json!([[0, 2.0001]]),
        json!([[0, -0.1]]),
        json!([[61440, 1]]),
        json!([[0, 1, 1.01]]),
        json!([[0, 1, "line"]]),
        json!([[0]]),
        json!([[0, 1, 0, 0]]),
        json!([[0, 1], [0, 0.5]]),
        json!([[0, null]]),
        json!((0..2049).map(|i| json!([i, 1])).collect::<Vec<_>>()),
    ] {
        assert_eq!(read(bad.clone()), 1, "{}", brief(&bad));
    }
    for target in [
        "", "volum", "macro5", "0/a/b", "131/a/b", "1//b", "1/a", "1/a/b/c",
    ] {
        let (_, song) = with(&format!("{TRACK}/lanes/0/target"), json!(target));
        let lanes = song.patterns[0].tracks[0].lanes.clone().unwrap();
        assert_eq!(lanes.list.len(), 1, "{target}");
        assert_eq!(lanes.kept.len(), 1, "{target}");
    }
    // A lane more than a track holds.
    let mut v = full();
    let lane = |i: usize| json!({"target": format!("1/n{i}/k"), "points": [[0, 1]]});
    for (count, fits) in [(32, true), (33, false)] {
        v["data"]["patterns"][0]["tracks"][0]["lanes"] = (0..count).map(lane).collect();
        let song = super::read(&v);
        let held = song.patterns[0].tracks[0]
            .lanes
            .as_ref()
            .map_or(0, |l| l.list.len());
        assert_eq!(held == count, fits, "{count} lanes: {held}");
        assert_eq!(json_of(&song), v);
    }
}

#[test]
fn a_meter_and_a_studio_are_read_whole_or_kept_whole() {
    for (path, good, bad) in [
        ("patterns/0/meter/rowsPerBeat", vec![1, 32], vec![0, 33, -1]),
        ("patterns/0/meter/rowsPerBar", vec![1, 256], vec![0, 257]),
    ] {
        for (values, fits) in [(good, true), (bad, false)] {
            for v in values {
                let (_, song) = with(&format!("/data/{path}"), json!(v));
                assert_eq!(song.patterns[0].meter.is_some(), fits, "{path} {v}");
                if !fits {
                    assert_eq!(song.meter(0), song.song_meter());
                }
            }
        }
    }
    for (path, good, bad) in [
        (
            "tracks/0/volume",
            json!([0, 2]),
            json!([-0.1, 2.1, "1", null]),
        ),
        ("tracks/0/pan", json!([-1, 1]), json!([-1.1, 1.1])),
        ("tracks/0/reverb", json!([0, 1]), json!([-0.1, 1.1])),
        ("output/level", json!([0, 4]), json!([4.1, -1])),
        ("output/limiter", json!([true, false]), json!([1, "yes"])),
        ("meter/rowsPerBar", json!([4]), json!([0, 1.5])),
        ("tracks", json!([[], [null, null]]), json!([{}, 3, [7]])),
        ("ui", json!([{}]), json!([[], 3, "x"])),
    ] {
        for (values, fits) in [(good, true), (bad, false)] {
            for v in values.as_array().unwrap() {
                let mut file = full();
                *file
                    .pointer_mut(&format!("/data/studio/{path}"))
                    .unwrap_or_else(|| panic!("no {path}")) = v.clone();
                let song = super::read(&file);
                assert_eq!(song.studio.is_some(), fits, "{path} {v}");
                if !fits {
                    assert_eq!(json_of(&song), file, "{path} {v} is kept");
                }
            }
        }
    }
}

#[test]
fn what_cannot_be_read_is_named_and_an_edit_replaces_it() {
    let mut v = full();
    let t = &mut v["data"]["patterns"][0]["tracks"][0];
    t["clip"]["notes"][1][3] = json!(200);
    t["lanes"][0]["points"][0][1] = json!("loud");
    v["data"]["studio"]["output"]["level"] = json!(-4);
    v["data"]["patterns"][0]["meter"] = json!({"rowsPerBeat": 99});
    let mut d = NativeDoc::from_song(read(&v)).unwrap();
    let problems = d.validate().join("\n");
    for part in [
        "pattern 0, track 0: its clip cannot be read (note 1: ",
        "200",
        "pattern 0, track 0: a lane for volume cannot be read",
        "pattern 0: its meter cannot be read",
        "the song's studio (faders, output) cannot be read",
        "is kept but not",
    ] {
        assert!(problems.contains(part), "no '{part}' in:\n{problems}");
    }
    // Something else is edited: they stay.
    ok(&mut d, json!({"op": "set_title", "title": "New"}));
    let now = json_of(&d.song());
    assert_eq!(now["data"]["patterns"], v["data"]["patterns"]);
    assert_eq!(now["data"]["studio"], v["data"]["studio"]);
    // An edit of the thing itself replaces it, and undo brings it back.
    let before = json_of(&d.song());
    add(&mut d, 0, 0, &[[0, 10, 60, 100]]);
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 1, "volume": 0.5}),
    );
    ok(
        &mut d,
        json!({"op": "set_meter", "pattern": 0, "rows_per_beat": 4, "rows_per_bar": 8}),
    );
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 1]]}),
    );
    let after = json_of(&d.song());
    assert_eq!(
        after["data"]["patterns"][0]["tracks"][0]["clip"]["notes"],
        json!([[0, 10, 60, 100]])
    );
    assert_eq!(after["data"]["studio"]["tracks"][1]["volume"], json!(0.5));
    let left = d.validate().join("\n");
    assert!(!left.contains("cannot be read"), "{left}");
    for _ in 0..4 {
        d.undo().unwrap();
    }
    assert_eq!(json_of(&d.song()), before);
}

#[test]
fn notes_past_the_end_are_kept_silent_and_counted() {
    let mut v = full();
    v["data"]["patterns"][0]["rows"] = json!(1);
    let d = NativeDoc::from_song(read(&v)).unwrap();
    assert_eq!(json_of(&d.song()), v);
    let t = d.track_notes(0, 0).unwrap();
    assert_eq!((t.notes.len(), t.beyond, t.ticks), (2, 1, 240));
    let problems = d.validate().join("\n");
    assert!(
        problems.contains("1 note of its clip past the end"),
        "{problems}"
    );
}

#[test]
fn unknown_keys_inside_the_new_ones_come_back() {
    let mut v = full();
    let t = &mut v["data"]["patterns"][0]["tracks"][0];
    t["clip"]["color"] = json!("#123456");
    t["lanes"][0]["height"] = json!([1, {"a": null}]);
    v["data"]["studio"]["later"] = json!({"x": 1e10});
    let mut d = NativeDoc::from_song(read(&v)).unwrap();
    assert_eq!(json_of(&d.song()), v);
    // And survive an edit of the clip, the lane and the studio.
    add(&mut d, 0, 0, &[[480, 10, 60, 100]]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[5, 1]]}),
    );
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 1, "volume": 0.5}),
    );
    let now = json_of(&d.song());
    let t = &now["data"]["patterns"][0]["tracks"][0];
    assert_eq!(t["clip"]["color"], json!("#123456"));
    assert_eq!(t["lanes"][0]["height"], json!([1, {"a": null}]));
    assert_eq!(now["data"]["studio"]["later"], json!({"x": 1e10}));
}

#[test]
fn the_player_ignores_clips_and_lanes_for_now_and_plays_the_cells() {
    use cubed_tracker::native::NativeProgram;
    let v = full();
    let mut plain = v.clone();
    for key in ["clip", "lanes"] {
        plain["data"]["patterns"][0]["tracks"][0]
            .as_object_mut()
            .unwrap()
            .remove(key);
    }
    assert!(NativeProgram::build(&read(&v)).is_ok());
    assert!(NativeProgram::build(&read(&plain)).is_ok());
}

#[test]
fn a_snapshot_carries_the_ids() {
    let mut d = doc();
    let ids = add(&mut d, 0, 2, &[[0, 10, 60, 100], [240, 10, 62, 100]]);
    let back = read_cmod(&d.to_snapshot().unwrap()).unwrap();
    let there: Vec<u32> = back.patterns[0].tracks[2]
        .clip
        .as_ref()
        .unwrap()
        .notes
        .iter()
        .map(|n| n.id)
        .collect();
    assert_eq!(there, ids);
    // A user's file has none.
    let file = String::from_utf8(d.to_json_bytes().unwrap()).unwrap();
    assert!(!file.contains("\"ids\""));
}
