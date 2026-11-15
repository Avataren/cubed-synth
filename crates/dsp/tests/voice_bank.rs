//! What a host that plays one engine as a bank of tracker voices needs of it: a
//! voice count of its own (`init_with_patch_voices`), a per-voice view of the
//! mix (`enable_voice_taps`: peaks and a capture), and a gain per voice and per
//! sample (`AutomationFrame::enable_gain_lanes`). All of it is additive: the DAW's
//! way of playing an engine does not move by a bit (`graph_golden.rs` and
//! `native_patch.rs` pin that), and this file proves the new paths leave the
//! sound alone too.
//!
//! Engines are built inside `seed::with_deterministic`, which is per thread, so
//! these tests do not race on the global seed.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::live::ParamEdit;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::traits::PortId;
use cubed_dsp::AutomationFrame;
use serde_json::{json, Value};

const SEED: u64 = 0x5EED_0001;

/// The bank's way to build an engine: one voice to start, then the patch with
/// `voices` voices (or its own count).
fn build(patch: &Value, voices: Option<usize>) -> AudioEngine {
    with_deterministic(SEED, || {
        let mut engine = AudioEngine::new_with_block_size(RATE, 1, BLOCK);
        let text = patch.to_string();
        match voices {
            Some(n) => engine.init_with_patch_voices(&text, n),
            None => engine.init_with_patch(&text),
        }
        .unwrap_or_else(|e| panic!("the patch loads: {e}"));
        engine
    })
}

/// A voice's notes for a block: each voice plays a different pitch at a different
/// level and is gated on and off at its own times.
fn drive(frame: &mut AutomationFrame, block: usize, voices: usize) {
    for v in 0..voices {
        let gate = if ((block + 7 * v) / 20) % 3 != 2 {
            1.0
        } else {
            0.0
        };
        frame.set_voice_values(v, gate, 110.0 * (v + 1) as f32, 1.0, 0.1 + 0.11 * v as f32);
    }
}

type Stereo = (Vec<f32>, Vec<f32>);

/// Renders `blocks` blocks of what `per_block` writes into the frame.
fn render(
    engine: &mut AudioEngine,
    frame: &mut AutomationFrame,
    blocks: usize,
    mut per_block: impl FnMut(usize, &mut AutomationFrame),
) -> Stereo {
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let (mut all_l, mut all_r) = (Vec::new(), Vec::new());
    for block in 0..blocks {
        per_block(block, frame);
        engine.process_with_frame(frame, 1.0, &mut l, &mut r);
        all_l.extend_from_slice(&l);
        all_r.extend_from_slice(&r);
    }
    (all_l, all_r)
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|s| s.to_bits()).collect()
}

fn assert_same_bits(a: &Stereo, b: &Stereo, what: &str) {
    assert_eq!(a.0.len(), b.0.len());
    assert!(
        a.0.iter().any(|s| s.abs() > 1e-4),
        "{what}: the render is not silence"
    );
    assert_eq!(bits(&a.0), bits(&b.0), "{what}: left");
    assert_eq!(bits(&a.1), bits(&b.1), "{what}: right");
}

/// The patches the identity tests run: the plain one and three of the DAW's.
fn patches() -> Vec<(String, Value)> {
    let mut all = vec![("basic".to_string(), basic_patch(8))];
    all.extend(daw_patches().into_iter().take(3));
    all
}

#[test]
fn voice_taps_leave_the_sound_bit_for_bit_alone() {
    for (name, patch) in patches() {
        let mut plain = build(&patch, None);
        let mut tapped = build(&patch, None);
        let mut capturing = build(&patch, None);
        tapped.enable_voice_taps();
        capturing.enable_voice_taps();
        capturing.set_voice_capture(true);
        let voices = plain.num_voices();
        let new_frame = || AutomationFrame::with_dimensions(voices, 4, BLOCK);

        let a = render(&mut plain, &mut new_frame(), 120, |b, f| {
            drive(f, b, voices)
        });
        let b = render(&mut tapped, &mut new_frame(), 120, |b, f| {
            drive(f, b, voices)
        });
        let c = render(&mut capturing, &mut new_frame(), 120, |b, f| {
            drive(f, b, voices)
        });
        assert_same_bits(&a, &b, &format!("{name}: peaks only"));
        assert_same_bits(&a, &c, &format!("{name}: peaks and capture"));
        assert!(
            tapped.voice_peaks().iter().any(|&p| p > 0.0),
            "{name}: the taps measured something"
        );
    }
}

