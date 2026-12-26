//! What a voice does with its nodes' sound: how long it runs after the key is up,
//! and its two sides.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::catalog::ModulationType::{Additive, Vca};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::{AutomationFrame, PortId};
use serde_json::json;

/// Plays 220 Hz for `held` blocks of `blocks`; left and right.
fn play(doc: &PatchDoc, held: usize, blocks: usize) -> (Vec<f32>, Vec<f32>) {
    let mut engine: AudioEngine = engine_with(doc.value());
    let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for block in 0..blocks {
        let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        frame.set_voice_values(0, if block < held { 1.0 } else { 0.0 }, 220.0, 1.0, 1.0);
        engine.fill_macro_values(&mut frame);
        engine.process_with_frame_instrument(&frame, &mut l, &mut r);
        left.extend(l);
        right.extend(r);
    }
    (left, right)
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

fn node(doc: &PatchDoc, type_name: &str) -> String {
    let nodes = doc.nodes();
    let found = nodes.iter().find(|n| n.type_name == type_name);
    found.expect("a node of the init patch").id.clone()
}

fn wire(doc: &mut PatchDoc, from: (&str, PortId), to: (&str, PortId), amount: f32) {
    let kind = if to.1 == PortId::GainMod {
        Vca
    } else {
        Additive
    };
    doc.connect(from.0, from.1, to.0, to.1, amount, kind.value(), 0)
        .unwrap();
}

/// A short burst into a comb filter: the string rings after the envelope that
/// plucked it is over.
fn plucked() -> PatchDoc {
    let mut doc = PatchDoc::new("pluck");
    let (osc, env, mixer) = (
        node(&doc, "oscillator"),
        node(&doc, "envelope"),
        node(&doc, "mixer"),
    );
    let comb = doc.add_node("filter").unwrap();
    doc.set_param(&osc, "waveform", &json!(2)).unwrap();
    for (key, value) in [
        ("attack", 0.0),
        ("decay", 0.02),
        ("sustain", 0.0),
        ("release", 0.02),
    ] {
        doc.set_param(&env, key, &json!(value)).unwrap();
    }
    let types = cubed_dsp::catalog::node_spec("filter").unwrap();
    let kinds = types.params[types.param_index("filter_type").unwrap()].options;
    let comb_type = kinds
        .iter()
        .position(|k| *k == "Comb")
        .expect("a comb filter");
    doc.set_param(&comb, "filter_type", &json!(comb_type))
        .unwrap();
    doc.set_param(&comb, "resonance", &json!(0.995)).unwrap();
    doc.disconnect(&osc, PortId::AudioOutput0, &mixer, PortId::AudioInput0)
        .unwrap();
    doc.disconnect(&env, PortId::AudioOutput0, &mixer, PortId::GainMod)
        .unwrap();
    wire(
        &mut doc,
        (&osc, PortId::AudioOutput0),
        (&comb, PortId::AudioInput0),
        1.0,
    );
    wire(
        &mut doc,
        (&env, PortId::AudioOutput0),
        (&osc, PortId::GainMod),
        1.0,
    );
    wire(
        &mut doc,
        (&comb, PortId::AudioOutput0),
        (&mixer, PortId::AudioInput0),
        1.0,
    );
    doc
}

/// Blocks after the key is up until no voice sounds, up to `most`, and the peak of
/// the last block with sound.
fn blocks_to_the_end(doc: &PatchDoc, held: usize, most: usize) -> (usize, f32) {
    let mut engine: AudioEngine = engine_with(doc.value());
    // The limiter's look-ahead would hide where the voice itself ends.
    engine.set_effects_bypassed(true);
    let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    for block in 0..held + most {
        frame.set_voice_values(0, if block < held { 1.0 } else { 0.0 }, 220.0, 1.0, 1.0);
        engine.fill_macro_values(&mut frame);
        engine.process_with_frame_instrument(&frame, &mut l, &mut r);
        if block >= held && !engine.is_sounding() {
            return (block - held, l[BLOCK - 1].abs());
        }
    }
    (most, l[BLOCK - 1].abs())
}

#[test]
fn a_voice_without_an_envelope_ends_with_its_key() {
    let mut doc = PatchDoc::new("bare");
    let (env, mixer) = (node(&doc, "envelope"), node(&doc, "mixer"));
    doc.disconnect(&env, PortId::AudioOutput0, &mixer, PortId::GainMod)
        .unwrap();
    doc.set_param(&env, "release", &json!(0.01)).unwrap();
    let (blocks, _) = blocks_to_the_end(&doc, 20, 1000);
    assert!(blocks < 20, "still sounding after {blocks} blocks");
    for kind in ["va_oscillator", "spectral_pad"] {
        let mut doc = doc.clone();
        doc.remove_node(&node(&doc, "oscillator")).unwrap();
        let source = doc.add_node(kind).unwrap();
        for (from, to) in [
            (PortId::AudioOutput0, PortId::AudioInput0),
            (PortId::AudioOutput1, PortId::AudioInput1),
        ] {
            wire(&mut doc, (&source, from), (&mixer, to), 1.0);
        }
        let (left, _) = play(&doc, 20, 20);
        assert!(rms(&left) > 1e-3, "{kind} is silent");
        let (blocks, _) = blocks_to_the_end(&doc, 20, 1000);
        assert!(blocks < 20, "{kind}: still sounding after {blocks} blocks");
    }
}

#[test]
fn a_filter_that_oscillates_by_itself_does_not_keep_its_voice_for_ever() {
    let mut doc = plucked();
    let filter = node(&doc, "filter");
    for (key, value) in [("filter_type", 6.0), ("resonance", 1.0), ("cutoff", 400.0)] {
        doc.set_param(&filter, key, &json!(value)).unwrap();
    }
    let (left, _) = play(&doc, 20, 800);
    assert!(rms(&left[700 * BLOCK..]) > 1e-3, "it oscillates");
    // Two stretches of four seconds, then a faded block.
    let (blocks, last) = blocks_to_the_end(&doc, 20, 4000);
    assert!(blocks < 3500, "still sounding after {blocks} blocks");
    assert!(last < 1e-3, "faded out: {last} after {blocks}");
}

#[test]
fn a_string_rings_on_after_the_envelopes_end() {
    let (left, _) = play(&plucked(), 20, 400);
    let at = |block: usize| rms(&left[block * BLOCK..(block + 8) * BLOCK]);
    assert!(at(22) > 1e-3, "it sounds: {}", at(22));
    // The release is over after 28 blocks; the comb takes far longer.
    assert!(at(60) > 0.2 * at(22), "cut: {} to {}", at(22), at(60));
}

#[test]
fn a_string_on_the_right_side_only_rings_on_too() {
    let mut doc = plucked();
    let (osc, mixer) = (node(&doc, "oscillator"), node(&doc, "mixer"));
    // The oscillator's sound is only a constant source here: pan hard right.
    let lfo = doc.add_node("lfo").unwrap();
    doc.set_param(&lfo, "gain", &json!(0.0)).unwrap();
    wire(
        &mut doc,
        (&lfo, PortId::AudioOutput0),
        (&mixer, PortId::ParamMod1),
        1.0,
    );
    let centre = play(&doc, 20, 30);
    assert!(
        (rms(&centre.0) - rms(&centre.1)).abs() < 1e-6,
        "0 is no offset"
    );
    let env = doc.add_node("envelope").unwrap();
    for (key, value) in [("attack", 0.0), ("sustain", 1.0), ("release", 2.0)] {
        doc.set_param(&env, key, &json!(value)).unwrap();
    }
    wire(
        &mut doc,
        (&env, PortId::AudioOutput0),
        (&mixer, PortId::ParamMod1),
        40.0,
    );
    let (left, right) = play(&doc, 20, 120);
    assert!(
        rms(&left[BLOCK * 4..]) < 1e-3 * rms(&right[BLOCK * 4..]),
        "hard right"
    );
    assert!(rms(&right[90 * BLOCK..]) > 1e-3, "and it rings: {osc}");
}

#[test]
fn an_oscillators_two_sides_reach_the_output() {
    let mut doc = PatchDoc::new("wide");
    let (osc, mixer) = (node(&doc, "oscillator"), node(&doc, "mixer"));
    for (key, value) in [("waveform", 2.0), ("unison_voices", 5.0), ("spread", 20.0)] {
        doc.set_param(&osc, key, &json!(value)).unwrap();
    }
    let (l, r) = play(&doc, 100, 100);
    assert_eq!(l, r, "one input is a mono voice");
    wire(
        &mut doc,
        (&osc, PortId::AudioOutput1),
        (&mixer, PortId::AudioInput1),
        1.0,
    );
    let (l, r) = play(&doc, 100, 100);
    let side: Vec<f32> = l.iter().zip(&r).map(|(l, r)| l - r).collect();
    assert!(rms(&side) > 0.2 * rms(&l), "{} of {}", rms(&side), rms(&l));
    assert!((rms(&l) / rms(&r) - 1.0).abs() < 0.3);
}

/// A host that says which key was struck: a level that is scaled by the keyboard goes by it,
/// whatever the pitch does. One that does not say it has it by the pitch.
#[test]
fn a_node_hears_which_key_was_struck() {
    let mut doc = PatchDoc::new("keys");
    let (osc, mixer) = (node(&doc, "oscillator"), node(&doc, "mixer"));
    doc.remove_node(&osc).unwrap();
    let fm = doc.add_node("fm4").unwrap();
    doc.set_param(&fm, "op1_key_level", &json!(99)).unwrap();
    wire(
        &mut doc,
        (&fm, PortId::AudioOutput0),
        (&mixer, PortId::AudioInput0),
        1.0,
    );
    let play = |key: Option<f32>, hz: f32| {
        let mut engine: AudioEngine = engine_with(doc.value());
        let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
        frame.set_voice_values(0, 1.0, hz, 1.0, 1.0);
        if let Some(key) = key {
            frame.strike(0, key);
        }
        engine.fill_macro_values(&mut frame);
        let mut all = Vec::new();
        for _ in 0..100 {
            let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
            engine.process_with_frame_instrument(&frame, &mut l, &mut r);
            all.extend(l);
        }
        rms(&all[50 * BLOCK..])
    };
    let (low, high) = (play(Some(48.0), 880.0), play(Some(93.0), 880.0));
    assert!(low > 3.0 * high, "{low} {high}");
    let unsaid = play(None, 880.0);
    assert!((unsaid / play(Some(81.0), 880.0) - 1.0).abs() < 1e-3);
}
