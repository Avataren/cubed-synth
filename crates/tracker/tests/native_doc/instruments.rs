//! Instruments: slots, patches, patch operations and their undo.

use super::*;
use cubed_dsp::live::node_key;
use cubed_tracker::native::edit::InstrumentEdit;

/// A patch with `bytes` of embedded audio-like data: it must never be copied.
fn big_patch(bytes: usize) -> String {
    let mut v = PatchDoc::new("Big").into_value();
    v["audioAssets"]["blob"] = json!({"data": "A".repeat(bytes)});
    PatchDoc::from_value(v).unwrap().to_json()
}

fn patch_id(d: &NativeDoc, n: usize) -> String {
    d.instrument(n).unwrap()["patch_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn with_gain(name: &str, gain: f64) -> String {
    let mut doc = PatchDoc::new(name);
    doc.set_instrument_gain(gain).unwrap();
    doc.to_json()
}

fn text_of(d: &NativeDoc, n: usize) -> Arc<str> {
    d.patch_json(n).unwrap()
}

#[test]
fn add_instrument_makes_a_patch_that_plays_and_validates() {
    let mut d = doc();
    let r = ok(&mut d, json!({"op": "add_instrument", "name": "Lead"}));
    assert_eq!(r["instrument"], 1);
    assert_eq!(r["patch_id"], "patch_studio_1");
    assert_eq!(r["volume"], 1.0);
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(r["changed"]["instrument_list"], true);
    // The patch is the synth's plain voice: validate says nothing, it has an
    // oscillator and an envelope, and the id in the text is the slot's.
    let patch = PatchDoc::from_json(&text_of(&d, 1)).unwrap();
    assert_eq!(patch.validate(), Vec::<String>::new());
    let types: Vec<String> = patch.nodes().into_iter().map(|n| n.type_name).collect();
    assert!(types.contains(&"oscillator".to_owned()) && types.contains(&"envelope".to_owned()));
    assert_eq!(patch.value()["metadata"]["id"], "patch_studio_1");
    assert_eq!(patch.name(), "Lead");
    // The slot as this layer writes it.
    let s = &d.model().slots[0];
    assert_eq!(s.bank_name, "Song");
    assert_eq!(s.source.as_deref(), Some("song"));
    assert_eq!(s.instrument_type.as_deref(), Some("synth"));
    assert_eq!(s.instrument_format.as_deref(), Some("native"));
    assert_eq!(
        (s.patch_name.as_str(), s.instrument_name.as_str()),
        ("Lead", "Lead")
    );
    assert_eq!(s.volume, None, "a gain of 1 leaves the slot at its default");
    assert_eq!(d.validate(), Vec::<String>::new());
    // The next one takes the next slot, named as the slot.
    let r = ok(&mut d, json!({"op": "add_instrument"}));
    assert_eq!(r["instrument"], 2);
    assert_eq!(d.instrument(2).unwrap()["name"], "Instrument 2");
    assert_eq!(patch_id(&d, 2), "patch_studio_2");
    // It survives a round trip as a playable song.
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    let back = NativeDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
    assert_eq!(back.instruments(), d.instruments());
}

#[test]
fn a_patch_assigned_twice_gets_its_own_id_and_orphans_are_never_written() {
    let mut d = doc();
    let p = patch("Pad");
    ok(&mut d, json!({"op": "add_instrument", "patch_json": p}));
    ok(&mut d, json!({"op": "add_instrument", "patch_json": p}));
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 5, "patch_json": p}),
    );
    let ids: Vec<String> = [1, 2, 5].iter().map(|&n| patch_id(&d, n)).collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3, "{ids:?}");
    // The first kept the patch's own id, the others have `patch_studio_<n>`.
    let own = PatchDoc::from_json(&p).unwrap().value()["metadata"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(ids[0], own);
    assert!(ids[1].starts_with("patch_studio_") && ids[2].starts_with("patch_studio_"));
    for (n, id) in [(1, &ids[0]), (2, &ids[1]), (5, &ids[2])] {
        let doc = PatchDoc::from_json(&text_of(&d, n)).unwrap();
        assert_eq!(
            doc.value()["metadata"]["id"].as_str(),
            Some(id.as_str()),
            "the text carries the id"
        );
    }
    // songPatches is exactly the filled slots' patches.
    let song = d.song();
    assert_eq!(song.patches.len(), 3);
    assert!(song.orphan_patch_ids().is_empty());
    // Replacing a patch drops the old one; clearing drops it too; undo brings it back in place.
    let before = d.song();
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 2, "patch_json": patch("Other")}),
    );
    assert_eq!(d.song().patches.len(), 3);
    assert!(d.song().orphan_patch_ids().is_empty());
    ok(&mut d, json!({"op": "clear_instrument", "instrument": 1}));
    assert_eq!(d.song().patches.len(), 2);
    assert!(d.song().orphan_patch_ids().is_empty());
    assert!(!d.model().slots[0].is_filled());
    assert_eq!(d.model().slots[0].slot, 1, "slots never renumber");
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), before, "the patches are back in their places");
    // An orphan in a loaded file stays (the lossless writer's rule) and is never reused as an id.
    let mut song = d.song();
    song.patches
        .push(("patch_studio_9".to_owned(), Arc::from(patch("Orphan"))));
    let mut d = NativeDoc::from_song(song).unwrap();
    ok(&mut d, json!({"op": "add_instrument"}));
    assert!(
        !d.song().orphan_patch_ids().is_empty(),
        "the orphan is kept"
    );
    let id = patch_id(&d, 3);
    let n: u64 = id
        .strip_prefix("patch_studio_")
        .expect(&id)
        .parse()
        .unwrap();
    assert!(
        n > 9,
        "above every numeric suffix in the song (the orphan's 9): {id}"
    );
}

#[test]
fn two_slots_that_share_a_patch_in_a_file_part_on_the_first_edit() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": patch("Shared")}),
    );
    // Make slot 2 name the same patch id, as a file can.
    let mut song = d.song();
    song.slots[1] = song.slots[0].clone();
    song.slots[1].slot = 2;
    let mut d = NativeDoc::from_song(song).unwrap();
    assert_eq!(patch_id(&d, 1), patch_id(&d, 2));
    let shared_text = text_of(&d, 1);
    let osc = node_of(&d, 2, "oscillator");
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 2, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.25}}),
    );
    assert_ne!(
        patch_id(&d, 1),
        patch_id(&d, 2),
        "an edit must not move two instruments"
    );
    assert_eq!(text_of(&d, 1), shared_text, "the other kept its text");
    let edited = PatchDoc::from_json(&d.patch_json(2).unwrap()).unwrap();
    assert_eq!(edited.get_param(&osc, "gain").unwrap(), json!(0.25));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(patch_id(&d, 1), patch_id(&d, 2), "undo shares it again");
    assert_eq!(d.song().patches.len(), 1);
}

