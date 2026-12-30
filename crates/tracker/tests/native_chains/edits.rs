//! The operations: what they do, answer and refuse.

use cubed_tracker::native::edit::{SongEdit, SONG_CHAIN};
use cubed_tracker::native::Place;

use super::*;

#[test]
fn effects_are_added_where_they_are_told() {
    let mut d = doc();
    let r = ok(
        &mut d,
        json!({"op": "add_effect", "channel": 2, "kind": "delay", "input_db": -3}),
    );
    assert_eq!(
        r,
        json!({"id": 1, "changed": r["changed"], "revision": r["revision"]})
            .as_object()
            .map(|m| {
                let kept = m.iter().filter(|(_, v)| !v.is_null());
                Value::Object(kept.map(|(k, v)| (k.clone(), v.clone())).collect())
            })
            .unwrap()
    );
    assert_eq!(r["changed"]["chains"], json!([2]));
    ok(
        &mut d,
        json!({"op": "add_effect", "channel": 2, "kind": "gate", "at": 0, "key": 0, "off": true}),
    );
    ok(
        &mut d,
        json!({"op": "add_effect", "channel": 2, "kind": "equalizer", "at": 1, "params": {"mid1_gain": 4.5}}),
    );
    assert_eq!(
        chain(&d, Some(2)),
        json!({"input_db": -3, "off": false, "effects": [
        {"id": 2, "kind": "gate", "off": true, "key": 0, "params": {}},
        {"id": 3, "kind": "equalizer", "off": false, "params": {"mid1_gain": 4.5}},
        {"id": 1, "kind": "delay", "off": false, "params": {}}]})
    );
    let r = ok(
        &mut d,
        json!({"op": "add_effect", "song": true, "kind": "loudness"}),
    );
    assert_eq!(r["changed"]["chains"], json!(["song"]));
    assert_eq!(d.last_changes().chains, SONG_CHAIN);
    assert_eq!(kinds(&d, None), ["loudness"]);
    // Only tracks with effects have a chain to show.
    assert!(d.mix()["tracks"][0].get("chain").is_none());
}

#[test]
fn an_effect_that_cannot_be_is_refused() {
    let mut d = full();
    for (op, word) in [
        (json!({"kind": "delay"}), "channel"),
        (
            json!({"channel": 1, "song": true, "kind": "delay"}),
            "either",
        ),
        (json!({"channel": 4, "kind": "delay"}), "does not exist"),
        (json!({"channel": 999, "kind": "delay"}), "does not exist"),
        (json!({"channel": 0}), "kind"),
        (json!({"channel": 0, "kind": "shimmer"}), "equalizer"),
        (json!({"channel": 0, "kind": "loudness"}), "song's end"),
        (json!({"channel": 0, "kind": "bands"}), "song's end"),
        (json!({"channel": 0, "kind": "delay", "at": 1}), "'at'"),
        (
            json!({"channel": 0, "kind": "delay", "params": {"warmth": 1}}),
            "feedback",
        ),
        (
            json!({"channel": 0, "kind": "delay", "params": {"feedback": 99}}),
            "feedback",
        ),
        (
            json!({"channel": 0, "kind": "delay", "params": {"feedback": "a lot"}}),
            "feedback",
        ),
        (
            json!({"channel": 0, "kind": "delay", "params": 3}),
            "params",
        ),
        (json!({"channel": 0, "kind": "delay", "key": 1}), "listen"),
        (json!({"channel": 0, "kind": "gate", "key": 0}), "own track"),
        (
            json!({"channel": 0, "kind": "gate", "key": 7}),
            "does not exist",
        ),
        (json!({"channel": 0, "kind": "gate", "volume": 7}), "volume"),
        (
            json!({"channel": 0, "kind": "gate", "input_db": 37}),
            "input_db",
        ),
        (
            json!({"channel": 1, "kind": "gate", "input_db": 3}),
            "edit_chain",
        ),
    ] {
        let mut op = op;
        op["op"] = json!("add_effect");
        let e = err(&mut d, op.clone());
        assert!(e.contains(word), "{op}: {e}");
    }
    assert!(!d.can_undo());
}

