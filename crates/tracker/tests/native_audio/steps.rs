//! Undo and redo, groups, files and limits.

use super::*;
use cubed_tracker::native::edit::SongEdit;

#[test]
fn a_drag_is_one_step_and_can_be_given_up() {
    let mut d = recorded();
    let a = add(
        &mut d,
        json!({"channel": 1, "order": 0, "tick": 0, "seconds": 1, "recording": "r1"}),
    );
    let b = add(
        &mut d,
        json!({"channel": 1, "order": 1, "tick": 0, "seconds": 1, "recording": "r2"}),
    );
    let first = d.to_bytes().unwrap();
    let steps = |d: &NativeDoc| d.info()["undo_steps"].as_u64();
    let was = steps(&d);
    for _ in 0..20 {
        ok(
            &mut d,
            json!({"op": "move_audio", "ids": [a], "ticks": 111, "group": "drag"}),
        );
    }
    ok(
        &mut d,
        json!({"op": "edit_audio", "set": [{"id": a, "gain": 0.5}], "cut": true, "group": "drag"}),
    );
    assert_eq!(steps(&d).unwrap(), was.unwrap() + 1);
    let there = d.to_bytes().unwrap();
    assert!(clip(&d, b).seconds < 1.0 || all(&d).len() != 2);
    d.undo();
    assert_eq!(d.to_bytes().unwrap(), first);
    d.redo();
    assert_eq!(d.to_bytes().unwrap(), there);
    d.undo();
    ok(
        &mut d,
        json!({"op": "trim_audio", "id": b, "edge": "end", "order": 1, "tick": 700, "group": "g"}),
    );
    assert!(d.cancel_group("g").audio);
    assert_eq!(d.to_bytes().unwrap(), first);
    // A track moved, a clip, and the track again, in one step.
    for op in [
        json!({"op": "move_track", "channel": 1, "to": 3, "group": "h"}),
        json!({"op": "move_audio", "ids": [a], "ticks": 50, "group": "h"}),
        json!({"op": "duplicate_track", "channel": 3, "group": "h"}),
        json!({"op": "delete_order", "index": 0, "group": "h"}),
        json!({"op": "drop_recordings", "group": "h"}),
    ] {
        ok(&mut d, op);
    }
    let there = d.to_bytes().unwrap();
    d.undo();
    assert_eq!(d.to_bytes().unwrap(), first);
    d.redo();
    assert_eq!(d.to_bytes().unwrap(), there);
}

#[test]
fn a_take_is_one_step_with_its_clip() {
    // What the Studio does when a recording ends.
    let mut d = doc();
    let first = d.to_bytes().unwrap();
    let mut op = recording(0.5);
    op["group"] = json!("take");
    op["label"] = json!("Record");
    ok(&mut d, op);
    ok(
        &mut d,
        json!({"op": "edit_audio", "group": "take", "label": "Record",
        "add": [{"channel": 1, "order": 0, "tick": 480, "recording": "r1"}]}),
    );
    assert_eq!(d.undo_label(), Some("Record"));
    let samples = d.audio().unwrap().recordings[0].samples.clone();
    d.undo();
    assert_eq!(d.to_bytes().unwrap(), first);
    assert!(d.audio().unwrap().recordings.is_empty());
    d.redo();
    assert!(Arc::ptr_eq(
        &d.audio().unwrap().recordings[0].samples,
        &samples
    ));
}