#[test]
fn remove_instrument_is_refused_while_a_cell_names_it() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument"}));
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 1, 1, [62, 1, 0, 0, 0, 0, 0]);
    assert_eq!(d.instrument(1).unwrap()["uses"], 2);
    let e = err(&mut d, json!({"op": "remove_instrument", "instrument": 1}));
    assert_eq!(
        e,
        "instrument 1 is used by 2 cells (pass force to remove it anyway)"
    );
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 3, "instrument": 1, "add": [[0, 9, 60]]}),
    );
    let e = err(&mut d, json!({"op": "remove_instrument", "instrument": 1}));
    assert!(e.contains("is used by 2 cells and 1 clip ("), "{e}");
    ok(&mut d, json!({"op": "undo"}));
    ok(
        &mut d,
        json!({"op": "remove_instrument", "instrument": 1, "force": true}),
    );
    assert!(!d.model().slots[0].is_filled());
    // Cells that name an empty slot say so in validate (the instrument is gone).
    let problems = d.validate();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("empty slot") && p.contains("row 0")),
        "{problems:?}"
    );
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.validate(), Vec::<String>::new());
    // A slot no cell names goes without force.
    ok(&mut d, json!({"op": "add_instrument"}));
    ok(&mut d, json!({"op": "remove_instrument", "instrument": 2}));
}

#[test]
fn the_slot_volume_is_clamped_and_is_a_live_gain_edit() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument"}));
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": 0.5}),
    );
    assert_eq!(r["volume"], 0.5);
    assert_eq!(
        d.live_edits(),
        Some(vec![LiveEdit::PatchParam {
            instrument: 1,
            edit: ParamEdit::new(PATCH, PATCH_GAIN, 0.5)
        }])
    );
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": 7}),
    );
    assert_eq!(r["volume"], 2.0, "clamped like the DAW's setSlotVolume");
    assert_eq!(
        d.live_edits(),
        Some(vec![LiveEdit::PatchParam {
            instrument: 1,
            edit: ParamEdit::gain(2.0)
        }])
    );
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": -3}),
    );
    assert_eq!(r["volume"], 0.0);
    // The same volume is no change; a volume alone leaves the patch, the name and the id alone.
    let before = (
        text_of(&d, 1),
        patch_id(&d, 1),
        d.model().slots[0].instrument_name.clone(),
    );
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": 0}),
    );
    assert_eq!(r["changed"], json!({}));
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": 1.25}),
    );
    assert_eq!(
        before,
        (
            text_of(&d, 1),
            patch_id(&d, 1),
            d.model().slots[0].instrument_name.clone()
        )
    );
    assert_eq!(d.instrument(1).unwrap()["volume"], 1.25);
    // A name changes nothing anyone hears.
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "name": "Lead 2"}),
    );
    assert_eq!(d.live_edits(), Some(vec![]));
    assert_eq!(d.instrument(1).unwrap()["name"], "Lead 2");
    assert_eq!(d.instrument(1).unwrap()["patch_name"], "Instrument 1");
    // Undo puts the volume back, as a live edit too.
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(
        d.live_edits(),
        Some(vec![LiveEdit::PatchParam {
            instrument: 1,
            edit: ParamEdit::gain(0.0)
        }])
    );
}

#[test]
fn a_patch_without_a_volume_sets_the_slots_volume_from_its_gain() {
    let mut d = doc();
    // R4: the patch's instrumentGain, held to 0-2, when no volume is given.
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": with_gain("A", 1.5)}),
    );
    assert_eq!(r["volume"], 1.5);
    assert_eq!(d.instrument(1).unwrap()["gain"], 1.5, "shown");
    assert_eq!(d.instrument(1).unwrap()["volume"], 1.5);
    let r = ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": with_gain("B", 2.0)}),
    );
    assert_eq!(r["volume"], 2.0);
    // A volume named wins.
    let r = ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": with_gain("C", 1.5), "volume": 0.25}),
    );
    assert_eq!(r["volume"], 0.25);
    let n = r["instrument"].as_u64().unwrap() as usize;
    assert_eq!(d.instrument(n).unwrap()["gain"], 1.5);
    // R4: the gain stands in only "when the slot has no volume yet": a slot that has one (the
    // first patch gave it 1.5, or the user set it) keeps it when the patch is replaced.
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": with_gain("D", 0.5)}),
    );
    assert_eq!(r["volume"], 1.5, "the slot's own volume stays");
    assert_eq!(
        d.instrument(1).unwrap()["gain"],
        0.5,
        "the patch's gain is only shown"
    );
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": 1.25}),
    );
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": with_gain("D2", 0.4)}),
    );
    assert_eq!(
        r["volume"], 1.25,
        "a volume the user set is not reset by Apply"
    );
    // A volume named with the patch wins, as before.
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": with_gain("D3", 0.4), "volume": 0.9}),
    );
    assert_eq!(r["volume"], 0.9);
    // A cleared slot has no volume again: the next patch's gain stands in.
    ok(&mut d, json!({"op": "clear_instrument", "instrument": 1}));
    assert_eq!(d.model().slots[0].volume, None);
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": with_gain("D4", 0.5)}),
    );
    assert_eq!(r["volume"], 0.5);
    // A gain of 1 on a slot with no volume leaves it absent.
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 9, "patch_json": patch("E")}),
    );
    assert_eq!(d.model().slots[8].volume, None);
    // And patch_op refuses the instrument gain: the level is the slot's.
    let e = err(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_instrument_gain", "value": 1.0}}),
    );
    assert!(e.contains("volume"), "{e}");
}

#[test]
fn set_instrument_refuses_bad_json_and_returns_a_patchs_warnings() {
    let mut d = doc();
    let e = err(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": "{not json"}),
    );
    assert!(e.contains("not a patch"), "{e}");
    let e = err(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": "{}"}),
    );
    assert!(e.contains("synthState"), "{e}");
    assert!(err(
        &mut d,
        json!({"op": "set_instrument", "instrument": 131, "name": "x"})
    )
    .contains("131"));
    assert!(err(
        &mut d,
        json!({"op": "set_instrument", "instrument": 0, "name": "x"})
    )
    .contains("instrument 0"));
    // A patch with a second mixer is playable-ish: the edit happens and the
    // warnings are what the synth's validate says.
    let mut v = PatchDoc::new("Odd").into_value();
    v["synthState"]["layout"]["canonicalVoice"]["nodes"]["mixer"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "00000000-0000-4000-8000-000000000001", "name": "Mixer 2"}));
    let odd = PatchDoc::from_value(v).unwrap().to_json();
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": odd.clone()}),
    );
    let want = PatchDoc::from_json(&odd).unwrap().validate();
    assert!(!want.is_empty());
    assert_eq!(r["warnings"], json!(want));
    assert!(d.model().slots[0].is_filled());
    // name, bank_name.
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "name": "Odd one", "bank_name": "Mine"}),
    );
    assert_eq!(d.model().slots[0].instrument_name, "Odd one");
    assert_eq!(d.model().slots[0].bank_name, "Mine");
    // Nothing to say about an empty slot's name... the slot is still empty of patches.
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 7, "name": "Later"}),
    );
    assert!(!d.model().slots[6].is_filled());
    assert_eq!(d.instrument(7).unwrap()["empty"], true);
    assert_eq!(d.instrument(7).unwrap()["name"], "Later");
}

