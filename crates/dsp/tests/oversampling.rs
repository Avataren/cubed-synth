//! A patch's `oversampling`: the voices rendered at two or four times the rate and
//! brought down once. What must not change with it (pitch, level, timing but for
//! the latency it reports, the taps, silence) and what must (the partials that
//! folded back).
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::traits::PortId;
use cubed_dsp::AutomationFrame;
use serde_json::{json, Value};
use std::f64::consts::PI;

fn with(patch: &Value, factor: Value) -> Value {
    let mut patch = patch.clone();
    patch["synthState"]["oversampling"] = factor;
    patch
}

/// `patch` with no effects at all.
fn dry(mut patch: Value) -> Value {
    patch["synthState"]["effectChain"] = json!([]);
    patch
}

fn build(patch: &Value, rate: f32, voices: usize, block: usize) -> AudioEngine {
    with_deterministic(3, || {
        let mut engine = AudioEngine::new_empty(rate, 1, block);
        engine
            .init_with_patch_voices(&patch.to_string(), voices)
            .unwrap_or_else(|e| panic!("the patch loads: {e}"));
        engine
    })
}

/// Renders `frames` samples; `play` writes each block's lanes, told the block's
/// first sample.
fn render(
    engine: &mut AudioEngine,
    frames: usize,
    mut play: impl FnMut(usize, &mut AutomationFrame),
) -> (Vec<f32>, Vec<f32>) {
    let block = engine.block_size();
    let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, block);
    frame.enable_gain_lanes();
    let (mut l, mut r) = (vec![0.0; block], vec![0.0; block]);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for start in (0..frames).step_by(block) {
        play(start, &mut frame);
        engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
        left.extend_from_slice(&l);
        right.extend_from_slice(&r);
    }
    (left, right)
}

/// A held note.
fn held(engine: &mut AudioEngine, frequency: f32, frames: usize) -> Vec<f32> {
    render(engine, frames, |_, frame| {
        frame.set_voice_values(0, 1.0, frequency, 1.0, 0.5)
    })
    .0
}

/// A sine through an amp envelope with no filter and no effects.
fn sine() -> Value {
    let mut patch = dry(basic_patch(2));
    patch["synthState"]["oscillators"][OSCILLATOR]["waveform"] = json!(0);
    patch["synthState"]["filters"][FILTER]["active"] = json!(false);
    patch
}

/// Two sines, one bending the other's phase hard: an electric piano's recipe.
fn phase_modulated() -> Value {
    let mut doc = PatchDoc::new("FM");
    let first = |doc: &PatchDoc, kind: &str| {
        let node = doc.nodes().into_iter().find(|n| n.type_name == kind);
        node.expect("the init patch has one").id
    };
    let carrier = first(&doc, "oscillator");
    let modulator = doc.add_node("oscillator").unwrap();
    for (id, key, value) in [
        (&carrier, "waveform", json!(0)),
        (&carrier, "phase_mod_amount", json!(6.0)),
        (&modulator, "waveform", json!(0)),
        (&modulator, "detune_oct", json!(1)),
        (&modulator, "gain", json!(1.0)),
    ] {
        doc.set_param(id, key, &value).unwrap();
    }
    doc.connect(
        &modulator,
        PortId::AudioOutput0,
        &carrier,
        PortId::PhaseMod,
        1.0,
        2,
        0,
    )
    .unwrap();
    dry(serde_json::from_str(&doc.to_json()).unwrap())
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.max(1e-12).log10()
}