#[test]
fn a_place_holds_eight_and_a_song_48() {
    let mut d = doc();
    let eight = json!(vec![json!({"kind": "gate"}); 8]);
    for t in 0..4 {
        ok(
            &mut d,
            json!({"op": "set_chain", "channel": t, "effects": eight}),
        );
        let e = err(
            &mut d,
            json!({"op": "add_effect", "channel": t, "kind": "delay"}),
        );
        assert!(e.contains('8'), "{e}");
    }
    let nine = json!(vec![json!({"kind": "gate"}); 9]);
    err(
        &mut d,
        json!({"op": "set_chain", "song": true, "effects": nine}),
    );
    ok(
        &mut d,
        json!({"op": "set_chain", "song": true, "effects": eight}),
    );
    ok(&mut d, json!({"op": "set_channels", "count": 6}));
    ok(
        &mut d,
        json!({"op": "set_chain", "channel": 4, "effects": eight}),
    );
    let e = err(
        &mut d,
        json!({"op": "add_effect", "channel": 5, "kind": "delay"}),
    );
    assert!(e.contains("48"), "{e}");
    let copy = json!({"op": "move_effect", "id": ids(&d, Some(0))[0], "channel": 5, "copy": true});
    err(&mut d, copy);
    err(&mut d, json!({"op": "duplicate_track", "channel": 0}));
    // A chain that is full can be put in another order, and replaced.
    let first = ids(&d, Some(0))[0];
    ok(&mut d, json!({"op": "move_effect", "id": first, "at": 7}));
    assert_eq!(ids(&d, Some(0))[7], first);
    ok(
        &mut d,
        json!({"op": "set_chain", "channel": 0, "effects": eight}),
    );
    let one = ids(&d, Some(1))[0];
    ok(
        &mut d,
        json!({"op": "move_effect", "id": one, "channel": 5}),
    );
    assert_eq!((ids(&d, Some(1)).len(), ids(&d, Some(5))), (7, vec![one]));
    let limits = d.info()["limits"]["effects"].clone();
    assert_eq!(limits, json!({"chain": 8, "song": 48}));
}

#[test]
fn a_change_of_an_effect_leaves_the_rest_of_it() {
    let mut d = full();
    let r = ok(
        &mut d,
        json!({"op": "set_effect", "id": 2, "params": {"high_gain": 2.5}}),
    );
    assert_eq!(r["changed"]["chains"], json!([3]));
    assert_eq!(
        effects(&d, Some(3))[0]["params"],
        json!({"mid1_gain": -3, "high_gain": 2.5})
    );
    // Back to the default: null, false, or its number.
    ok(
        &mut d,
        json!({"op": "set_effect", "id": 2, "params": {"mid1_gain": null}}),
    );
    ok(
        &mut d,
        json!({"op": "set_effect", "id": 2, "params": {"high_gain": 0}}),
    );
    assert_eq!(effects(&d, Some(3))[0]["params"], json!({}));

    ok(&mut d, json!({"op": "set_effect", "id": 3, "off": false}));
    let compressor = &effects(&d, Some(3))[1];
    assert_eq!(
        (&compressor["off"], &compressor["key"]),
        (&json!(false), &json!(0))
    );
    ok(&mut d, json!({"op": "set_effect", "id": 3, "key": 2}));
    assert_eq!(effects(&d, Some(3))[1]["key"], 2);
    ok(&mut d, json!({"op": "set_effect", "id": 3, "key": false}));
    assert!(effects(&d, Some(3))[1].get("key").is_none());

    for (op, word) in [
        (json!({"id": 2}), "params"),
        (json!({"id": 77, "off": true}), "77"),
        (json!({"off": true}), "id"),
        (json!({"id": 2, "params": {"mid1_gain": 400}}), "mid1_gain"),
        (json!({"id": 2, "params": {"nothing": 1}}), "mid1_gain"),
        (json!({"id": 2, "key": 0}), "listen"),
        (json!({"id": 3, "key": 3}), "own track"),
        (json!({"id": 3, "off": "yes"}), "off"),
    ] {
        let mut op = op;
        op["op"] = json!("set_effect");
        let e = err(&mut d, op.clone());
        assert!(e.contains(word), "{op}: {e}");
    }
}