#[test]
fn copy_instrument_gives_the_copy_its_own_patch() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "add_instrument", "name": "Src", "volume": 0.75}),
    );
    let r = ok(&mut d, json!({"op": "copy_instrument", "from": 1}));
    assert_eq!(r["instrument"], 2);
    assert_ne!(patch_id(&d, 1), patch_id(&d, 2));
    assert_eq!(d.instrument(2).unwrap()["name"], "Src");
    assert_eq!(d.instrument(2).unwrap()["volume"], 0.75);
    let r = ok(&mut d, json!({"op": "copy_instrument", "from": 1, "to": 9}));
    assert_eq!(r["instrument"], 9);
    assert!(
        err(&mut d, json!({"op": "copy_instrument", "from": 1, "to": 2})).contains("not empty")
    );
    assert!(err(&mut d, json!({"op": "copy_instrument", "from": 4})).contains("no patch"));
    ok(&mut d, json!({"op": "undo"}));
    assert!(!d.model().slots[8].is_filled());
}

#[test]
fn patch_op_set_param_is_a_live_edit_and_nests_its_operation_as_patch_edit() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "Lead"}));
    let osc = node_of(&d, 1, "oscillator");
    let r = ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.3}}),
    );
    assert!(r["value"].as_f64().is_some());
    assert_eq!(r["edit"]["node"], node_key(&osc).unwrap().to_string());
    assert!(r["changed"]["params"] == 1, "{r}");
    assert!(
        r["changed"].get("patches").is_none(),
        "a parameter is not a rebuild"
    );
    let live = d.live_edits().unwrap();
    assert_eq!(live.len(), 1);
    let LiveEdit::PatchParam { instrument, edit } = live[0] else {
        panic!("{live:?}")
    };
    assert_eq!(instrument, 1);
    assert_eq!(edit.node, node_key(&osc).unwrap());
    assert!((edit.value - 0.3).abs() < 1e-6);
    // The macro: PATCH_MACRO0 + index.
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_macro", "index": 2, "value": 0.6}}),
    );
    let live = d.live_edits().unwrap();
    assert_eq!(
        live,
        vec![LiveEdit::PatchParam {
            instrument: 1,
            edit: ParamEdit::new(PATCH, PATCH_MACRO0 + 2, 0.6)
        }]
    );
    // The patch really changed.
    let patch = PatchDoc::from_json(&d.patch_json(1).unwrap()).unwrap();
    assert_eq!(patch.macro_values()[2], 0.6);
    assert_eq!(
        patch.get_param(&osc, "gain").unwrap().as_f64().unwrap(),
        0.3
    );
    // A missing nested op, and the old name for it.
    assert!(err(&mut d, json!({"op": "patch_op", "instrument": 1})).contains("patch_edit"));
    assert!(err(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"key": "gain"}})
    )
    .contains("'op'"));
    assert!(err(&mut d, json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": "nope", "key": "gain", "value": 1}})).contains("nope"));
    assert!(err(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_history", "steps": 5}})
    )
    .contains("not a patch operation"));
    assert!(err(
        &mut d,
        json!({"op": "patch_op", "instrument": 4, "patch_edit": {"op": "set_name", "name": "x"}})
    )
    .contains("no patch"));
    // A structure edit is a rebuild.
    let r = ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "lfo"}}),
    );
    assert!(r["id"].as_str().is_some());
    assert_eq!(r["changed"]["patches"], json!([1]));
    assert_eq!(d.live_edits(), None);
    // set_name also names the slot's patch.
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_name", "name": "Renamed"}}),
    );
    assert_eq!(d.model().slots[0].patch_name, "Renamed");
    assert_eq!(
        PatchDoc::from_json(&d.patch_json(1).unwrap())
            .unwrap()
            .name(),
        "Renamed"
    );
    // Every step is undone one at a time.
    for _ in 0..5 {
        ok(&mut d, json!({"op": "undo"}));
    }
    assert!(
        !d.can_undo() || d.info()["undo_steps"] == 1,
        "only the add_instrument is left"
    );
}

#[test]
fn how_loud_a_hard_note_is_goes_through_the_patch_and_back() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "Touch"}));
    let before = text_of(&d, 1);
    let none = d.play_settings(1).unwrap().to_json();
    assert_eq!(
        (&none["own"], &none["dynamics"]),
        (&json!(false), &json!(0.5))
    );
    let patch = |edit: Value| json!({"op": "patch_op", "instrument": 1, "group": "knob", "patch_edit": edit});
    ok(&mut d, patch(json!({"op": "set_voices", "count": 6})));
    ok(&mut d, patch(json!({"op": "set_dynamics", "value": 1.25})));
    let own = d.play_settings(1).unwrap().to_json();
    assert_eq!(
        (&own["own"], &own["dynamics"]),
        (&json!(true), &json!(1.25))
    );
    // Nothing else is played another way for it, and the voices are still the patch's.
    for (key, value) in none.as_object().unwrap() {
        if !matches!(key.as_str(), "own" | "dynamics" | "polyphony") {
            assert_eq!(&own[key], value, "{key}");
        }
    }
    assert_eq!(own["polyphony"], 6);
    ok(&mut d, patch(json!({"op": "set_voices", "count": 1})));
    assert_eq!(d.play_settings(1).unwrap().to_json()["polyphony"], 1);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(text_of(&d, 1), before);
}

#[test]
fn a_drag_in_one_group_is_one_undo_step_and_undo_restores_the_text_to_the_byte() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": patch("Lead")}),
    );
    let osc = node_of(&d, 1, "oscillator");
    let before = text_of(&d, 1);
    let steps = d.info()["undo_steps"].as_u64().unwrap();
    for i in 0..50 {
        let r = ok(
            &mut d,
            json!({"op": "patch_op", "instrument": 1, "group": "drag:cutoff",
            "patch_edit": {"op": "set_param", "id": osc, "key": "detune_cents", "value": i as f64 - 25.0}}),
        );
        assert!(r["changed"]["params"] == 1);
        assert!(d.live_edits().is_some());
    }
    assert_eq!(
        d.info()["undo_steps"].as_u64().unwrap(),
        steps + 1,
        "50 moves, one step"
    );
    let after = text_of(&d, 1);
    assert_ne!(after, before);
    let p = PatchDoc::from_json(&after).unwrap();
    assert_eq!(
        p.get_param(&osc, "detune_cents").unwrap().as_f64().unwrap(),
        24.0
    );
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(text_of(&d, 1), before, "byte for byte");
    assert_eq!(&*text_of(&d, 1), &*before);
    ok(&mut d, json!({"op": "redo"}));
    assert_eq!(
        text_of(&d, 1),
        after,
        "the redo has the last value of the drag"
    );
    // The group joins only while nothing else happens between.
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "group": "g", "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.1}}),
    );
    let n = d.info()["undo_steps"].as_u64().unwrap();
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "group": "g", "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.2}}),
    );
    assert_eq!(d.info()["undo_steps"].as_u64().unwrap(), n);
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "group": "g", "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.3}}),
    );
    assert_eq!(
        d.info()["undo_steps"].as_u64().unwrap(),
        n + 2,
        "a cell edit between ends the group"
    );
    // Another key is another step; no key never joins.
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "group": "h", "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.4}}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.5}}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.6}}),
    );
    assert_eq!(d.info()["undo_steps"].as_u64().unwrap(), n + 5);
    // Undo, undo: back through the cell to the 0.2 of the group.
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    let p = PatchDoc::from_json(&text_of(&d, 1)).unwrap();
    assert_eq!(p.get_param(&osc, "gain").unwrap().as_f64().unwrap(), 0.2);
    // A group named by the caller (begin_group) is one step too, whatever the ops.
    ok(&mut d, json!({"op": "begin_group"}));
    for v in [0.7, 0.8, 0.9] {
        ok(
            &mut d,
            json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": v}}),
        );
    }
    ok(&mut d, json!({"op": "add_instrument", "name": "Two"}));
    ok(&mut d, json!({"op": "end_group"}));
    let steps = d.info()["undo_steps"].as_u64().unwrap();
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.info()["undo_steps"].as_u64().unwrap(), steps - 1);
    assert!(!d.model().slots[1].is_filled());
    let p = PatchDoc::from_json(&text_of(&d, 1)).unwrap();
    assert_eq!(
        p.get_param(&osc, "gain").unwrap().as_f64().unwrap(),
        0.2,
        "the three moves went with it"
    );
}

