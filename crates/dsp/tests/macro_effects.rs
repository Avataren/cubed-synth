//! Macros that move parameters of effects: where the parameter is, from the first sample on, who
//! has it when a lane or a hand wants it too, and that a patch without them is what it was.
#![cfg(feature = "native-host")]

mod common;
use common::{hash, rms, BLOCK, RATE};
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::catalog::{self, macro_moves};
use cubed_dsp::live::{node_key, ParamEdit};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::AutomationFrame;
use serde_json::{json, Value};

/// A saw through one effect. The effect's id, too.
fn patch(effect: &str) -> (PatchDoc, String) {
    let mut doc = PatchDoc::new("test");
    for effect in doc.effects() {
        doc.remove_node(&effect.id).unwrap();
    }
    let id = doc.add_node(effect).unwrap();
    doc.set_param(&id, "active", &json!(true)).unwrap();
    (doc, id)
}

fn engine(doc: &PatchDoc) -> AudioEngine {
    with_deterministic(5, || {
        let mut engine = AudioEngine::new_empty(RATE, 1, BLOCK);
        engine.init_with_patch(&doc.to_json()).unwrap();
        engine
    })
}

/// Plays `blocks` of a held note; `before` comes before each.
fn play(
    engine: &mut AudioEngine,
    blocks: usize,
    gate: f32,
    mut before: impl FnMut(&mut AudioEngine, usize),
) -> Vec<f32> {
    let mut frame = AutomationFrame::with_dimensions(1, 4, BLOCK);
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    let mut out = Vec::new();
    for block in 0..blocks {
        before(engine, block);
        frame.set_voice_values(0, gate, 220.0, 1.0, 1.0);
        engine.fill_macro_values(&mut frame);
        engine.process_with_frame_instrument(&frame, &mut left, &mut right);
        out.extend(left);
        out.extend(right);
    }
    out
}

fn index_of(kind: &str, key: &str) -> u16 {
    catalog::param_index(kind, key).expect("a parameter") as u16
}

fn value(engine: &mut AudioEngine, id: &str, param: u16) -> f32 {
    engine.param_value(node_key(id).unwrap(), param).unwrap()
}

/// A reverb whose mix is stored at 0.2 and goes from 0 to 0.8 with macro 2.
fn reverb() -> (PatchDoc, String, u16) {
    let (mut doc, id) = patch("space");
    doc.set_param(&id, "mix", &json!(0.2)).unwrap();
    doc.set_macro_effect(2, &id, "mix", 0.0, 0.8).unwrap();
    (doc, id, index_of("space", "mix"))
}

/// Every parameter a macro can move begins where its macro has it, to the bit as if the patch had
/// been stored with that value.
#[test]
fn a_parameter_begins_where_its_macro_has_it() {
    let mut routed = 0;
    for spec in catalog::EFFECTS {
        for (index, param) in spec.params.iter().enumerate() {
            if !macro_moves(spec.type_name, param) {
                continue;
            }
            routed += 1;
            let label = format!("{} {}", spec.type_name, param.key);
            let (mut doc, id) = patch(spec.type_name);
            let own = doc.get_param(&id, param.key).unwrap();
            let (from, to) = (param.value_at(0.15), param.value_at(0.8));
            doc.set_macro_value(2, 0.4).unwrap();
            doc.set_macro_effect(2, &id, param.key, from as f64, to as f64)
                .unwrap_or_else(|e| panic!("{label}: {e}"));
            assert_eq!(doc.get_param(&id, param.key).unwrap(), own, "{label}");
            assert_eq!(doc.validate(), Vec::<String>::new());
            let mut moved = engine(&doc);
            let at = moved.param_value(node_key(&id).unwrap(), index as u16);
            let at = at.expect("a value");
            let place = param.position(at);
            assert!(
                (place - (0.15 + 0.4 * 0.65)).abs() < 1e-3,
                "{label}: {place}"
            );
            let (mut plain, id) = patch(spec.type_name);
            plain.set_param(&id, param.key, &json!(at)).unwrap();
            let one = play(&mut moved, 60, 1.0, |_, _| {});
            let other = play(&mut engine(&plain), 60, 1.0, |_, _| {});
            assert!(one.iter().all(|x| x.is_finite()), "{label}");
            assert_eq!(hash(&one), hash(&other), "{label}");
        }
    }
    assert!(routed > 80, "{routed}");
}

