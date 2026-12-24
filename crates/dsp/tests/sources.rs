//! The sound sources in their clean quality, measured: what must not be in the sound
//! (folding, images, drift, clicks) and what must (levels, slopes, corners). And that
//! nothing a host sends leaves a source broken.

use cubed_dsp::graph::{ModulationSource, ModulationTransformation, ModulationType};
use cubed_dsp::nodes::morph_wavetable::WavetableSynthBank;
use cubed_dsp::nodes::{
    AnalogOscillator, AnalogOscillatorStateUpdate, NoiseGenerator, NoiseType, NoiseUpdate,
    OscillatorState, OscillatorTone, SampleData, Sampler, SamplerLoopMode, SamplerTriggerMode,
    Waveform, WavetableBank, WavetableOscillator, WavetableOscillatorStateUpdate,
};
use cubed_dsp::{AudioNode, Outputs, PortId, PortMap};
use rustc_hash::FxHashMap;
use rustfft::{num_complex::Complex, FftPlanner};
use std::cell::RefCell;
use std::f64::consts::TAU;
use std::rc::Rc;
use std::sync::Arc;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
/// Samples a spectrum is taken of.
const LONG: usize = 1 << 16;

// ---------------------------------------------------------------------------
// Playing a node

/// Plays `node` for `frames`: `inputs` fills each port's block from the frame it
/// starts at.
fn play(
    node: &mut dyn AudioNode,
    frames: usize,
    inputs: &[(PortId, &dyn Fn(usize) -> f32)],
) -> (Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    for (b, (l, r)) in left
        .chunks_mut(BLOCK)
        .zip(right.chunks_mut(BLOCK))
        .enumerate()
    {
        let size = l.len();
        let blocks: Vec<Vec<f32>> = inputs
            .iter()
            .map(|(_, f)| (0..size).map(|i| f(b * BLOCK + i)).collect())
            .collect();
        let mut map: PortMap<Vec<ModulationSource>> = PortMap::default();
        for ((port, _), buffer) in inputs.iter().zip(&blocks) {
            map.insert(
                *port,
                vec![ModulationSource {
                    buffer: &buffer[..],
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }],
            );
        }
        let mut outputs: Outputs = Outputs::default();
        outputs.insert(PortId::AudioOutput0, l);
        outputs.insert(PortId::AudioOutput1, r);
        node.process(&map.as_inputs(), &mut outputs, size);
    }
    (left, right)
}

fn play_note(node: &mut dyn AudioNode, frames: usize, hz: f32) -> (Vec<f32>, Vec<f32>) {
    play(node, frames, &[(PortId::GlobalFrequency, &|_| hz)])
}

fn analog_params(waveform: Waveform) -> AnalogOscillatorStateUpdate {
    AnalogOscillatorStateUpdate {
        id: None,
        phase_mod_amount: 0.0,
        freq_mod_amount: 0.0,
        detune_oct: 0.0,
        detune_semi: 0.0,
        detune_cents: 0.0,
        detune: 0.0,
        hard_sync: false,
        gain: 1.0,
        active: true,
        feedback_amount: 0.0,
        waveform,
        unison_voices: 1,
        spread: 0.0,
        wave_index: 0.0,
    }
}

fn wavetable_params() -> WavetableOscillatorStateUpdate {
    WavetableOscillatorStateUpdate {
        id: None,
        phase_mod_amount: 0.0,
        freq_mod_amount: 0.0,
        detune_oct: 0.0,
        detune_semi: 0.0,
        detune_cents: 0.0,
        detune: 0.0,
        hard_sync: false,
        gain: 1.0,
        active: true,
        feedback_amount: 0.0,
        waveform: 0,
        unison_voices: 1,
        spread: 0.0,
        wavetable_index: 0.0,
    }
}

const CLEAN: OscillatorTone = OscillatorTone {
    quality: 1,
    unison_width: 0.5,
};

fn analog(params: &AnalogOscillatorStateUpdate, tone: OscillatorTone) -> AnalogOscillator {
    let mut banks = FxHashMap::default();
    for w in [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ] {
        banks.insert(w, Arc::new(WavetableBank::new(w, 2048, RATE).unwrap()));
    }
    let mut osc = AnalogOscillator::new(RATE, params.waveform, Arc::new(banks));
    osc.update_params(params);
    osc.set_tone(tone);
    osc
}