#[test]
fn voice_taps_leave_a_gain_lane_mix_alone_too() {
    let patch = basic_patch(8);
    let mut plain = build(&patch, None);
    let mut tapped = build(&patch, None);
    tapped.enable_voice_taps();
    tapped.set_voice_capture(true);
    let voices = plain.num_voices();
    let lanes = |b: usize, f: &mut AutomationFrame| {
        drive(f, b, voices);
        for v in 0..voices {
            for (s, g) in f.gain_lane_mut(v).iter_mut().enumerate() {
                *g = 0.5 + 0.4 * ((b * BLOCK + s + 37 * v) as f32 * 0.003).sin();
            }
        }
    };
    let mut frame_a = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    let mut frame_b = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    frame_a.enable_gain_lanes();
    frame_b.enable_gain_lanes();
    let a = render(&mut plain, &mut frame_a, 100, lanes);
    let b = render(&mut tapped, &mut frame_b, 100, lanes);
    assert_same_bits(&a, &b, "gain lanes with and without taps");
}

#[test]
fn a_frame_without_gain_lanes_is_the_old_frame() {
    let mut frame = AutomationFrame::with_dimensions(3, 4, BLOCK);
    assert!(frame.gain_lanes().is_empty());
    assert!(frame.gain_lane_mut(0).is_empty(), "no lanes before enable");

    // The public slice entry point and a frame without lanes are one path.
    let patch = basic_patch(3);
    let (mut a, mut b) = (build(&patch, None), build(&patch, None));
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let (mut via_frame, mut via_slices) = (Vec::new(), Vec::new());
    for block in 0..100 {
        drive(&mut frame, block, 3);
        a.process_with_frame(&frame, 1.0, &mut l, &mut r);
        via_frame.extend_from_slice(&l);
        b.process_audio(
            frame.gates(),
            frame.frequencies(),
            frame.gains(),
            frame.velocities(),
            frame.macro_buffers(),
            1.0,
            &mut l,
            &mut r,
        );
        via_slices.extend_from_slice(&l);
    }
    assert!(via_frame.iter().any(|s| s.abs() > 1e-3));
    assert_eq!(bits(&via_frame), bits(&via_slices));
}

#[test]
fn gain_lanes_are_per_voice_blocks_that_start_at_one() {
    let mut frame = AutomationFrame::with_dimensions(3, 4, BLOCK);
    frame.enable_gain_lanes();
    assert_eq!(frame.gain_lanes().len(), 3 * BLOCK);
    assert!(frame.gain_lanes().iter().all(|&g| g == 1.0));
    for v in 0..3 {
        assert_eq!(frame.gain_lane_mut(v).len(), BLOCK);
    }
    assert!(frame.gain_lane_mut(3).is_empty(), "no fourth voice");
    assert!(frame.gain_lane_mut(usize::MAX).is_empty());

    frame.gain_lane_mut(1)[5] = 0.25;
    frame.enable_gain_lanes();
    assert_eq!(
        frame.gain_lanes()[BLOCK + 5],
        0.25,
        "enabling twice keeps the lanes as they are"
    );
    assert_eq!(frame.gain_lanes()[5], 1.0, "and lane 1 is the second block");
}

#[test]
fn a_lane_that_equals_the_scalar_gain_is_the_scalar_mix() {
    let patch = basic_patch(8);
    let (mut scalar, mut laned) = (build(&patch, None), build(&patch, None));
    let voices = scalar.num_voices();
    let mut frame_scalar = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    let mut frame_laned = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    frame_laned.enable_gain_lanes();
    let a = render(&mut scalar, &mut frame_scalar, 100, |b, f| {
        drive(f, b, voices)
    });
    let b = render(&mut laned, &mut frame_laned, 100, |b, f| {
        drive(f, b, voices);
        for v in 0..voices {
            let gain = f.gains()[v];
            f.gain_lane_mut(v).fill(gain);
        }
    });
    assert_same_bits(&a, &b, "constant lanes");
}

/// One voice of `voices` playing `frequency` for `blocks` blocks with the
/// effects out of the way, so the engine's output is what the voices add.
fn solo(patch: &Value, voices: usize, voice: usize, frequency: f32, blocks: usize) -> Stereo {
    let mut engine = build(patch, Some(voices));
    engine.set_effects_bypassed(true);
    let mut frame = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    render(&mut engine, &mut frame, blocks, |_, f| {
        f.set_voice_values(voice, 1.0, frequency, 1.0, 1.0)
    })
}

