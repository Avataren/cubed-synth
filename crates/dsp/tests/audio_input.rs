//! What a host hands an engine from outside (`AudioEngine::set_input`) comes out of the patch's
//! `audio_input` nodes: at once and to the bit, silence where nothing is handed on, from the side
//! that is asked for, and the same sound whatever rate the voices run at.
#![cfg(feature = "native-host")]

mod common;
use common::{max_abs_diff, rms, BLOCK, RATE};
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::catalog::param_index;
use cubed_dsp::live::{node_key, ParamEdit};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::traits::PortId;
use cubed_dsp::AutomationFrame;
use serde_json::json;

/// What a mixer in the middle leaves of a side.
const CENTRE: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The input into both sides of the voice's mixer and nothing else. Its id, too.
fn patch(settings: &[(&str, serde_json::Value)], oversampling: usize) -> (PatchDoc, String) {
    let mut doc = PatchDoc::new("Clean");
    let first = |doc: &PatchDoc, kind: &str| {
        let node = doc.nodes().into_iter().find(|n| n.type_name == kind);
        node.expect("the init patch has one").id
    };
    for effect in doc.effects() {
        doc.remove_node(&effect.id).unwrap();
    }
    for kind in ["oscillator", "envelope"] {
        let id = first(&doc, kind);
        doc.remove_node(&id).unwrap();
    }
    let mixer = first(&doc, "mixer");
    let input = doc.add_node("audio_input").unwrap();
    for c in doc.connections() {
        if c.to_id == mixer {
            let from = c.from_port.expect("a port");
            doc.disconnect(&c.from_id, from, &c.to_id, c.to_port)
                .unwrap();
        }
    }
    let sides = [
        (PortId::AudioOutput0, PortId::AudioInput0),
        (PortId::AudioOutput1, PortId::AudioInput1),
    ];
    for (from, to) in sides {
        doc.connect(&input, from, &mixer, to, 1.0, 2, 0).unwrap();
    }
    for (key, value) in settings {
        doc.set_param(&input, key, value).unwrap();
    }
    doc.set_oversampling(oversampling as f64).unwrap();
    assert_eq!(doc.validate(), Vec::<String>::new());
    (doc, input)
}

fn engine(doc: &PatchDoc) -> AudioEngine {
    let mut engine = AudioEngine::new_empty(RATE, 1, BLOCK);
    let voices = engine.init_with_patch(&doc.to_json()).unwrap();
    assert_eq!(voices, 1, "a patch that listens has one voice");
    engine
}

/// A sound for each side.
fn sound(frames: usize) -> [Vec<f32>; 2] {
    let wave = |hz: f32, level: f32| {
        let turn = std::f32::consts::TAU * hz / RATE;
        (0..frames)
            .map(|i| level * (i as f32 * turn).sin())
            .collect()
    };
    [wave(330.0, 0.5), wave(501.0, 0.3)]
}