fn wavetable(params: &WavetableOscillatorStateUpdate, tone: OscillatorTone) -> WavetableOscillator {
    let bank = Rc::new(RefCell::new(WavetableSynthBank::new(RATE)));
    let mut osc = WavetableOscillator::new(RATE, bank);
    osc.update_params(params);
    osc.set_tone(tone);
    osc
}

fn sampler(frames: Vec<f32>, mode: SamplerLoopMode, start: f32, end: f32) -> Sampler {
    let data = Rc::new(RefCell::new(SampleData::new()));
    data.borrow_mut().load_from_wav(frames, 1, RATE);
    data.borrow_mut().root_note = 69.0;
    let mut sampler = Sampler::new(RATE);
    sampler.set_sample_data(data);
    sampler.set_loop_mode(mode);
    sampler.set_loop_start(start);
    sampler.set_loop_end(end);
    sampler.set_quality(1);
    sampler
}

fn noise(kind: NoiseType, quality: u8, cutoff: f32, voice: usize) -> NoiseGenerator {
    let mut noise = NoiseGenerator::new(RATE);
    noise.update(NoiseUpdate {
        noise_type: kind,
        cutoff: cutoff * RATE,
        gain: 1.0,
        enabled: true,
    });
    noise.set_cutoff_position(cutoff);
    noise.set_quality(quality, voice, 0x1234_5678);
    noise
}

// ---------------------------------------------------------------------------
// Measuring it

/// The power in each bin (`RATE / x.len()` apart) of a sound whose partials are in
/// whole bins.
fn powers(x: &[f32]) -> Vec<f64> {
    let mut bins: Vec<Complex<f64>> = x.iter().map(|v| Complex::new(*v as f64, 0.0)).collect();
    FftPlanner::new()
        .plan_fft_forward(x.len())
        .process(&mut bins);
    let scale = 2.0 / (x.len() as f64).powi(2);
    bins[..x.len() / 2]
        .iter()
        .map(|b| b.norm_sqr() * scale)
        .collect()
}

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-30).log10()
}

fn level(x: &[f32]) -> f64 {
    db(x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64)
}

/// A frequency near `hz` whose period fits a spectrum: its bin, and it in Hz.
fn in_a_bin(hz: f32) -> (usize, f32) {
    let bin = (hz * LONG as f32 / RATE) as usize | 1;
    (bin, bin as f32 * RATE / LONG as f32)
}

/// What is not at a multiple of `bin`, up to 18 kHz, in dB below the whole.
fn off_the_partials(x: &[f32], bin: usize) -> f64 {
    let powers = powers(x);
    let heard = (18_000.0 * LONG as f32 / RATE) as usize;
    let off: f64 = (1..heard).filter(|i| i % bin != 0).map(|i| powers[i]).sum();
    db(off / powers.iter().sum::<f64>())
}

/// The noise power per Hz around `hz`, in dB.
fn density(x: &[f32], hz: f64) -> f64 {
    let size = 1 << 13;
    let bin = RATE as f64 / size as f64;
    let (from, to) = ((hz / 1.1 / bin) as usize, (hz * 1.1 / bin).ceil() as usize);
    let mut sum = 0.0;
    for part in x.chunks_exact(size) {
        let windowed: Vec<f32> = part
            .iter()
            .enumerate()
            .map(|(i, v)| v * (0.5 - 0.5 * (TAU * i as f64 / size as f64).cos()) as f32)
            .collect();
        sum += powers(&windowed)[from..to].iter().sum::<f64>();
    }
    db(sum / ((to - from) * (x.len() / size)) as f64)
}

// ---------------------------------------------------------------------------
// Oscillators

#[test]
fn a_clean_wave_has_its_partials_and_nothing_else() {
    // The classic saw is at -41, -47, -50 and -54 dB here.
    for hz in [220.0, 880.0, 1760.0, 3520.0] {
        let (bin, hz) = in_a_bin(hz);
        for waveform in [
            Waveform::Sine,
            Waveform::Saw,
            Waveform::Square,
            Waveform::Triangle,
        ] {
            let mut osc = analog(&analog_params(waveform), CLEAN);
            play_note(&mut osc, 1024, hz);
            let (out, _) = play_note(&mut osc, LONG, hz);
            let off = off_the_partials(&out, bin);
            assert!(off < -75.0, "{waveform:?} at {hz} Hz: {off:.1} dB");
        }
        let mut osc = wavetable(&wavetable_params(), CLEAN);
        play_note(&mut osc, 1024, hz);
        let (out, _) = play_note(&mut osc, LONG, hz);
        let off = off_the_partials(&out, bin);
        assert!(off < -100.0, "wavetable at {hz} Hz: {off:.1} dB");
    }
}