#[test]
fn a_gain_lane_multiplies_every_sample_exactly() {
    let patch = basic_patch(1);
    let blocks = 30;
    // What voices 0 and 2 sound like alone, at unit gain.
    let ref0 = solo(&patch, 3, 0, 220.0, blocks);
    let ref2 = solo(&patch, 3, 2, 330.0, blocks);
    let idle = {
        let mut engine = build(&patch, Some(3));
        engine.set_effects_bypassed(true);
        let mut frame = AutomationFrame::with_dimensions(3, 4, BLOCK);
        render(&mut engine, &mut frame, 4, |_, _| {})
    };
    assert!(
        idle.0.iter().chain(&idle.1).all(|&s| s == 0.0),
        "an idle voice adds exact zeros"
    );

    // Both together, each with a lane that moves inside the block; the scalar
    // gains are set to something else to show they are not used.
    let mut engine = build(&patch, Some(3));
    engine.set_effects_bypassed(true);
    let mut frame = AutomationFrame::with_dimensions(3, 4, BLOCK);
    frame.enable_gain_lanes();
    let lane0 = |n: usize| 0.9 - 0.0002 * n as f32;
    let lane2 = |n: usize| 0.05 + 0.0001 * ((n * 7) % 3000) as f32;
    let out = render(&mut engine, &mut frame, blocks, |block, f| {
        f.set_voice_values(0, 1.0, 220.0, 1.0, 0.0123);
        f.set_voice_values(2, 1.0, 330.0, 1.0, 0.0123);
        for s in 0..BLOCK {
            f.gain_lane_mut(0)[s] = lane0(block * BLOCK + s);
            f.gain_lane_mut(2)[s] = lane2(block * BLOCK + s);
        }
    });

    assert!(ref0.0.iter().any(|s| s.abs() > 0.05), "voice 0 is heard");
    assert!(ref2.1.iter().any(|s| s.abs() > 0.05), "voice 2 is heard");
    for n in 0..blocks * BLOCK {
        let left = ref0.0[n] * lane0(n) + ref2.0[n] * lane2(n);
        let right = ref0.1[n] * lane0(n) + ref2.1[n] * lane2(n);
        assert_eq!(out.0[n], left, "left sample {n}");
        assert_eq!(out.1[n], right, "right sample {n}");
    }
}

#[test]
fn a_lane_of_zeros_silences_its_voice_and_only_its_voice() {
    let patch = basic_patch(1);
    let blocks = 20;
    let ref2 = solo(&patch, 3, 2, 330.0, blocks);
    let mut engine = build(&patch, Some(3));
    engine.set_effects_bypassed(true);
    let mut frame = AutomationFrame::with_dimensions(3, 4, BLOCK);
    frame.enable_gain_lanes();
    let out = render(&mut engine, &mut frame, blocks, |_, f| {
        f.set_voice_values(0, 1.0, 220.0, 1.0, 1.0);
        f.set_voice_values(2, 1.0, 330.0, 1.0, 1.0);
        f.gain_lane_mut(0).fill(0.0);
        f.gain_lane_mut(2).fill(1.0);
    });
    assert_eq!(out.0.len(), ref2.0.len());
    for n in 0..out.0.len() {
        assert_eq!(out.0[n], ref2.0[n], "left sample {n}");
    }
}