#[test]
fn an_option_goes_by_its_name_or_its_number() {
    use cubed_dsp::chain_effects::ChainKind;
    let find = |k: &ChainKind| Some((*k, k.params().iter().position(|p| p.options.len() > 2)?));
    let (kind, index) = ChainKind::ALL.iter().find_map(find).unwrap();
    let param = &kind.params()[index];
    let mut d = doc();
    let place = if kind.place().allows(false) {
        json!(0)
    } else {
        json!(null)
    };
    let song = place.is_null();
    let id = ok(
        &mut d,
        json!({"op": "add_effect", "channel": place, "song": song, "kind": kind.name()}),
    )["id"]
        .clone();
    let place = (!song).then_some(0);
    let other = (0..param.options.len())
        .find(|i| *i as f32 != param.default)
        .unwrap();
    for value in [json!(param.options[other]), json!(other)] {
        ok(
            &mut d,
            json!({"op": "set_effect", "id": id, "params": {param.key: null}}),
        );
        ok(
            &mut d,
            json!({"op": "set_effect", "id": id, "params": {param.key: value}}),
        );
        assert_eq!(effects(&d, place)[0]["params"][param.key], json!(other));
    }
    for value in [json!("nothing"), json!(0.5), json!(param.options.len())] {
        err(
            &mut d,
            json!({"op": "set_effect", "id": id, "params": {param.key: value}}),
        );
    }
}

#[test]
fn effects_move_within_a_chain_and_to_others() {
    let mut d = full();
    let r = ok(&mut d, json!({"op": "move_effect", "id": 3, "at": 0}));
    assert_eq!(
        (&r["id"], &r["changed"]["chains"]),
        (&json!(3), &json!([3]))
    );
    assert_eq!(ids(&d, Some(3)), [3, 2]);
    // To where it is: nothing.
    let was = d.revision();
    ok(&mut d, json!({"op": "move_effect", "id": 3, "at": 0}));
    assert_eq!(d.revision(), was);

    let r = ok(
        &mut d,
        json!({"op": "move_effect", "id": 2, "song": true, "at": 1}),
    );
    assert_eq!(r["changed"]["chains"], json!([3, "song"]));
    assert_eq!((ids(&d, Some(3)), ids(&d, None)), (vec![3], vec![4, 2, 5]));
    // The last one takes the head along.
    ok(&mut d, json!({"op": "move_effect", "id": 3, "channel": 2}));
    assert!(chain(&d, Some(3)).is_null());
    assert_eq!(chain(&d, Some(2))["input_db"], 0);

    let r = ok(&mut d, json!({"op": "move_effect", "id": 3, "copy": true}));
    let copy = r["id"].as_u64().unwrap();
    assert!(copy > 5);
    assert_eq!(ids(&d, Some(2)), [3, copy]);
    let e = effects(&d, Some(2));
    assert_eq!(
        (&e[0]["key"], &e[0]["params"]),
        (&e[1]["key"], &e[1]["params"])
    );

    err(&mut d, json!({"op": "move_effect", "id": 3}));
    err(&mut d, json!({"op": "move_effect", "id": 3, "at": 2}));
    err(&mut d, json!({"op": "move_effect", "id": 3, "channel": 9}));
    // It listens to track 0.
    let e = err(&mut d, json!({"op": "move_effect", "id": 3, "channel": 0}));
    assert!(e.contains("own track"), "{e}");
    let loud = ok(
        &mut d,
        json!({"op": "add_effect", "song": true, "kind": "loudness"}),
    )["id"]
        .clone();
    let e = err(
        &mut d,
        json!({"op": "move_effect", "id": loud, "channel": 0}),
    );
    assert!(e.contains("song's end"), "{e}");
}

