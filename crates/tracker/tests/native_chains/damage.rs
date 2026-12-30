//! Chains that are damaged, too long, or from a later version: the faders stay, what is not
//! understood is written back, and what is understood is played.

use super::*;

/// It opens with its faders, and writes and reads the same from then on.
fn holds(chains: &Value) -> NativeDoc {
    let d = with_chains(chains.clone());
    let what = chains.to_string().chars().take(200).collect::<String>();
    faders_hold(&d, &what);
    let first = text(d.model());
    let again = reopened(&d);
    assert_eq!(text(again.model()), first, "{what}");
    d.validate();
    d
}

#[test]
fn what_is_no_list_is_kept_until_a_chain_is_edited() {
    for chains in [
        json!(null),
        json!(7),
        json!("x"),
        json!({"track": 1}),
        json!(true),
    ] {
        let mut d = holds(&chains);
        assert_eq!(written(&d), chains);
        let problem = d.mix()["problem"].as_str().map(str::to_owned);
        assert_eq!(problem.is_some(), !chains.is_null(), "{problem:?}");
        // A fader leaves it alone.
        ok(
            &mut d,
            json!({"op": "set_strip", "channel": 0, "volume": 0.75}),
        );
        assert_eq!(written(&d), chains);
        ok(
            &mut d,
            json!({"op": "add_effect", "channel": 0, "kind": "delay"}),
        );
        assert_eq!(kinds(&d, Some(0)), ["delay"]);
        assert!(d.mix().get("problem").is_none());
        d.undo().unwrap();
        assert_eq!(written(&d), chains);
    }
}

#[test]
fn entries_that_are_no_chain_are_kept_beside_the_others() {
    for bad in [
        json!(7),
        json!(null),
        json!([]),
        json!({}),
        json!({"track": 1}),
        json!({"track": 0, "effects": 3}),
        json!({"bus": "drums", "effects": [{"kind": "delay"}]}),
        json!({"track": -1, "effects": [{"kind": "delay"}]}),
        json!({"track": 0.5, "effects": [{"kind": "delay"}]}),
        json!({"track": 2, "id": "T03", "effects": [], "later": {"a": 1}}),
    ] {
        let good =
            json!({"track": 0, "id": "T01", "effects": [{"id": 1, "kind": "delay", "params": {}}]});
        let mut d = holds(&json!([bad, good]));
        assert_eq!(kinds(&d, Some(0)), ["delay"], "{bad}");
        assert_eq!(written(&d), json!([good, bad]));
        // An edit of another chain leaves it there.
        ok(
            &mut d,
            json!({"op": "add_effect", "channel": 1, "kind": "gate"}),
        );
        assert_eq!(written(&d)[2], bad);
    }
}

#[test]
fn an_effect_that_is_not_known_passes_and_can_be_moved() {
    let odd = json!({"id": 7, "kind": "shimmer", "off": true, "params": {"a": [1, 2]}, "x": "y"});
    let mut d = holds(&json!([{"track": 0, "id": "T01", "effects": [
        {"id": 3, "kind": "delay", "params": {}}, odd]}]));
    let of = &effects(&d, Some(0))[1];
    assert_eq!(
        (&of["id"], &of["kind"], &of["unknown"]),
        (&json!(7), &json!("shimmer"), &json!(true))
    );
    let problem = chain(&d, Some(0))["problem"].as_str().unwrap().to_owned();
    assert!(problem.contains("shimmer"), "{problem}");
    assert!(d.validate().join("; ").contains("shimmer"));
    let e = err(
        &mut d,
        json!({"op": "set_effect", "id": 7, "params": {"a": 1}}),
    );
    assert!(e.contains("shimmer"), "{e}");
    err(&mut d, json!({"op": "set_effect", "id": 7, "off": false}));

    ok(&mut d, json!({"op": "move_effect", "id": 7, "at": 0}));
    assert_eq!(written(&d)[0]["effects"][0], odd);
    ok(&mut d, json!({"op": "move_effect", "id": 7, "song": true}));
    assert_eq!(written(&d)[1]["effects"], json!([odd]));
    let copy = ok(
        &mut d,
        json!({"op": "move_effect", "id": 7, "channel": 2, "copy": true}),
    )["id"]
        .clone();
    let mut other = odd.clone();
    other["id"] = copy.clone();
    assert_eq!(written(&d)[1]["effects"], json!([other]));
    ok(&mut d, json!({"op": "remove_effect", "id": copy}));
    ok(&mut d, json!({"op": "remove_effect", "id": 7}));
    assert_eq!(kinds(&d, None), Vec::<String>::new());
}