#[test]
fn set_instrument_with_a_group_joins_the_steps_of_one_apply() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "add_instrument", "patch_json": patch("A")}),
    );
    let before = text_of(&d, 1);
    let steps = d.info()["undo_steps"].as_u64().unwrap();
    for name in ["B", "C", "D"] {
        let r = ok(
            &mut d,
            json!({"op": "set_instrument", "instrument": 1, "patch_json": patch(name), "group": "synthtab"}),
        );
        assert_eq!(r["changed"]["patches"], json!([1]));
    }
    assert_eq!(d.info()["undo_steps"].as_u64().unwrap(), steps + 1);
    assert_eq!(d.instrument(1).unwrap()["patch_name"], "D");
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(text_of(&d, 1), before);
    assert_eq!(d.instrument(1).unwrap()["patch_name"], "A");
    assert!(d.song().orphan_patch_ids().is_empty());
}

#[test]
fn a_big_patch_is_never_copied_by_a_snapshot_a_step_or_an_undo() {
    let mut d = doc();
    let big = big_patch(2_000_000);
    ok(&mut d, json!({"op": "add_instrument", "patch_json": big}));
    ok(&mut d, json!({"op": "add_instrument", "name": "small"}));
    let a = d.song();
    let b = d.song();
    let at = |s: &NativeSong, n: usize| s.slot_patch(n as u32).unwrap().clone();
    assert!(
        Arc::ptr_eq(&at(&a, 1), &at(&b, 1)),
        "two snapshots share the patch"
    );
    assert!(at(&a, 1).len() > 2_000_000);
    // A cell edit, an order edit and a name change do not touch the patch.
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 1, "pattern": 0}),
    );
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "name": "renamed", "volume": 0.5}),
    );
    let c = d.song();
    assert!(Arc::ptr_eq(&at(&a, 1), &at(&c, 1)));
    assert!(Arc::ptr_eq(&at(&a, 2), &at(&c, 2)));
    // The patch being edited is written once per edit, however often it is asked for.
    let osc = node_of(&d, 2, "oscillator");
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 2, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.9}}),
    );
    let e = d.song();
    let f = d.song();
    assert!(Arc::ptr_eq(&at(&e, 2), &at(&f, 2)), "frozen once");
    assert!(!Arc::ptr_eq(&at(&a, 2), &at(&e, 2)));
    assert!(
        Arc::ptr_eq(&at(&a, 1), &at(&e, 1)),
        "the big one is still the same text"
    );
    // Editing the big patch costs its serialisation, never a copy in the log: undo gives the very text back.
    let bosc = node_of(&d, 1, "oscillator");
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": bosc, "key": "gain", "value": 0.7}}),
    );
    assert_ne!(&*at(&d.song(), 1), &*at(&a, 1));
    ok(&mut d, json!({"op": "undo"}));
    assert!(
        Arc::ptr_eq(&at(&a, 1), &at(&d.song(), 1)),
        "undo restores the same allocation"
    );
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    assert!(Arc::ptr_eq(&at(&a, 1), &at(&d.song(), 1)));
    // The log counts it at its size.
    assert!(d.info()["history_bytes"].as_u64().unwrap() > 0);
}

#[test]
fn the_log_is_bounded_in_bytes_and_a_patch_step_counts_at_its_size() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    d.set_history_limits(1000, 3_000_000);
    for i in 0..4 {
        ok(
            &mut d,
            json!({"op": "set_instrument", "instrument": 1, "patch_json": big_patch(1_500_000 + i)}),
        );
    }
    // Each step holds a 1.5 MB patch: at most two fit; the newest always stays.
    let steps = d.info()["undo_steps"].as_u64().unwrap();
    assert!((1..=2).contains(&steps), "{steps}");
    assert!(d.info()["history_bytes"].as_u64().unwrap() <= 3_500_000);
    // A step beyond the bound by itself stays alone.
    d.set_history_limits(1000, 100);
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": big_patch(2_000_000)}),
    );
    assert_eq!(d.info()["undo_steps"], 1);
    assert!(d.can_undo());
    ok(&mut d, json!({"op": "undo"}));
    assert!(d.model().slots[0].is_filled());
}