#[test]
fn voice_peaks_and_capture_are_what_the_voice_added_to_the_mix() {
    let patch = basic_patch(1);
    let blocks = 12;
    let (gain0, gain2) = (0.3_f32, 0.07_f32);
    // The voices alone at unit gain: the raw sound the taps weigh.
    let raw0 = solo(&patch, 3, 0, 375.0, blocks);
    let raw2 = solo(&patch, 3, 2, 330.0, blocks);

    let mut engine = build(&patch, Some(3));
    engine.set_effects_bypassed(true);
    assert!(engine.voice_peaks().is_empty(), "no taps before enable");
    assert!(engine.voice_capture(0).is_empty());
    engine.enable_voice_taps();
    assert_eq!(engine.voice_peaks(), &[0.0, 0.0, 0.0]);
    assert!(engine.voice_capture(0).is_empty(), "capture starts off");
    let mut frame = AutomationFrame::with_dimensions(3, 4, BLOCK);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);

    for block in 0..blocks {
        // Capture switched on from block 4: before that its slices are empty.
        if block == 4 {
            engine.set_voice_capture(true);
        }
        frame.set_voice_values(0, 1.0, 375.0, 1.0, gain0);
        frame.set_voice_values(2, 1.0, 330.0, 1.0, gain2);
        engine.process_with_frame(&frame, 1.0, &mut l, &mut r);

        let span = block * BLOCK..(block + 1) * BLOCK;
        for (voice, raw, gain) in [(0, &raw0, gain0), (2, &raw2, gain2)] {
            // The same products the mix adds, so the same bits.
            let (lg, rg): (Vec<f32>, Vec<f32>) = (
                raw.0[span.clone()].iter().map(|s| s * gain).collect(),
                raw.1[span.clone()].iter().map(|s| s * gain).collect(),
            );
            let peak = lg.iter().chain(&rg).fold(0.0_f32, |m, s| m.max(s.abs()));
            assert_eq!(engine.voice_peaks()[voice], peak, "peak of voice {voice}");
            if block >= 4 {
                let capture = engine.voice_capture(voice);
                assert_eq!(capture.len(), BLOCK);
                for s in 0..BLOCK {
                    assert_eq!(
                        capture[s],
                        (lg[s] + rg[s]) * 0.5,
                        "voice {voice} sample {s}"
                    );
                }
            } else {
                assert!(engine.voice_capture(voice).is_empty());
            }
        }
        // The idle voice: nothing at all.
        assert_eq!(engine.voice_peaks()[1], 0.0);
        if block >= 4 {
            assert!(engine.voice_capture(1).iter().all(|&s| s == 0.0));
        }
        // What the engine plays is the two voices' sum: left = its voices' lefts.
        for s in 0..BLOCK {
            let n = block * BLOCK + s;
            assert_eq!(l[s], raw0.0[n] * gain0 + raw2.0[n] * gain2);
        }
    }

    // Sanity on the numbers themselves, from the patch rather than from a
    // second render: a saw at 0.8 through the envelope's sustain 0.7 and the
    // voice's own gain stays well under it, and above silence.
    let peak0 = engine.voice_peaks()[0];
    assert!(peak0 > 0.2 * gain0 && peak0 < gain0, "peak 0: {peak0}");
    let peak2 = engine.voice_peaks()[2];
    assert!(peak2 > 0.2 * gain2 && peak2 < gain2, "peak 2: {peak2}");
    // 375 Hz is one period of the saw per 128-sample block at 48 kHz: its
    // capture has a mean near zero, and an RMS well under the peak (of the louder
    // channel; the capture is the two channels' mean).
    let capture = engine.voice_capture(0);
    let mean = capture.iter().sum::<f32>() / capture.len() as f32;
    assert!(mean.abs() < 0.1 * peak0, "mean {mean} of a saw");
    let ratio = rms(capture) / peak0;
    assert!(ratio > 0.2 && ratio < 0.7, "rms / peak of a saw: {ratio}");

    // Switching capture off drops what was captured, and on again shows
    // silence (not the old block) until the next block; the peaks go on.
    engine.set_voice_capture(false);
    assert!(engine.voice_capture(0).is_empty());
    assert!(engine.voice_capture(99).is_empty());
    engine.set_voice_capture(true);
    assert_eq!(engine.voice_capture(0).len(), BLOCK);
    assert!(engine.voice_capture(0).iter().all(|&s| s == 0.0));
    engine.set_voice_capture(false);
    // A block rendered while capture is off writes no capture.
    frame.set_voice_values(0, 1.0, 375.0, 1.0, gain0);
    engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
    assert!(engine.voice_peaks()[0] > 0.0);
    engine.set_voice_capture(true);
    assert!(engine.voice_capture(0).iter().all(|&s| s == 0.0));
}

