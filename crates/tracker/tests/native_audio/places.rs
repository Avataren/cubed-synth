//! Where clips are after they were moved, and after edits of the order list, of patterns and of
//! whole tracks.

use super::*;

/// A clip at the start of each place of the order list on track 1, and one on track 2.
fn placed() -> (NativeDoc, Vec<u32>) {
    let mut d = recorded();
    let mut ids: Vec<u32> = (0..4)
        .map(|order| {
            add(&mut d, json!({"channel": 1, "order": order, "tick": 10 * order, "seconds": 0.2, "recording": "r1"}))
        })
        .collect();
    ids.push(add(
        &mut d,
        json!({"channel": 2, "order": 2, "tick": 77, "seconds": 0.2, "recording": "r2"}),
    ));
    (d, ids)
}

/// Where the clips are: order by id.
fn orders(d: &NativeDoc, ids: &[u32]) -> Vec<Option<u16>> {
    let places = all(d);
    let of = |id: &u32| places.iter().find(|p| p.0 == *id).map(|p| p.2);
    ids.iter().map(of).collect()
}

#[test]
fn clips_move_along_the_song_over_the_ends_of_patterns() {
    let (mut d, ids) = placed();
    let (a, b) = (ids[0], ids[4]);
    let done = ok(
        &mut d,
        json!({"op": "move_audio", "ids": [a, b], "ticks": 16 * 240 + 5}),
    );
    assert_eq!(
        (&done["ids"], &done["ticks"]),
        (&json!([a, b]), &json!(3845))
    );
    assert_eq!(d.undo_label(), Some("Move recorded clip"));
    let at = |d: &NativeDoc, id| (clip(d, id).order, clip(d, id).tick);
    assert_eq!((at(&d, a), at(&d, b)), ((1, 5), (3, 82)));
    // As far as the first can go back, together.
    let done = ok(
        &mut d,
        json!({"op": "move_audio", "ids": [a, b], "ticks": -99_999}),
    );
    assert_eq!(done["ticks"], -3845);
    assert_eq!((at(&d, a), at(&d, b)), ((0, 0), (2, 77)));
    // And on, to the last tick.
    let done = ok(
        &mut d,
        json!({"op": "move_audio", "ids": [a, b], "ticks": 99_999}),
    );
    assert_eq!(done["ticks"], 24 * 240 + 16 * 240 - 77 - 1);
    assert_eq!(at(&d, b), (3, 24 * 240 - 1));
    d.undo();
    // To the other track, as copies.
    let done = ok(
        &mut d,
        json!({"op": "move_audio", "ids": [a], "channels": 1, "copy": true}),
    );
    let copy = done["ids"][0].as_u64().unwrap() as u32;
    assert!(!ids.contains(&copy));
    assert_eq!((clip(&d, copy).track, clip(&d, a).track), (2, 1));
    assert_eq!(d.undo_label(), Some("Copy recorded clip"));
    // Nowhere is no step.
    let rev = d.revision();
    ok(&mut d, json!({"op": "move_audio", "ids": [a], "ticks": -5}));
    assert_eq!(d.revision(), rev);
}

#[test]
fn the_order_list_takes_its_clips_along() {
    let some = |list: &[u16]| -> Vec<Option<u16>> { list.iter().map(|o| Some(*o)).collect() };
    let (d, ids) = placed();
    let first = d.to_bytes().unwrap();
    assert_eq!(orders(&d, &ids), some(&[0, 1, 2, 3, 2]));
    let mut gone = some(&[0, 1, 2, 2, 2]);
    (gone[2], gone[4]) = (None, None);
    let mut no_first = some(&[0, 0, 0, 1, 0]);
    (no_first[0], no_first[2], no_first[4]) = (None, None, None);
    for (op, wanted) in [
        (
            json!({"op": "insert_order", "index": 2, "pattern": 1}),
            some(&[0, 1, 3, 4, 3]),
        ),
        (
            json!({"op": "insert_order", "index": 0, "pattern": 1}),
            some(&[1, 2, 3, 4, 3]),
        ),
        (
            json!({"op": "insert_order", "index": 4, "pattern": 1}),
            some(&[0, 1, 2, 3, 2]),
        ),
        (json!({"op": "delete_order", "index": 2}), gone),
        (
            json!({"op": "move_order", "from": 0, "to": 2}),
            some(&[2, 0, 1, 3, 1]),
        ),
        (
            json!({"op": "move_order", "from": 3, "to": 0}),
            some(&[1, 2, 3, 0, 3]),
        ),
        (
            json!({"op": "set_order", "index": 0, "pattern": 2}),
            some(&[0, 1, 2, 3, 2]),
        ),
        // Its places of the order list go with a pattern.
        (json!({"op": "delete_pattern", "pattern": 0}), no_first),
        (
            json!({"op": "duplicate_pattern", "pattern": 0}),
            some(&[0, 1, 2, 3, 2]),
        ),
        // A pattern that is made shorter or longer keeps them where they were.
        (
            json!({"op": "set_pattern_rows", "pattern": 0, "rows": 1}),
            some(&[0, 1, 2, 3, 2]),
        ),
    ] {
        let mut d = NativeDoc::from_song(d.song()).unwrap();
        let ids: Vec<u32> = {
            // (The ids are given anew when a song is opened.)
            let (was, now) = (d.audio().unwrap().clone(), placed().0);
            let old = now.audio().unwrap().clips.iter().map(|c| c.id);
            let new: Vec<(u32, u32)> = old.zip(was.clips.iter().map(|c| c.id)).collect();
            ids.iter()
                .map(|id| new.iter().find(|n| n.0 == *id).unwrap().1)
                .collect()
        };
        let ticks = |d: &NativeDoc| {
            all(d)
                .iter()
                .map(|c| (c.0, c.3))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let was = ticks(&d);
        ok(&mut d, op.clone());
        assert_eq!(orders(&d, &ids), wanted, "{op}");
        assert!(ticks(&d).iter().all(|(id, t)| was[id] == *t), "{op}");
        d.undo();
        assert_eq!(d.to_bytes().unwrap(), first, "{op}");
        d.redo();
        assert_eq!(orders(&d, &ids), wanted, "{op}");
    }
}

#[test]
fn a_shortened_pattern_gives_its_clips_back() {
    let (mut d, ids) = placed();
    ok(
        &mut d,
        json!({"op": "move_audio", "ids": [ids[4]], "ticks": 3000}),
    );
    let was = clip(&d, ids[4]);
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 2}),
    );
    assert_eq!(clip(&d, ids[4]), was);
    let view = |d: &NativeDoc| {
        let v = d.audio_view()["clips"].as_array().unwrap().clone();
        v.into_iter().find(|c| c["id"] == ids[4]).unwrap()
    };
    assert_eq!(view(&d)["played"], false);
    // It can be taken back into the song by hand, or comes back with the rows.
    ok(
        &mut d,
        json!({"op": "move_audio", "ids": [ids[4]], "ticks": -100}),
    );
    assert_eq!(view(&d)["played"], true);
    d.undo();
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 16}),
    );
    assert_eq!((clip(&d, ids[4]), &view(&d)["played"]), (was, &json!(true)));
}