#[test]
fn the_instrument_shapes_have_what_the_studio_asks_for() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "Lead"}));
    let osc = node_of(&d, 1, "oscillator");
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_macro", "index": 1, "value": 0.5}}),
    );
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "macro_route", "macro": 1, "target": osc, "port": "GainMod", "amount": 0.4}}),
    );
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": 1.2}),
    );
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    set(&mut d, 0, 1, 0, [62, 1, 0, 0, 0, 0, 0]);
    let mut song = d.song();
    // A cell that names the slot as the DAW writes it: "1".
    let mut p = (*song.patterns[0]).clone();
    let mut e = NativeEntry::new(9);
    e.instrument = Some("1".into());
    p.tracks[3].entries.push(e);
    song.patterns[0] = Arc::new(p);
    let d = NativeDoc::from_song(song).unwrap();
    let list = d.instruments();
    assert_eq!(list["instruments"].as_array().unwrap().len(), 1);
    let one = d.instrument(1).unwrap();
    assert_eq!(
        list["instruments"][0], one,
        "the list entries are the instrument() shape"
    );
    for key in [
        "n",
        "instrument",
        "name",
        "patch_name",
        "patch_id",
        "bank_name",
        "volume",
        "gain",
        "voices",
        "uses",
        "patch_bytes",
        "has_assets",
        "instrument_type",
        "instrument_format",
        "source",
        "macros",
        "routes",
        "nodes",
        "effects",
    ] {
        assert!(one.get(key).is_some(), "missing {key}: {one}");
    }
    assert_eq!(
        (one["n"].as_u64(), one["instrument"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(one["name"], "Lead");
    assert_eq!(one["volume"], 1.2);
    assert_eq!(one["gain"], 1.0);
    assert_eq!(one["voices"], 8);
    assert_eq!(one["uses"], 3);
    assert_eq!(one["has_assets"], false);
    assert_eq!(one["instrument_type"], "synth");
    assert_eq!(one["instrument_format"], "native");
    assert_eq!(one["source"], "song");
    assert_eq!(one["macros"], json!([0.0, 0.5, 0.0, 0.0]));
    let route = &one["routes"][0];
    assert_eq!(route["macro"], 1);
    assert_eq!(route["target"], osc);
    assert_eq!(route["target_name"], "Oscillator");
    assert_eq!(route["port"], "GainMod");
    assert!((route["amount"].as_f64().unwrap() - 0.4).abs() < 1e-6);
    assert!(one["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == osc && n["type"] == "oscillator" && n["name"] == "Oscillator"));
    assert!(one["effects"]
        .as_array()
        .unwrap()
        .iter()
        .all(Value::is_string));
    // Never the patch text: no value is anywhere near its size.
    assert!(one["patch_bytes"].as_u64().unwrap() > 1000);
    assert!(
        serde_json::to_string(&one).unwrap().len() < one["patch_bytes"].as_u64().unwrap() as usize
    );
    // An empty slot.
    let empty = d.instrument(2).unwrap();
    assert_eq!(empty["uses"], 0);
    assert_eq!(empty["empty"], true);
    assert!(empty.get("nodes").is_none());
    // The patch itself is the `patch` read.
    let mut d = d;
    let p = ok(&mut d, json!({"op": "patch", "instrument": 1}));
    assert_eq!(p["id"], one["patch_id"]);
    assert_eq!(p["bytes"], one["patch_bytes"]);
    assert_eq!(p["json"].as_str().unwrap(), &*d.patch_json(1).unwrap());
    assert!(d
        .apply(&json!({"op": "instrument", "instrument": 200}))
        .is_err());
}

#[test]
fn a_macro_that_moves_an_effect_is_a_live_edit_and_is_read_with_the_rest() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    let patch_op = |edit: Value| json!({"op": "patch_op", "instrument": 1, "patch_edit": edit});
    let r = ok(&mut d, patch_op(json!({"op": "add_node", "type": "space"})));
    let id = r["id"].as_str().unwrap().to_string();
    ok(
        &mut d,
        patch_op(json!({"op": "set_macro", "index": 2, "value": 0.5})),
    );
    let before = d.patch_json(1).unwrap();
    let r = ok(
        &mut d,
        patch_op(
            json!({"op": "macro_effect", "macro": 2, "target": id, "key": "mix", "from": 0.0, "to": 0.8}),
        ),
    );
    // Three changes for a synth that plays, and it is not built again.
    let changed = &r["changed"];
    assert_eq!(
        (&changed["params"], changed.get("patches")),
        (&json!(3), None),
        "{r}"
    );
    let one = d.instrument(1).unwrap();
    let route = &one["effect_routes"][0];
    assert_eq!(
        (&route["macro"], &route["target"], &route["param"]),
        (&json!(2), &json!(id), &json!("mix"))
    );
    assert_eq!((&route["from"], &route["to"]), (&json!(0.0), &json!(0.8)));
    // A lane on it rests where the macro has it.
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    let targets = ok(&mut d, json!({"op": "targets", "pattern": 0, "channel": 0}));
    let targets = targets.to_string();
    let at = targets.find(&format!("1/{id}/mix")).expect("the mix");
    let around = &targets[at.saturating_sub(300)..(at + 300).min(targets.len())];
    assert!(around.contains("\"base\":0.4"), "{around}");
    assert!(targets.contains("Mix"));
    // Off again, and back by an undo.
    let off = patch_op(json!({"op": "remove_macro_effect", "target": id, "key": "mix"}));
    let r = ok(&mut d, off.clone());
    assert_eq!(r["changed"]["params"], 1, "{r}");
    assert_eq!(d.instrument(1).unwrap()["effect_routes"], json!([]));
    assert_eq!(d.patch_json(1).unwrap(), before);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.instrument(1).unwrap()["effect_routes"][0]["param"], "mix");
    // (The cell, and then the route.)
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    assert!(d.patch_json(1).unwrap() == before);
}

#[test]
fn patch_query_reads_and_changes_nothing() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    let rev = d.revision();
    let r = ok(
        &mut d,
        json!({"op": "patch_query", "instrument": 1, "question": {"query": "wavetable_presets"}}),
    );
    assert!(r.is_object() || r.is_array());
    assert_eq!(d.revision(), rev);
    assert!(err(&mut d, json!({"op": "patch_query", "instrument": 1})).contains("question"));
    assert!(err(
        &mut d,
        json!({"op": "patch_query", "instrument": 1, "question": {"query": "nope"}})
    )
    .contains("nope"));
    assert!(d.patch_query(3, &json!({"query": "history"})).is_err());
}

#[test]
fn a_failed_patch_op_in_a_batch_leaves_the_instrument_as_it_was() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    let osc = node_of(&d, 1, "oscillator");
    let before = (d.song(), text_of(&d, 1));
    let e = err(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.9}},
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "detune_cents", "value": 3}},
            {"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 999},
        ]}),
    );
    assert!(e.contains("operation 2"), "{e}");
    assert_eq!(text_of(&d, 1), before.1);
    assert_eq!(d.song(), before.0);
    // The same batch without the bad op: one step, both edits.
    let steps = d.info()["undo_steps"].as_u64().unwrap();
    let r = ok(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.9}},
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "detune_cents", "value": 3}},
            {"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 60},
        ]}),
    );
    assert_eq!(r["results"].as_array().unwrap().len(), 3);
    assert_eq!(r["changed"]["params"], 2);
    assert_eq!(d.info()["undo_steps"].as_u64().unwrap(), steps + 1);
    let live = d.live_edits().unwrap();
    assert_eq!(live.len(), 3, "two parameters and a cell");
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(text_of(&d, 1), before.1);
    assert_eq!(d.song(), before.0);
}

#[test]
fn module_only_operations_say_so() {
    let mut d = doc();
    for op in [
        "set_sample",
        "import_sample",
        "generate_wave",
        "set_envelope",
        "set_keymap",
        "set_global_volume",
        "set_flag",
        "add_sample",
        "samples",
    ] {
        let e = err(&mut d, json!({"op": op}));
        assert!(
            e.contains("tracker modules") && e.contains("set_instrument"),
            "{op}: {e}"
        );
    }
    assert!(err(&mut d, json!({"op": "frobnicate"})).contains("unknown operation"));
    assert!(err(&mut d, json!({"x": 1})).contains("'op'"));
    let _ = InstrumentEdit::default();
}

#[test]
fn an_undone_patch_edit_does_not_come_back_with_the_next_one() {
    // The decoded patch a drag kept open must not outlive the step that undoes it.
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    let osc = node_of(&d, 1, "oscillator");
    let value = |d: &NativeDoc, key: &str| {
        PatchDoc::from_json(&d.patch_json(1).unwrap())
            .unwrap()
            .get_param(&osc, key)
            .unwrap()
            .as_f64()
            .unwrap()
    };
    let gain0 = value(&d, "gain");
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.77}}),
    );
    ok(&mut d, json!({"op": "undo"}));
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "detune_cents", "value": 5}}),
    );
    assert_eq!(
        value(&d, "gain"),
        gain0,
        "the undone gain is not resurrected"
    );
    assert_eq!(value(&d, "detune_cents"), 5.0);
    // The same after a redo and after a read of the patch.
    ok(&mut d, json!({"op": "undo"}));
    let _ = d.patch_query(1, &json!({"query": "history"}));
    ok(&mut d, json!({"op": "redo"}));
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.2}}),
    );
    assert_eq!(value(&d, "detune_cents"), 5.0);
    assert_eq!(value(&d, "gain"), 0.2);
}