#[test]
fn a_whole_chain_is_set_at_once() {
    let mut d = full();
    let list = effects(&d, Some(3));
    // What `mix` says of one chain can be given to another place.
    let r = ok(
        &mut d,
        json!({"op": "set_chain", "channel": 1, "effects": list}),
    );
    assert_eq!(r["changed"]["chains"], json!([1]));
    assert_eq!(r["ids"], json!(ids(&d, Some(1))));
    assert_eq!(ids(&d, Some(3)), [2, 3], "ids are not given twice");
    assert_eq!(kinds(&d, Some(1)), kinds(&d, Some(3)));
    assert_eq!(effects(&d, Some(1))[1]["key"], 0);

    // The head stays, if nothing is said of it.
    ok(
        &mut d,
        json!({"op": "set_chain", "channel": 3, "effects": [{"kind": "delay"}]}),
    );
    let c = chain(&d, Some(3));
    assert_eq!((&c["input_db"], &c["off"]), (&json!(-6.5), &json!(true)));
    ok(
        &mut d,
        json!({"op": "set_chain", "channel": 3, "effects": [{"kind": "delay"}], "input_db": 1, "off": false}),
    );
    let c = chain(&d, Some(3));
    assert_eq!((&c["input_db"], &c["off"]), (&json!(1), &json!(false)));

    let r = ok(
        &mut d,
        json!({"op": "set_chain", "channel": 3, "effects": []}),
    );
    assert_eq!(r["ids"], json!([]));
    assert!(chain(&d, Some(3)).is_null());

    err(&mut d, json!({"op": "set_chain", "channel": 3}));
    let e = err(
        &mut d,
        json!({"op": "set_chain", "channel": 0, "effects": [{"kind": "delay"}, {"kind": "gate", "key": 0}]}),
    );
    assert!(e.contains("own track"), "{e}");
    let e = err(
        &mut d,
        json!({"op": "set_chain", "channel": 0, "effects": [{"kind": "delay"}, {"kind": "delay", "params": {"mix": 7}}]}),
    );
    assert!(e.contains("effect 1"), "{e}");
    err(
        &mut d,
        json!({"op": "set_chain", "channel": 0, "effects": [7]}),
    );
    err(
        &mut d,
        json!({"op": "set_chain", "channel": 0, "effects": [{"kind": "delay", "mix": 1}]}),
    );
}

#[test]
fn the_head_of_a_chain_is_set() {
    let mut d = full();
    let r = ok(
        &mut d,
        json!({"op": "edit_chain", "song": true, "off": true}),
    );
    assert_eq!(r["changed"]["chains"], json!(["song"]));
    ok(
        &mut d,
        json!({"op": "edit_chain", "song": true, "input_db": 0}),
    );
    let c = chain(&d, None);
    assert_eq!((&c["input_db"], &c["off"]), (&json!(0), &json!(true)));
    err(
        &mut d,
        json!({"op": "edit_chain", "channel": 0, "off": true}),
    );
    err(&mut d, json!({"op": "edit_chain", "channel": 1}));
    err(
        &mut d,
        json!({"op": "edit_chain", "channel": 1, "input_db": -25}),
    );
}

/// Two tracks cannot listen to each other, whichever way round and however far.
#[test]
fn rings_are_refused_by_the_names_of_the_tracks() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_channel", "channel": 0, "name": "Kick"}),
    );
    let gate = |t: usize, key: usize| json!({"op": "add_effect", "channel": t, "kind": "gate", "key": key});
    ok(&mut d, gate(1, 0));
    let e = err(&mut d, gate(0, 1));
    assert!(e.contains("'Kick'"), "{e}");
    ok(&mut d, gate(2, 1));
    err(&mut d, gate(0, 2));
    let free = ok(
        &mut d,
        json!({"op": "add_effect", "channel": 0, "kind": "gate"}),
    )["id"]
        .clone();
    err(&mut d, json!({"op": "set_effect", "id": free, "key": 2}));
    err(
        &mut d,
        json!({"op": "set_chain", "channel": 0, "effects": [{"kind": "gate", "key": 1}]}),
    );
    // The song hears any track.
    ok(
        &mut d,
        json!({"op": "add_effect", "song": true, "kind": "gate", "key": 2}),
    );
    let order = d.model().studio.as_ref().unwrap().chains.order();
    assert_eq!((order.tracks, order.dead), (vec![0, 1, 2], vec![]));
}