#[test]
fn the_peak_is_the_louder_of_the_two_channels() {
    // Macro 0 is the voice's pan (as the tracker's pan cells make it): the mixer
    // is hard left at 0 and hard right at 1.
    let mut doc = PatchDoc::from_value(basic_patch(1)).unwrap();
    doc.set_macro_route(0, MIXER, PortId::StereoPan, 1.0, 2, 0)
        .unwrap();
    let patch = doc.value().clone();
    let blocks = 10;
    let gain = 0.375_f32;
    let play = |engine: &mut AudioEngine, pan: f32, blocks: usize| {
        let mut frame = AutomationFrame::with_dimensions(2, 4, BLOCK);
        let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        let mut peaks = Vec::new();
        for _ in 0..blocks {
            frame.set_voice_values(0, 1.0, 200.0, 1.0, gain);
            frame.set_macro_value(0, 0, pan);
            engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
            peaks.push((l.clone(), r.clone()));
        }
        peaks
    };

    for (pan, right_is_louder) in [(0.1, false), (0.9, true)] {
        // What the engine plays with the effects out of the way is the voice
        // alone at its gain: its blocks are the reference.
        let mut reference = build(&patch, Some(2));
        reference.set_effects_bypassed(true);
        let played = play(&mut reference, pan, blocks);

        let mut engine = build(&patch, Some(2));
        engine.set_effects_bypassed(true);
        engine.enable_voice_taps();
        engine.set_voice_capture(true);
        let mut frame = AutomationFrame::with_dimensions(2, 4, BLOCK);
        let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        for (block, (want_l, want_r)) in played.iter().enumerate() {
            frame.set_voice_values(0, 1.0, 200.0, 1.0, gain);
            frame.set_macro_value(0, 0, pan);
            engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
            // The engine's output is the voice's own products (one voice sounds).
            assert_eq!((&l, &r), (want_l, want_r));
            let peak = |channel: &[f32]| channel.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            let (left_peak, right_peak) = (peak(&l), peak(&r));
            assert_eq!(
                left_peak > right_peak,
                !right_is_louder,
                "pan {pan}, block {block}"
            );
            assert_eq!(engine.voice_peaks()[0], left_peak.max(right_peak));
            let capture = engine.voice_capture(0);
            for s in 0..BLOCK {
                assert_eq!(capture[s], (l[s] + r[s]) * 0.5);
            }
        }
    }
}

#[test]
fn a_gain_lane_sets_what_the_taps_measure() {
    let patch = basic_patch(1);
    let blocks = 8;
    let raw = solo(&patch, 2, 1, 440.0, blocks);
    let mut engine = build(&patch, Some(2));
    engine.set_effects_bypassed(true);
    engine.enable_voice_taps();
    engine.set_voice_capture(true);
    let mut frame = AutomationFrame::with_dimensions(2, 4, BLOCK);
    frame.enable_gain_lanes();
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    for block in 0..blocks {
        frame.set_voice_values(1, 1.0, 440.0, 1.0, 9.0);
        // A fade across the block, so the peak is at the loud end.
        for (s, g) in frame.gain_lane_mut(1).iter_mut().enumerate() {
            *g = 0.4 * (1.0 - s as f32 / BLOCK as f32);
        }
        engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
        let span = block * BLOCK..(block + 1) * BLOCK;
        let mut peak = 0.0_f32;
        for (s, n) in span.enumerate() {
            let g = 0.4 * (1.0 - s as f32 / BLOCK as f32);
            let (lg, rg) = (raw.0[n] * g, raw.1[n] * g);
            peak = peak.max(lg.abs()).max(rg.abs());
            assert_eq!(engine.voice_capture(1)[s], (lg + rg) * 0.5);
        }
        assert_eq!(engine.voice_peaks()[1], peak);
        assert_eq!(engine.voice_peaks()[0], 0.0);
    }
}

fn macro_patch(layout_voices: usize, value: f64) -> Value {
    let mut doc = PatchDoc::from_value(basic_patch(layout_voices)).unwrap();
    // Macro 0 scales the voice mixer's gain (a VCA route).
    doc.set_macro_route(0, MIXER, PortId::GainMod, 1.0, 0, 0)
        .unwrap();
    doc.set_macro_value(0, value).unwrap();
    doc.value().clone()
}

/// Voice `voice` of the engine plays 220 Hz for 50 blocks and rests for 5; the
/// effects are out of the way. Returns the left channel.
fn play_voice(engine: &mut AudioEngine, voice: usize) -> Vec<f32> {
    engine.set_effects_bypassed(true);
    let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
    engine.fill_macro_values(&mut frame);
    render(engine, &mut frame, 55, |block, f| {
        f.set_voice_values(voice, if block < 50 { 1.0 } else { 0.0 }, 220.0, 1.0, 1.0);
    })
    .0
}