#[test]
fn a_gain_that_is_no_binary_fraction_is_written_as_it_was_typed() {
    // The patch holds its gain as an f32: 0.7 must not come out as 0.699999988079071.
    let mut d = doc();
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "patch_json": with_gain("A", 0.7)}),
    );
    assert_eq!(r["volume"], 0.7);
    assert_eq!(
        d.model().slots[0].volume.as_ref().and_then(|v| v.as_f64()),
        Some(0.7)
    );
    let one = d.instrument(1).unwrap();
    assert_eq!(
        (one["volume"].clone(), one["gain"].clone()),
        (json!(0.7), json!(0.7))
    );
    let file = String::from_utf8(d.to_json_bytes().unwrap()).unwrap();
    assert!(!file.contains("0.69999"), "the file says 0.7");
    let v: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(
        v["data"]["instrumentSlots"][0]["volume"].as_f64(),
        Some(0.7)
    );
    // The macros are shown the same way.
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_macro", "index": 0, "value": 0.3}}),
    );
    assert_eq!(d.instrument(1).unwrap()["macros"][0], 0.3);
    // And a live volume edit is the f32 of the number the file has.
    let live = d.live_edits();
    assert!(live.is_some());
}

#[test]
fn generated_patch_ids_count_only_their_own_numbers() {
    // The ids a patch brings may end in digits (they are random): only
    // `patch_studio_<n>` ids set the counter, so the ids made here are the same every time.
    let mut d = doc();
    let with_id = |id: &str| {
        let mut v = PatchDoc::new("x").into_value();
        v["metadata"]["id"] = json!(id);
        PatchDoc::from_value(v).unwrap().to_json()
    };
    let p = with_id("patch_0123456789abcdef0123456789abcde9");
    ok(&mut d, json!({"op": "add_instrument", "patch_json": p}));
    ok(&mut d, json!({"op": "add_instrument", "patch_json": p}));
    ok(&mut d, json!({"op": "add_instrument"}));
    let ids: Vec<String> = [1, 2, 3].iter().map(|&n| patch_id(&d, n)).collect();
    assert_eq!(
        ids,
        [
            "patch_0123456789abcdef0123456789abcde9",
            "patch_studio_1",
            "patch_studio_2"
        ]
    );
    // Orphans and other slots' ids with numbers in them: only the studio ones count.
    let mut song = d.song();
    song.patches
        .push(("patch_orphan_x".into(), Arc::from(patch("O1"))));
    song.patches
        .push(("patch_studio_9".into(), Arc::from(patch("O2"))));
    song.patches
        .push(("patch_77".into(), Arc::from(patch("O3"))));
    let mut d = NativeDoc::from_song(song).unwrap();
    ok(&mut d, json!({"op": "add_instrument"}));
    assert_eq!(patch_id(&d, 4), "patch_studio_10");
    assert_eq!(d.song().orphan_patch_ids().len(), 3, "the orphans are kept");
}

#[test]
fn patch_bytes_follow_the_patch_being_edited() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "a"}));
    ok(&mut d, json!({"op": "add_instrument", "name": "b"}));
    for _ in 0..4 {
        ok(
            &mut d,
            json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "lfo"}}),
        );
        // Asked before anything wrote the edited patch out: the size is the one
        // the next snapshot has, not the one the song had before the edit.
        let shown = d.instrument(1).unwrap()["patch_bytes"].as_u64().unwrap();
        let listed = d.instruments()["instruments"][0]["patch_bytes"]
            .as_u64()
            .unwrap();
        let all = d.info()["patch_bytes"].as_u64().unwrap();
        let song = d.song();
        let real = song
            .patch(song.slots[0].patch_id.as_deref().unwrap())
            .unwrap()
            .len() as u64;
        let total: u64 = song.patches.iter().map(|(_, t)| t.len() as u64).sum();
        assert_eq!(shown, real, "instrument(n)");
        assert_eq!(listed, real, "instruments()");
        assert_eq!(all, total, "info()");
        assert_eq!(d.patch_json(1).unwrap().len() as u64, real);
    }
    // The first edit after a clean read: the other order of the calls.
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "lfo"}}),
    );
    let all = d.info()["patch_bytes"].as_u64().unwrap();
    let shown = d.instrument(1).unwrap()["patch_bytes"].as_u64().unwrap();
    assert_eq!(shown, d.patch_json(1).unwrap().len() as u64);
    assert_eq!(
        all,
        d.song()
            .patches
            .iter()
            .map(|(_, t)| t.len() as u64)
            .sum::<u64>()
    );
}

#[test]
fn a_patch_op_that_no_one_hears_is_not_a_patch_change() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "a"}));
    let osc = node_of(&d, 1, "oscillator");
    let op = |edit: Value| json!({"op": "patch_op", "instrument": 1, "patch_edit": edit});
    // What changes the sound is a patch change (a rebuild of a playing song).
    for edit in [
        json!({"op": "add_node", "type": "lfo"}),
        json!({"op": "set_voices", "count": 3}),
    ] {
        let r = ok(&mut d, op(edit.clone()));
        assert_eq!(r["changed"]["patches"], json!([1]), "{edit}");
        assert!(d.live_edits().is_none(), "{edit}");
    }
    // A node's place on the canvas, the patch's name and a node's name are heard by no one:
    // the instrument is reported, the song is not built again.
    for edit in [
        json!({"op": "set_editor", "editor": {"nodes": {"x": {"x": 5, "y": 6}}}}),
        json!({"op": "set_name", "name": "Renamed"}),
        json!({"op": "rename_node", "id": osc, "name": "Saw"}),
    ] {
        let r = ok(&mut d, op(edit.clone()));
        assert!(r["changed"].get("patches").is_none(), "{edit}: {r}");
        assert_eq!(r["changed"]["instruments"], json!([1]), "{edit}");
        assert_eq!(d.live_edits(), Some(Vec::new()), "{edit}");
    }
    assert_eq!(d.instrument(1).unwrap()["patch_name"], "Renamed");
    // A connection that is not there is not removed.
    let r = ok(
        &mut d,
        op(
            json!({"op": "disconnect", "from": osc, "from_port": "AudioOutput0", "to": osc, "to_port": "GainMod"}),
        ),
    );
    assert_eq!(r["removed"], false);
    assert!(r["changed"].get("patches").is_none(), "{r}");
    assert_eq!(d.live_edits(), Some(Vec::new()));
    // Undo of such an edit is a plain history move.
    ok(&mut d, json!({"op": "undo"}));
}

// ---------------------------------------------------------------------------
// A patch from outside is never a panic (the third review): `metadata` of any
// JSON type, an id that is a huge number, a `group` inside the patch edit.

/// A patch whose `metadata` is `meta` (`None`: the key is missing), as text.
fn patch_with_metadata(meta: Option<Value>) -> String {
    let mut v = PatchDoc::new("Odd").into_value();
    match meta {
        Some(m) => v["metadata"] = m,
        None => {
            v.as_object_mut().unwrap().remove("metadata");
        }
    }
    v.to_string()
}

fn odd_metadata() -> Vec<Option<Value>> {
    vec![
        Some(json!(5)),
        Some(json!(2.5)),
        Some(json!("x")),
        Some(json!([1])),
        Some(json!([])),
        Some(json!(true)),
        Some(json!(false)),
        Some(Value::Null),
        None,
        Some(json!({})),
        Some(json!({"id": 5, "name": 7})),
    ]
}

