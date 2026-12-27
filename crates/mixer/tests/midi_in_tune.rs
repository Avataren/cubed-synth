//! Guitars and basses of the General MIDI bank are in tune, softly and hard: a string that goes on
//! touching the frets is shorter than its note, and beside other instruments one hears it.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod midi_bank;

use std::f64::consts::TAU;

use cubed_midi::Message;
use cubed_mixer::midi::{LiveSounds, MidiBank, MidiSynth, SynthOptions};
use midi_bank::{cc, play, RATE};

/// How strong `hz` is in a sound, seen through a window without side lobes that matter.
fn strength(sound: &[f32], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    let n = sound.len() as f64;
    for (i, &x) in sound.iter().enumerate() {
        let at = i as f64 / n * TAU;
        let window = 0.42 - 0.5 * at.cos() + 0.08 * (2.0 * at).cos();
        let (sin, cos) = (i as f64 * hz / f64::from(RATE) * TAU).sin_cos();
        re += x as f64 * window * cos;
        im += x as f64 * window * sin;
    }
    re.hypot(im)
}

/// How far a note is from where it should be, in cents: its first partials, each by its strength.
fn cents_off(sound: &[f32], hz: f64) -> f64 {
    let (mut sum, mut weight) = (0.0, 0.0);
    for partial in 1..=5 {
        let near = |cents: f64| strength(sound, hz * partial as f64 * (cents / 1200.0).exp2());
        // First where it is roughly, then to a cent or two.
        let best = |from: f64, to: f64, step: f64| {
            let steps = ((to - from) / step) as usize;
            (0..=steps)
                .map(|k| from + k as f64 * step)
                .map(|cents| (near(cents), cents))
                .fold((0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a })
        };
        let rough = best(-120.0, 120.0, 12.0).1;
        let (strong, cents) = best(rough - 10.0, rough + 10.0, 2.0);
        sum += strong * cents;
        weight += strong;
    }
    sum / weight
}

fn worst(programs: std::ops::Range<u8>, keys: [u8; 3]) -> Vec<String> {
    let bank = MidiBank::general_midi();
    let mut off = Vec::new();
    for program in programs {
        for key in keys {
            for velocity in [70, 127] {
                let sounds = LiveSounds::new().program(0, (0, 0), program);
                let options = SynthOptions::default();
                let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &options).unwrap();
                let on = Message::NoteOn {
                    channel: 0,
                    key,
                    velocity,
                };
                let start = [cc(0, 91, 0), cc(0, 93, 0), on].map(|m| (0, m));
                let sound = play(&mut synth, 38_400, &start);
                let hz = 440.0 * ((f64::from(key) - 69.0) / 12.0).exp2();
                let cents = cents_off(&sound[9_600..], hz);
                if cents.abs() > 20.0 {
                    off.push(format!(
                        "program {program}, key {key} at {velocity}: {cents:.0} cents"
                    ));
                }
            }
        }
    }
    off
}

#[test]
fn basses_are_in_tune() {
    let off = worst(32..38, [28, 36, 43]);
    assert!(off.is_empty(), "{off:#?}");
}

#[test]
fn guitars_are_in_tune() {
    // (Not the one that plays harmonics, whose partials are its own.)
    let off = worst(24..31, [40, 52, 64]);
    assert!(off.is_empty(), "{off:#?}");
}
