//! Building an engine from a patch and letting it rest: what is shared between
//! engines and left out of a build must not be heard, and a voice with nothing to
//! play costs nothing but the time its free-running LFOs keep.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::AutomationFrame;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|x| x.to_bits()).collect()
}

/// The plain patch with all that a build draws random numbers for: the velocity's
/// table (heard as the voice's level) and the plate of the convolver.
fn random_patch() -> Value {
    let mut patch = basic_patch(3);
    patch["synthState"]["velocity"] = json!({"sensitivity": 1, "randomize": 1.0, "active": true});
    patch["synthState"]["layout"]["canonicalVoice"]["connections"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"fromId": GATE_MIXER, "toId": GLOBAL_VELOCITY, "target": 26,
                   "amount": 1.0, "modulationType": 2, "modulationTransformation": 0}),
            json!({"fromId": GLOBAL_VELOCITY, "toId": MIXER, "target": 17,
                   "amount": 1.0, "modulationType": 0, "modulationTransformation": 0}),
        ]);
    patch["synthState"]["convolvers"] =
        json!({"10003": {"id": "10003", "wetMix": 0.7, "active": true}});
    patch
}

#[test]
fn an_engine_for_a_patch_is_the_one_with_the_unused_effects() {
    let text = random_patch().to_string();
    let sound = |new: fn(f32, usize, usize) -> AudioEngine| {
        let mut engine = with_deterministic(11, || {
            let mut engine = new(RATE, 8, BLOCK);
            engine.init_with_patch(&text).unwrap();
            engine
        });
        play(&mut engine, 220.0, 40, 40)
    };
    let full = sound(AudioEngine::new_with_block_size);
    let bare = sound(AudioEngine::new_for_patch);
    assert!(rms(&full) > 1e-3);
    assert_eq!(bits(&full), bits(&bare));
}

/// The basic patch with an LFO that runs on by itself and moves the pitch.
fn wobbling() -> Value {
    const LFO: &str = "00000000-0000-4000-8000-000000000010";
    let mut patch = basic_patch(2);
    let voice = &mut patch["synthState"]["layout"]["canonicalVoice"];
    voice["nodes"]["lfo"] = json!([{"id": LFO, "type": "lfo", "name": "LFO"}]);
    voice["connections"].as_array_mut().unwrap().push(json!({
        "fromId": LFO, "toId": OSCILLATOR, "target": 12, "amount": 40.0,
        "modulationType": 2, "modulationTransformation": 0,
    }));
    patch["synthState"]["lfos"] = json!({LFO: {
        "id": LFO, "frequency": 0.7, "phaseOffset": 0, "waveform": 0, "useAbsolute": false,
        "useNormalized": false, "triggerMode": 0, "gain": 1, "active": true,
        "loopMode": 0, "loopStart": 0, "loopEnd": 1,
    }});
    // A sine, whose cycles can be counted.
    patch["synthState"]["oscillators"][OSCILLATOR]["waveform"] = json!(0);
    patch
}

#[test]
fn a_free_running_lfo_runs_on_through_the_rest() {
    // Voice 0 rests for a while and is then played along with voice 1, which has
    // been held from the start: time has taken their LFOs to the same place.
    for oversampling in [1, 2, 4] {
        let mut patch = wobbling();
        patch["synthState"]["oversampling"] = json!(oversampling);
        let mut engine = engine_with(&patch);
        engine.enable_voice_taps();
        engine.set_voice_capture(true);
        let mut frame = AutomationFrame::with_dimensions(2, 4, BLOCK);
        let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        let mut crossings = [0usize; 2];
        let mut last = [0.0_f32; 2];
        for block in 0..900 {
            frame.set_voice_values(0, (block >= 500) as u32 as f32, 400.0, 1.0, 1.0);
            frame.set_voice_values(1, 1.0, 400.0, 1.0, 1.0);
            engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
            if !(510..710).contains(&block) {
                continue;
            }
            // Half a second of a slow wobble: count cycles.
            for voice in 0..2 {
                for &x in engine.voice_capture(voice) {
                    crossings[voice] += (last[voice] <= 0.0 && x > 0.0) as usize;
                    last[voice] = x;
                }
            }
        }
        let [a, b] = crossings;
        assert!(b > 150, "{b} cycles");
        assert!(a.abs_diff(b) <= 2, "{oversampling}x: {a} and {b} cycles");
        assert!(
            b.abs_diff(213) > 3,
            "the wobble is far from its middle: {b} cycles"
        );
    }
}

/// The best of a few timings, for a machine that does other things too.
fn best(mut f: impl FnMut()) -> Duration {
    (0..40)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
fn a_resting_voice_costs_next_to_nothing() {
    let mut patch = wobbling();
    patch["synthState"]["effectChain"] = json!([]);
    let mut engine = engine_with(&patch);
    with_deterministic(1, || {
        engine
            .init_with_patch_voices(&patch.to_string(), 32)
            .unwrap()
    });
    let mut frame = AutomationFrame::with_dimensions(32, 4, BLOCK);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut time = |held: usize, engine: &mut AudioEngine| {
        for voice in 0..32 {
            frame.set_voice_values(voice, (voice < held) as u32 as f32, 220.0, 1.0, 0.1);
        }
        for _ in 0..400 {
            engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
        }
        best(|| {
            for _ in 0..20 {
                engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
            }
        })
    };
    let resting = time(0, &mut engine);
    let playing = time(32, &mut engine);
    // 32 voices at rest cost less than one that plays.
    println!("resting {resting:?}, playing {playing:?}");
    assert!(resting * 32 < playing, "{resting:?} and {playing:?}");
}