#[test]
fn effects_that_are_none_are_kept_in_their_place() {
    for bad in [
        json!(5),
        json!(null),
        json!([1]),
        json!({"id": 9}),
        json!({"id": 9, "kind": 4}),
        json!({"id": 9, "kind": "delay", "params": 3}),
        json!({"id": 9, "kind": "delay", "params": [1]}),
        // It can only stand at the song's end.
        json!({"id": 9, "kind": "loudness", "params": {"amount": 0.5}}),
    ] {
        let of = json!([{"track": 0, "id": "T01", "effects": [
            {"id": 1, "kind": "delay", "params": {}}, bad, {"id": 2, "kind": "gate", "params": {}}]}]);
        let d = holds(&of);
        assert_eq!(written(&d), of);
        assert_eq!(effects(&d, Some(0))[1]["unknown"], true);
        assert!(!chain(&d, Some(0))["problem"].is_null());
        assert_eq!(effects(&d, Some(0)).len(), 3);
    }
}

/// One that stands in a wrong place is read when it is moved to a right one.
#[test]
fn a_misplaced_effect_is_itself_again_where_it_may_stand() {
    let mut d =
        holds(&json!([{"track": 0, "id": "T01", "effects": [{"id": 9, "kind": "loudness"}]}]));
    ok(&mut d, json!({"op": "move_effect", "id": 9, "song": true}));
    let e = &effects(&d, None)[0];
    assert_eq!((&e["kind"], &e["id"]), (&json!("loudness"), &json!(9)));
    assert!(e.get("unknown").is_none());
}

#[test]
fn values_that_cannot_be_are_played_as_near_as_can_be_and_written_as_they_were() {
    let of = json!([{"track": 0, "id": "T01", "effects": [{"id": 1, "kind": "delay", "params":
        {"feedback": 99, "mix": "loud", "warmth": 3}}]}]);
    let mut d = holds(&of);
    assert_eq!(written(&d), of);
    let e = &d.model().studio.as_ref().unwrap().chains.tracks[0]
        .as_ref()
        .unwrap()
        .effects[0];
    let kind = e.kind().unwrap();
    let (feedback, mix) = (kind.param("feedback").unwrap(), kind.param("mix").unwrap());
    assert_eq!(e.value(feedback), kind.params()[feedback].max);
    assert_eq!(e.value(mix), kind.params()[mix].default);
    let problem = chain(&d, Some(0))["problem"].as_str().unwrap().to_owned();
    for word in ["feedback", "mix", "warmth"] {
        assert!(problem.contains(word), "{word}: {problem}");
    }
    // Set by hand it is what was set; the others stay.
    ok(
        &mut d,
        json!({"op": "set_effect", "id": 1, "params": {"feedback": 0.25}}),
    );
    let params = json!({"feedback": 0.25, "mix": "loud", "warmth": 3});
    assert_eq!(written(&d)[0]["effects"][0]["params"], params);
}