#[test]
fn bending_the_phase_of_a_bright_wave_does_not_fold() {
    // A saw modulated 4 radians deep by a sine of its own pitch: the partials stay
    // multiples of it, and what is anywhere else has folded. (The classic one: -22 dB.)
    let (bin, hz) = in_a_bin(440.0);
    let sine = |i: usize| (TAU * ((i * bin) % LONG) as f64 / LONG as f64).sin() as f32;
    let mut params = analog_params(Waveform::Saw);
    params.phase_mod_amount = 4.0;
    let mut osc = analog(&params, CLEAN);
    let inputs: [(PortId, &dyn Fn(usize) -> f32); 2] = [
        (PortId::GlobalFrequency, &|_| hz),
        (PortId::PhaseMod, &sine),
    ];
    let (out, _) = play(&mut osc, 2 * LONG, &inputs);
    let off = off_the_partials(&out[LONG..], bin);
    assert!(off < -90.0, "{off:.1} dB");
}

#[test]
fn full_feedback_stays_a_note() {
    // The classic oscillator turns to noise from about 0.9 on (-38 dB here, and -10 dB
    // with what is above 18 kHz).
    let (bin, hz) = in_a_bin(440.0);
    let mut params = analog_params(Waveform::Sine);
    params.feedback_amount = 1.0;
    let mut osc = analog(&params, CLEAN);
    play_note(&mut osc, 8192, hz);
    let (out, _) = play_note(&mut osc, LONG, hz);
    let off = off_the_partials(&out, bin);
    assert!(off < -65.0, "{off:.1} dB");
}

#[test]
fn unison_is_as_loud_as_one_voice_from_its_first_moment() {
    for voices in [1, 2, 3, 5, 8, 10] {
        let mut params = analog_params(Waveform::Saw);
        params.unison_voices = voices;
        params.spread = 25.0;
        let mut osc = analog(&params, CLEAN);
        let (left, right) = play_note(&mut osc, RATE as usize * 3, 220.0);
        let both: Vec<f32> = left.iter().chain(&right).copied().collect();
        // One voice of the classic oscillator: 3 dB under a saw of a mono source.
        let mean = level(&both);
        assert!((mean + 3.9).abs() < 0.5, "{voices} voices: {mean:.2} dB");
        assert!(
            (level(&left) - level(&right)).abs() < 0.5,
            "{voices} voices lean to a side"
        );
        let start = level(&left[..2400]).max(level(&right[..2400]));
        assert!(
            start < mean + 3.0,
            "{voices} voices start at {start:.2} dB, a burst over {mean:.2}"
        );
    }
}

#[test]
fn neither_side_of_a_wide_unison_is_the_sharp_one() {
    for voices in 2..=10 {
        let mut params = analog_params(Waveform::Sine);
        params.unison_voices = voices;
        params.spread = 100.0;
        let wide = OscillatorTone {
            quality: 1,
            unison_width: 1.0,
        };
        let mut osc = analog(&params, wide);
        let (left, right) = play_note(&mut osc, 1 << 17, 2000.0);
        let centre = |x: &[f32]| {
            let powers = powers(x);
            let sum: f64 = powers.iter().sum();
            let hz = RATE as f64 / x.len() as f64;
            let mean = powers.iter().enumerate().map(|(i, p)| i as f64 * p);
            mean.sum::<f64>() / sum * hz
        };
        let cents = 1200.0 * (centre(&left) / centre(&right)).log2();
        // Two or three voices have one to a side; the classic unison is 47 cents apart
        // even with ten.
        let limit = match voices {
            2 | 3 => 101.0,
            6 | 7 => 12.0,
            _ => 4.0,
        };
        assert!(cents.abs() < limit, "{voices} voices: {cents:.1} cents");
    }
}