/// How far a parameter goes in a block at most, and how many blocks it needs for `way` of it.
fn blocks_for(way: f32) -> usize {
    (way / catalog::AUTOMATION_SPEED).ceil() as usize
}

#[test]
fn it_follows_its_macro_and_no_faster_than_a_lane_may() {
    let (doc, id, mix) = reverb();
    let mut engine = engine(&doc);
    assert_eq!(value(&mut engine, &id, mix), 0.0);
    play(&mut engine, 10, 1.0, |_, _| {});
    engine.edit_param(ParamEdit::macro_value(2, 1.0)).unwrap();
    let mut last = 0.0;
    for _ in 0..blocks_for(0.8) {
        play(&mut engine, 1, 1.0, |_, _| {});
        let now = value(&mut engine, &id, mix);
        assert!(now > last && now - last <= catalog::AUTOMATION_SPEED * 1.001);
        last = now;
    }
    assert!((last - 0.8).abs() < 1e-6, "{last}");
    // What the host says goes before the patch's own, and holds.
    engine.tell_macros([0.0, 0.0, 0.5, 0.0]);
    play(&mut engine, 40, 1.0, |_, _| {});
    assert!((value(&mut engine, &id, mix) - 0.4).abs() < 1e-6);
    // The ends may lie the other way round.
    let (mut doc, id) = patch("equalizer");
    doc.set_macro_value(0, 1.0).unwrap();
    doc.set_macro_effect(0, &id, "high_cut", 12_000.0, 3_000.0)
        .unwrap();
    let cut = index_of("equalizer", "high_cut");
    let mut engine = self::engine(&doc);
    assert!((value(&mut engine, &id, cut) - 3_000.0).abs() < 1.0);
    engine.edit_param(ParamEdit::macro_value(0, 0.5)).unwrap();
    play(&mut engine, 40, 1.0, |_, _| {});
    // (Halfway along a curve of octaves.)
    assert!((value(&mut engine, &id, cut) - 6_000.0).abs() < 2.0);
}

#[test]
fn out_of_silence_it_is_there_at_once_and_under_a_tail_it_glides() {
    let (doc, id, mix) = reverb();
    let mut engine = engine(&doc);
    play(&mut engine, 4, 0.0, |_, _| {});
    engine.edit_param(ParamEdit::macro_value(2, 1.0)).unwrap();
    play(&mut engine, 1, 1.0, |_, _| {});
    assert_eq!(value(&mut engine, &id, mix), 0.8);
    // The voice ends, the tail rings on and the macro still counts.
    play(&mut engine, 100, 1.0, |_, _| {});
    let tail = play(&mut engine, 100, 0.0, |_, _| {});
    assert!(rms(&tail[tail.len() - 4 * BLOCK..]) > 1e-3);
    engine.edit_param(ParamEdit::macro_value(2, 0.5)).unwrap();
    play(&mut engine, 1, 0.0, |_, _| {});
    let now = value(&mut engine, &id, mix);
    assert!(now < 0.8 && now > 0.7, "{now}");
    play(&mut engine, 40, 0.0, |_, _| {});
    assert!((value(&mut engine, &id, mix) - 0.4).abs() < 1e-6);
}

#[test]
fn a_lane_goes_before_the_macro_and_a_hand_waits_until_the_route_is_gone() {
    let (mut doc, id, mix) = reverb();
    doc.set_macro_value(2, 1.0).unwrap();
    let node = node_key(&id).unwrap();
    let mut engine = engine(&doc);
    play(&mut engine, 4, 1.0, |_, _| {});
    // A hand: nothing moves.
    let set = doc.set_param(&id, "mix", &json!(0.3)).unwrap();
    engine.edit_param(set.edit.unwrap()).unwrap();
    play(&mut engine, 40, 1.0, |_, _| {});
    assert_eq!(value(&mut engine, &id, mix), 0.8);
    // A lane.
    assert!(engine.hold_from_macro(node, mix, true));
    engine.automate_param(node, mix, 0.1).unwrap();
    play(&mut engine, 4, 1.0, |_, _| {});
    assert_eq!(value(&mut engine, &id, mix), 0.1);
    // It lets go: back to the macro, from where it was.
    assert!(engine.hold_from_macro(node, mix, false));
    play(&mut engine, 1, 1.0, |_, _| {});
    let now = value(&mut engine, &id, mix);
    assert!(now > 0.1 && now < 0.15, "{now}");
    play(&mut engine, 40, 1.0, |_, _| {});
    assert_eq!(value(&mut engine, &id, mix), 0.8);
    // The route goes: what the hand said counts.
    let edit = doc.remove_macro_effect(None, &id, "mix").unwrap();
    engine.edit_param(edit).unwrap();
    assert!(engine.has_macro_effects());
    play(&mut engine, 40, 1.0, |_, _| {});
    assert_eq!(value(&mut engine, &id, mix), 0.3);
    assert!(!engine.has_macro_effects());
    assert!(!engine.hold_from_macro(node, mix, true));
}