#[test]
fn a_damaged_head_is_a_plain_one_until_it_is_set() {
    let of = json!([{"track": 0, "id": "T01", "input_db": 99, "off": "yes", "colour": "red",
        "effects": [{"id": 1, "kind": "gate", "off": 1, "key": "kick", "params": {}, "note": [1]}]}]);
    let mut d = holds(&of);
    assert_eq!(written(&d), of);
    let c = chain(&d, Some(0));
    assert_eq!((&c["input_db"], &c["off"]), (&json!(36), &json!(false)));
    // It hears silence: not itself, which would be another sound.
    assert_eq!(
        (&c["effects"][0]["key"], &c["effects"][0]["off"]),
        (&json!(-1), &json!(false))
    );
    for word in ["input_db", "off", "key"] {
        assert!(c["problem"].as_str().unwrap().contains(word), "{c}");
    }
    ok(
        &mut d,
        json!({"op": "edit_chain", "channel": 0, "input_db": 3, "off": false}),
    );
    ok(
        &mut d,
        json!({"op": "set_effect", "id": 1, "off": false, "key": false}),
    );
    let of = json!([{"track": 0, "id": "T01", "input_db": 3, "colour": "red",
        "effects": [{"id": 1, "kind": "gate", "params": {}, "note": [1]}]}]);
    assert_eq!(written(&d), of);
    assert!(chain(&d, Some(0)).get("problem").is_none());
}

#[test]
fn ids_that_are_doubled_or_missing_are_given_anew() {
    let d = holds(&json!([
        {"track": 0, "id": "T01", "effects": [{"id": 5, "kind": "delay"}, {"id": 5, "kind": "gate"}, {"kind": "chorus"}]},
        {"song": true, "effects": [{"id": 5, "kind": "limiter"}, {"id": -1, "kind": "delay"},
            {"id": 1.5, "kind": "delay"}, {"id": 1e12, "kind": "delay"}, {"id": 2, "kind": "later"}]}]));
    let mut all = ids(&d, Some(0));
    assert_eq!(all[0], 5, "the first keeps its own");
    all.extend(ids(&d, None));
    assert_eq!(*all.last().unwrap(), 2);
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 8);
}

#[test]
fn a_second_chain_for_a_place_stands_behind_the_first() {
    let d = holds(&json!([
        {"track": 0, "id": "T01", "input_db": 1, "effects": [{"id": 1, "kind": "delay"}]},
        {"track": 0, "id": "T01", "input_db": 2, "effects": [{"id": 2, "kind": "gate", "key": {"track": 1, "id": "T02"}}]},
        {"song": true, "effects": [{"id": 3, "kind": "limiter"}]},
        {"song": true, "effects": [{"id": 4, "kind": "loudness"}]}]));
    assert_eq!(kinds(&d, Some(0)), ["delay", "gate"]);
    assert_eq!(effects(&d, Some(0))[1]["key"], 1);
    assert_eq!(chain(&d, Some(0))["input_db"], 1);
    assert_eq!(kinds(&d, None), ["limiter", "loudness"]);
}

#[test]
fn a_second_chain_without_the_id_of_its_track_is_not_lost() {
    let d = holds(&json!([
        {"track": 0, "effects": [{"id": 1, "kind": "delay"}]},
        {"track": 0, "effects": [{"id": 2, "kind": "gate"}]}]));
    assert_eq!(kinds(&d, Some(0)), ["delay", "gate"]);
}

/// A song of more tracks than open for editing is read and written all the same.
#[test]
fn chains_of_tracks_over_the_limit_are_kept() {
    let mut v = json_of(doc().model());
    let track = |t: usize| json!({"id": format!("T{:03}", t + 1), "entries": []});
    v["data"]["patterns"][0]["tracks"] = (0..300).map(track).collect();
    let chain = |t: usize, id: &str| {
        json!({"track": t, "id": id, "effects": [
        {"id": 1, "kind": "gate", "key": {"track": 31, "id": "T032"}, "params": {}}]})
    };
    // (The last says a wrong number: its id decides.)
    let far = [chain(39, "T040"), chain(299, "T300"), chain(3, "T290")];
    let mut chains = vec![chain(2, "T003")];
    chains.extend(far.clone());
    v["data"]["studio"] = json!({"chains": chains});
    let song = read_cmod(v.to_string().as_bytes()).unwrap();
    let held = &song.studio.as_ref().unwrap().chains;
    assert_eq!((held.iter().count(), held.kept.len()), (1, 3));
    let first = text(&song);
    let written = &json_of(&song)["data"]["studio"]["chains"];
    assert_eq!(written[0], chain(2, "T003"));
    // (A number that no track can have is not repeated.)
    assert_eq!(written[1]["id"], "T040");
    assert_eq!(written[2]["id"], "T300");
    assert_eq!(written[3], far[2]);
    for i in 1..4 {
        assert_eq!(written[i]["effects"], far[0]["effects"]);
    }
    assert_eq!(text(&read_cmod(first.as_bytes()).unwrap()), first);
    assert!(NativeDoc::from_song(song).is_err());
}