#[test]
fn width_goes_from_one_point_to_both_sides() {
    let mut params = analog_params(Waveform::Saw);
    params.unison_voices = 5;
    params.spread = 20.0;
    for quality in [0, 1] {
        let apart = |unison_width: f32| {
            let mut osc = analog(
                &params,
                OscillatorTone {
                    quality,
                    unison_width,
                },
            );
            let (left, right) = play_note(&mut osc, 48_000, 220.0);
            let side: Vec<f32> = left.iter().zip(&right).map(|(l, r)| l - r).collect();
            level(&side) - level(&left)
        };
        assert!(apart(0.0) < -100.0, "quality {quality}: mono");
        assert!(apart(0.5) > -20.0 && apart(1.0) > apart(0.5) + 3.0);
    }
}

#[test]
fn a_small_edit_of_the_spread_is_heard() {
    // It used to be dropped unless the spread moved by more than half a cent in a
    // block, so a slow turn of the knob did nothing at all.
    let mut params = analog_params(Waveform::Saw);
    params.unison_voices = 2;
    params.spread = 20.0;
    let mut table = wavetable_params();
    table.unison_voices = 2;
    table.spread = 20.0;
    for quality in [0, 1] {
        let tone = OscillatorTone { quality, ..CLEAN };
        let mut edited = analog(&params, tone);
        let mut same = analog(&params, tone);
        let mut edited_table = wavetable(&table, tone);
        let mut same_table = wavetable(&table, tone);
        for step in 0..20 {
            let spread = 20.0 + 0.4 * step as f32;
            edited.update_params(&AnalogOscillatorStateUpdate {
                spread,
                ..params.clone()
            });
            edited_table.update_params(&WavetableOscillatorStateUpdate {
                spread,
                ..table.clone()
            });
            for osc in [&mut edited, &mut same] {
                play_note(osc, BLOCK, 440.0);
            }
            for osc in [&mut edited_table, &mut same_table] {
                play_note(osc, BLOCK, 440.0);
            }
        }
        // Half a second on, the voices of the edited one have drifted further apart.
        let differ = |a: &mut dyn AudioNode, b: &mut dyn AudioNode| {
            let (a, _) = play_note(a, 24_000, 440.0);
            let (b, _) = play_note(b, 24_000, 440.0);
            let rest: Vec<f32> = a.iter().zip(&b).map(|(a, b)| a - b).collect();
            level(&rest) - level(&a)
        };
        assert!(differ(&mut edited, &mut same) > -20.0);
        assert!(differ(&mut edited_table, &mut same_table) > -20.0);
    }
}

#[test]
fn a_block_of_an_edit_glides() {
    // The gain of a playing note goes from 0.50 to 0.54 between two blocks, as it does
    // when a host turns the knob: the wave must not step.
    let mut params = analog_params(Waveform::Sine);
    params.gain = 0.5;
    let mut table = wavetable_params();
    table.gain = 0.5;
    for quality in [0, 1] {
        let tone = OscillatorTone { quality, ..CLEAN };
        let mut pairs: Vec<[Box<dyn AudioNode>; 2]> = Vec::new();
        let (a, mut b) = (analog(&params, tone), analog(&params, tone));
        play_note(&mut b, 4 * BLOCK, 440.0);
        params.gain = 0.54;
        b.update_params(&params);
        params.gain = 0.5;
        pairs.push([Box::new(a), Box::new(b)]);
        let (a, mut b) = (wavetable(&table, tone), wavetable(&table, tone));
        play_note(&mut b, 4 * BLOCK, 440.0);
        table.gain = 0.54;
        b.update_params(&table);
        table.gain = 0.5;
        pairs.push([Box::new(a), Box::new(b)]);
        for [mut same, mut edited] in pairs {
            play_note(&mut *same, 4 * BLOCK, 440.0);
            let (same, _) = play_note(&mut *same, BLOCK, 440.0);
            let (edited, _) = play_note(&mut *edited, BLOCK, 440.0);
            for (i, (a, b)) in same.iter().zip(&edited).enumerate() {
                let gain = 1.0 + 0.08 * (i + 1) as f32 / BLOCK as f32;
                assert!((a * gain - b).abs() < 1e-4, "at sample {i}: {a} {b}");
            }
        }
    }
}

