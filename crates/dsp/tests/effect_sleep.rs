//! Effects that sleep in silence: what is left in one when it stops running must
//! not be heard when it runs again.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::AutomationFrame;
use serde_json::json;

/// The init patch with a short release and one effect running.
fn patch_with(effect: &str, params: &[(&str, f64)]) -> (PatchDoc, String) {
    let mut doc = PatchDoc::new("asleep");
    let find = |doc: &PatchDoc, kind: &str| {
        let nodes = doc.nodes();
        nodes
            .iter()
            .find(|n| n.type_name == kind)
            .unwrap()
            .id
            .clone()
    };
    let env = find(&doc, "envelope");
    doc.set_param(&env, "release", &json!(0.01)).unwrap();
    let id = find(&doc, effect);
    doc.set_param(&id, "active", &json!(true)).unwrap();
    for (key, value) in params {
        doc.set_param(&id, key, &json!(value)).unwrap();
    }
    (doc, id)
}

/// Renders `blocks` with voice 0 at `gate`, mixed in at `gain`.
fn run(engine: &mut AudioEngine, gate: f32, gain: f32, blocks: usize) -> Vec<f32> {
    let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut out = Vec::new();
    for _ in 0..blocks {
        frame.set_voice_values(0, gate, 220.0, 1.0, gain);
        engine.fill_macro_values(&mut frame);
        engine.process_with_frame_instrument(&frame, &mut l, &mut r);
        out.extend(l.iter().zip(&r).map(|(l, r)| l.abs().max(r.abs())));
    }
    out
}

/// A note while the effect cannot be heard (its mix is 0), a long rest, then the
/// mix goes up and a very quiet note wakes the effect: the loudest it gets.
fn ghost(effect: &str, params: &[(&str, f64)], mix: &str) -> f32 {
    let (mut doc, id) = patch_with(effect, params);
    let mut engine = engine_with(doc.value());
    let loud = run(&mut engine, 1.0, 1.0, 100);
    assert!(loud.iter().any(|x| *x > 0.05), "{effect}: the note sounds");
    // Forty seconds: everything the effect held would have died away long ago.
    run(&mut engine, 0.0, 1.0, 15_000);
    let edit = doc.set_param(&id, mix, &json!(1.0)).unwrap().edit.unwrap();
    engine.edit_param(edit).unwrap();
    run(&mut engine, 0.0, 1.0, 40);
    let woken = run(&mut engine, 1.0, 1e-4, 20);
    let after = run(&mut engine, 0.0, 1e-4, 800);
    woken.iter().chain(&after).fold(0.0, |peak, x| peak.max(*x))
}

#[test]
fn an_effect_that_was_mixed_out_wakes_without_the_old_sound() {
    let mut back = Vec::new();
    let cases: [(&str, &[(&str, f64)], &str); 4] = [
        ("convolver", &[("wetMix", 0.0)], "wetMix"),
        (
            "delay",
            &[("wetMix", 0.0), ("feedback", 0.9), ("delayMs", 300.0)],
            "wetMix",
        ),
        (
            "chorus",
            &[("mix", 0.0), ("feedback", 0.98), ("baseDelayMs", 60.0)],
            "mix",
        ),
        ("freeverb", &[("wet", 0.0), ("dry", 1.0)], "wet"),
    ];
    for (effect, params, mix) in cases {
        let peak = ghost(effect, params, mix);
        if peak > 1e-3 {
            back.push((effect, peak));
        }
    }
    assert!(back.is_empty(), "the old note came back: {back:?}");
}

#[test]
fn a_setting_changed_while_a_chorus_sleeps_is_there_when_the_note_begins() {
    // The same edit while the effect still runs, and while it sleeps.
    let second_note = |rest_before_edit: usize| {
        let (mut doc, id) = patch_with(
            "chorus",
            &[("mix", 0.5), ("feedback", 0.0), ("depthMs", 0.0)],
        );
        let mut engine = engine_with(doc.value());
        run(&mut engine, 1.0, 1.0, 100);
        run(&mut engine, 0.0, 1.0, rest_before_edit);
        let edit = doc.set_param(&id, "baseDelayMs", &json!(30.0)).unwrap();
        engine.edit_param(edit.edit.unwrap()).unwrap();
        run(&mut engine, 0.0, 1.0, 3000);
        run(&mut engine, 1.0, 1.0, 100)
    };
    let (awake, asleep) = (second_note(10), second_note(1000));
    let off = max_abs_diff(&awake, &asleep);
    assert!(off < 1e-4, "it is still on its way there: {off}");
}

#[test]
fn turning_a_knob_of_an_echo_does_not_cut_what_still_sounds() {
    let cases: [(&str, &[(&str, f64)], &str, f64); 4] = [
        (
            "delay",
            &[
                ("wetMix", 0.5),
                ("feedback", 0.8),
                ("delayMs", 100.0),
                ("tempo_sync", 0.0),
            ],
            "wetMix",
            0.55,
        ),
        (
            "delay",
            &[
                ("wetMix", 0.5),
                ("feedback", 0.8),
                ("delayMs", 100.0),
                ("tempo_sync", 0.0),
            ],
            "feedback",
            0.85,
        ),
        ("freeverb", &[("wet", 0.6), ("room_size", 0.9)], "wet", 0.65),
        (
            "freeverb",
            &[("wet", 0.6), ("room_size", 0.9)],
            "width",
            0.9,
        ),
    ];
    let mut cut = Vec::new();
    for (effect, params, key, value) in cases {
        let (mut doc, id) = patch_with(effect, params);
        let mut engine = engine_with(doc.value());
        run(&mut engine, 1.0, 1.0, 200);
        // The note is over and only its echoes sound.
        run(&mut engine, 0.0, 1.0, 40);
        let before = rms(&run(&mut engine, 0.0, 1.0, 38));
        let edit = doc
            .set_param(&id, key, &json!(value))
            .unwrap()
            .edit
            .unwrap();
        engine.edit_param(edit).unwrap();
        let after = rms(&run(&mut engine, 0.0, 1.0, 38));
        assert!(before > 1e-3, "{effect} sounds: {before}");
        if after < 0.5 * before {
            cut.push((effect, key, before, after));
        }
    }
    assert!(cut.is_empty(), "cut off: {cut:?}");
}

#[test]
fn an_effect_turned_off_and_on_starts_from_silence() {
    let mut back = Vec::new();
    for effect in ["delay", "chorus", "freeverb"] {
        let (mut doc, id) = patch_with(effect, &[]);
        let mut engine = engine_with(doc.value());
        run(&mut engine, 1.0, 1.0, 100);
        for on in [false, true] {
            let edit = doc.set_param(&id, "active", &json!(on)).unwrap();
            engine.edit_param(edit.edit.unwrap()).unwrap();
            run(&mut engine, 0.0, 1.0, 1000 * usize::from(!on));
        }
        let after = run(&mut engine, 0.0, 1.0, 400);
        let peak = after.iter().fold(0.0f32, |peak, x| peak.max(*x));
        if peak > 1e-3 {
            back.push((effect, peak));
        }
    }
    assert!(back.is_empty(), "the old note came back: {back:?}");
}