#[test]
fn the_times_follow_the_song() {
    let (mut d, ids) = placed();
    let start = |d: &NativeDoc| {
        let c = clip(d, ids[3]);
        d.times().seconds(c.order, c.tick)
    };
    let was = start(&d);
    assert!(Arc::ptr_eq(&d.times(), &d.times()));
    ok(&mut d, json!({"op": "set_tempo", "tempo": 60}));
    // (The second pattern, played by speed 3, and all before the tempo of the last.)
    assert!((start(&d) - 2.0 * was).abs() < 1e-6, "{} {was}", start(&d));
    d.undo();
    assert_eq!(start(&d), was);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 3, "effect": 15, "param": 12}),
    );
    assert!(start(&d) > 1.5 * was);
    d.undo();
    assert!(close(start(&d), was));
    ok(&mut d, json!({"op": "delete_order", "index": 0}));
    assert!(close(d.times().seconds(2, 30), was - 2.0), "{was}");
}

#[test]
fn tracks_take_their_clips_along() {
    let (mut d, ids) = placed();
    let first = d.to_bytes().unwrap();
    let tracks = |d: &NativeDoc| -> Vec<(u8, u8)> {
        d.audio().map_or(vec![], |a| {
            a.tracks.iter().map(|t| (t.track, t.slot)).collect()
        })
    };
    let track = |d: &NativeDoc, id| clip(d, id).track;
    ok(
        &mut d,
        json!({"op": "set_audio_track", "channel": 2, "instrument": 2}),
    );

    ok(&mut d, json!({"op": "move_track", "channel": 2, "to": 0}));
    assert_eq!(tracks(&d), [(0, 2), (2, 1)]);
    assert_eq!((track(&d, ids[4]), track(&d, ids[0])), (0, 2));
    d.undo();

    ok(&mut d, json!({"op": "duplicate_track", "channel": 1}));
    assert_eq!(tracks(&d), [(1, 1), (2, 1), (3, 2)]);
    assert_eq!((track(&d, ids[4]), all(&d).len()), (3, 9));
    let of = |t: u8| -> Vec<AudioClip> {
        let clips = d.audio().unwrap().clips.iter().filter(|c| c.track == t);
        clips
            .map(|c| AudioClip {
                track: 0,
                ..c.clone()
            })
            .collect()
    };
    assert_eq!(of(1), of(2));
    let unique: std::collections::HashSet<u32> = all(&d).iter().map(|c| c.0).collect();
    assert_eq!(unique.len(), 9);
    d.undo();

    refused(
        &mut d,
        json!({"op": "remove_track", "channel": 1}),
        "recorded clips",
    );
    ok(
        &mut d,
        json!({"op": "remove_track", "channel": 1, "force": true}),
    );
    assert_eq!((tracks(&d), all(&d).len()), (vec![(1, 2)], 1));
    assert_eq!(track(&d, ids[4]), 1);
    d.undo();

    refused(
        &mut d,
        json!({"op": "set_channels", "count": 2}),
        "recorded clips",
    );
    ok(
        &mut d,
        json!({"op": "set_channels", "count": 2, "force": true}),
    );
    assert_eq!((tracks(&d), all(&d).len()), (vec![(1, 1)], 4));
    d.undo();
    d.undo();
    assert_eq!(d.to_bytes().unwrap(), first);
}