/// Very many tracks, patterns and chains take the time of reading them, not of trying each with
/// each.
#[test]
fn a_file_of_very_many_tracks_and_chains_is_read_at_once() {
    let tracks = vec![r#"{"entries":[]}"#; 100_000].join(",");
    let many = |entry: &str| vec![entry; 256 * 1024 / (entry.len() + 1) - 1].join(",");
    let wide = format!(r#"{{"id":"p","rows":64,"tracks":[{tracks}]}}"#);
    let narrow = (0..20_000).map(|i| format!(r#"{{"id":"q{i}","rows":1,"tracks":[]}}"#));
    let patterns = narrow.chain([wide.clone()]).collect::<Vec<_>>().join(",");
    let mut v = json_of(doc().model());
    v["data"]["studio"] = json!({"chains": "CHAINS"});
    v["data"]["patterns"] = json!("PATTERNS");
    let frame = v.to_string();
    let keys = r#"{"track":0,"effects":[{"kind":"gate","key":{"id":"x"}},{"kind":"gate","key":{"id":"y"}}]}"#;
    for (patterns, entry) in [
        (&wide, r#"{"id":"x","effects":[0]}"#),
        (&wide, r#"{"id":"","effects":[0]}"#),
        (&wide, r#"{"track":0,"effects":[0]}"#),
        (&wide, keys),
        (&patterns, r#"{"id":"x","effects":[0]}"#),
        (&patterns, keys),
    ] {
        let file = frame
            .replace("\"PATTERNS\"", &format!("[{patterns}]"))
            .replace("\"CHAINS\"", &format!("[{}]", many(entry)));
        let time = |work: &dyn Fn()| {
            // (The best of three: the computer may be busy.)
            let once = |_| {
                let start = std::time::Instant::now();
                work();
                start.elapsed()
            };
            (0..3).map(once).min().unwrap()
        };
        let song = read_cmod(file.as_bytes()).unwrap();
        assert_eq!(song.track_count(), 100_000);
        let chains = song.studio.as_ref().map(|s| &s.chains);
        assert!(
            chains.is_none_or(|c| c.whole.is_none()),
            "{entry}: too long"
        );
        let read = time(&|| drop(read_cmod(file.as_bytes())));
        let written = time(&|| drop(text(&song)));
        let refused = time(&|| assert!(NativeDoc::from_song(song.clone()).is_err()));
        println!(
            "{} bytes, {entry}: {read:?}, {written:?}, {refused:?}",
            file.len()
        );
        let most = if cfg!(debug_assertions) { 5000 } else { 800 };
        for took in [read, written, refused] {
            assert!(took.as_millis() < most, "{entry}: {took:?}");
        }
    }
}

/// Nine and more at a place: eight are played, the others kept, and they come when there is room.
#[test]
fn what_is_over_the_limit_of_a_place_waits() {
    let effect =
        |id: usize| json!({"id": id, "kind": "delay", "params": {"feedback": id as f64 / 32.0}});
    let list: Vec<Value> = (1..=10).map(effect).collect();
    let of = json!([{"track": 0, "id": "T01", "effects": list}]);
    let mut d = holds(&of);
    assert_eq!(written(&d), of);
    assert_eq!(ids(&d, Some(0)), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert!(!chain(&d, Some(0))["problem"].is_null());
    err(
        &mut d,
        json!({"op": "add_effect", "channel": 0, "kind": "gate"}),
    );
    ok(&mut d, json!({"op": "move_effect", "id": 1, "at": 7}));
    assert_eq!(ids(&d, Some(0)), [2, 3, 4, 5, 6, 7, 8, 1]);
    ok(&mut d, json!({"op": "remove_effect", "id": 3}));
    assert_eq!(ids(&d, Some(0))[..7], [2, 4, 5, 6, 7, 8, 1]);
    let last = effects(&d, Some(0))[7].clone();
    assert_eq!(last["params"]["feedback"], 9.0 / 32.0);
    assert_eq!(written(&d)[0]["effects"].as_array().unwrap().len(), 9);
    d.undo().unwrap();
    d.undo().unwrap();
    assert_eq!(written(&d), of);
}

#[test]
fn a_song_plays_48_and_keeps_the_others() {
    let mut chains = Vec::new();
    for t in 0..8 {
        let list: Vec<Value> = (0..8)
            .map(|i| {
                json!({"id": t * 8 + i + 1, "kind": "gate", "params": {},
            "key": {"track": 0, "id": "T01"}})
            })
            .collect();
        chains.push(json!({"track": t, "id": format!("T{:02}", t + 1), "effects": list}));
    }
    let mut eight = doc();
    ok(&mut eight, json!({"op": "set_channels", "count": 8}));
    let mut v = json_of(eight.model());
    v["data"]["studio"] = json!({"chains": chains});
    let mut d = open(&v);
    let played = |d: &NativeDoc| {
        (0..8)
            .map(|t| effects(d, Some(t)).len())
            .collect::<Vec<_>>()
    };
    assert_eq!(written(&d), json!(chains));
    assert_eq!(played(&d), [8, 8, 8, 8, 8, 8, 0, 0]);
    err(
        &mut d,
        json!({"op": "add_effect", "song": true, "kind": "gate"}),
    );
    err(&mut d, json!({"op": "duplicate_track", "channel": 1}));
    // A track that goes makes room, and so it is when the song is read again.
    ok(
        &mut d,
        json!({"op": "remove_track", "channel": 0, "force": true}),
    );
    assert_eq!(played(&d), [8, 8, 8, 8, 8, 8, 0, 0]);
    assert_eq!(effects(&d, Some(5))[0]["key"], -1);
    let again = reopened(&d);
    assert_eq!(again.model(), d.model());
    d.undo().unwrap();
    assert_eq!(written(&d), json!(chains));
}

#[test]
fn chains_too_long_to_be_read_are_kept() {
    let long = "x".repeat(300 * 1024);
    let of = json!([{"track": 0, "id": "T01", "effects": [{"id": 1, "kind": "later", "x": long}]}]);
    let d = holds(&of);
    assert_eq!(written(&d), of);
    assert!(d.mix()["problem"].as_str().unwrap().contains("effects"));
    assert_eq!(kinds(&d, Some(0)), Vec::<String>::new());

    // Edits cannot make a song that long.
    let long = "x".repeat(100 * 1024);
    let mut d = holds(
        &json!([{"track": 0, "id": "T01", "effects": [{"id": 1, "kind": "later", "x": long}]}]),
    );
    ok(
        &mut d,
        json!({"op": "move_effect", "id": 1, "channel": 1, "copy": true}),
    );
    let e = err(
        &mut d,
        json!({"op": "move_effect", "id": 1, "channel": 1, "copy": true}),
    );
    assert!(e.contains("bytes"), "{e}");
    err(&mut d, json!({"op": "duplicate_track", "channel": 1}));
}

/// Spaces, escapes and deep nesting do not matter.
#[test]
fn text_with_spaces_and_escapes_is_the_same_song() {
    let of = json!([{"track": 0, "id": "T01", "effects": [
        {"id": 1, "kind": "a \"b\\", "params": {"x y": "  \\\" , [ {"}}]}]);
    let mut v = json_of(full().model());
    v["data"]["studio"]["chains"] = of.clone();
    let pretty = serde_json::to_string_pretty(&v).unwrap();
    let d = NativeDoc::from_song(read_cmod(pretty.as_bytes()).unwrap()).unwrap();
    assert_eq!(written(&d), of);
    assert_eq!(text(d.model()), text(open(&v).model()));

    let deep = format!("{}{}", "[".repeat(100), "]".repeat(100));
    let effect =
        format!(r#"[{{"track":0,"id":"T01","effects":[{{"id":1,"kind":"later","x":{deep}}}]}}]"#);
    let file = v.to_string().replace(&of.to_string(), &effect);
    assert!(file.contains(&deep));
    let d = NativeDoc::from_song(read_cmod(file.as_bytes()).unwrap()).unwrap();
    faders_hold(&d, "deep");
    assert!(text(d.model()).contains(&deep));
}

/// All the values inside `v`, as pointers.
fn inside(v: &Value, at: String, out: &mut Vec<String>) {
    match v {
        Value::Array(list) => {
            for (i, v) in list.iter().enumerate() {
                inside(v, format!("{at}/{i}"), out);
            }
        }
        Value::Object(map) => map
            .iter()
            .for_each(|(k, v)| inside(v, format!("{at}/{k}"), out)),
        _ => {}
    }
    out.push(at);
}

/// Values swapped, doubled, cut and replaced: the faders stay, what is written is read as the
/// same song, and it can be edited and undone. `CHAIN_ROUNDS=5000` does it that often.
#[test]
fn whatever_is_damaged_costs_no_fader() {
    let of = json_of(full().model())["data"]["studio"]["chains"].clone();
    let junk = [
        json!(null),
        json!(true),
        json!(false),
        json!(0),
        json!(-1),
        json!(1.5),
        json!(31),
        json!(32),
        json!(1e300),
        json!(4294967296u64),
        json!(""),
        json!("T01"),
        json!("T04"),
        json!("gate"),
        json!("loudness"),
        json!("shimmer"),
        json!([]),
        json!({}),
        json!([[]]),
        json!({"id": "T03"}),
        json!({"track": 2}),
        json!({"kind": "gate", "key": {"id": "T09"}}),
    ];
    let mut rng = steps::Rng(77);
    let mut unread = 0;
    let rounds = std::env::var("CHAIN_ROUNDS").map_or(300, |n| n.parse().unwrap());
    for round in 0..rounds {
        let mut chains = of.clone();
        for _ in 0..1 + rng.below(4) {
            let mut all = Vec::new();
            inside(&chains, String::new(), &mut all);
            let one = all[rng.below(all.len())].clone();
            let other = chains.pointer(&all[rng.below(all.len())]).unwrap().clone();
            let v = chains.pointer_mut(&one).unwrap();
            match (rng.below(4), &mut *v) {
                (0, _) => *v = other,
                (1, Value::Array(list)) => {
                    for _ in 0..rng.below(12) {
                        list.push(other.clone());
                    }
                }
                (1, Value::Object(map)) => {
                    let key =
                        ["key", "off", "track", "song", "id", "params", "later"][rng.below(7)];
                    map.insert(key.to_owned(), other);
                }
                (2, Value::Object(map)) => {
                    if let Some(key) = map.keys().nth(rng.below(map.len().max(1))).cloned() {
                        map.remove(&key);
                    }
                }
                _ => *v = junk[rng.below(junk.len())].clone(),
            }
        }
        let mut d = holds(&chains);
        let before = text(d.model());
        for id in ids(&d, Some(3)).into_iter().chain(ids(&d, None)).take(4) {
            for op in [
                json!({"op": "set_effect", "id": id, "off": true}),
                json!({"op": "move_effect", "id": id, "channel": 0, "copy": true}),
                json!({"op": "move_effect", "id": id, "channel": 2}),
                json!({"op": "move_track", "channel": 2, "to": 1}),
                json!({"op": "remove_effect", "id": id}),
            ] {
                let _ = d.apply(&op);
                let now = text(d.model());
                let again = text(reopened(&d).model());
                assert_eq!(again, now, "round {round}, {op}: {chains}");
            }
        }
        while d.undo().is_some() {}
        assert_eq!(text(d.model()), before, "round {round}: {chains}");
        unread += usize::from(!d.validate().is_empty());
    }
    assert!(unread > rounds / 6, "only {unread} had something to say");
}