/// A song whose slot 1 holds `text` as it stands in the file (no `PatchDoc`
/// has seen it), with slot 2 naming the same patch when `shared`.
fn doc_holding_raw_patch(text: &str, shared: bool) -> NativeDoc {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "a"}));
    let mut song = d.song();
    let id = song.slots[0].patch_id.clone().unwrap();
    for (k, t) in song.patches.iter_mut() {
        if *k == id {
            *t = Arc::from(text);
        }
    }
    if shared {
        song.slots[1] = song.slots[0].clone();
        song.slots[1].slot = 2;
    }
    NativeDoc::from_song(song).unwrap()
}

/// What a patch put into a slot must satisfy: it parses, its id is the slot's,
/// the song is valid and writes and reads back.
fn assert_sound_patch(d: &NativeDoc, n: usize, what: &str) {
    let id = patch_id(d, n);
    let patch = PatchDoc::from_json(&text_of(d, n)).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(
        patch.value()["metadata"]["id"].as_str(),
        Some(id.as_str()),
        "{what}: the text carries the slot's id"
    );
    assert!(d.validate().is_empty(), "{what}: {:?}", d.validate());
    let back = NativeDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
    assert_eq!(back.song(), d.song(), "{what}: the file reads back");
}

#[test]
fn a_patch_whose_metadata_is_not_an_object_is_taken_not_a_panic() {
    for meta in odd_metadata() {
        let text = patch_with_metadata(meta.clone());
        let what = format!("metadata {meta:?}");
        // set_instrument into an empty slot, and again into a filled one.
        let mut d = doc();
        ok(
            &mut d,
            json!({"op": "set_instrument", "instrument": 1, "patch_json": text}),
        );
        assert_sound_patch(&d, 1, &format!("set_instrument, {what}"));
        ok(
            &mut d,
            json!({"op": "set_instrument", "instrument": 1, "patch_json": text}),
        );
        assert_sound_patch(&d, 1, &format!("set_instrument again, {what}"));
        // add_instrument, twice (the second one's id is taken).
        let mut d = doc();
        ok(&mut d, json!({"op": "add_instrument", "patch_json": text}));
        ok(&mut d, json!({"op": "add_instrument", "patch_json": text}));
        assert_sound_patch(&d, 1, &format!("add_instrument, {what}"));
        assert_sound_patch(&d, 2, &format!("add_instrument 2, {what}"));
        assert_ne!(patch_id(&d, 1), patch_id(&d, 2), "{what}");
        // The edit is one undo step and undo is exact.
        let start = doc().song();
        ok(&mut d, json!({"op": "undo"}));
        ok(&mut d, json!({"op": "undo"}));
        assert_eq!(d.song(), start, "{what}");
    }
}

#[test]
fn a_stored_patch_whose_metadata_is_not_an_object_can_be_copied_and_unshared() {
    for meta in odd_metadata() {
        let text = patch_with_metadata(meta.clone());
        let what = format!("metadata {meta:?}");
        // copy_instrument makes the copy's own id.
        let mut d = doc_holding_raw_patch(&text, false);
        let r = ok(&mut d, json!({"op": "copy_instrument", "from": 1}));
        assert_eq!(r["instrument"], 2, "{what}");
        assert_sound_patch(&d, 2, &format!("copy, {what}"));
        // Two slots share the patch (a file can): an edit of the second parts them.
        let mut d = doc_holding_raw_patch(&text, true);
        let start = d.song();
        let osc = node_of(&d, 2, "oscillator");
        ok(
            &mut d,
            json!({"op": "patch_op", "instrument": 2, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.25}}),
        );
        assert_ne!(patch_id(&d, 1), patch_id(&d, 2), "{what}");
        assert_sound_patch(&d, 2, &format!("un-shared, {what}"));
        ok(&mut d, json!({"op": "undo"}));
        assert_eq!(d.song(), start, "{what}");
    }
}

#[test]
fn a_patch_id_that_is_a_huge_number_is_not_an_overflow() {
    // `patch_studio_<n>` ids count; one at the top of u64 must not overflow the next.
    let with_id = |id: &str| {
        let mut v = PatchDoc::new("x").into_value();
        v["metadata"]["id"] = json!(id);
        PatchDoc::from_value(v).unwrap().to_json()
    };
    for id in [
        "patch_studio_18446744073709551615",
        "patch_studio_18446744073709551614",
        "patch_studio_999999999999999999",
        "patch_studio_99999999999999999999999",
    ] {
        let p = with_id(id);
        let mut d = doc();
        ok(&mut d, json!({"op": "add_instrument", "patch_json": p}));
        ok(&mut d, json!({"op": "add_instrument", "patch_json": p}));
        ok(&mut d, json!({"op": "add_instrument"}));
        ok(&mut d, json!({"op": "copy_instrument", "from": 1, "to": 9}));
        let ids: Vec<String> = [1, 2, 3, 9].iter().map(|&n| patch_id(&d, n)).collect();
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 4, "{id}: {ids:?}");
        assert_eq!(ids[0], id, "the first keeps its own id");
        assert!(d.validate().is_empty(), "{id}: {:?}", d.validate());
    }
    // The same through a dangling slot id and an orphan of a loaded file.
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument"}));
    let mut song = d.song();
    song.patches.push((
        "patch_studio_18446744073709551615".into(),
        Arc::from(patch("Orphan")),
    ));
    let mut d = NativeDoc::from_song(song).unwrap();
    ok(&mut d, json!({"op": "add_instrument"}));
    assert!(patch_id(&d, 2).starts_with("patch_studio_"));
    assert_ne!(patch_id(&d, 2), "patch_studio_18446744073709551615");
}

#[test]
fn a_group_inside_the_patch_edit_groups_like_the_outer_one() {
    // The patch edit is a PatchDoc operation, and PatchDoc takes `group` inside
    // the operation: a caller that does the same must not lose the grouping.
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "a"}));
    d.clear_history();
    let osc = node_of(&d, 1, "oscillator");
    let start = d.song();
    let steps = |d: &NativeDoc| d.info()["undo_steps"].as_u64().unwrap();
    for i in 0..20 {
        ok(
            &mut d,
            json!({"op": "patch_op", "instrument": 1,
            "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": i as f64 / 40.0, "group": "drag"}}),
        );
    }
    assert_eq!(steps(&d), 1, "twenty moves of a drag are one step");
    // The outer one wins when both are given; another key is another step.
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "group": "other",
        "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.9, "group": "drag"}}),
    );
    assert_eq!(steps(&d), 2);
    // The typed method does the same.
    let mut d2 = doc();
    ok(&mut d2, json!({"op": "add_instrument", "name": "a"}));
    d2.clear_history();
    let osc2 = node_of(&d2, 1, "oscillator");
    for i in 0..5 {
        d2.patch_op(
            1,
            &json!({"op": "set_param", "id": osc2, "key": "gain", "value": i as f64 / 10.0, "group": "drag"}),
            None,
        )
        .unwrap();
    }
    assert_eq!(steps(&d2), 1);
    ok(&mut d2, json!({"op": "undo"}));
    assert!(!d2.can_undo());
    // And undo of the first doc gives the whole drag back.
    ok(&mut d, json!({"op": "undo"}));
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.song(), start);
}

// ---------------------------------------------------------------------------
// `uses` of an instrument is the cells that name it: an edit that changes it
// says so in `Changes.instruments` (the third review).

