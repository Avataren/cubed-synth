//! The nodes that move the others: envelopes, LFOs, glide, velocity, macros and the
//! voice's mixer. Times and levels by the clock, and no step where nobody asked for one.
#![cfg(feature = "native-host")]
#![allow(clippy::single_range_in_vec_init)] // a gate that is open once

mod common;
use common::*;
use cubed_dsp::catalog;
use cubed_dsp::graph::{ModulationSource, ModulationTransformation, ModulationType};
use cubed_dsp::live::ParamEdit;
use cubed_dsp::nodes::*;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::traits::{Inputs, Outputs};
use cubed_dsp::{AudioNode, AutomationFrame, PortId};
use serde_json::json;

const VCA: ModulationType = ModulationType::VCA;
const ADD: ModulationType = ModulationType::Additive;

/// Runs a node over `inputs` (port, signal, how it is combined), all as long as the
/// first, in blocks; its output at `out`.
fn run_port(
    node: &mut dyn AudioNode,
    inputs: &[(PortId, &[f32], ModulationType)],
    out: PortId,
) -> Vec<f32> {
    let mut output = Vec::new();
    for start in (0..inputs[0].1.len()).step_by(BLOCK) {
        let sources: Vec<[ModulationSource; 1]> = inputs
            .iter()
            .map(|(_, signal, kind)| {
                [ModulationSource {
                    buffer: &signal[start..start + BLOCK],
                    amount: 1.0,
                    mod_type: *kind,
                    transformation: ModulationTransformation::None,
                }]
            })
            .collect();
        let mut ports = Inputs::new();
        for ((port, ..), source) in inputs.iter().zip(&sources) {
            ports.insert(*port, source);
        }
        let (mut a, mut b) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let mut outputs = Outputs::new();
        outputs.insert(PortId::AudioOutput0, &mut a);
        outputs.insert(PortId::AudioOutput1, &mut b);
        node.process(&ports, &mut outputs, BLOCK);
        output.extend_from_slice(if out == PortId::AudioOutput1 { &b } else { &a });
    }
    output
}

fn run(node: &mut dyn AudioNode, inputs: &[(PortId, &[f32], ModulationType)]) -> Vec<f32> {
    run_port(node, inputs, PortId::AudioOutput0)
}

/// `len` samples (made whole blocks) that are 1 within `on` and 0 elsewhere.
fn gate(len: usize, on: &[std::ops::Range<usize>]) -> Vec<f32> {
    (0..len.next_multiple_of(BLOCK))
        .map(|i| on.iter().any(|r| r.contains(&i)) as u8 as f32)
        .collect()
}

fn play_gate(env: &mut Envelope, gate: &[f32]) -> Vec<f32> {
    run(env, &[(PortId::CombinedGate, gate, ADD)])
}