#[test]
fn a_patch_that_asks_for_too_many_voices_gets_all_there_are() {
    let mut most = analog_params(Waveform::Saw);
    most.unison_voices = 16;
    most.spread = 10.0;
    let mut table = wavetable_params();
    table.unison_voices = 16;
    table.spread = 10.0;
    for quality in [0, 1] {
        let tone = OscillatorTone { quality, ..CLEAN };
        let expected = play_note(&mut analog(&most, tone), 512, 220.0);
        let expected_table = play_note(&mut wavetable(&table, tone), 512, 220.0);
        let too_many = AnalogOscillatorStateUpdate {
            unison_voices: 4_000_000_000,
            ..most.clone()
        };
        let too_many_table = WavetableOscillatorStateUpdate {
            unison_voices: 4_000_000_000,
            ..table.clone()
        };
        assert_eq!(
            play_note(&mut analog(&too_many, tone), 512, 220.0),
            expected
        );
        assert_eq!(
            play_note(&mut wavetable(&too_many_table, tone), 512, 220.0),
            expected_table
        );
        // And while it plays.
        let mut osc = analog(&analog_params(Waveform::Saw), tone);
        play_note(&mut osc, 512, 220.0);
        osc.update_params(&too_many);
        let (out, _) = play_note(&mut osc, 512, 220.0);
        assert!(out.iter().all(|v| v.is_finite()));
    }
}

#[test]
fn a_state_without_a_quality_is_the_classic_sound() {
    let mut json = serde_json::to_value(analog_params(Waveform::Saw)).unwrap();
    let old: OscillatorState<AnalogOscillatorStateUpdate> =
        serde_json::from_value(json.clone()).unwrap();
    assert_eq!(
        old.tone,
        OscillatorTone {
            quality: 0,
            unison_width: 1.0
        }
    );
    json["quality"] = 1.into();
    json["unison_width"] = 0.25.into();
    let new: OscillatorState<AnalogOscillatorStateUpdate> =
        serde_json::from_value(json.clone()).unwrap();
    assert_eq!((new.tone.quality, new.tone.unison_width), (1, 0.25));
    assert_eq!(new.params.waveform, Waveform::Saw);
    assert_eq!(serde_json::to_value(&new).unwrap(), json);

    // A host that only knows the old parameters does not take the quality away.
    let mut osc = analog(&new.params, new.tone);
    let expected = play_note(&mut analog(&new.params, new.tone), 1024, 440.0);
    osc.update_params(&new.params);
    assert_eq!(play_note(&mut osc, 1024, 440.0), expected);
}

// ---------------------------------------------------------------------------
// Sampler

/// `cycles` of a sine over `frames`.
fn sine(cycles: usize, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| 0.5 * (TAU * ((i * cycles) % frames) as f64 / frames as f64).sin() as f32)
        .collect()
}

/// How far `x` is from a sine of `hz` that starts at phase 0 at its first sample.
fn off_a_sine(x: &[f32], hz: f64, first: usize) -> f64 {
    let rest: Vec<f32> = x
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let cycles = (hz * (first + i) as f64 / RATE as f64).fract();
            (*v as f64 - 0.5 * (TAU * cycles).sin()) as f32
        })
        .collect();
    level(&rest) - level(x)
}

#[test]
fn a_long_loop_stays_in_tune() {
    // Ten seconds of a tone, looped, played at pitches that are no simple ratio: after
    // 20 s it is still at the phase it should have. (With the classic playhead the last
    // pitch is 25 cents flat within the first pass.)
    let mut sampler = sampler(sine(4000, 480_000), SamplerLoopMode::Loop, 0.0, 1.0);
    for note in [469.0f32, 311.0, 73.0] {
        sampler.reset();
        let (out, _) = play_note(&mut sampler, 960_000, note);
        let hz = 400.0 * note as f64 / 440.0;
        let from = 960_000 - 4800;
        let off = off_a_sine(&out[from..], hz, from);
        assert!(off < -60.0, "{note} Hz: {off:.1} dB");
    }
}

#[test]
fn a_sample_between_its_frames_has_no_images_and_an_octave_up_does_not_fold() {
    // A tone at 15 kHz, played at 0.7 and at 2 times its speed. Straight lines between
    // the frames leave an image 14 dB down; at twice the speed it belongs at 30 kHz,
    // which is nowhere.
    let tone = |ratio: f32| {
        let mut sampler = sampler(sine(150_000, 480_000), SamplerLoopMode::Loop, 0.0, 1.0);
        let (out, _) = play_note(&mut sampler, 24_000, 440.0 * ratio);
        out
    };
    let slow = tone(0.7);
    let off = off_a_sine(&slow[4800..], 15_000.0 * 0.7, 4800);
    assert!(off < -60.0, "{off:.1} dB");
    let fast = level(&tone(2.0)[4800..]);
    assert!(fast < -70.0, "{fast:.1} dB");
}