#[test]
fn edits_by_the_methods_are_steps_with_a_name_and_a_group() {
    let mut d = doc();
    let first = d.to_bytes().unwrap();
    let steps = |d: &NativeDoc| d.info()["undo_steps"].as_u64().unwrap();
    let was = steps(&d);
    let sound = || Recording::from_frames("Take", &[0.25; 4000], 1, 8000.0).unwrap();
    let place =
        |tick: u32, id: &str| json!({"channel": 1, "order": 0, "tick": tick, "recording": id});
    // A take, then its clip as an operation, then one more take by the methods: one step.
    let id = d.step(Some("Record"), Some("take"), |d| {
        Ok(d.add_recording(sound())?.0)
    });
    assert_eq!(id.as_deref(), Ok("r1"));
    assert!(d.last_changes().audio);
    ok(
        &mut d,
        json!({"op": "edit_audio", "add": [place(0, "r1")], "group": "take"}),
    );
    let done = d.step(Some("Record"), Some("take"), |d| {
        let id = d.add_recording(sound())?.0;
        d.apply(
            &json!({"op": "edit_audio", "add": [place(2000, &id)], "label": "Other", "group": "x"}),
        )
    });
    assert_eq!(done.unwrap()["ids"].as_array().unwrap().len(), 1);
    assert_eq!((steps(&d), d.undo_label()), (was + 1, Some("Record")));
    let there = d.to_bytes().unwrap();
    // One that fails halfway leaves the song, its history and the group as they were.
    let (rev, revision) = (d.audio_rev(), d.revision());
    let failed = d.step(Some("Broken"), Some("take"), |d| {
        d.add_recording(sound())?;
        d.set_audio_track(1, Some(2))?;
        d.set_audio_track(99, Some(2))
    });
    assert!(failed.unwrap_err().contains("99"));
    assert_eq!(
        (d.audio_rev(), d.revision(), steps(&d)),
        (rev, revision, was + 1)
    );
    assert_eq!(
        (d.to_bytes().unwrap(), d.undo_label()),
        (there.clone(), Some("Record"))
    );
    assert!(d.step(Some(" "), None, |_| Ok(())).is_err());
    // Nothing done is no step, and its name goes to no other.
    d.step(Some("Nothing"), None, |_| Ok(())).unwrap();
    assert_eq!(steps(&d), was + 1);
    ok(
        &mut d,
        json!({"op": "edit_audio", "add": [place(3000, "r1")], "group": "take"}),
    );
    assert_eq!((steps(&d), d.undo_label()), (was + 1, Some("Record")));
    // A name that is given to what joins is the step's from then on, as for operations.
    d.step(Some("Takes"), Some("take"), |d| {
        d.rename_recording("r1", "x")
    })
    .unwrap();
    assert_eq!((steps(&d), d.undo_label()), (was + 1, Some("Takes")));
    d.undo();
    assert_eq!(d.to_bytes().unwrap(), first);
    assert!(d.audio().unwrap().recordings.is_empty());
    d.redo();
    assert_eq!(d.audio().unwrap().clips.len(), 3);
    // Without a group each is a step of its own, all that is in it together.
    d.step(Some("Two"), None, |d| {
        d.rename_recording("r1", "a")?;
        d.rename_recording("r2", "b")
    })
    .unwrap();
    assert_eq!((steps(&d), d.undo_label()), (was + 2, Some("Two")));
    // In an open group it is a part of that.
    d.begin_group();
    d.step(None, Some("take"), |d| d.rename_recording("r1", "c"))
        .unwrap();
    d.step(None, None, |d| d.rename_recording("r1", "d"))
        .unwrap();
    d.end_group();
    assert_eq!(steps(&d), was + 3);
    d.undo();
    assert_eq!(d.audio().unwrap().recordings[0].name, "a");
}

#[test]
fn a_playing_song_is_told() {
    let mut d = recorded();
    ok(
        &mut d,
        json!({"op": "edit_audio", "add": [{"channel": 1, "order": 0, "tick": 0, "recording": "r1"}]}),
    );
    let told = |d: &NativeDoc| -> Option<Arc<SongAudio>> {
        match &d.song_edits().unwrap()[..] {
            [SongEdit::Audio(audio)] => audio.clone(),
            other => panic!("{} edits", other.len()),
        }
    };
    assert!(Arc::ptr_eq(&told(&d).unwrap(), d.audio().unwrap()));
    assert!(d.live_edits().is_none());
    let rev = d.audio_rev();
    d.undo();
    assert!(told(&d).unwrap().clips.is_empty());
    assert_ne!(d.audio_rev(), rev);
    d.redo();
    assert_eq!(d.audio_rev(), rev);
}