#[test]
fn init_with_patch_voices_builds_the_count_asked_for_each_with_the_routes() {
    for voices in [1, 2, 5, 12] {
        let open = macro_patch(2, 1.0);
        let closed = macro_patch(2, 0.0);
        let engine = build(&open, Some(voices));
        assert_eq!(engine.num_voices(), voices);

        let mut reference: Option<Vec<f32>> = None;
        for voice in 0..voices {
            // The route is on this voice: open it is heard, closed it is not.
            let mut engine = build(&open, Some(voices));
            let heard = play_voice(&mut engine, voice);
            assert!(rms(&heard) > 0.05, "{voices} voices, voice {voice}: heard");
            let mut engine = build(&closed, Some(voices));
            let silent = play_voice(&mut engine, voice);
            assert!(
                rms(&silent) < 1e-6,
                "{voices} voices, voice {voice}: closed"
            );
            // And every voice is the same voice: the same notes, the same bits.
            match &reference {
                None => reference = Some(heard),
                Some(first) => assert_eq!(bits(first), bits(&heard), "voice {voice}"),
            }
        }
    }
}

#[test]
fn init_with_patch_voices_reports_the_count_and_refuses_none() {
    let patch = basic_patch(2);
    let mut engine = AudioEngine::new_with_block_size(RATE, 1, BLOCK);
    assert_eq!(engine.init_with_patch_voices(&patch.to_string(), 9), Ok(9));
    assert_eq!(engine.num_voices(), 9);
    // Fewer than the layout has.
    assert_eq!(
        engine.init_with_patch_voices(&basic_patch(6).to_string(), 4),
        Ok(4)
    );
    assert_eq!(engine.num_voices(), 4);
    assert_eq!(
        engine.init_with_patch_voices(&patch.to_string(), 0),
        Err("Patch contains no voices".to_string())
    );
    assert!(engine
        .init_with_patch_voices("not json", 2)
        .unwrap_err()
        .starts_with("Failed to parse patch JSON"));
}

#[test]
fn init_with_patch_still_takes_the_voices_the_patch_has() {
    let mut engine = AudioEngine::new_with_block_size(RATE, 1, BLOCK);
    assert_eq!(engine.init_with_patch(&basic_patch(3).to_string()), Ok(3));
    assert_eq!(engine.num_voices(), 3);

    // No voiceCount: the canonical voice is one voice.
    let mut patch = basic_patch(3);
    patch["synthState"]["layout"]
        .as_object_mut()
        .unwrap()
        .remove("voiceCount");
    assert_eq!(engine.init_with_patch(&patch.to_string()), Ok(1));

    // A voiceCount of 0 is no count, and with no voice layout there is nothing.
    let mut patch = basic_patch(3);
    patch["synthState"]["layout"]["voiceCount"] = 0.into();
    assert_eq!(engine.init_with_patch(&patch.to_string()), Ok(1));
    patch["synthState"]["layout"]["canonicalVoice"] = Value::Null;
    assert_eq!(
        engine.init_with_patch(&patch.to_string()),
        Err("Patch contains no voices".to_string())
    );

    // And it is the same engine as the same count asked for by hand.
    let patch = macro_patch(4, 1.0);
    let mut own = build(&patch, None);
    let mut asked = build(&patch, Some(4));
    assert_eq!(own.num_voices(), 4);
    assert_eq!(
        bits(&play_voice(&mut own, 3)),
        bits(&play_voice(&mut asked, 3))
    );
}

#[test]
fn the_patchs_live_state_reaches_every_voice_of_the_count_asked_for() {
    // The patch's own settings: its oscillator gain.
    let patch = |gain: f64| {
        let mut patch = basic_patch(2);
        patch["synthState"]["oscillators"][OSCILLATOR]["gain"] = gain.into();
        patch
    };
    let voices = 5;
    for voice in [0, 4] {
        let loud = rms(&play_voice(&mut build(&patch(0.8), Some(voices)), voice));
        let quiet = rms(&play_voice(&mut build(&patch(0.2), Some(voices)), voice));
        assert!(
            (quiet / loud - 0.25).abs() < 0.02,
            "voice {voice}: a quarter of the oscillator gain, a quarter of the level: {}",
            quiet / loud
        );
    }

    // And an edit of the running engine, which the document's `ParamEdit` is.
    let mut doc = PatchDoc::from_value(basic_patch(2)).unwrap();
    let mut engine = build(doc.value(), Some(voices));
    let before = rms(&play_voice(&mut engine, 4));
    assert!(before > 0.05);
    let set = doc.set_param(OSCILLATOR, "gain", &json!(0.0)).unwrap();
    let edit: ParamEdit = set.edit.expect("an edit for a node of the document");
    engine.edit_param(edit).unwrap();
    // A step to nothing is ducked and applied at once; let it land.
    let mut frame = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    render(&mut engine, &mut frame, 40, |_, _| {});
    let after = rms(&play_voice(&mut engine, 4));
    assert!(after < 1e-4 * before, "voice 4 follows the edit: {after}");
    let after0 = rms(&play_voice(&mut engine, 0));
    assert!(after0 < 1e-4 * before, "and voice 0: {after0}");
}