#[test]
fn loops_turn_and_join_where_they_should() {
    // A triangle of 200 frames up, played back and forth, is a triangle of 199 steps
    // each way for ever; its corners are the kernel's to round.
    let ramp: Vec<f32> = (0..200).map(|i| i as f32 / 199.0).collect();
    let mut bounce = sampler(ramp.clone(), SamplerLoopMode::PingPong, 0.0, 1.0);
    let ratio = 0.37f64;
    let (out, _) = play_note(&mut bounce, 48_000, (440.0 * ratio) as f32);
    let ratio = (440.0 * ratio) as f32 as f64 / 440.0;
    for (i, v) in out.iter().enumerate().skip(1000) {
        let at = (i as f64 * ratio) % 398.0;
        let at = if at > 199.0 { 398.0 - at } else { at };
        if (12.0..187.0).contains(&at) {
            assert!((*v as f64 - at / 199.0).abs() < 2e-3, "sample {i}");
        }
    }
    // A plain loop plays nothing but itself; with its attack, what comes before it is
    // heard once.
    let mut frames = vec![0.0f32; 9_600];
    frames.extend(sine(400, 9_600));
    let mut only = sampler(frames.clone(), SamplerLoopMode::Loop, 0.5, 1.0);
    let (out, _) = play_note(&mut only, 48_000, 440.0);
    assert!(off_a_sine(&out[4800..], 2000.0, 4800) < -60.0);
    let mut attack = sampler(frames, SamplerLoopMode::AttackLoop, 0.5, 1.0);
    let (out, _) = play_note(&mut attack, 48_000, 440.0);
    assert!(level(&out[..9_500]) < -90.0);
    assert!(off_a_sine(&out[9_700..], 2000.0, 9_700) < -60.0);
}

/// The largest step from one sample to the next.
fn step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn a_sample_starts_at_once_and_ends_and_restarts_without_a_click() {
    // A bass note that is cut off in mid-swing: 100 Hz moves 0.0066 a sample.
    let frames: Vec<f32> = sine(100, 48_000)[..10_150].to_vec();
    let gate = |i: usize| if i % 4000 < 3000 { 1.0 } else { 0.0 };
    for trigger in [SamplerTriggerMode::Gate, SamplerTriggerMode::OneShot] {
        let mut sampler = sampler(frames.clone(), SamplerLoopMode::Off, 0.0, 1.0);
        sampler.set_trigger_mode(trigger);
        let (out, _) = play(&mut sampler, 20_000, &[(PortId::GlobalGate, &gate)]);
        assert!(
            (out[100] - frames[100]).abs() < 1e-3,
            "no fade at the start"
        );
        let worst = step(&out);
        assert!(worst < 0.02, "{trigger:?}: a step of {worst}");
    }
    // Free running it plays once and is over: silence, not the last frame for ever.
    let mut sampler = sampler(frames, SamplerLoopMode::Off, 0.0, 1.0);
    sampler.set_trigger_mode(SamplerTriggerMode::FreeRunning);
    let (out, _) = play(&mut sampler, 20_000, &[]);
    assert!(step(&out) < 0.02 && out[10_200..].iter().all(|v| *v == 0.0));
}

// ---------------------------------------------------------------------------
// Noise

#[test]
fn pink_and_brown_fall_as_they_should_up_to_the_top() {
    // The classic ones rise again to where they started, at 12 and 24 kHz.
    let octaves = [100.0, 200.0, 800.0, 3200.0, 12_000.0, 20_000.0];
    for (kind, slope) in [
        (NoiseType::White, 0.0),
        (NoiseType::Pink, -3.01),
        (NoiseType::Brownian, -6.02),
    ] {
        let (out, _) = play(&mut noise(kind, 1, 1.0, 0), 1 << 19, &[]);
        let first = density(&out, octaves[0]);
        for hz in &octaves[1..] {
            // Brown noise bends up a little near Nyquist, as any sampled one does.
            let slack = if *hz > 10_000.0 { 3.5 } else { 1.2 };
            let expected = slope * (hz / octaves[0]).log2();
            let got = density(&out, *hz) - first;
            assert!(
                (got - expected).abs() < slack,
                "{kind:?} at {hz} Hz: {got:.1} dB, not {expected:.1}"
            );
        }
        let level = level(&out);
        assert!((-13.0..-4.0).contains(&level), "{kind:?}: {level:.1} dB");
    }
}

