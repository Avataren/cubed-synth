//! `seed::with_deterministic`: an engine built inside it is the same engine
//! every time, down to the random impulse responses of its convolver and the
//! random table of its velocity node, with no help from the OS.
//!
//! The scope is per thread (thread-local), so these tests run side by side. Only
//! one sets the global seed, to show that a seeded build ignores it; native
//! builds never read it otherwise.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::impulse_generator::{fill_seed, ImpulseResponseGenerator};
use cubed_dsp::seed::{set_seed, with_deterministic};
use cubed_dsp::{AutomationFrame, NodeId};
use serde_json::{json, Value};

/// The plain patch with what the seed reaches: a velocity that is mostly random
/// (and drives the voice's level, so the random table is heard), and the
/// convolver switched on at full wet (its impulse response is generated when the
/// engine is built).
fn random_patch() -> Value {
    let mut patch = basic_patch(2);
    patch["synthState"]["velocity"] = json!({"sensitivity": 1, "randomize": 1.0, "active": true});
    patch["synthState"]["layout"]["canonicalVoice"]["connections"]
        .as_array_mut()
        .unwrap()
        .extend([
            // The gate reaches the velocity node (its random value changes on a
            // gate's rising edge) and the velocity scales the voice's level.
            json!({"fromId": GATE_MIXER, "toId": GLOBAL_VELOCITY, "target": 26,
                   "amount": 1.0, "modulationType": 2, "modulationTransformation": 0}),
            json!({"fromId": GLOBAL_VELOCITY, "toId": MIXER, "target": 17,
                   "amount": 1.0, "modulationType": 0, "modulationTransformation": 0}),
        ]);
    patch["synthState"]["convolvers"] =
        json!({"10003": {"id": "10003", "wetMix": 1.0, "active": true}});
    patch
}

/// The engine as the bank builds it, with a hall impulse response from the
/// generator on top of the plate the patch's convolver starts with.
fn build_engine(patch: &Value) -> AudioEngine {
    let mut engine = AudioEngine::new_with_block_size(RATE, 1, BLOCK);
    engine
        .init_with_patch_voices(&patch.to_string(), 3)
        .expect("the patch loads");
    let hall = engine.generate_hall_impulse(1.5, 0.8);
    engine
        .update_effect_impulse(3, hall)
        .expect("a convolver at effect 3");
    engine
}

/// Three notes on three voices, gated again so the velocity table is read more
/// than once, with the tail ringing out: the left channel.
fn sound(engine: &mut AudioEngine) -> Vec<f32> {
    let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut out = Vec::new();
    for block in 0..160 {
        for v in 0..3 {
            let gate = if (block / 12 + v) % 2 == 0 && block < 120 {
                1.0
            } else {
                0.0
            };
            frame.set_voice_values(v, gate, 200.0 + 60.0 * v as f32, 1.0, 1.0);
        }
        engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
        out.extend_from_slice(&l);
    }
    out
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|s| s.to_bits()).collect()
}

fn seeded(seed: u64, patch: &Value) -> Vec<f32> {
    with_deterministic(seed, || sound(&mut build_engine(patch)))
}

#[test]
fn two_builds_inside_the_same_seed_are_one_sound() {
    let patch = random_patch();
    let first = seeded(0x5EED, &patch);
    let second = seeded(0x5EED, &patch);
    assert!(
        rms(&first) > 0.001,
        "the patch makes a sound: {}",
        rms(&first)
    );
    assert!(first.iter().all(|s| s.is_finite()));
    assert_eq!(bits(&first), bits(&second));
}

#[test]
fn another_seed_is_another_sound() {
    let patch = random_patch();
    let a = seeded(1, &patch);
    let b = seeded(2, &patch);
    assert!(
        max_abs_diff(&a, &b) > 1e-4,
        "the seed reaches the sound: {}",
        max_abs_diff(&a, &b)
    );
}