#[test]
fn the_taps_follow_the_engine_through_a_rebuild() {
    let patch = basic_patch(8);
    let mut engine = AudioEngine::new_with_block_size(RATE, 1, BLOCK);
    engine.enable_voice_taps();
    engine.set_voice_capture(true);
    assert_eq!(engine.voice_peaks().len(), 1);

    for voices in [9, 3, 12] {
        engine
            .init_with_patch_voices(&patch.to_string(), voices)
            .unwrap();
        assert_eq!(engine.voice_peaks().len(), voices);
        assert!(
            engine.voice_capture(voices - 1).iter().all(|&s| s == 0.0),
            "nothing captured yet"
        );
        let mut frame = AutomationFrame::with_dimensions(voices, 4, BLOCK);
        let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        frame.set_voice_values(voices - 1, 1.0, 330.0, 1.0, 0.5);
        for _ in 0..10 {
            engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
        }
        assert!(engine.voice_peaks()[voices - 1] > 0.0, "{voices} voices");
        assert_eq!(engine.voice_capture(voices - 1).len(), BLOCK);
        assert!(engine.voice_capture(voices).is_empty());
    }
    // Back to the patch's own count.
    engine.init_with_patch(&patch.to_string()).unwrap();
    assert_eq!(engine.voice_peaks().len(), 8);
    engine.init(RATE, 2);
    assert_eq!(engine.voice_peaks().len(), 2);
}

#[test]
fn an_empty_engine_has_no_effects_and_loads_a_patch_like_any_other() {
    let mut empty = AudioEngine::new_empty(RATE, 1, BLOCK);
    assert_eq!(empty.num_voices(), 1);
    assert!(empty.effect_kinds().is_empty());
    assert!(empty.effect_ids().is_empty());
    let full = AudioEngine::new_with_block_size(RATE, 1, BLOCK);
    assert_eq!(full.effect_kinds().len(), 8, "the DAW's default stack");
    // Before a patch it is a silent engine.
    let mut frame = AutomationFrame::with_dimensions(1, 4, BLOCK);
    let out = render(&mut empty, &mut frame, 4, |_, f| {
        f.set_voice_values(0, 1.0, 440.0, 1.0, 1.0)
    });
    assert!(out.0.iter().chain(&out.1).all(|&s| s == 0.0));

    // Loading a patch gives it the patch's own chain, as the other constructor
    // does, and the same sound (this patch has no random impulse response in
    // its sound: the convolver is off).
    let patch = basic_patch(2);
    let load = |empty: bool| {
        with_deterministic(SEED, || {
            let mut engine = if empty {
                AudioEngine::new_empty(RATE, 1, BLOCK)
            } else {
                AudioEngine::new_with_block_size(RATE, 1, BLOCK)
            };
            engine
                .init_with_patch_voices(&patch.to_string(), 3)
                .unwrap();
            engine
        })
    };
    let (mut a, mut b) = (load(false), load(true));
    assert_eq!(a.effect_kinds().len(), 8);
    assert_eq!(a.effect_kinds(), b.effect_kinds());
    assert_eq!(a.effect_ids(), b.effect_ids());
    let mut frame_a = AutomationFrame::with_dimensions(3, 4, BLOCK);
    let mut frame_b = AutomationFrame::with_dimensions(3, 4, BLOCK);
    let ra = render(&mut a, &mut frame_a, 100, |n, f| drive(f, n, 3));
    let rb = render(&mut b, &mut frame_b, 100, |n, f| drive(f, n, 3));
    assert_same_bits(&ra, &rb, "new_empty then a patch");

    // `init` is the DAW's own and still builds the default stack.
    empty.init(RATE, 2);
    assert_eq!(empty.effect_kinds().len(), 8);
    assert_eq!(empty.num_voices(), 2);
}