/// A held note with `input` handed on, in the blocks that `told` names.
fn play(
    engine: &mut AudioEngine,
    input: &[Vec<f32>; 2],
    told: impl Fn(usize) -> bool,
) -> [Vec<f32>; 2] {
    let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
    let mut out = [Vec::new(), Vec::new()];
    for block in 0..input[0].len() / BLOCK {
        let at = block * BLOCK..(block + 1) * BLOCK;
        if told(block) {
            engine.set_input(&input[0][at.clone()], &input[1][at]);
        }
        let (mut l, mut r) = ([9.0; BLOCK], [9.0; BLOCK]);
        frame.set_voice_values(0, 1.0, 440.0, 1.0, 1.0);
        engine.process_with_frame_instrument(&frame, &mut l, &mut r);
        out[0].extend(l);
        out[1].extend(r);
    }
    out
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn what_is_handed_on_comes_out_in_the_same_frame_to_the_bit() {
    let input = sound(20 * BLOCK);
    let (doc, _) = patch(&[], 1);
    let mut engine = engine(&doc);
    assert!(engine.has_audio_input());
    let out = play(&mut engine, &input, |_| true);
    for (out, input) in out.iter().zip(&input) {
        let input: Vec<f32> = input.iter().map(|x| x * CENTRE).collect();
        assert_eq!(bits(out), bits(&input));
    }
}

#[test]
fn a_block_that_is_not_handed_on_is_silent_and_so_is_a_patch_that_does_not_listen() {
    let input = sound(20 * BLOCK);
    let (doc, _) = patch(&[], 1);
    let out = play(&mut engine(&doc), &input, |block| block != 7);
    for side in &out {
        for (block, out) in side.chunks(BLOCK).enumerate() {
            assert_eq!(rms(out) == 0.0, block == 7, "block {block}");
        }
    }
    let mut deaf = AudioEngine::new_empty(RATE, 1, BLOCK);
    deaf.init_with_patch(&common::basic_patch(3).to_string())
        .unwrap();
    assert!(!deaf.has_audio_input());
    let told = play(&mut deaf, &input, |_| true);
    let mut deaf = AudioEngine::new_empty(RATE, 1, BLOCK);
    deaf.init_with_patch(&common::basic_patch(3).to_string())
        .unwrap();
    assert_eq!(told, play(&mut deaf, &input, |_| false));
}

#[test]
fn the_channel_and_the_gain_do_what_they_say() {
    let input = sound(20 * BLOCK);
    let [left, right] = &input;
    let both: Vec<f32> = left.iter().zip(right).map(|(l, r)| 0.5 * (l + r)).collect();
    let options = [[left, right], [left, left], [right, right], [&both, &both]];
    for (channel, expected) in options.iter().enumerate() {
        let settings = [("channel", json!(channel)), ("gain", json!(2.0))];
        let (doc, _) = patch(&settings, 1);
        let out = play(&mut engine(&doc), &input, |_| true);
        for (out, expected) in out.iter().zip(expected) {
            let expected: Vec<f32> = expected.iter().map(|x| x * 2.0 * CENTRE).collect();
            assert!(max_abs_diff(out, &expected) < 1e-6, "channel {channel}");
        }
    }
}

#[test]
fn another_channel_while_it_sounds_does_not_click() {
    // Two levels that stand still: every step in the output is the change's.
    let input = [vec![0.8; 40 * BLOCK], vec![-0.4; 40 * BLOCK]];
    let (doc, id) = patch(&[], 1);
    let mut engine = engine(&doc);
    let _ = play(&mut engine, &input, |_| true);
    let channel = param_index("audio_input", "channel").expect("a parameter") as u16;
    let edit = ParamEdit::new(node_key(&id).expect("an id"), channel, 2.0);
    engine.edit_param(edit).unwrap();
    let out = play(&mut engine, &input, |_| true);
    let steps = out[0].windows(2).map(|w| (w[1] - w[0]).abs());
    let most = steps.fold((out[0][0] - 0.8 * CENTRE).abs(), f32::max);
    assert!(most < 0.01, "a step of {most}");
    assert_eq!(out[0][39 * BLOCK], -0.4 * CENTRE);
}

#[test]
fn oversampled_voices_hear_the_same_sound() {
    let input = sound(60 * BLOCK);
    for factor in [2, 4] {
        let (doc, _) = patch(&[], factor);
        let mut engine = engine(&doc);
        assert_eq!(engine.oversampling(), factor);
        let out = play(&mut engine, &input, |_| true);
        for (out, input) in out.iter().zip(&input) {
            // As loud, and as late as the way down says and the way up adds: the delay that
            // fits best is found first, to a tenth of a frame.
            let at = |t: f32| {
                let i = t.floor() as usize;
                let part = t - i as f32;
                CENTRE * (input[i] * (1.0 - part) + input[i + 1] * part)
            };
            let span = 10 * BLOCK..50 * BLOCK;
            let off = |delay: f32| {
                let far = |i: usize| (out[i] - at(i as f32 - delay)).powi(2);
                (span.clone().map(far).sum::<f32>() / span.len() as f32).sqrt()
            };
            let delays = (0..400).map(|d| d as f32 * 0.1);
            let (delay, off) =
                delays
                    .map(|d| (d, off(d)))
                    .fold((0.0, 9.0), |best, x| if x.1 < best.1 { x } else { best });
            let latency = engine.voice_latency_frames() as f32;
            assert!(
                (latency..latency + 6.0).contains(&delay),
                "{factor}x: {delay}"
            );
            assert!(off < 1e-3, "{factor}x: {off} off");
        }
        // The last of it runs out, and then it is still.
        let out = play(&mut engine, &input, |block| block < 20);
        assert_eq!(rms(&out[0][23 * BLOCK..]), 0.0);
    }
}