#[test]
fn the_song_is_written_and_opened_with_its_sound() {
    let mut d = recorded();
    let clip = json!({"channel": 1, "order": 0, "tick": 0, "takes": [["r1", 0], ["r3", 0.1]], "name": "Å"});
    let id = add(&mut d, clip);
    ok(
        &mut d,
        json!({"op": "split_audio", "ids": [id], "order": 0, "tick": 999}),
    );
    let bytes = d.to_bytes().unwrap();
    let mut again = NativeDoc::from_bytes(&bytes).unwrap();
    // What no clip has (r2) is not in the file.
    let audio = again.audio().unwrap().clone();
    let ids: Vec<&str> = audio.recordings.iter().map(|r| &r.id[..]).collect();
    assert_eq!(ids, ["r1", "r3"]);
    assert_eq!(audio.clips, d.audio().unwrap().clips);
    assert_eq!(audio.recordings[0], d.audio().unwrap().recordings[0]);
    assert_eq!(again.to_bytes().unwrap(), bytes);
    // Ids go on after the highest there is.
    assert_eq!(ok(&mut again, recording(0.1))["recording"], "r4");
}

#[test]
fn recordings_count_for_the_memory_of_undo() {
    let mut d = recorded();
    let held = |d: &NativeDoc| d.info()["history_bytes"].as_u64().unwrap();
    let before = held(&d);
    ok(&mut d, json!({"op": "drop_recordings"}));
    let sound = 2 * 68_000;
    assert!(
        (sound..sound + 4096).contains(&(held(&d) - before)),
        "{}",
        held(&d) - before
    );
    // A clip that is moved costs next to nothing.
    d.undo();
    let id = add(
        &mut d,
        json!({"channel": 1, "order": 0, "tick": 0, "recording": "r2"}),
    );
    let before = held(&d);
    ok(&mut d, json!({"op": "move_audio", "ids": [id], "ticks": 9}));
    assert!(held(&d) - before < 2048, "{}", held(&d) - before);
}

#[test]
fn a_song_holds_so_many_clips() {
    let mut d = recorded();
    let clips: Vec<Value> = (0..4096)
        .map(|i| json!({"channel": 1, "order": 0, "tick": i % 3840, "seconds": 0.005, "recording": "r1"}))
        .collect();
    let start = std::time::Instant::now();
    ok(&mut d, json!({"op": "edit_audio", "add": clips}));
    let one = json!({"channel": 2, "order": 0, "tick": 0, "recording": "r1"});
    refused(&mut d, json!({"op": "edit_audio", "add": [one]}), "4096");
    let id = all(&d)[7].0;
    refused(
        &mut d,
        json!({"op": "move_audio", "ids": [id], "copy": true}),
        "4096",
    );
    refused(
        &mut d,
        json!({"op": "duplicate_track", "channel": 1}),
        "4096",
    );
    // With as many the other operations are still quick, all of them at once too.
    let ids: Vec<u32> = all(&d).iter().map(|c| c.0).collect();
    ok(
        &mut d,
        json!({"op": "move_audio", "ids": ids, "ticks": 100, "cut": true}),
    );
    ok(
        &mut d,
        json!({"op": "split_audio", "ids": ids, "order": 0, "tick": 100}),
    );
    ok(
        &mut d,
        json!({"op": "edit_audio", "set": [{"id": ids[0], "order": 0, "tick": 0, "seconds": 3}], "cut": true}),
    );
    assert!(all(&d).len() < 4000);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn recorded_sound_that_cannot_be_read_is_not_edited() {
    let mut d = recorded();
    add(
        &mut d,
        json!({"channel": 1, "order": 0, "tick": 0, "recording": "r1"}),
    );
    let text = String::from_utf8(d.to_json_bytes().unwrap()).unwrap();
    let newer = text.replace("\"tracks\": [\n", "\"warp\": 1, \"tracks\": [\n");
    let mut v: Value = serde_json::from_str(&newer).unwrap();
    v["data"]["audio"]["warp"] = json!({"to": "a later version"});
    let mut d = NativeDoc::from_bytes(v.to_string().as_bytes()).unwrap();
    assert!(d.audio().is_none());
    let first = d.to_bytes().unwrap();
    let words = "cannot be read here";
    refused(&mut d, recording(0.1), words);
    refused(
        &mut d,
        json!({"op": "set_audio_track", "channel": 0, "instrument": 1}),
        words,
    );
    assert!(
        d.validate().iter().any(|p| p.contains("warp")),
        "{:?}",
        d.validate()
    );
    // Other edits go on, and it stays.
    ok(&mut d, json!({"op": "set_title", "title": "x"}));
    d.undo();
    assert_eq!(d.to_bytes().unwrap(), first);
}