/// What a frame for fewer voices than the engine has does to the voices it does
/// not describe: they get no gate, so they release, and with no lane to mix them
/// by they are mixed at their scalar gain (1.0 when the frame has none either),
/// while the voices the frame does have are mixed by their lanes.
#[test]
fn a_voice_with_no_lane_in_the_frame_is_mixed_at_its_scalar_gain() {
    let patch = basic_patch(1);
    let voices = 3;
    // Voice 2 sounds for 12 blocks under a frame that describes all three
    // voices, then the frame is one for two voices with lanes: voice 2 is outside
    // it, in its release (0.1 s, 37 blocks), and voice 0 plays at a lane of 0.5.
    let (sounding, after) = (12, 8);
    let phase_one = |_: usize, f: &mut AutomationFrame| {
        f.set_voice_values(0, 0.0, 220.0, 1.0, 1.0);
        f.set_voice_values(2, 1.0, 220.0, 1.0, 1.0);
    };

    // The same two phases under a frame for all three voices and no lanes:
    // voice 2 released at gain 1.0, voice 0 at the gain 0.5 the lane will say.
    let mut reference = build(&patch, Some(voices));
    reference.set_effects_bypassed(true);
    let mut frame_all = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    render(&mut reference, &mut frame_all, sounding, phase_one);
    let expected = render(&mut reference, &mut frame_all, after, |_, f| {
        f.set_voice_values(0, 1.0, 220.0, 1.0, 0.5);
        f.set_voice_values(2, 0.0, 220.0, 1.0, 1.0);
    });

    let mut engine = build(&patch, Some(voices));
    engine.set_effects_bypassed(true);
    engine.enable_voice_taps();
    let mut frame_all = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    render(&mut engine, &mut frame_all, sounding, phase_one);
    let mut frame2 = AutomationFrame::with_dimensions(2, 4, BLOCK);
    frame2.enable_gain_lanes();
    // By hand, to read the taps after every block.
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let (mut out_l, mut out_r) = (Vec::new(), Vec::new());
    for block in 0..after {
        // The scalar gain of voice 0 is not the lane's: the lane is what counts.
        frame2.set_voice_values(0, 1.0, 220.0, 1.0, 0.123);
        frame2.gain_lane_mut(0).fill(0.5);
        engine.process_with_frame(&frame2, 1.0, &mut l, &mut r);
        out_l.extend_from_slice(&l);
        out_r.extend_from_slice(&r);
        assert!(
            engine.voice_peaks()[2] > 0.0,
            "block {block}: voice 2 is still heard, from outside the frame"
        );
    }

    assert!(
        expected.0.iter().any(|s| s.abs() > 0.01),
        "the reference sounds"
    );
    assert_eq!(bits(&out_l), bits(&expected.0), "left");
    assert_eq!(bits(&out_r), bits(&expected.1), "right");
}

#[test]
fn enabling_the_taps_again_keeps_the_capture_switch() {
    let patch = basic_patch(2);
    let mut engine = build(&patch, Some(2));
    engine.enable_voice_taps();
    engine.set_voice_capture(true);
    assert_eq!(engine.voice_capture(0).len(), BLOCK);
    // Enabling is idempotent as far as the switch goes: the host that does it
    // again (after a rebuild, say) does not lose its scope.
    engine.enable_voice_taps();
    assert_eq!(engine.voice_peaks().len(), 2);
    assert_eq!(
        engine.voice_capture(0).len(),
        BLOCK,
        "capture is still on after a second enable"
    );
    assert!(engine.voice_capture(0).iter().all(|&s| s == 0.0));
    let mut frame = AutomationFrame::with_dimensions(2, 4, BLOCK);
    frame.set_voice_values(0, 1.0, 220.0, 1.0, 1.0);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    for _ in 0..4 {
        engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
    }
    assert!(engine.voice_peaks()[0] > 0.0);
    assert!(
        engine.voice_capture(0).iter().any(|&s| s != 0.0),
        "and it captures"
    );

    // Off stays off through a second enable too.
    engine.set_voice_capture(false);
    engine.enable_voice_taps();
    assert!(engine.voice_capture(0).is_empty());
}

/// The lanes are read with the engine's block as their stride; a frame whose lanes
/// are another length would be read misaligned, silently, so the engine says so
/// (in a debug build: the check costs a release build nothing).
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "gain lanes")]
fn a_frame_with_lanes_of_another_block_length_is_refused() {
    let patch = basic_patch(1);
    let mut engine = build(&patch, Some(2));
    let mut frame = AutomationFrame::with_dimensions(2, 4, BLOCK / 2);
    frame.enable_gain_lanes();
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
}

/// Frames with no lanes keep their old length freedom: only lanes are strict.
#[test]
fn a_frame_without_lanes_may_be_any_block_length() {
    let patch = basic_patch(1);
    let mut engine = build(&patch, Some(2));
    let frame = AutomationFrame::with_dimensions(2, 4, BLOCK / 2);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
}