/// A route made while the patch plays is where a patch built with it is, and none of it clicks:
/// the way there is a lane's.
#[test]
fn a_route_can_be_made_moved_and_taken_away_while_it_plays() {
    let (mut doc, id) = patch("space");
    doc.set_param(&id, "mix", &json!(0.2)).unwrap();
    doc.set_macro_value(1, 0.5).unwrap();
    let mix = index_of("space", "mix");
    let mut engine = engine(&doc);
    let mut run = |engine: &mut AudioEngine, op: Value, want: f32| {
        let result = doc.apply(&op).unwrap();
        for edit in result["edits"].as_array().unwrap() {
            let number = |key: &str| edit[key].as_f64().unwrap();
            let node: u128 = edit["node"].as_str().unwrap().parse().unwrap();
            let edit = ParamEdit::new(node, number("param") as u16, number("value") as f32);
            engine.edit_param(edit).unwrap();
        }
        let before = value(engine, &id, mix);
        play(engine, 1, 1.0, |_, _| {});
        assert!((value(engine, &id, mix) - before).abs() <= catalog::AUTOMATION_SPEED * 1.001);
        play(engine, 40, 1.0, |_, _| {});
        assert!((value(engine, &id, mix) - want).abs() < 1e-6);
        let mut again = self::engine(&doc);
        assert!((value(&mut again, &id, mix) - want).abs() < 1e-6);
        assert_eq!(engine.has_macro_effects(), again.has_macro_effects());
    };
    play(&mut engine, 10, 1.0, |_, _| {});
    let on = |index: usize, from: f64, to: f64| json!({"op": "macro_effect", "macro": index, "target": id, "key": "mix", "from": from, "to": to});
    run(&mut engine, on(1, 0.4, 0.8), 0.6);
    run(&mut engine, on(1, 1.0, 0.0), 0.5);
    run(&mut engine, on(0, 0.1, 0.9), 0.1);
    let off = json!({"op": "remove_macro_effect", "target": id, "key": "mix"});
    run(&mut engine, off.clone(), 0.2);
    let nothing = doc.apply(&off).unwrap();
    assert_eq!(nothing, json!({"removed": false, "edits": []}));
}

#[test]
fn the_document_keeps_what_it_should() {
    let (mut doc, id) = patch("space");
    let before = doc.to_json();
    assert!(!before.contains("macroIndex"));
    doc.apply(&json!({"op": "set_history", "steps": 10}))
        .unwrap();
    let bad = [
        json!({"op": "macro_effect", "macro": 4, "target": id, "key": "mix", "from": 0, "to": 1}),
        json!({"op": "macro_effect", "macro": 0, "target": "10099", "key": "mix", "from": 0, "to": 1}),
        json!({"op": "macro_effect", "macro": 0, "target": id, "key": "nope", "from": 0, "to": 1}),
        json!({"op": "macro_effect", "macro": 0, "target": id, "key": "style", "from": 0, "to": 1}),
        json!({"op": "macro_effect", "macro": 0, "target": id, "key": "active", "from": 0, "to": 1}),
        json!({"op": "macro_effect", "macro": 0, "target": id, "key": "mix", "from": 0}),
    ];
    for op in &bad {
        assert!(doc.apply(op).is_err(), "{op}");
    }
    assert_eq!(doc.to_json(), before);
    // A voice's node has inputs for its macros.
    let osc = doc
        .nodes()
        .into_iter()
        .find(|n| n.type_name == "oscillator");
    let osc = osc.unwrap().id;
    assert!(doc.set_macro_effect(0, &osc, "gain", 0.0, 1.0).is_err());
    // Both ends are held to the parameter's range, and there is one macro to a parameter.
    doc.set_macro_effect(0, &id, "mix", -1.0, 9.0).unwrap();
    assert_eq!(doc.macro_effects()[0].ends, [0.0, 1.0]);
    doc.set_macro_effect(3, &id, "mix", 0.0, 0.5).unwrap();
    doc.set_macro_effect(3, &id, "decay", 1.0, 4.0).unwrap();
    let routes = doc.macro_effects();
    assert_eq!(routes.len(), 2);
    assert!(routes
        .iter()
        .all(|r| r.macro_index == 3 && r.target_id == id));
    assert!(doc.remove_macro_effect(Some(0), &id, "mix").is_none());
    // Read again it is the same, and the effect takes its routes along.
    let again = PatchDoc::from_json(&doc.to_json()).unwrap();
    assert_eq!(again.macro_effects(), routes);
    assert_eq!(again.to_json(), doc.to_json());
    doc.remove_node(&id).unwrap();
    assert!(doc.macro_effects().is_empty());
    assert!(doc.value()["synthState"]["macros"].get("effects").is_none());
}