/// The amplitude of `x` at `frequency`, through a Blackman-Harris window.
fn amplitude(x: &[f32], frequency: f64, rate: f64) -> f64 {
    let n = x.len() as f64;
    let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
    for (i, &x) in x.iter().enumerate() {
        let t = 2.0 * PI * i as f64 / n;
        let window =
            0.35875 - 0.48829 * t.cos() + 0.14128 * (2.0 * t).cos() - 0.01168 * (3.0 * t).cos();
        let angle = 2.0 * PI * frequency * i as f64 / rate;
        re += window * x as f64 * angle.cos();
        im += window * x as f64 * angle.sin();
        sum += window;
    }
    2.0 * re.hypot(im) / sum
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn a_patch_that_does_not_ask_is_what_it_was() {
    let mut patches = vec![("basic".to_string(), basic_patch(2))];
    patches.extend(daw_patches().into_iter().take(2));
    for (name, patch) in patches {
        let plain = held(&mut build(&patch, RATE, 2, BLOCK), 220.0, 6000);
        assert!(plain.iter().any(|x| x.abs() > 1e-3), "{name} sounds");
        for factor in [json!(1), json!(1.0), json!(0), json!(null), json!("2")] {
            let mut engine = build(&with(&patch, factor.clone()), RATE, 2, BLOCK);
            assert_eq!(
                (engine.oversampling(), engine.voice_latency_frames()),
                (1, 0)
            );
            let same = held(&mut engine, 220.0, 6000);
            assert_eq!(bits(&plain), bits(&same), "{name} with {factor}");
        }
    }
}

#[test]
fn the_factor_is_what_the_device_needs() {
    let patch = sine();
    for (rate, asked, factor, latency) in [
        (44_100.0, 2, 2, 23),
        (48_000.0, 2, 2, 23),
        (48_000.0, 3, 2, 23),
        (48_000.0, 4, 4, 26),
        (48_000.0, 64, 4, 26),
        (88_200.0, 2, 1, 0),
        (96_000.0, 2, 1, 0),
        (96_000.0, 4, 2, 23),
        (192_000.0, 4, 1, 0),
    ] {
        let engine = build(&with(&patch, json!(asked)), rate, 1, BLOCK);
        let got = (engine.oversampling(), engine.voice_latency_frames());
        assert_eq!(got, (factor, latency), "{asked} at {rate}");
    }
    let plain = held(&mut build(&patch, 96_000.0, 1, BLOCK), 440.0, 6000);
    let asked = with(&patch, json!(2));
    let same = held(&mut build(&asked, 96_000.0, 1, BLOCK), 440.0, 6000);
    assert_eq!(bits(&plain), bits(&same), "nothing to do at 96 kHz");

    // The next patch is at the device's rate again.
    let mut engine = build(&asked, RATE, 1, BLOCK);
    with_deterministic(3, || {
        engine
            .init_with_patch_voices(&patch.to_string(), 1)
            .unwrap()
    });
    assert_eq!(engine.oversampling(), 1);
    let after = held(&mut engine, 440.0, 6000);
    let plain = held(&mut build(&patch, RATE, 1, BLOCK), 440.0, 6000);
    assert_eq!(bits(&plain), bits(&after));
}

/// A linear phase lowpass at `cutoff` of the rate, for judging what is heard.
fn lowpass(x: &[f32], cutoff: f64, half: usize) -> Vec<f64> {
    let taps: Vec<f64> = (0..=2 * half)
        .map(|i| {
            let k = i as f64 - half as f64;
            let ideal = if k == 0.0 {
                2.0 * cutoff
            } else {
                (2.0 * PI * cutoff * k).sin() / (PI * k)
            };
            let t = PI * i as f64 / half as f64;
            ideal
                * (0.35875 - 0.48829 * t.cos() + 0.14128 * (2.0 * t).cos()
                    - 0.01168 * (3.0 * t).cos())
        })
        .collect();
    (half..x.len() - half)
        .map(|n| {
            (0..=2 * half)
                .map(|i| taps[i] * x[n + half - i] as f64)
                .sum()
        })
        .collect()
}

#[test]
fn the_voices_are_those_of_a_device_at_the_higher_rate() {
    // Chords, bends, gates and gains that move inside the blocks, against an engine
    // at the voices' rate that is played the same lanes held and brought down here.
    let patch = with(&phase_modulated(), json!(1));
    for factor in [2, 4] {
        let block = 64;
        let frames = 9600;
        let lanes = |sample: usize, voice: usize| {
            let t = sample as f32 / RATE;
            let gate = ((sample + 700 * voice) % 4000 < 2900) as u32 as f32;
            let bend = 1.0 + 0.02 * (30.0 * t + voice as f32).sin();
            let gain = 0.3 + 0.2 * (17.0 * t * (voice + 1) as f32).cos();
            (gate, 220.0 * (voice + 1) as f32 * bend, gain)
        };
        let play = |start: usize, held: usize, frame: &mut AutomationFrame| {
            for voice in 0..3 {
                frame.set_voice_values(voice, 0.0, 220.0, 0.7, 1.0);
                let length = frame.gate_buffer_len();
                for i in 0..length {
                    let (gate, frequency, gain) = lanes((start + i) / held, voice);
                    frame.gates_mut()[voice * length + i] = gate;
                    frame.frequencies_mut()[voice * length + i] = frequency;
                    frame.gain_lane_mut(voice)[i] = gain;
                }
            }
        };
        let mut low = build(&with(&patch, json!(factor)), RATE, 3, block);
        let (left, right) = render(&mut low, frames, |start, frame| play(start, 1, frame));
        let mut high = build(&patch, RATE * factor as f32, 3, block);
        let (above, _) = render(&mut high, frames * factor, |start, frame| {
            play(start, factor, frame)
        });
        assert_eq!(bits(&left), bits(&right), "a mono patch");
        // Below 16 kHz the two filters let everything through.
        let heard = lowpass(&left, 16_000.0 / RATE as f64, 64);
        let expected = lowpass(
            &above,
            16_000.0 / (RATE * factor as f32) as f64,
            64 * factor,
        );
        let latency = low.voice_latency_frames();
        let (mut error, mut power) = (0.0, 0.0);
        for n in 0..heard.len() - latency {
            let (is, should) = (heard[n + latency], expected[n * factor]);
            error += (is - should).powi(2);
            power += should.powi(2);
        }
        let error = db((error / power).sqrt());
        assert!(error < -85.0, "{factor}x: {error:.1} dB");
    }
}

#[test]
fn notes_start_and_stop_on_time_at_the_same_level() {
    let patch = sine();
    for (rate, block) in [
        (44_100.0, 128),
        (48_000.0, 128),
        (48_000.0, 32),
        (48_000.0, 1),
    ] {
        // On a block's edge the oscillators of both start together, and the two
        // renders are the same wave.
        for (from, compare) in [(1024, true), (1000, false)] {
            let play = |start: usize, frame: &mut AutomationFrame| {
                // 100 samples to a cycle.
                frame.set_voice_values(0, 0.0, rate / 100.0, 1.0, 0.5);
                for i in 0..block {
                    let on = (from..from + 4096).contains(&(start + i));
                    frame.gates_mut()[i] = on as u32 as f32;
                }
            };
            let plain = render(&mut build(&patch, rate, 1, block), 11_000, play).0;
            for factor in [2, 4] {
                let what = format!("{factor}x, {rate} Hz, blocks of {block}, from {from}");
                let mut engine = build(&with(&patch, json!(factor)), rate, 1, block);
                let latency = engine.voice_latency_frames();
                let got = &render(&mut engine, 11_000, play).0[latency..];
                // The filter rings half its length ahead of what it passes.
                assert!(got[..from - 30].iter().all(|x| *x == 0.0), "{what}: early");
                let start = rms(&got[from..from + 300]) / rms(&got[3000..4000]);
                assert!(start > 0.3, "{what}: late, {start}");
                let level = rms(&got[3000..5000]) / rms(&plain[3000..5000]);
                let level = db(level as f64);
                assert!(level.abs() < 0.02, "{what}: {level:.3} dB");
                // The oscillator's first sample is one step into its cycle and the
                // attack is smoothed over 16 samples, both of the voices' rate: a
                // fraction of a sample's difference (the sine moves 0.025 in one).
                if compare {
                    let difference = max_abs_diff(&plain[..10_000], &got[..10_000]);
                    assert!(difference < 0.025, "{what}: {difference}");
                }
            }
        }
    }
}

#[test]
fn what_folded_back_is_gone() {
    // A modulator an octave up makes partials at the note's odd multiples. The
    // ones above the range come back 159 Hz and more beside any of them.
    let patch = phase_modulated();
    let fundamental = 3010.0;
    let folded = |factor: usize| {
        let mut engine = build(&with(&patch, json!(factor)), RATE, 1, BLOCK);
        let x = held(&mut engine, fundamental as f32, 26_000);
        let x = &x[9600..];
        let power = |f: f64| amplitude(x, f, RATE as f64).powi(2);
        let odd = || (0..).map(|k| (2 * k + 1) as f64 * fundamental);
        let real: f64 = odd().take_while(|f| *f < 16_000.0).map(power).sum();
        let rate = RATE as f64;
        let back: f64 = odd()
            .skip_while(|f| *f < rate / 2.0)
            .take_while(|f| *f < 3.0 * rate)
            .map(|f| (f - (f / rate).round() * rate).abs())
            .filter(|f| *f < 16_000.0)
            .map(power)
            .sum();
        10.0 * (back / real).log10()
    };
    let (one, two, four) = (folded(1), folded(2), folded(4));
    println!("folded: {one:.1} dB, {two:.1} dB at 2x, {four:.1} dB at 4x");
    assert!(one > -45.0, "the test hears it at 1x: {one:.1} dB");
    assert!(two < one - 40.0, "{one:.1} to {two:.1} dB");
    assert!(four < -100.0, "{four:.1} dB");
}

#[test]
fn the_taps_are_in_step_with_the_mix() {
    let patch = with(&dry(basic_patch(3)), json!(2));
    let mut engine = build(&patch, RATE, 3, BLOCK);
    engine.enable_voice_taps();
    engine.set_voice_capture(true);
    let mut frame = AutomationFrame::with_dimensions(3, 4, BLOCK);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let (mut loudest, mut captured) = (0.0_f32, 0.0_f32);
    for block in 0..300 {
        for (voice, until) in [(0, 90), (1, 120)] {
            let gate = (block < until) as u32 as f32;
            frame.set_voice_values(voice, gate, 200.0 + 90.0 * voice as f32, 1.0, 0.5);
        }
        engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
        for i in 0..BLOCK {
            let voices: f32 = (0..3).map(|v| engine.voice_capture(v)[i]).sum();
            let mix = 0.5 * (l[i] + r[i]);
            assert!((voices - mix).abs() < 1e-5, "block {block}: {voices} {mix}");
        }
        let peaks = engine.voice_peaks();
        assert_eq!(peaks[2], 0.0);
        if (60..90).contains(&block) {
            loudest = loudest.max(peaks[0]);
            let capture = engine.voice_capture(0);
            captured = capture.iter().fold(captured, |m, x| m.max(x.abs()));
        }
    }
    assert!(captured > 0.05);
    let ratio = loudest / captured;
    assert!((0.9..1.2).contains(&ratio), "{loudest} and {captured}");
    let silent = |x: &[f32]| x.iter().all(|x| *x == 0.0);
    assert!(silent(&l) && silent(&r), "rung out to nothing at all");
    assert!((0..3).all(|v| silent(engine.voice_capture(v))));
    assert!(silent(engine.voice_peaks()));
}

#[test]
fn noise_is_as_loud_and_as_bright() {
    // White, pink and brown, open and closed down, against the device's rate.
    let mut doc = PatchDoc::new("Noise");
    let node = |doc: &PatchDoc, kind: &str| {
        let node = doc.nodes().into_iter().find(|n| n.type_name == kind);
        node.expect("the init patch has one").id
    };
    let (osc, mixer) = (node(&doc, "oscillator"), node(&doc, "mixer"));
    doc.remove_node(&osc).unwrap();
    let noise = doc.add_node("noise").unwrap();
    doc.connect(
        &noise,
        PortId::AudioOutput0,
        &mixer,
        PortId::AudioInput0,
        1.0,
        2,
        0,
    )
    .unwrap();
    let base = dry(serde_json::from_str(&doc.to_json()).unwrap());
    // Octaves from the top, which is 6 to 12 kHz. The node's filters repeat along
    // the spectrum (it renders four samples at a time), at the voices' rate, so
    // only open white noise is the same all the way up.
    for (kind, cutoff, from) in [(0, 1.0, 0), (0, 0.15, 3), (1, 1.0, 3), (2, 1.0, 3)] {
        let mut patch = base.clone();
        patch["synthState"]["noise"] =
            json!({"noiseType": kind, "cutoff": cutoff, "gain": 0.5, "is_enabled": true});
        // The power in octaves, by a filter bank of one-pole differences.
        let octaves = |factor: usize| {
            let mut engine = build(&with(&patch, json!(factor)), RATE, 1, BLOCK);
            let x = held(&mut engine, 220.0, 100_000);
            let mut x: Vec<f64> = lowpass(&x[4000..], 0.25, 24);
            let mut octaves = Vec::new();
            for _ in 0..6 {
                let low: Vec<f64> = x.windows(2).map(|w| 0.5 * (w[0] + w[1])).collect();
                let high: f64 = x.windows(2).map(|w| (0.5 * (w[0] - w[1])).powi(2)).sum();
                octaves.push(10.0 * (high / x.len() as f64).log10());
                x = low.into_iter().step_by(2).collect();
            }
            octaves
        };
        let (one, two) = (octaves(1), octaves(2));
        for (octave, (one, two)) in one.iter().zip(&two).enumerate().skip(from) {
            assert!(
                (one - two).abs() < 1.0,
                "noise {kind} at {cutoff}, octave {octave}: {one:.2} and {two:.2} dB"
            );
        }
    }
}

#[test]
fn a_document_sets_it_and_takes_it_back() {
    let mut doc = PatchDoc::new("Bells");
    assert_eq!(doc.oversampling(), 1, "a new patch costs what it did");
    assert!(doc.value()["synthState"].get("oversampling").is_none());
    for (asked, stored) in [(2.0, 2), (4.0, 4), (3.0, 2), (0.0, 1), (100.0, 4), (1.0, 1)] {
        let set = doc.set_oversampling(asked).unwrap();
        assert_eq!(set.value, json!(stored), "{asked}");
        assert!(set.edit.is_none(), "the synth is built anew");
        assert_eq!(doc.oversampling(), stored);
    }
    assert!(doc.set_oversampling(f64::NAN).is_err());

    doc.apply(&json!({"op": "set_history", "steps": 10}))
        .unwrap();
    let result = doc.apply(&json!({"op": "set_oversampling", "value": 2}));
    assert_eq!(result.unwrap()["value"], json!(2));
    assert!(doc.apply(&json!({"op": "set_oversampling"})).is_err());
    let again = PatchDoc::from_json(&doc.to_json()).unwrap();
    assert_eq!(again.oversampling(), 2);
    let patch: Value = serde_json::from_str(&doc.to_json()).unwrap();
    assert_eq!(build(&patch, RATE, 1, BLOCK).oversampling(), 2);
    doc.apply(&json!({"op": "undo"})).unwrap();
    assert_eq!(doc.oversampling(), 1);
}
