//! Tracks that play recordings, the recordings, and clips that are added and changed.

use super::*;

#[test]
fn a_track_is_made_one_for_recordings_and_back() {
    let mut d = doc();
    let done = ok(
        &mut d,
        json!({"op": "set_audio_track", "channel": 3, "instrument": 2}),
    );
    assert_eq!(done["changed"]["audio"], true);
    assert_eq!(done["changed"]["instruments"], json!([2]));
    assert_eq!((d.audio_slot(3), d.audio_slot(0)), (Some(2), None));
    assert_eq!(d.undo_label(), Some("Change audio track"));
    let uses = d.instruments()["instruments"][1]["uses"].clone();
    assert_eq!(uses, 1);
    refused(
        &mut d,
        json!({"op": "remove_instrument", "instrument": 2}),
        "1 audio track",
    );
    // The same again is no step.
    let rev = d.revision();
    ok(
        &mut d,
        json!({"op": "set_audio_track", "channel": 3, "instrument": 2}),
    );
    assert_eq!(d.revision(), rev);
    // Without an instrument it is none any more.
    ok(
        &mut d,
        json!({"op": "set_audio_track", "channel": 3, "instrument": null}),
    );
    assert_eq!(d.audio_slot(3), None);
    for (channel, instrument, words) in [
        (4, json!(1), "track 4"),
        (0, json!(131), "131"),
        (0, json!(0), "0"),
        (0, json!("x"), "whole number"),
    ] {
        refused(
            &mut d,
            json!({"op": "set_audio_track", "channel": channel, "instrument": instrument}),
            words,
        );
    }
    // The last thing recorded in a song gone, it has nothing recorded.
    for channel in [1, 2] {
        ok(&mut d, json!({"op": "set_audio_track", "channel": channel}));
    }
    assert!(d.audio().is_none() && d.audio_rev() == 0);
}

#[test]
fn recordings_come_in_as_wav_files() {
    let mut d = doc();
    let done = ok(&mut d, recording(0.5));
    assert_eq!(
        (&done["recording"], &done["seconds"]),
        (&json!("r1"), &json!(0.5))
    );
    assert_eq!(done["changed"], json!({"audio": true}));
    let mut measured = recording(0.5);
    measured["rate"] = json!(7998.5);
    let seconds = ok(&mut d, measured)["seconds"].as_f64().unwrap();
    assert!(close(seconds, 4000.0 / 7998.5));
    let audio = d.audio().unwrap().clone();
    assert_eq!((audio.recordings.len(), audio.samples()), (2, 8000));
    assert_eq!(audio.recordings[1].rate, 7998.5);
    // Ids are not given twice while they are in use, whatever was undone.
    d.undo();
    assert_eq!(ok(&mut d, recording(0.25))["recording"], "r2");

    ok(
        &mut d,
        json!({"op": "rename_recording", "recording": "r2", "name": " Riff "}),
    );
    assert_eq!(d.audio().unwrap().recordings[1].name, "Riff");
    // (It is the same sound, shared.)
    assert!(Arc::ptr_eq(
        &d.audio().unwrap().recordings[0].samples,
        &audio.recordings[0].samples
    ));
    let id = add(
        &mut d,
        json!({"channel": 1, "order": 0, "tick": 0, "recording": "r2"}),
    );
    let dropped = ok(&mut d, json!({"op": "drop_recordings"}));
    assert_eq!(dropped["dropped"], 1);
    assert_eq!(d.audio().unwrap().recordings[0].id, "r2");
    ok(&mut d, json!({"op": "edit_audio", "remove": [id]}));
    assert_eq!(ok(&mut d, json!({"op": "drop_recordings"}))["dropped"], 1);
    assert_eq!(ok(&mut d, json!({"op": "drop_recordings"}))["dropped"], 0);
    for _ in 0..3 {
        d.undo();
    }
    assert_eq!(d.audio().unwrap().recordings.len(), 2);

    let wav =
        |sound: &[f32], channels| wav::base64_encode(&wav::encode_wav_i16(sound, channels, 8000));
    for (data, rate, words) in [
        ("####".to_owned(), json!(null), ""),
        (wav::base64_encode(b"RIFFxxxxWAVE"), json!(null), ""),
        (wav(&[], 1), json!(null), "at least one frame"),
        (wav(&[0.5; 300], 3), json!(null), "3"),
        (wav(&[0.5; 300], 1), json!(12), "frames a second"),
        (wav(&[0.5; 300], 1), json!("fast"), "rate"),
    ] {
        refused(
            &mut d,
            json!({"op": "add_recording", "name": "x", "data": data, "rate": rate}),
            words,
        );
    }
    refused(&mut d, json!({"op": "add_recording"}), "data");
    refused(
        &mut d,
        json!({"op": "rename_recording", "recording": "r9", "name": "x"}),
        "r9",
    );
    refused(
        &mut d,
        json!({"op": "rename_recording", "recording": "r1", "name": "x".repeat(201)}),
        "200",
    );
}