fn biggest_step(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

fn exponential() -> EnvelopeConfig {
    EnvelopeConfig {
        attack: 0.01,
        decay: 0.1,
        sustain: 0.5,
        release: 0.2,
        decay_curve: -5.0,
        release_curve: -6.9,
        shape: SHAPE_EXPONENTIAL,
        retrigger: RETRIGGER_LEVEL,
        ..Default::default()
    }
}

// --- Envelope -------------------------------------------------------------

#[test]
fn an_exponential_release_falls_in_a_straight_line_of_decibels() {
    let mut env = Envelope::new(RATE, exponential());
    let off = 24_000;
    let out = play_gate(&mut env, &gate(off + 12_000, &[0..off]));
    let db = |seconds: f32| 20.0 * (out[off + (seconds * RATE) as usize] / 0.5).log10();
    // 60 dB in 0.2 s.
    for (at, level) in [(0.02, -6.0), (0.05, -15.0), (0.1, -30.0), (0.14, -43.1)] {
        assert!((db(at) - level).abs() < 0.7, "{at} s: {} dB", db(at));
    }
    assert_eq!(out[off + (0.2 * RATE) as usize + 2], 0.0);
}

#[test]
fn stages_last_as_long_as_they_are_set_at_every_sample_rate() {
    for rate in [44_100.0f32, 96_000.0, 192_000.0] {
        let config = EnvelopeConfig {
            delay: 0.05,
            attack: 0.02,
            hold: 0.1,
            decay: 5.0,
            sustain: 0.0,
            decay_curve: 0.0,
            ..exponential()
        };
        let mut env = Envelope::new(rate, config);
        let len = (5.4 * rate) as usize;
        let out = play_gate(&mut env, &gate(len, &[0..len + BLOCK]));
        let first = |test: &dyn Fn(f32) -> bool| {
            out.iter().position(|x| test(*x)).expect("it gets there") as f32 / rate
        };
        let last_top = out.iter().rposition(|x| *x == 1.0).unwrap() as f32 / rate;
        assert!((first(&|x| x > 0.0) - 0.05).abs() < 1e-4, "delay");
        assert!((first(&|x| x == 1.0) - 0.07).abs() < 1e-4, "attack");
        assert!((last_top - 0.17).abs() < 1e-4, "hold: {last_top}");
        let half = out.iter().rposition(|x| *x > 0.5).unwrap() as f32 / rate;
        assert!((half - 2.67).abs() < 1e-3, "decay at {rate}: {half}");
        let end = out.iter().rposition(|x| *x > 0.0).unwrap() as f32 / rate;
        assert!((end - 5.17).abs() < 1e-3, "decay at {rate}: {end}");
    }
}

#[test]
fn no_exponential_setting_falls_with_a_click() {
    // As steep as a straight fade of 3 ms, or of its attack.
    let limit = 1.0 / (0.003 * RATE) * 1.01;
    for curve in [-10.0, -5.0, 0.0, 5.0, 10.0] {
        for time in [0.0, 0.001, 0.004] {
            let config = EnvelopeConfig {
                attack: 0.1,
                decay: time,
                release: time,
                sustain: 0.3,
                decay_curve: curve,
                release_curve: curve,
                ..exponential()
            };
            let mut env = Envelope::new(RATE, config);
            let out = play_gate(&mut env, &gate(16_000, &[0..3_000, 9_000..15_000]));
            let step = biggest_step(&out);
            assert!(step <= limit, "curve {curve}, {time} s: {step}");
        }
    }
}

#[test]
fn a_note_over_the_last_ones_release_starts_where_that_is() {
    let gate = gate(6_000, &[0..3_000, 3_600..6_000]);
    // From the level: it goes up from there.
    let out = play_gate(&mut Envelope::new(RATE, exponential()), &gate);
    let (before, after) = (out[3_599], out[3_600]);
    assert!(before > 0.1 && after >= before && after < before + 0.01);
    // From zero, or after a delay: down to it, but not at once.
    for (retrigger, delay) in [(RETRIGGER_ZERO, 0.0), (RETRIGGER_LEVEL, 0.02)] {
        let config = EnvelopeConfig {
            retrigger,
            delay,
            attack: 0.1,
            ..exponential()
        };
        let out = play_gate(&mut Envelope::new(RATE, config), &gate);
        let around = &out[3_590..3_800];
        assert!(biggest_step(around) < 0.02, "{}", biggest_step(around));
        assert!(around.iter().any(|x| *x < 0.05), "it starts over");
    }
}

#[test]
fn velocity_scales_an_envelope_and_the_key_shortens_it() {
    let len = 24_000;
    let gate = gate(len, &[0..12_000]);
    let flat = |x: f32| vec![x; gate.len()];
    let play = |level: f32, octaves: f32| {
        let mut env = Envelope::new(RATE, exponential());
        run(
            &mut env,
            &[
                (PortId::CombinedGate, &gate, ADD),
                (PortId::ParamMod1, &flat(level), VCA),
                (PortId::ParamMod2, &flat(octaves), ADD),
            ],
        )
    };
    let plain = play_gate(&mut Envelope::new(RATE, exponential()), &gate);
    assert!(max_abs_diff(&play(1.0, 0.0), &plain) < 1e-6);
    let soft = play(0.25, 0.0);
    assert!(soft
        .iter()
        .zip(&plain)
        .all(|(a, b)| (a - 0.25 * b).abs() < 1e-6));
    // An octave up everything takes half as long.
    let end = |x: &[f32]| x.iter().rposition(|v| *v > 0.0).unwrap() as f32 - 12_000.0;
    let peak = |x: &[f32]| x.iter().position(|v| *v == 1.0).unwrap() as f32;
    let high = play(1.0, 1.0);
    assert!((end(&high) / end(&plain) - 0.5).abs() < 1e-3);
    assert!((peak(&high) / peak(&plain) - 0.5).abs() < 1e-2);
    // A broken source is heard as a pause at most, and is gone with its cause.
    for (level, octaves) in [(f32::NAN, 0.0), (1.0, f32::NAN), (1.0, f32::INFINITY)] {
        let mut env = Envelope::new(RATE, exponential());
        let block = [1.0; BLOCK];
        let bad = [
            (PortId::CombinedGate, &block[..], ADD),
            (PortId::ParamMod1, &[level; BLOCK][..], VCA),
            (PortId::ParamMod2, &[octaves; BLOCK][..], ADD),
        ];
        assert!(run(&mut env, &bad).iter().all(|x| x.is_finite()));
        let after = play_gate(&mut env, &[1.0; 100 * BLOCK]);
        assert!((after[after.len() - 1] - 0.5).abs() < 1e-6);
    }
}

#[test]
fn turning_an_envelopes_knobs_under_a_note_makes_no_step() {
    for shape in [SHAPE_CLASSIC, SHAPE_EXPONENTIAL] {
        let base = EnvelopeConfig {
            attack: 0.2,
            decay: 0.5,
            release: 0.5,
            sustain: 0.8,
            decay_curve: -2.0,
            release_curve: -2.0,
            shape,
            ..exponential()
        };
        // Each is turned within the attack, the decay, the sustain and the release.
        let turned = [
            EnvelopeConfig {
                sustain: 0.6,
                ..base.clone()
            },
            EnvelopeConfig {
                attack_curve: -3.0,
                ..base.clone()
            },
            EnvelopeConfig {
                decay_curve: 0.0,
                ..base.clone()
            },
            EnvelopeConfig {
                release_curve: -5.0,
                ..base.clone()
            },
            EnvelopeConfig {
                shape: 1 - shape,
                ..base.clone()
            },
        ];
        for (n, turned) in turned.iter().enumerate() {
            for at in [10, 120, 300, 420] {
                let mut env = Envelope::new(RATE, base.clone());
                let gate = gate(600 * BLOCK, &[0..400 * BLOCK]);
                let (first, rest) = gate.split_at(at * BLOCK);
                let mut out = play_gate(&mut env, first);
                env.update_config(turned.clone());
                out.extend(play_gate(&mut env, rest));
                let step = biggest_step(&out[(at - 1) * BLOCK..(at + 2) * BLOCK]);
                assert!(step < 0.002, "shape {shape}, edit {n}, block {at}: {step}");
            }
        }
    }
}

// --- LFO ------------------------------------------------------------------

fn lfo(waveform: LfoWaveform, hz: f32, mode: LfoRetriggerMode) -> Lfo {
    let mut lfo = Lfo::new(RATE);
    lfo.set_waveform(waveform);
    lfo.set_frequency(hz);
    lfo.set_retrigger_mode(mode);
    lfo
}

#[test]
fn a_one_shot_ends_where_its_waveform_does() {
    for (waveform, end) in [
        (LfoWaveform::Saw, 1.0),
        (LfoWaveform::InverseSaw, -1.0),
        (LfoWaveform::Square, -1.0),
        (LfoWaveform::Sine, 0.0),
        (LfoWaveform::Triangle, 0.0),
    ] {
        let mut lfo = lfo(waveform, 10.0, LfoRetriggerMode::OneShot);
        let gate = gate(12_000, &[0..12_000]);
        let out = run(&mut lfo, &[(PortId::CombinedGate, &gate, ADD)]);
        // The square's own step in the middle aside.
        let step = biggest_step(&out[4_000..]);
        assert!(step < 0.01, "{waveform:?} steps by {step}");
        let last = out[11_000];
        assert!((last - end).abs() < 0.01, "{waveform:?} ends at {last}");
    }
}

#[test]
fn a_negative_gain_turns_the_lfo_upside_down() {
    let still = vec![0.0; 9_600];
    let play = |gain: f32| {
        let mut lfo = lfo(LfoWaveform::Sine, 5.0, LfoRetriggerMode::FreeRunning);
        lfo.set_gain(gain);
        run(&mut lfo, &[(PortId::CombinedGate, &still, ADD)])
    };
    let (up, down) = (play(0.7), play(-0.7));
    assert!(up.iter().any(|x| *x > 0.69));
    assert!(up.iter().zip(&down).all(|(a, b)| a == &-b));
}

#[test]
fn a_slow_lfo_keeps_time() {
    let rate = 192_000.0;
    let mut lfo = Lfo::new(rate);
    lfo.set_waveform(LfoWaveform::Saw);
    let still = vec![0.0; (10.0 * rate) as usize / BLOCK * BLOCK];
    // Quickly to 0.6 of the cycle, where a step is all but lost in the rounding.
    lfo.set_frequency(0.6 * rate / BLOCK as f32);
    run(&mut lfo, &[(PortId::CombinedGate, &[0.0; BLOCK], ADD)]);
    lfo.set_frequency(0.01);
    // A tenth of the cycle in ten seconds.
    let out = run(&mut lfo, &[(PortId::CombinedGate, &still, ADD)]);
    let cycles = (out[out.len() - 1] + 1.0) / 2.0 - 0.6;
    assert!((cycles - 0.1).abs() < 5e-4, "{cycles} cycles");
}

#[test]
fn an_lfo_waits_and_fades_in_with_every_note() {
    let mut lfo = lfo(LfoWaveform::Square, 0.01, LfoRetriggerMode::FreeRunning);
    lfo.set_onset(0.1, 0.2); // 4800 and 9600 samples
    let gate = gate(48_000, &[256..20_000, 24_000..48_000]);
    let out = run(&mut lfo, &[(PortId::CombinedGate, &gate, ADD)]);
    assert!(out[256..256 + 4_700].iter().all(|x| *x == 0.0));
    assert!((out[256 + 9_600] - 0.5).abs() < 0.01);
    assert!(out[256 + 14_500..24_000].iter().all(|x| *x == 1.0));
    // The next note takes it back without a step.
    assert!(biggest_step(&out[23_000..]) < 0.01);
    assert!(out[24_300..28_700].iter().all(|x| *x == 0.0));
}

#[test]
fn random_waveforms_go_on_without_a_step_and_never_repeat() {
    let still = vec![0.0; 10 * 9_600];
    for (waveform, most) in [
        (LfoWaveform::SampleHold, 0.035),
        (LfoWaveform::SmoothRandom, 0.0011),
    ] {
        let play = |voice: usize, spread: f32| {
            let mut lfo = lfo(waveform, 10.0, LfoRetriggerMode::FreeRunning);
            lfo.set_voice(voice, 77);
            lfo.set_phase_spread(spread);
            run(&mut lfo, &[(PortId::CombinedGate, &still, ADD)])
        };
        let out = play(0, 0.0);
        assert!(biggest_step(&out) < most, "{}", biggest_step(&out));
        let mut values: Vec<f32> = out.iter().skip(4_790).step_by(4_800).copied().collect();
        assert!(values.iter().any(|v| *v > 0.4) && values.iter().any(|v| *v < -0.4));
        values.sort_by(f32::total_cmp);
        assert!(values.windows(2).all(|w| w[0] != w[1]));
        assert_eq!(out, play(3, 0.0), "voices go together");
        assert!(max_abs_diff(&out, &play(3, 1.0)) > 0.3, "voices go apart");
    }
    // Once per note: a value that stays until the next one.
    let mut once = lfo(LfoWaveform::SampleHold, 1.0, LfoRetriggerMode::OneShot);
    let notes = gate(4 * 60 * BLOCK, &[0..6_000, 7_680..12_000, 15_360..20_000]);
    let out = run(&mut once, &[(PortId::CombinedGate, &notes, ADD)]);
    let values = [out[200], out[7_880], out[15_560]];
    assert!(values[0] != values[1] && values[1] != values[2]);
    assert!(out[200..7_680].iter().all(|x| *x == values[0]));
    assert!(biggest_step(&out) < 0.035);
}

#[test]
fn the_voices_of_an_lfo_can_be_spread_over_its_cycle() {
    let at = |voice: usize, spread: f32| {
        let mut lfo = lfo(LfoWaveform::Saw, 1.0, LfoRetriggerMode::FreeRunning);
        lfo.set_voice(voice, 1);
        lfo.set_phase_spread(spread);
        run(&mut lfo, &[(PortId::CombinedGate, &[0.0; BLOCK], ADD)])[0]
    };
    assert_eq!(at(0, 0.0), at(5, 0.0));
    let mut phases: Vec<f32> = (0..8).map(|v| (at(v, 1.0) + 1.0) / 2.0).collect();
    phases.sort_by(f32::total_cmp);
    let gap = phases.windows(2).map(|w| w[1] - w[0]).fold(1.0, f32::min);
    assert!(gap > 0.05, "two voices {gap} of a cycle apart");
}

// --- Velocity and glide -----------------------------------------------------

#[test]
fn a_natural_sensitivity_of_zero_ignores_the_velocity() {
    let play = |response: u8, sensitivity: f32, velocity: f32| {
        let mut node = GlobalVelocityNode::new(0.0, BLOCK);
        node.set_response(response);
        node.set_sensitivity(sensitivity);
        node.set_velocity(&[velocity]);
        run(&mut node, &[(PortId::GlobalGate, &[1.0; BLOCK], ADD)])[BLOCK - 1]
    };
    assert_eq!(play(RESPONSE_NATURAL, 0.0, 0.3), 1.0);
    assert_eq!(play(RESPONSE_NATURAL, 1.0, 0.3), 0.3);
    assert!((play(RESPONSE_NATURAL, 2.0, 0.3) - 0.09).abs() < 1e-6);
    // As patches have it: the other way round.
    assert_eq!(play(RESPONSE_CLASSIC, 0.0, 0.3), 0.0);
    assert!((play(RESPONSE_CLASSIC, 2.0, 0.3) - 0.3f32.sqrt()).abs() < 1e-6);
}

#[test]
fn a_note_within_a_block_leaves_the_last_ones_velocity_alone() {
    let mut node = GlobalVelocityNode::new(0.0, BLOCK);
    node.set_velocity(&[0.9]);
    run(&mut node, &[(PortId::GlobalGate, &[1.0; BLOCK], ADD)]);
    run(&mut node, &[(PortId::GlobalGate, &[0.0; BLOCK], ADD)]);
    // The host has one velocity a block: that of the note that begins at 50.
    node.set_velocity(&[0.2]);
    let out = run(
        &mut node,
        &[(PortId::GlobalGate, &gate(BLOCK, &[50..BLOCK]), ADD)],
    );
    assert!(out[..50].iter().all(|v| *v == 0.9), "{}", out[0]);
    assert!(out[50..].iter().all(|v| *v == 0.2), "{}", out[50]);
}

/// The pitch over `gate` when the keys go 220, 440, 440 (of 12800 samples each), with
/// a bend on the way in.
fn glided(mode: u8, legato: bool, gate: &[f32], bend: impl Fn(usize) -> f32) -> Vec<f32> {
    let mut glide = Glide::new(RATE, 0.1);
    glide.set_active(true);
    glide.set_mode(mode, legato);
    let pitch: Vec<f32> = (0..gate.len())
        .map(|i| if i < 12_800 { 220.0 } else { 440.0 } * bend(i))
        .collect();
    run(
        &mut glide,
        &[
            (PortId::AudioInput0, &pitch, ADD),
            (PortId::CombinedGate, gate, ADD),
        ],
    )
}

#[test]
fn a_glide_is_a_straight_line_in_cents_that_arrives_on_time() {
    let held = vec![1.0; 25_600];
    let out = glided(GLIDE_FIXED_TIME, true, &held, |_| 1.0);
    let cents = |i: usize| 1200.0 * (out[12_800 + i] / 220.0).log2();
    for (sample, at) in [(0, 0.0), (1_200, 300.0), (2_400, 600.0), (3_600, 900.0)] {
        assert!(
            (cents(sample) - at).abs() < 1.0,
            "{sample}: {}",
            cents(sample)
        );
    }
    assert!(out[12_800 + 4_800..].iter().all(|hz| *hz == 440.0));
    // A vibrato on the way in is neither late nor smaller while it glides.
    let vibrato = |i: usize| (0.02 * (i as f32 * 0.0007).sin()).exp2();
    let bent = glided(GLIDE_FIXED_TIME, true, &held, vibrato);
    for i in 12_800..25_600 {
        assert!((bent[i] / out[i] / vibrato(i) - 1.0).abs() < 1e-5, "at {i}");
    }
}

#[test]
fn only_held_notes_glide_when_it_is_legato() {
    // The key is up for 100 samples before the second note.
    let apart = gate(25_600, &[0..12_700, 12_800..25_600]);
    let late = 12_800 + 1_200;
    assert_eq!(glided(GLIDE_FIXED_TIME, true, &apart, |_| 1.0)[late], 440.0);
    let always = glided(GLIDE_FIXED_TIME, false, &apart, |_| 1.0)[late];
    assert!((always - 220.0 * 0.25f32.exp2()).abs() < 1.0, "{always}");
}

#[test]
fn an_arpeggio_starts_over_with_a_note_within_a_block() {
    let step = |value: f32| PatternStep {
        value,
        active: true,
    };
    let mut arp = ArpeggiatorGenerator::new();
    arp.enable(vec![step(0.0), step(7.0), step(12.0)], 100);
    arp.set_gate_output_enabled(true);
    let mut play = |on: &[f32]| {
        let source = [ModulationSource {
            buffer: on,
            amount: 1.0,
            mod_type: ADD,
            transformation: ModulationTransformation::None,
        }];
        let mut ports = Inputs::new();
        ports.insert(PortId::GlobalGate, &source);
        let (mut pitch, mut open) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let mut outputs = Outputs::new();
        outputs.insert(PortId::AudioOutput0, &mut pitch);
        outputs.insert(PortId::ArpGate, &mut open);
        arp.process(&ports, &mut outputs, BLOCK);
        (pitch, open)
    };
    play(&[1.0; BLOCK]);
    // 28 samples into the second step; the next note begins at 90.
    let (pitch, open) = play(&gate(BLOCK, &[90..BLOCK]));
    assert_eq!((pitch[60], pitch[80], pitch[90]), (7.0, 12.0, 0.0));
    let shut: Vec<usize> = (0..BLOCK).filter(|i| open[*i] == 0.0).collect();
    assert_eq!(shut, [70, 71], "the gap between the last note's steps");
}

// --- Macros and the mixer ---------------------------------------------------

#[test]
fn a_controller_moves_a_macro_without_zipper_noise() {
    let mut doc = PatchDoc::from_value(basic_patch(1)).unwrap();
    doc.set_macro_route(0, MIXER, PortId::GainMod, 1.0, VCA as i32, 0)
        .unwrap();
    doc.set_macro_value(0, 0.0).unwrap();
    let mut engine = engine_with(doc.value());
    let mut frame = AutomationFrame::with_dimensions(1, 4, BLOCK);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut lane = Vec::new();
    for block in 0..500 {
        // A controller's 128 steps, one every four blocks (10.7 ms).
        let step = (block / 4).min(127) as f32 / 127.0;
        engine.edit_param(ParamEdit::macro_value(0, step)).unwrap();
        frame.set_voice_values(0, 1.0, 220.0, 1.0, 1.0);
        engine.fill_macro_values(&mut frame);
        lane.extend_from_slice(frame.macro_slice(0, 0));
        engine.process_with_frame_instrument(&frame, &mut l, &mut r);
    }
    // What is left of the staircase: how far the lane is from a line through it over
    // the time of one step.
    let ripple = (8_000..56_000)
        .map(|i| (lane[i] - 0.5 * (lane[i - 256] + lane[i + 256])).abs())
        .fold(0.0, f32::max);
    assert!(ripple < 0.0005, "{ripple}");
}

#[test]
fn a_voice_that_breaks_does_not_break_the_mix() {
    let mut mixer = Mixer::new();
    let mut signal = vec![0.5; BLOCK];
    signal[7] = f32::NAN;
    signal[9] = f32::INFINITY;
    for out in [PortId::AudioOutput0, PortId::AudioOutput1] {
        let out = run_port(&mut mixer, &[(PortId::AudioInput0, &signal, ADD)], out);
        assert!((out[7], out[9]) == (0.0, 0.0));
        assert!((out[8] - 0.5 * 0.5f32.sqrt()).abs() < 1e-6);
    }
}

#[test]
fn a_patch_carries_the_new_settings_into_every_voice() {
    // The same note at two velocities, on two voices; the level of voice `v`.
    let level = |doc: &PatchDoc, voice: usize, velocity: f32| {
        let mut engine = engine_with(doc.value());
        let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
        let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        let mut out = Vec::new();
        for _ in 0..80 {
            frame.set_voice_values(voice, 1.0, 220.0, velocity, 1.0);
            engine.fill_macro_values(&mut frame);
            engine.process_with_frame_instrument(&frame, &mut l, &mut r);
            out.extend_from_slice(&l);
        }
        out
    };
    let mut doc = PatchDoc::from_value(basic_patch(2)).unwrap();
    let velocity = doc
        .nodes()
        .iter()
        .find(|n| n.type_name == "global_velocity")
        .unwrap()
        .id
        .clone();
    doc.connect(
        &velocity,
        PortId::AudioOutput0,
        ENVELOPE,
        PortId::ParamMod1,
        1.0,
        catalog::ModulationType::Vca.value(),
        0,
    )
    .unwrap();
    for (node, key, value) in [
        // Quiet enough for the limiter to leave it alone.
        (OSCILLATOR, "gain", json!(0.1)),
        (ENVELOPE, "shape", json!(1)),
        (ENVELOPE, "delay", json!(0.05)),
        (&velocity, "response", json!(1)),
        (&velocity, "sensitivity", json!(2.0)),
    ] {
        doc.set_param(node, key, &value).unwrap();
    }
    for voice in 0..2 {
        let (loud, soft) = (level(&doc, voice, 1.0), level(&doc, voice, 0.5));
        assert!(loud[..2_300].iter().all(|x| *x == 0.0), "the delay");
        let ratio = rms(&soft[4_800..]) / rms(&loud[4_800..]);
        assert!((ratio - 0.25).abs() < 0.01, "voice {voice}: {ratio}");
    }
}

// --- What a new node has ----------------------------------------------------

#[test]
fn a_new_patch_has_the_better_sound_and_a_stored_one_its_own() {
    let doc = PatchDoc::new("new");
    let states = &doc.value()["synthState"];
    let new = |kind: &str| states[kind].as_object().unwrap().values().next().unwrap();
    assert_eq!(new("envelopes")["shape"], json!(SHAPE_EXPONENTIAL));
    assert_eq!(new("envelopes")["retrigger"], json!(RETRIGGER_LEVEL));
    assert_eq!(new("glides")["mode"], json!(GLIDE_FIXED_TIME));
    assert_eq!(new("glides")["legato"], json!(false));
    // What an envelope of an old patch holds.
    let stored = json!({"attack": 0.0, "decay": 0.1, "sustain": 0.5, "release": 0.1,
        "attackCurve": 0, "decayCurve": 0, "releaseCurve": 0, "active": true});
    let config: EnvelopeConfig = serde_json::from_value(stored).unwrap();
    assert_eq!((config.shape, config.retrigger), (0, 0));
    assert_eq!((config.delay, config.hold), (0.0, 0.0));
    // A velocity scales the level it is connected to.
    let level = catalog::node_spec("envelope")
        .and_then(|spec| spec.input(PortId::ParamMod1))
        .unwrap();
    assert!(level.default_modulation() == catalog::ModulationType::Vca);
    // The better settings are new parameters' or a new node's, never what a missing
    // key means.
    for (kind, key) in [
        ("envelope", "shape"),
        ("envelope", "retrigger"),
        ("glide", "mode"),
        ("global_velocity", "response"),
    ] {
        let spec = catalog::node_spec(kind).unwrap();
        let param = &spec.params[spec.param_index(key).unwrap()];
        assert_eq!((param.default, param.fresh), (0.0, Some(1.0)), "{key}");
    }
}