#[test]
fn the_noise_cutoff_is_where_it_says() {
    let open = play(&mut noise(NoiseType::White, 1, 1.0, 0), 1 << 19, &[]).0;
    for cutoff in [0.5f32, 0.7, 0.9] {
        let hz = 20.0 * 1000f64.powf(cutoff as f64);
        let (out, _) = play(&mut noise(NoiseType::White, 1, cutoff, 0), 1 << 19, &[]);
        let down = density(&out, hz) - density(&open, hz);
        assert!((down + 3.0).abs() < 0.6, "{hz:.0} Hz: {down:.2} dB");
    }
}

#[test]
fn every_voice_and_side_has_noise_of_its_own() {
    let same = |a: &[f32], b: &[f32]| {
        let dot = |x: &[f32], y: &[f32]| -> f64 {
            x.iter().zip(y).map(|(x, y)| *x as f64 * *y as f64).sum()
        };
        dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
    };
    let voices: Vec<Vec<f32>> = (0..4)
        .flat_map(|v| {
            let (l, r) = play(&mut noise(NoiseType::White, 1, 1.0, v), 48_000, &[]);
            [l, r]
        })
        .collect();
    for a in 0..voices.len() {
        for b in 0..a {
            let same = same(&voices[a], &voices[b]);
            assert!(same.abs() < 0.03, "{a} and {b}: {same:.3}");
        }
    }
    // And the same one every time it is built.
    let again = play(&mut noise(NoiseType::White, 1, 1.0, 1), 48_000, &[]).0;
    assert_eq!(again, voices[2]);
}

// ---------------------------------------------------------------------------
// All of them

#[test]
fn nothing_an_input_sends_stays_in_a_source() {
    let build = |quality: u8| -> Vec<Box<dyn AudioNode>> {
        let tone = OscillatorTone { quality, ..CLEAN };
        let mut nodes: Vec<Box<dyn AudioNode>> = Vec::new();
        for (voices, feedback) in [(1, 0.0), (1, 0.4), (9, 0.0), (9, 0.4)] {
            let mut params = analog_params(Waveform::Saw);
            params.unison_voices = voices;
            params.feedback_amount = feedback;
            params.phase_mod_amount = 1.0;
            params.spread = 20.0;
            nodes.push(Box::new(analog(&params, tone)));
            let mut params = wavetable_params();
            params.unison_voices = voices;
            params.feedback_amount = feedback;
            params.phase_mod_amount = 1.0;
            params.spread = 20.0;
            nodes.push(Box::new(wavetable(&params, tone)));
        }
        for mode in [
            SamplerLoopMode::Loop,
            SamplerLoopMode::PingPong,
            SamplerLoopMode::AttackLoop,
        ] {
            let mut sampler = sampler(sine(100, 4800), mode, 0.25, 0.75);
            sampler.set_quality(quality);
            nodes.push(Box::new(sampler));
        }
        for kind in [NoiseType::White, NoiseType::Pink, NoiseType::Brownian] {
            nodes.push(Box::new(noise(kind, quality, 0.9, 0)));
        }
        nodes
    };
    let ports = [
        PortId::GlobalFrequency,
        PortId::FrequencyMod,
        PortId::PhaseMod,
        PortId::DetuneMod,
        PortId::FeedbackMod,
        PortId::ModIndex,
        PortId::WavetableIndex,
        PortId::CutoffMod,
    ];
    for quality in [0, 1] {
        for (index, mut node) in build(quality).into_iter().enumerate() {
            for port in ports {
                for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30] {
                    let hit = |i: usize| if i % 50 == 3 { bad } else { 0.1 };
                    play(&mut *node, 2 * BLOCK, &[(port, &hit)]);
                    let (l, r) = play_note(&mut *node, 20 * BLOCK, 440.0);
                    let tail = &l[4 * BLOCK..];
                    assert!(
                        tail.iter().chain(&r[4 * BLOCK..]).all(|v| v.is_finite()),
                        "node {index}, quality {quality}: {port:?} at {bad} stays"
                    );
                    assert!(
                        level(tail) > -60.0,
                        "node {index}, quality {quality}: silent after {port:?} at {bad}"
                    );
                }
            }
        }
    }
}
