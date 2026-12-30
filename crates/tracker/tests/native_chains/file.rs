//! What is written, and that it is read again.

use cubed_tracker::native::chain::{read_entry, write_entry};
use cubed_tracker::native::Place;

use super::*;

#[test]
fn a_chain_is_a_line_with_what_is_not_as_usual() {
    let written = text(full().model());
    for line in [
        r#"{"track":1,"id":"T02","effects":[{"id":1,"kind":"delay","params":{"feedback":0.25}}]}"#,
        r#"{"track":3,"id":"T04","input_db":-6.5,"off":true,"effects":[{"id":2,"kind":"equalizer","params":{"mid1_gain":-3}},{"id":3,"kind":"compressor","off":true,"key":{"track":0,"id":"T01"},"params":{}}]}"#,
        r#"{"song":true,"input_db":2.1,"effects":[{"id":4,"kind":"compressor","key":{"track":1,"id":"T02"},"params":{}},{"id":5,"kind":"limiter","params":{}}]}"#,
    ] {
        let there = |l: &str| l.trim().trim_end_matches(',') == line;
        assert!(written.lines().any(there), "{line}\nis not in\n{written}");
    }
}

#[test]
fn a_song_with_effects_is_read_as_it_was_written() {
    let d = full();
    let back = open(&json_of(d.model()));
    assert_eq!(back.model(), d.model());
    assert_eq!(text(back.model()), text(d.model()));
    assert_eq!(back.mix(), d.mix());
}

/// Every kind with every parameter at an end of its range, and between.
#[test]
fn every_kind_with_every_parameter_comes_back() {
    use cubed_dsp::chain_effects::{ChainCurve, ChainKind};
    for kind in ChainKind::ALL {
        for part in [0.0, 0.37, 1.0] {
            let of = |p: &cubed_dsp::chain_effects::ChainParam| {
                let v = p.min + (p.max - p.min) * part;
                let v = if p.curve == ChainCurve::Step {
                    v.round()
                } else {
                    v
                };
                (p.key.to_owned(), json!(v))
            };
            let params: serde_json::Map<_, _> = kind.params().iter().map(of).collect();
            let place = if kind.place().allows(true) {
                "song"
            } else {
                "channel"
            };
            let mut op = json!({"op": "add_effect", "kind": kind.name(), "params": params});
            op[place] = if place == "song" {
                json!(true)
            } else {
                json!(0)
            };
            let mut d = doc();
            ok(&mut d, op);
            let back = open(&json_of(d.model()));
            assert_eq!(back.model(), d.model(), "{} at {part}", kind.name());
        }
    }
}

/// An effect that was there and is gone, by undo or by hand, leaves no byte behind.
#[test]
fn a_song_that_has_no_effects_any_more_is_the_song_it_was() {
    let mut count = 0;
    for (name, bytes) in songs() {
        let Ok(mut d) = NativeDoc::from_bytes(&bytes) else {
            continue;
        };
        count += 1;
        let before = text(d.model());
        assert!(!before.contains("\"chains\""), "{name}");
        let id = ok(
            &mut d,
            json!({"op": "add_effect", "channel": 0, "kind": "reverb"}),
        )["id"]
            .clone();
        assert!(text(d.model()).contains("\"chains\""), "{name}");
        d.undo().unwrap();
        assert_eq!(text(d.model()), before, "{name}: undone");
        d.redo().unwrap();
        ok(&mut d, json!({"op": "remove_effect", "id": id}));
        let after = json_of(d.model());
        let had = serde_json::from_str::<Value>(&before).unwrap();
        // (An edit makes a studio where there was none.)
        let studio = |v: &Value| {
            let studio = v["data"]["studio"].as_object().cloned();
            studio.filter(|s| !s.is_empty())
        };
        assert_eq!(studio(&after), studio(&had), "{name}: taken out");
    }
    assert!(count > 20, "only {count} songs");
}

/// A program that does not know of chains keeps their text and may move the tracks.
#[test]
fn chains_find_their_tracks_after_an_old_program_moved_them() {
    let from = full();
    let chains = written(&from);
    let mut plain = json_of(from.model());
    let studio = plain["data"]["studio"].as_object_mut().unwrap();
    studio.remove("chains");
    let back = |ops: &[Value]| {
        let mut old = open(&plain);
        for op in ops {
            ok(&mut old, op.clone());
        }
        let mut v = json_of(old.model());
        v["data"]["studio"]["chains"] = chains.clone();
        open(&v)
    };
    let d = back(&[]);
    assert_eq!(text(d.model()), text(from.model()));

    let d = back(&[json!({"op": "move_track", "channel": 3, "to": 0})]);
    assert_eq!(kinds(&d, Some(0)), ["equalizer", "compressor"]);
    assert_eq!(kinds(&d, Some(2)), ["delay"]);
    assert_eq!(
        effects(&d, Some(0))[1]["key"],
        1,
        "it listens to the same track"
    );
    assert_eq!(effects(&d, None)[0]["key"], 2);

    let d = back(&[json!({"op": "duplicate_track", "channel": 0})]);
    assert_eq!(kinds(&d, Some(2)), ["delay"]);
    assert_eq!(kinds(&d, Some(4)), ["equalizer", "compressor"]);
    assert_eq!(effects(&d, Some(4))[1]["key"], 0);

    let d = back(&[json!({"op": "remove_track", "channel": 1, "force": true})]);
    assert_eq!(kinds(&d, Some(1)), Vec::<String>::new());
    assert_eq!(kinds(&d, Some(2)), ["equalizer", "compressor"]);
    assert_eq!(
        effects(&d, None)[0]["key"],
        -1,
        "what it listened to is gone"
    );
    assert_eq!(kinds(&d, None), ["compressor", "limiter"]);
}

#[test]
fn a_chain_without_ids_of_tracks_goes_by_the_numbers() {
    let d = with_chains(json!([
        {"track": 2, "effects": [{"kind": "gate", "key": {"track": 1}, "params": {}}]},
        {"track": 9, "effects": [{"kind": "delay"}]}]));
    assert_eq!(kinds(&d, Some(2)), ["gate"]);
    assert_eq!(effects(&d, Some(2))[0]["key"], 1);
    let of = json!([{"track": 2, "id": "T03", "effects": [
        {"id": 1, "kind": "gate", "key": {"track": 1, "id": "T02"}, "params": {}}]}]);
    assert_eq!(written(&d), of);
}

#[test]
fn the_daws_own_form_has_none() {
    let of = to_json(full().model(), WriteMode::DawCanonical).unwrap();
    assert!(!of.contains("chains") && !of.contains("equalizer"));
}

/// A chain by itself: what a player in another thread is sent.
#[test]
fn an_entry_says_a_chain_by_itself() {
    let mut d = full();
    ok(
        &mut d,
        json!({"op": "remove_track", "channel": 0, "force": true}),
    );
    let chains = &d.model().studio.as_ref().unwrap().chains;
    for (place, chain) in chains.iter() {
        let (at, back) = read_entry(&write_entry(place, Some(chain))).unwrap();
        assert_eq!((at, back.as_ref()), (place, Some(&**chain)));
    }
    let none = write_entry(Place::Track(1), None);
    assert_eq!(read_entry(&none), Ok((Place::Track(1), None)));
    for bad in [
        "",
        "7",
        "{}",
        r#"{"id":"T01","effects":[]}"#,
        r#"{"track":1}"#,
    ] {
        assert!(read_entry(bad).is_err(), "{bad}");
    }
}
