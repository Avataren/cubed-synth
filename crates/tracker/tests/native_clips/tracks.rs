//! Whole tracks moved, doubled and taken out.

use super::*;

/// Three tracks in two patterns, each with its own of everything: track 0 cells and a macro's
/// ramp, track 1 a clip and a lane, track 2 a clip of another instrument.
fn full() -> NativeDoc {
    let mut d = doc();
    ok(&mut d, json!({"op": "set_channels", "count": 3}));
    for op in [
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 0, "note": 49, "instrument": 2}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 2, "row1": 9, "macro": 1, "start": 0.25, "end": 1, "curve": "exponential"}),
        json!({"op": "edit_notes", "pattern": 0, "channel": 1, "instrument": 1, "add": [[0, 240, 60, 100], [480, 60, 64, 90]]}),
        json!({"op": "edit_lane", "pattern": 0, "channel": 1, "target": "pan", "add": [[0, -1], [960, 1]]}),
        json!({"op": "duplicate_pattern", "pattern": 0}),
        json!({"op": "edit_notes", "pattern": 1, "channel": 2, "instrument": 2, "add": [[7, 9, 50, 1]]}),
        json!({"op": "set_strip", "channel": 1, "volume": 0.5, "pan": -0.5, "reverb": 0.25}),
    ] {
        ok(&mut d, op);
    }
    for (channel, name) in ["Drums", "Bass", "Lead"].into_iter().enumerate() {
        ok(
            &mut d,
            json!({"op": "set_channel", "channel": channel, "name": name, "color": format!("#00000{channel}")}),
        );
    }
    d.clear_history();
    d
}

/// Everything of a track, in all patterns, with its strip.
fn all_of(song: &NativeSong, track: usize) -> Value {
    let song_json = json_of(song);
    let patterns = song_json["data"]["patterns"].as_array().unwrap();
    let tracks: Vec<Value> = patterns
        .iter()
        .map(|p| {
            let mut t = p["tracks"].get(track).cloned().unwrap_or(Value::Null);
            if let Some(map) = t.as_object_mut() {
                map.remove("id");
            }
            t
        })
        .collect();
    json!([tracks, format!("{:?}", song.strip(track))])
}

/// The tracks of `after` are those of `before` at the places `was`.
fn arranged(before: &NativeSong, after: &NativeSong, was: &[usize], what: &str) {
    for (now, was) in was.iter().enumerate() {
        assert_eq!(
            all_of(after, now),
            all_of(before, *was),
            "{what}: {now} was {was}"
        );
    }
}

fn names(d: &NativeDoc) -> Vec<String> {
    let tracks = &d.model().patterns[0].tracks;
    tracks.iter().map(|t| t.name.clone()).collect()
}

#[test]
fn a_track_moves_with_all_that_is_its_own() {
    for (from, to, was) in [
        (0, 2, [1, 2, 0]),
        (2, 0, [2, 0, 1]),
        (1, 2, [0, 2, 1]),
        (1, 0, [1, 0, 2]),
        (1, 1, [0, 1, 2]),
    ] {
        let mut d = full();
        let before = d.song();
        let r = ok(
            &mut d,
            json!({"op": "move_track", "channel": from, "to": to}),
        );
        let after = d.song();
        arranged(&before, &after, &was, &format!("{from} to {to}"));
        if from == to {
            assert_eq!(r["changed"], json!({}));
            assert!(!d.can_undo());
            continue;
        }
        let changed = &r["changed"];
        assert_eq!(changed["tracks"], json!(was));
        assert_eq!(
            (&changed["layout"], &changed["channels"]),
            (&json!(true), &json!(true))
        );
        assert_eq!(changed["patterns"].as_array().unwrap().len(), 2);
        // The ids of the notes go along: a view that has them selected keeps them.
        assert_eq!(numbers_of(&before).len(), numbers_of(&after).len());
        // One step, there and back.
        assert_eq!(d.info()["undo_steps"], json!(1));
        assert_eq!(d.undo_label(), Some("Move track"));
        let back = d.undo().unwrap();
        assert!(same_song(&d.song(), &before));
        let inverse: Vec<_> = (0..3).map(|t| was.iter().position(|w| *w == t)).collect();
        assert_eq!(back.tracks, Some(inverse));
        assert_eq!(d.redo().unwrap().to_json()["tracks"], json!(was));
        assert!(same_song(&d.song(), &after));
        // The file has it.
        let file = d.to_bytes().unwrap();
        assert!(NativeDoc::from_bytes(&file).unwrap().song() == after);
    }
}