/// What a stranger may have written there: a patch that plays, with the routes that are ones.
#[test]
fn nonsense_is_left_out() {
    let (doc, id, mix) = reverb();
    let mut nonsense = vec![
        json!(null),
        json!(7),
        json!({"macroIndex": -1, "targetId": id, "param": "decay", "from": 0, "to": 1}),
        json!({"macroIndex": 9, "targetId": id, "param": "decay", "from": 0, "to": 1}),
        json!({"macroIndex": 1, "targetId": "x", "param": "decay", "from": 0, "to": 1}),
        json!({"macroIndex": 1, "targetId": "77", "param": "decay", "from": 0, "to": 1}),
        json!({"macroIndex": 1, "targetId": id, "param": "style", "from": 0, "to": 1}),
        json!({"macroIndex": 1, "targetId": id, "param": "decay", "from": "a", "to": 1}),
        json!({"macroIndex": 1, "targetId": id, "param": "decay", "from": 1e300, "to": 1}),
    ];
    let mut patch = doc.value().clone();
    let good = patch["synthState"]["macros"]["effects"][0].clone();
    nonsense.push(good);
    patch["synthState"]["macros"]["effects"] = json!(nonsense);
    let mut read = PatchDoc::from_value(patch.clone()).unwrap();
    assert_eq!(read.macro_effects().len(), 4);
    let mut engine = engine(&read);
    assert_eq!(value(&mut engine, &id, mix), 0.0);
    read.set_macro_value(2, 0.5).unwrap();
    let mut engine = self::engine(&read);
    assert!((value(&mut engine, &id, mix) - 0.4).abs() < 1e-6);
    for list in [json!(5), json!({"a": 1}), json!(null), json!("x")] {
        patch["synthState"]["macros"]["effects"] = list;
        let read = PatchDoc::from_value(patch.clone()).unwrap();
        assert!(!self::engine(&read).has_macro_effects());
    }
    // More than there is room for.
    let many: Vec<Value> = (0..500)
        .map(|i| json!({"macroIndex": 1, "targetId": id, "param": "decay", "from": 0.1, "to": i}))
        .collect();
    patch["synthState"]["macros"]["effects"] = json!(many);
    let mut engine = self::engine(&PatchDoc::from_value(patch).unwrap());
    let out = play(&mut engine, 20, 1.0, |_, _| {});
    assert!(out.iter().all(|x| x.is_finite()));
}

/// The three edits of a route count as each was said last, in whatever order they come.
#[test]
fn the_edits_of_a_route_come_in_any_order() {
    let (mut doc, id) = patch("space");
    doc.set_macro_value(1, 1.0).unwrap();
    let mix = index_of("space", "mix");
    let edits = ParamEdit::macro_route(node_key(&id).unwrap(), mix, 1, [0.1, 0.7]);
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0], [2, 0, 1]] {
        let mut engine = engine(&doc);
        for i in order {
            engine.edit_param(edits[i]).unwrap();
        }
        play(&mut engine, 40, 1.0, |_, _| {});
        assert!(
            (value(&mut engine, &id, mix) - 0.7).abs() < 1e-6,
            "{order:?}"
        );
    }
}