fn uses_of(d: &NativeDoc, n: usize) -> u64 {
    d.instrument(n).unwrap()["uses"].as_u64().unwrap()
}

fn reported(d: &NativeDoc) -> Vec<usize> {
    d.last_changes().instruments.clone()
}

#[test]
fn a_cell_that_names_or_leaves_a_slot_reports_the_slot() {
    let mut d = doc();
    for _ in 0..3 {
        ok(&mut d, json!({"op": "add_instrument"}));
    }
    d.clear_history();
    // A cell naming a slot: its uses grew.
    set(&mut d, 0, 0, 0, [60, 2, 0, 0, 0, 0, 0]);
    assert_eq!(uses_of(&d, 2), 1);
    assert_eq!(reported(&d), [2]);
    let r = ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "cell": [62, 3, 0, 0, 0, 0, 0]}),
    );
    assert_eq!(r["changed"]["instruments"], json!([3]));
    // Another note on the same instrument: its uses did not change, nothing to say.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 64}),
    );
    assert!(reported(&d).is_empty(), "{:?}", d.last_changes());
    // The instrument of a cell changes: both slots.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "instrument": 3}),
    );
    assert_eq!(reported(&d), [2, 3]);
    assert_eq!((uses_of(&d, 2), uses_of(&d, 3)), (0, 2));
    // Clearing the cell, a range, a paste, a row shift: each says what it left or named.
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 1, "channel0": 0, "channel1": 0, "columns": ["instrument"]}),
    );
    assert_eq!(reported(&d), [3]);
    assert_eq!(uses_of(&d, 3), 0);
    let clip = d
        .copy_range(Region {
            pattern: 0,
            row0: 0,
            row1: 1,
            channel0: 0,
            channel1: 0,
        })
        .unwrap();
    assert_eq!(clip.cells.len(), 2);
    set(&mut d, 0, 5, 1, [60, 1, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "delete_row", "pattern": 0, "row": 5, "count": 1}),
    );
    assert_eq!(reported(&d), [1], "the cell that was deleted");
    // Undo and redo report the same slots as the edit they take back.
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(reported(&d), [1]);
    assert_eq!(uses_of(&d, 1), 1);
    ok(&mut d, json!({"op": "redo"}));
    assert_eq!(reported(&d), [1]);
    assert_eq!(uses_of(&d, 1), 0);
    // A text that is not a slot (a number past 130) names none.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 9, "channel": 0, "text": {"instrument": "131", "note": "C-4"}}),
    );
    assert!(reported(&d).is_empty(), "{:?}", d.last_changes());
}

// ---------------------------------------------------------------------------
// Reads keep no decoded patch behind

fn decoded(d: &NativeDoc) -> u64 {
    d.info()["decoded_patches"].as_u64().unwrap()
}

/// Every question of `questions` asked of every instrument of `d` and of a copy of the song
/// read from its bytes: the answers must be the same (a decoded patch kept for a read must not
/// outlive the text it was made from).
fn answers_match_a_fresh_read(d: &NativeDoc, questions: &[Value]) {
    let fresh = NativeDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
    for n in 1..=6 {
        for q in questions {
            let (a, b) = (d.patch_query(n, q), fresh.patch_query(n, q));
            assert_eq!(a, b, "instrument {n}: {q}");
        }
    }
}

#[test]
fn reading_many_patches_keeps_at_most_one_decoded() {
    let mut d = doc();
    for name in ["a", "b", "c", "d", "e", "f"] {
        ok(&mut d, json!({"op": "add_instrument", "name": name}));
    }
    assert_eq!(decoded(&d), 0, "nothing is decoded before a read");
    let revision = d.revision();
    let mut questions = Vec::new();
    for n in 1..=6 {
        let osc = node_of(&d, n, "oscillator");
        questions.push(json!({"query": "wavetable_info", "node": osc}));
        questions.push(json!({"query": "sample_info", "node": osc}));
    }
    questions.push(json!({"query": "history"}));
    for n in 1..=6 {
        for q in &questions {
            let _ = d.patch_query(n, q);
        }
        ok(
            &mut d,
            json!({"op": "patch_query", "instrument": n, "question": {"query": "history"}}),
        );
        assert!(
            decoded(&d) <= 1,
            "after reading instrument {n}: {}",
            decoded(&d)
        );
    }
    answers_match_a_fresh_read(&d, &questions);
    // The same slot asked again: the answer is the same and still nothing piles up.
    let q = &questions[0];
    assert_eq!(d.patch_query(6, q), d.patch_query(6, q));
    assert!(decoded(&d) <= 1);
    // Reading changes nothing.
    assert_eq!(d.revision(), revision);
}

#[test]
fn a_read_after_an_edit_sees_the_edit_and_the_patch_being_edited_is_one_more() {
    let mut d = doc();
    for name in ["a", "b", "c"] {
        ok(&mut d, json!({"op": "add_instrument", "name": name}));
    }
    let osc = |d: &NativeDoc, n| node_of(d, n, "oscillator");
    let mut questions = Vec::new();
    for n in 1..=3 {
        let o = osc(&d, n);
        questions.push(json!({"query": "wavetable_info", "node": o}));
    }
    for n in 1..=3 {
        for q in &questions {
            let _ = d.patch_query(n, q);
        }
    }
    answers_match_a_fresh_read(&d, &questions);
    // Another patch into slot 2 right after it was read: the old text must not be answered from.
    let _ = d.patch_query(2, &questions[1]);
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 2, "patch_json": patch("other")}),
    );
    let mut now = questions.clone();
    now.push(json!({"query": "wavetable_info", "node": osc(&d, 2)}));
    let fresh = NativeDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
    let new_node = now.last().unwrap();
    assert_eq!(d.patch_query(2, new_node), fresh.patch_query(2, new_node));
    assert_ne!(
        d.patch_query(2, new_node),
        d.patch_query(2, &questions[1]),
        "the question the new patch answers differs from the old patch's"
    );
    answers_match_a_fresh_read(&d, &now);
    // Undo and redo too: read the slot, change it back, read it again.
    let _ = d.patch_query(2, new_node);
    ok(&mut d, json!({"op": "undo"}));
    let fresh = NativeDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
    assert_eq!(d.patch_query(2, new_node), fresh.patch_query(2, new_node));
    assert_eq!(
        d.patch_query(2, &questions[1]),
        fresh.patch_query(2, &questions[1])
    );
    answers_match_a_fresh_read(&d, &now);
    let _ = d.patch_query(2, &questions[1]);
    ok(&mut d, json!({"op": "redo"}));
    let fresh = NativeDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
    assert_eq!(d.patch_query(2, new_node), fresh.patch_query(2, new_node));
    answers_match_a_fresh_read(&d, &now);
    // The patch being edited is held decoded (that is the edit's working copy), and the reads
    // add at most one: the one that was read last, never the one now being edited.
    let o = osc(&d, 1);
    let _ = d.patch_query(1, &now[0]);
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": o, "key": "gain", "value": 0.3}}),
    );
    assert_eq!(
        decoded(&d),
        1,
        "the read copy of the patch now edited is let go"
    );
    for n in 1..=3 {
        let _ = d.patch_query(n, &now[0]);
    }
    assert_eq!(
        decoded(&d),
        2,
        "the working copy of 1 and the read copy of 3"
    );
    answers_match_a_fresh_read(&d, &now);
}