#[test]
fn a_drag_over_many_places_is_one_step_and_says_each() {
    let mut d = full();
    let before = d.song();
    let mut at = 0;
    for to in [1, 2, 1, 2] {
        ok(
            &mut d,
            json!({"op": "move_track", "channel": at, "to": to, "group": "drag"}),
        );
        at = to;
    }
    arranged(&before, &d.song(), &[1, 2, 0], "the drag");
    assert_eq!(d.info()["undo_steps"], json!(1));
    d.undo();
    assert!(same_song(&d.song(), &before));
    // Clips edited in the same step before and after a move are each put back.
    ok(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "edit_notes", "pattern": 0, "channel": 1, "add": [[1000, 10, 70, 9]]},
            {"op": "move_track", "channel": 1, "to": 2},
            {"op": "edit_notes", "pattern": 1, "channel": 1, "add": [[1000, 10, 71, 9]]},
            {"op": "edit_notes", "pattern": 1, "channel": 2, "add": [[1000, 10, 72, 9]]},
            {"op": "set_strip", "channel": 1, "volume": 0.1},
            {"op": "remove_track", "channel": 0, "force": true},
            {"op": "duplicate_track", "channel": 0},
        ]}),
    );
    assert_eq!(names(&d), ["Lead", "Lead", "Bass"]);
    assert_eq!(d.last_changes().tracks, Some(vec![Some(2), None, Some(1)]));
    let after = d.song();
    d.undo();
    assert!(same_song(&d.song(), &before));
    d.redo();
    assert!(same_song(&d.song(), &after));
}

#[test]
fn a_copy_stands_behind_the_track_with_notes_of_its_own() {
    let mut d = full();
    let before = d.song();
    let r = ok(&mut d, json!({"op": "duplicate_track", "channel": 1}));
    assert_eq!(r["channel"], json!(2));
    assert_eq!(r["changed"]["tracks"], json!([0, 1, -1, 2]));
    let after = d.song();
    arranged(&before, &after, &[0, 1, 1, 2], "the copy");
    let clips = after.patterns.iter().flat_map(|p| &p.tracks);
    let clips = clips.filter_map(|t| t.clip.as_ref());
    let ids: Vec<u32> = clips.flat_map(|c| &c.notes).map(|n| n.id).collect();
    assert_eq!(ids.len(), 9);
    let mut once = ids.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), ids.len(), "an id is one note's in a song");
    let ids: Vec<_> = after.patterns[0].tracks.iter().map(|t| &t.id[..]).collect();
    assert_eq!(ids, ["T01", "T02", "T04", "T03"]);
    // Another is not called like one that is there; and there are 32 at most.
    ok(
        &mut d,
        json!({"op": "remove_track", "channel": 3, "force": true}),
    );
    ok(&mut d, json!({"op": "set_channels", "count": 32}));
    let song = d.song();
    let mut ids: Vec<_> = song.patterns[1].tracks.iter().map(|t| &t.id[..]).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 32);
    let e = err(&mut d, json!({"op": "duplicate_track", "channel": 0}));
    assert_eq!(e, "a song has 1-32 tracks");
    while d.undo().is_some() {}
    assert!(same_song(&d.song(), &before));
}

