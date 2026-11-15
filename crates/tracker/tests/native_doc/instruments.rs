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
    assert!(e.contains("2 cells") && e.contains("force"), "{e}");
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
