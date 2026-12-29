//! The sets of General MIDI sounds, heard: every program of every synth sounds, is as loud as
//! ours, and those that play a melody play the note that is written.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod midi_bank;

use std::f64::consts::TAU;

use cubed_midi::Message;
use cubed_mixer::midi::{LiveSounds, MidiBank, MidiSet, MidiSynth, SynthOptions};
use midi_bank::{cc, play, RATE};

const SECOND: usize = RATE as usize;

/// A key where the program is at home.
fn home(program: u8) -> u8 {
    match program {
        32..=39 | 43 | 58 | 87 => 40,
        42 | 47 | 57 | 67 | 70 => 48,
        9 | 13 | 72 | 78 => 79,
        24..=31 => 52,
        _ => 60,
    }
}

/// A note of a second, and half a second after it.
fn note(bank: &MidiBank, program: u8, key: u8) -> Vec<f32> {
    let sounds = LiveSounds::new().program(0, (0, 0), program);
    let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
    let on = Message::NoteOn {
        channel: 0,
        key,
        velocity: 100,
    };
    let off = Message::NoteOff {
        channel: 0,
        key,
        velocity: 0,
    };
    let start = [cc(0, 91, 0), cc(0, 93, 0), on].map(|m| (0, m));
    let mut all = start.to_vec();
    all.push((SECOND, off));
    play(&mut synth, SECOND * 3 / 2, &all)
}

/// The loudest 50 ms, in dB.
fn loud(sound: &[f32]) -> f32 {
    let power = |w: &[f32]| w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32;
    let most = sound.chunks(SECOND / 20).map(power).fold(0.0, f32::max);
    10.0 * (most + 1e-12).log10()
}

/// How strong `hz` is in a sound.
fn strength(sound: &[f32], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    let n = sound.len() as f64;
    for (i, &x) in sound.iter().enumerate() {
        let window = 0.5 - 0.5 * (i as f64 / n * TAU).cos();
        let (sin, cos) = (i as f64 * hz / f64::from(RATE) * TAU).sin_cos();
        re += x as f64 * window * cos;
        im += x as f64 * window * sin;
    }
    re.hypot(im)
}

/// How much of a note is on the written key and its octaves, and how much on the other notes of
/// the scale, at most: 1 and more is in tune.
fn in_tune(sound: &[f32], key: u8) -> f64 {
    let sound = &sound[SECOND / 25..SECOND * 3 / 10];
    let of = |semitones: i32| -> f64 {
        let hz = |k: i32| 440.0 * ((k as f64 - 69.0) / 12.0).exp2();
        let octaves = [-12, 0, 12, 24].map(|o| hz(key as i32 + semitones + o));
        octaves.map(|hz| strength(sound, hz)).iter().sum()
    };
    // (A fifth is in many a sound, and a major third in the partials.)
    let others = [1, 2, 3, 5, 6, 8, 9, 10, 11].map(of);
    of(0) / others.into_iter().fold(0.0, f64::max)
}

fn check(set: MidiSet) {
    let (bank, ours) = (set.bank(), MidiBank::general_midi());
    let mut wrong = Vec::new();
    for program in 0..128u8 {
        let key = home(program);
        let name = &bank.program(0, 0, program).unwrap().name;
        let (is, was) = (note(bank, program, key), note(ours, program, key));
        assert!(is.iter().all(|x| x.is_finite()), "{program} {name}");
        let (a, b) = (loud(&is), loud(&was));
        // (An effect is what it is.)
        let most = if program < 112 { 12.0 } else { 24.0 };
        if (a - b).abs() > most {
            wrong.push(format!("{program} {name}: {a:.0} dB, ours {b:.0}"));
        }
        // Fifths and chords, bells and the percussion have no one note.
        let melody = matches!(program, 0..=8 | 10..=12 | 15..=54 | 56..=85 | 87..=92 | 104..=111);
        let tune = in_tune(&is, key);
        if melody && tune < 1.0 {
            wrong.push(format!("{program} {name}: out of tune, {tune:.2}"));
        }
        // What ours holds is held.
        let hold = |s: &[f32]| loud(&s[SECOND * 7 / 10..SECOND]) - loud(s);
        let held = matches!(program, 16..=23 | 40..=44 | 48..=54 | 56..=95 | 109..=111);
        if held && hold(&is) < hold(&was) - 15.0 {
            wrong.push(format!("{program} {name} is not held: {:.0} dB", hold(&is)));
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:#?}", set.name());
}

#[test]
fn adlib() {
    check(MidiSet::AdLib);
}

#[test]
fn sid() {
    check(MidiSet::Sid);
}

#[test]
fn dx7() {
    check(MidiSet::Dx7);
}

#[test]
fn tx81z() {
    check(MidiSet::Tx81z);
}

#[test]
fn cz101() {
    check(MidiSet::Cz101);
}

#[test]
fn juno106() {
    check(MidiSet::Juno106);
}

#[test]
fn prophet5() {
    check(MidiSet::Prophet5);
}