#[test]
fn each_seeded_source_is_heard_on_its_own() {
    // Without the convolver the velocity table alone must tell seeds apart ...
    let mut patch = random_patch();
    patch["synthState"]["convolvers"] =
        json!({"10003": {"id": "10003", "wetMix": 0.0, "active": false}});
    let velocity_only = |seed| {
        with_deterministic(seed, || {
            let mut engine = AudioEngine::new_with_block_size(RATE, 1, BLOCK);
            engine
                .init_with_patch_voices(&patch.to_string(), 3)
                .unwrap();
            sound(&mut engine)
        })
    };
    let (a, b) = (velocity_only(11), velocity_only(12));
    assert!(rms(&a) > 0.001);
    assert!(max_abs_diff(&a, &b) > 1e-4, "the velocity table");
    assert_eq!(bits(&a), bits(&velocity_only(11)));

    // ... and with velocity out of the sound, the impulse response alone.
    let mut patch = random_patch();
    patch["synthState"]["velocity"] = json!({"sensitivity": 1, "randomize": 0.0, "active": true});
    let reverb_only = |seed| seeded(seed, &patch);
    let (a, b) = (reverb_only(11), reverb_only(12));
    assert!(max_abs_diff(&a, &b) > 1e-4, "the impulse response");
    assert_eq!(bits(&a), bits(&reverb_only(11)));
}

#[test]
fn outside_the_scope_a_build_is_still_a_random_one() {
    let patch = random_patch();
    let render = || sound(&mut build_engine(&patch));
    let (a, b) = (render(), render());
    assert!(
        max_abs_diff(&a, &b) > 1e-4,
        "unseeded builds read the OS: {}",
        max_abs_diff(&a, &b)
    );

    // And the scope ends with its closure: a build after it is random again.
    let inside = with_deterministic(3, render);
    let after = render();
    assert!(max_abs_diff(&inside, &after) > 1e-4);
    let mut bytes = [0u8; 16];
    let mut again = [0u8; 16];
    fill_seed(&mut bytes).unwrap();
    fill_seed(&mut again).unwrap();
    assert_ne!(bytes, again);
}

#[test]
fn the_global_seed_does_not_reach_a_seeded_build() {
    // `set_seed` is the host's stream for builds that have no OS to ask; a
    // build inside the scope has its own and never touches it.
    let patch = random_patch();
    set_seed(1);
    let a = seeded(77, &patch);
    set_seed(2);
    let b = seeded(77, &patch);
    assert_eq!(bits(&a), bits(&b));
}

#[test]
fn nesting_restores_the_outer_stream() {
    let patch = random_patch();
    // Alone: the first and the second engine built in a scope of seed 5, and the
    // first of seed 6.
    let (first, second) = with_deterministic(5, || {
        (
            sound(&mut build_engine(&patch)),
            sound(&mut build_engine(&patch)),
        )
    });
    let inner_alone = seeded(6, &patch);
    assert!(max_abs_diff(&first, &second) > 1e-4, "the stream moves on");

    let (outer_first, inner, outer_second) = with_deterministic(5, || {
        let a = sound(&mut build_engine(&patch));
        let inner = with_deterministic(6, || sound(&mut build_engine(&patch)));
        let b = sound(&mut build_engine(&patch));
        (a, inner, b)
    });
    assert_eq!(bits(&outer_first), bits(&first));
    assert_eq!(
        bits(&inner),
        bits(&inner_alone),
        "the inner scope is its own"
    );
    assert_eq!(
        bits(&outer_second),
        bits(&second),
        "the outer stream is where the inner call found it"
    );
}

#[test]
fn the_generators_draw_from_the_scope() {
    let generator = ImpulseResponseGenerator::new(RATE);
    let plate = |seed| with_deterministic(seed, || generator.plate(0.5, 0.6));
    let hall = |seed| with_deterministic(seed, || generator.hall(0.5, 0.8));
    assert_eq!(bits(&plate(9)), bits(&plate(9)));
    assert_eq!(bits(&hall(9)), bits(&hall(9)));
    assert_ne!(bits(&plate(9)), bits(&plate(10)));
    assert_ne!(bits(&hall(9)), bits(&hall(10)));
    // Two draws in one scope are two different responses.
    let (one, two) =
        with_deterministic(9, || (generator.plate(0.5, 0.6), generator.plate(0.5, 0.6)));
    assert_ne!(bits(&one), bits(&two));
    assert_eq!(bits(&one), bits(&plate(9)));
}

#[test]
fn node_ids_are_never_seeded() {
    // Two scopes of the same seed make nodes with different ids (and a scope
    // never makes two the same): ids stay unique whatever the seed.
    let ids = |seed| {
        with_deterministic(seed, || {
            (0..4)
                .map(|_| NodeId::new().to_string())
                .collect::<Vec<_>>()
        })
    };
    let (a, b) = (ids(4), ids(4));
    for id in &a {
        assert!(!b.contains(id), "{id} came out of two scopes");
    }
    let mut unique = a.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), a.len());
}