#[test]
fn tracks_run_after_those_they_listen_to_and_a_ring_of_a_file_is_silent() {
    let mut d = doc();
    for (t, key) in [(0, 3), (3, 2), (2, 1)] {
        ok(
            &mut d,
            json!({"op": "add_effect", "channel": t, "kind": "compressor", "key": key}),
        );
    }
    let order = |d: &NativeDoc| d.model().studio.as_ref().unwrap().chains.order();
    assert_eq!(order(&d).tracks, [2, 3, 0]);
    let mut chains = written(&d);
    chains
        .as_array_mut()
        .unwrap()
        .push(json!({"track": 1, "id": "T02", "effects": [
        {"id": 9, "kind": "gate", "key": {"track": 0, "id": "T01"}, "params": {}}]}));
    let mut d = with_chains(chains.clone());
    // The one that closes it, in the order of the tracks, hears nothing.
    let found = order(&d);
    assert_eq!(found.dead.len(), 1);
    let mut all = found.tracks;
    all.sort();
    assert_eq!(all, [0, 1, 2, 3]);
    assert!(d.validate().join("; ").contains("listens to this one"));
    // It can be edited on, and mended.
    ok(
        &mut d,
        json!({"op": "set_effect", "id": 9, "params": {"threshold_db": -20}}),
    );
    ok(&mut d, json!({"op": "set_effect", "id": 9, "key": false}));
    assert!(order(&d).dead.is_empty());
}

/// What a playing song is told: the whole chain of each place that changed.
#[test]
fn a_player_is_sent_the_chains_that_changed() {
    let mut d = full();
    let sent = |d: &NativeDoc| -> Vec<(Place, usize)> {
        let edits = d.song_edits().expect("the song plays on");
        edits
            .into_iter()
            .map(|e| match e {
                SongEdit::Chain { place, chain } => (place, chain.map_or(0, |c| c.effects.len())),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    ok(&mut d, json!({"op": "move_effect", "id": 2, "song": true}));
    assert_eq!(sent(&d), [(Place::Track(3), 1), (Place::Song, 3)]);
    ok(&mut d, json!({"op": "remove_effect", "id": 3}));
    assert_eq!(sent(&d), [(Place::Track(3), 0)]);
    d.undo().unwrap();
    assert_eq!(sent(&d), [(Place::Track(3), 1)]);
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 3, "volume": 0.4}),
    );
    assert_eq!(d.last_changes().chains, 0);
}

/// The page shows these to a person: they say the same as long as it does.
#[test]
fn the_messages_a_page_shows() {
    let mut d = full();
    ok(
        &mut d,
        json!({"op": "set_channel", "channel": 0, "name": "Kick"}),
    );
    ok(
        &mut d,
        json!({"op": "set_channel", "channel": 3, "name": "Bass"}),
    );
    let gate = |t: usize, key: usize| json!({"op": "add_effect", "channel": t, "kind": "gate", "key": key});
    let ring = "'Kick' and 'Bass' cannot listen to each other";
    assert_eq!(err(&mut d, gate(0, 3)), ring);
    let own = "an effect cannot listen to its own track, 'Kick'";
    assert_eq!(err(&mut d, gate(0, 0)), own);
    let none = "track 4 does not exist (the song has 4; tracks count from 0)";
    assert_eq!(err(&mut d, gate(4, 0)), none);
    assert_eq!(err(&mut d, gate(0, 4)), none);
    assert_eq!(
        err(&mut d, json!({"op": "remove_effect", "id": 77})),
        "the song has no effect 77"
    );

    let eight = json!(vec![json!({"kind": "gate"}); 8]);
    ok(&mut d, json!({"op": "set_channels", "count": 7}));
    for t in 0..6 {
        ok(
            &mut d,
            json!({"op": "set_chain", "channel": t, "effects": eight}),
        );
        if t == 0 {
            assert_eq!(err(&mut d, gate(0, 1)), "a chain holds 8 effects");
            ok(
                &mut d,
                json!({"op": "set_chain", "song": true, "effects": []}),
            );
        }
    }
    assert_eq!(
        err(&mut d, gate(6, 1)),
        "a song holds 48 effects (it has 48)"
    );
}