#[test]
fn a_clip_has_all_it_is_not_told() {
    let mut d = recorded();
    let added = ok(
        &mut d,
        json!({"op": "edit_audio", "add": [
            {"channel": 2, "order": 1, "tick": 240, "recording": "r2", "from": 3.0},
            {"channel": 1, "order": 0, "tick": 7, "seconds": 9, "takes": [{"recording": "r1"}, ["r2", 0.5]],
                "take": 1, "gain": 0.5, "fade_in": 0.25, "fade_out": 0.5, "mute": true, "name": "Verse"}]}),
    );
    assert_eq!(d.undo_label(), Some("Add recorded clip"));
    let ids: Vec<u32> = serde_json::from_value(added["ids"].clone()).unwrap();
    let (a, b) = (clip(&d, ids[0]), clip(&d, ids[1]));
    assert_eq!((a.seconds, a.gain, a.take, a.mute), (2.0, 1.0, 0, false));
    assert_eq!((a.fade_in, a.fade_out, a.name), (0.0, 0.0, None));
    // As long as the longest take has sound.
    assert_eq!((b.seconds, b.gain, b.take, b.mute), (4.5, 0.5, 1, true));
    assert_eq!(
        (b.fade_in, b.fade_out, &b.name.as_deref()),
        (0.25, 0.5, &Some("Verse"))
    );

    // What a view gets: where it is on the timeline, by the tempo there.
    let view = ok(&mut d, json!({"op": "audio"}));
    let times = d.times();
    let v = &view["clips"][1];
    assert_eq!((&v["id"], &v["channel"]), (&json!(ids[0]), &json!(2)));
    assert_eq!(v["start"], 16 * 240 + 240);
    assert_eq!(v["start_seconds"], times.seconds(1, 240));
    let end = times.place(times.seconds(1, 240) + 2.0);
    let end = times.song_tick(end.0, 0) as f64 + end.1;
    assert!((v["ticks"].as_f64().unwrap() - (end - 17.0 * 240.0)).abs() <= 0.5);
    assert_eq!(v["takes"], json!([{"recording": "r2", "from": 3.0}]));
    assert_eq!(
        view["tracks"],
        json!([{"channel": 1, "instrument": 1}, {"channel": 2, "instrument": 1}])
    );
    let used: Vec<&Value> = view["recordings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["used"])
        .collect();
    assert_eq!(used, [1, 2, 0]);
    assert_eq!(
        d.info()["audio"],
        json!({"tracks": 2, "clips": 2, "recordings": 3, "unused": 1, "missing": 0, "bytes": 136_000})
    );

    // Changes keep what they do not name.
    let id = ids[1];
    ok(
        &mut d,
        json!({"op": "edit_audio", "set": [{"id": id, "take": 0, "mute": false, "name": null, "channel": 2}]}),
    );
    assert_eq!(d.undo_label(), Some("Change recorded clip"));
    let c = clip(&d, id);
    assert_eq!(
        (c.take, c.mute, c.name, c.track, c.tick),
        (0, false, None, 2, 7)
    );
    assert_eq!((c.takes.len(), c.seconds, c.gain), (2, 4.5, 0.5));
    // Where the take that is heard starts, alone; the length follows what there is.
    ok(
        &mut d,
        json!({"op": "edit_audio", "set": [{"id": id, "from": 2.0, "take": 1}]}),
    );
    let c = clip(&d, id);
    assert_eq!(
        (c.takes[0].from, c.takes[1].from, c.seconds),
        (0.0, 2.0, 3.0)
    );
    // Fades that meet: the one that is set stays, the other gives way.
    ok(
        &mut d,
        json!({"op": "edit_audio", "set": [{"id": id, "fade_out": 2.9}]}),
    );
    let c = clip(&d, id);
    assert!(close(c.fade_out, 2.9) && close(c.fade_in, 0.1), "{c:?}");
    ok(
        &mut d,
        json!({"op": "edit_audio", "set": [{"id": id, "fade_in": 100}]}),
    );
    assert_eq!((clip(&d, id).fade_in, clip(&d, id).fade_out), (3.0, 0.0));
    // Removed.
    ok(&mut d, json!({"op": "edit_audio", "remove": [id]}));
    assert_eq!(d.undo_label(), Some("Remove recorded clip"));
    assert_eq!(all(&d).len(), 1);
}

#[test]
fn what_makes_no_sense_is_refused() {
    let mut d = recorded();
    let id = add(
        &mut d,
        json!({"channel": 1, "order": 0, "tick": 0, "recording": "r1"}),
    );
    let good = json!({"channel": 1, "order": 1, "tick": 0, "recording": "r1"});
    for (field, value, words) in [
        ("channel", json!(0), "plays no recordings"),
        ("channel", json!(40), "40"),
        ("channel", Value::Null, "'channel'"),
        ("order", json!(4), "order 4"),
        ("order", json!(1.5), "1.5"),
        ("tick", json!(8 * 240), "past the end"),
        ("tick", json!(-1), "-1"),
        ("seconds", json!(0.004), "0.004"),
        ("seconds", json!(1801), "1801"),
        ("seconds", json!("long"), "long"),
        ("recording", json!("r4"), "r4"),
        ("recording", json!(1), "text"),
        ("from", json!(2.999), "2.999"),
        ("from", json!(-0.1), "-0.1"),
        ("takes", json!([["r1", 0]]), "'takes'"),
        ("take", json!(1), "take 1"),
        ("gain", json!(8.5), "8.5"),
        ("fade_in", json!(-1), "-1"),
        ("mute", json!("no"), "mute"),
        ("name", json!("x".repeat(201)), "200"),
        ("id", json!(3), "'id'"),
        ("volume", json!(1), "'volume'"),
    ] {
        let mut clip = good.clone();
        clip[field] = value;
        refused(
            &mut d,
            json!({"op": "edit_audio", "add": [good, clip]}),
            words,
        );
    }
    for missing in ["channel", "order", "tick", "recording"] {
        let mut clip = good.clone();
        clip.as_object_mut().unwrap().remove(missing);
        refused(&mut d, json!({"op": "edit_audio", "add": [clip]}), missing);
    }
    let takes = vec![json!(["r1", 0]); 65];
    for (op, words) in [
        (
            json!({"op": "edit_audio", "add": [{"channel": 1, "order": 0, "tick": 0, "takes": []}]}),
            "takes",
        ),
        (
            json!({"op": "edit_audio", "add": [{"channel": 1, "order": 0, "tick": 0, "takes": takes}]}),
            "64",
        ),
        (
            json!({"op": "edit_audio", "set": [{"id": 99, "gain": 1}]}),
            "99",
        ),
        (json!({"op": "edit_audio", "set": [{"gain": 1}]}), "id"),
        (json!({"op": "edit_audio", "remove": [id, 98]}), "98"),
        (json!({"op": "edit_audio", "remove": id}), "remove"),
        (json!({"op": "edit_audio", "cuts": true}), "cuts"),
        (
            json!({"op": "set_audio_track", "channel": 1}),
            "1 recorded clip",
        ),
        (json!({"op": "move_audio", "ids": [], "ticks": 5}), "ids"),
        (
            json!({"op": "move_audio", "ids": [id], "channels": -1}),
            "track 0",
        ),
        (
            json!({"op": "move_audio", "ids": [id], "channels": -2}),
            "-1",
        ),
        (
            json!({"op": "split_audio", "ids": [id], "order": 4, "tick": 0}),
            "order 4",
        ),
        (json!({"op": "split_audio", "ids": [id]}), "order"),
        (
            json!({"op": "trim_audio", "id": id, "edge": "middle", "order": 0, "tick": 0}),
            "middle",
        ),
        (
            json!({"op": "trim_audio", "id": 77, "edge": "end", "order": 0, "tick": 0}),
            "77",
        ),
        (json!({"op": "join_audio", "ids": [id]}), "two clips"),
    ] {
        refused(&mut d, op, words);
    }
}

#[test]
fn problems_are_told() {
    let mut d = recorded();
    assert!(!d.validate().iter().any(|p| p.contains("record")));
    add(
        &mut d,
        json!({"channel": 1, "order": 0, "tick": 3000, "recording": "r1"}),
    );
    ok(
        &mut d,
        json!({"op": "set_audio_track", "channel": 2, "instrument": 2}),
    );
    ok(
        &mut d,
        json!({"op": "set_audio_track", "channel": 3, "instrument": 7}),
    );
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 4}),
    );
    let problems = d.validate();
    for words in [
        "track 2: its recordings go through instrument 2, which has no audio input",
        "track 3: its recordings go through instrument 7, an empty slot",
        "order 0, tick 3000 of track 1",
    ] {
        assert!(
            problems.iter().any(|p| p.contains(words)),
            "{words}: {problems:?}"
        );
    }
    // A song that is only its text has the clips, not the sounds.
    let song = read_cmod(&d.to_json_bytes().unwrap()).unwrap();
    let problems = NativeDoc::from_song(song).unwrap().validate();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("'3 s' (r1) is not there")),
        "{problems:?}"
    );
}