#[test]
fn a_track_that_goes_takes_only_its_own_along() {
    let mut d = full();
    let before = d.song();
    let e = err(&mut d, json!({"op": "remove_track", "channel": 1}));
    assert_eq!(e, "track 1 has data in pattern 0 (pass force to remove it)");
    let r = ok(
        &mut d,
        json!({"op": "remove_track", "channel": 1, "force": true}),
    );
    assert_eq!(r["changed"]["tracks"], json!([0, 2]));
    arranged(&before, &d.song(), &[0, 2], "without one");
    assert_eq!(names(&d), ["Drums", "Lead"]);
    assert_eq!(d.song().strip(1), before.strip(2), "the strip went with it");
    assert_eq!(d.undo_label(), Some("Remove track"));
    let back = d.undo().unwrap();
    assert!(same_song(&d.song(), &before));
    assert_eq!(back.tracks, Some(vec![Some(0), None, Some(1)]));
    // An empty one goes without a word, the last one stays.
    ok(&mut d, json!({"op": "set_channels", "count": 4}));
    ok(&mut d, json!({"op": "remove_track", "channel": 3}));
    for _ in 0..2 {
        ok(
            &mut d,
            json!({"op": "remove_track", "channel": 0, "force": true}),
        );
    }
    let e = err(
        &mut d,
        json!({"op": "remove_track", "channel": 0, "force": true}),
    );
    assert_eq!(e, "a song keeps one track");
}

#[test]
fn what_is_not_there_is_refused() {
    let mut d = full();
    for (op, says) in [
        (
            json!({"op": "move_track", "channel": 3, "to": 0}),
            "track 3 does not exist",
        ),
        (
            json!({"op": "move_track", "channel": 0, "to": 3}),
            "track 3 does not exist",
        ),
        (json!({"op": "move_track", "channel": 0}), "'to'"),
        (
            json!({"op": "move_track", "channel": 0, "to": 1, "pattern": 0}),
            "no field 'pattern'",
        ),
        (json!({"op": "duplicate_track", "channel": 9}), "track 9"),
        (json!({"op": "remove_track", "channel": 9}), "track 9"),
    ] {
        let e = err(&mut d, op);
        assert!(e.contains(says), "{e}");
    }
}

/// A file whose patterns have different numbers of tracks.
#[test]
fn patterns_of_different_widths_stay_aligned() {
    let wide = |song: &NativeSong| -> Vec<usize> {
        song.patterns.iter().map(|p| p.tracks.len()).collect()
    };
    let make = || {
        let mut song = full().song();
        let first = Arc::make_mut(&mut song.patterns[0]);
        first.tracks.truncate(1);
        NativeDoc::from_song(song).unwrap()
    };
    let there = |song: &NativeSong, pattern: usize, track: usize| {
        let track = song.patterns[pattern].tracks.get(track)?;
        Some((
            track.name.clone(),
            track.entries.len(),
            track.clip.is_some(),
        ))
    };
    let before = make().song();
    assert_eq!(wide(&before), [1, 3]);
    for (op, was) in [
        (
            json!({"op": "move_track", "channel": 0, "to": 2}),
            vec![Some(1), Some(2), Some(0)],
        ),
        (
            json!({"op": "move_track", "channel": 2, "to": 1}),
            vec![Some(0), Some(2), Some(1)],
        ),
        (
            json!({"op": "duplicate_track", "channel": 0}),
            vec![Some(0), Some(0), Some(1), Some(2)],
        ),
        (
            json!({"op": "duplicate_track", "channel": 1}),
            vec![Some(0), Some(1), Some(1), Some(2)],
        ),
        (
            json!({"op": "remove_track", "channel": 0, "force": true}),
            vec![Some(1), Some(2)],
        ),
        (
            json!({"op": "remove_track", "channel": 1, "force": true}),
            vec![Some(0), Some(2)],
        ),
    ] {
        let mut d = make();
        let before = d.song();
        ok(&mut d, op.clone());
        let after = d.song();
        for (now, was) in was.iter().enumerate() {
            for p in 0..2 {
                let old = was.and_then(|t| there(&before, p, t));
                let new = there(&after, p, now);
                // (What a pattern lacked is an empty track, or still lacking.)
                let empty = |t: &(String, usize, bool)| t.1 == 0 && !t.2;
                match old {
                    Some(old) => assert_eq!(new, Some(old), "{op}: pattern {p}, track {now}"),
                    None => assert!(new.as_ref().is_none_or(empty), "{op}: {new:?}"),
                }
            }
        }
        assert!(after.patterns.iter().all(|p| !p.tracks.is_empty()));
        d.undo();
        assert!(same_song(&d.song(), &before), "{op}");
        d.redo();
        assert!(same_song(&d.song(), &after), "{op}");
    }
}
