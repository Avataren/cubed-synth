//! What the TX81Z needs of the player, and how its sounds hold.

#[path = "common/midi_bank.rs"]
mod midi_bank;

use cubed_midi::Message;
use cubed_mixer::midi::{classic_bank, LiveSounds, MidiSynth, SynthOptions};
use midi_bank::{bank, cc, cents, frequency, play, synth, RATE};
use serde_json::{json, Value};

fn on(key: u8) -> Message {
    Message::NoteOn {
        channel: 0,
        key,
        velocity: 127,
    }
}

fn off(key: u8) -> Message {
    Message::NoteOff {
        channel: 0,
        key,
        velocity: 64,
    }
}

/// A sine as a program with these options.
fn tone(options: Value) -> MidiSynth {
    let mut program = json!({"program": 0, "patch": "tone"});
    let options = options.as_object().unwrap().clone();
    program.as_object_mut().unwrap().extend(options);
    let bank = bank(json!([program]), json!([]));
    synth(&bank, 1, &SynthOptions::default())
}

fn semitone(sound: &[f32], from: usize) -> f64 {
    cents(frequency(&sound[from..from + 1_200], RATE), 0.0) / 100.0
}

#[test]
fn a_program_bends_as_far_as_it_says_until_a_song_says_how_far() {
    let wheel = |value: i16| Message::PitchBend { channel: 0, value };
    for (options, own) in [
        (json!({}), 2.0),
        (json!({"bend": 7}), 7.0),
        (json!({"bend": 0}), 0.0),
    ] {
        let mut synth = tone(options);
        let mut messages = vec![(0, on(57)), (6_000, wheel(-8_192))];
        messages.extend([(101, 0), (100, 0), (6, 12)].map(|(c, v)| (24_000, cc(0, c, v))));
        let sound = play(&mut synth, 48_000, &messages);
        for (at, bent) in [(4_000, 0.0), (20_000, own), (44_000, 12.0)] {
            let is = semitone(&sound, at);
            assert!((is - 57.0 + bent).abs() < 0.05, "{own} at {at}: {is}");
        }
    }
}

#[test]
fn a_program_says_which_notes_glide() {
    // The second note struck after the first was let go, and while it is held.
    for (mono, glides, apart, together) in [
        (true, "mono", true, true),
        (true, "held", false, true),
        (false, "all", true, true),
        (false, "held", false, false),
        (false, "mono", false, false),
    ] {
        for (held, meant) in [(false, apart), (true, together)] {
            let options = json!({"mono": mono, "glide": 0.4, "glides": glides});
            let mut synth = tone(options);
            let release = if held { 24_010 } else { 23_000 };
            let mut messages = vec![(0, on(57)), (24_000, on(69)), (release, off(57))];
            messages.sort_by_key(|m| m.0);
            let sound = play(&mut synth, 60_000, &messages);
            let (early, late) = (semitone(&sound, 28_000), semitone(&sound, 57_000));
            assert!((late - 69.0).abs() < 0.05, "{glides} {held}: {late}");
            let glided = early < 68.0;
            assert_eq!(glided, meant, "{glides}, mono {mono}, held {held}: {early}");
        }
    }
}

/// How far the level falls between two moments that are both louder, in dB.
fn dip(levels: &[f32]) -> f32 {
    let peak = |of: &[f32]| of.iter().copied().fold(f32::MIN, f32::max);
    (1..levels.len() - 1)
        .map(|i| peak(&levels[..i]).min(peak(&levels[i + 1..])) - levels[i])
        .fold(0.0, f32::max)
}

/// Two carriers a few cents apart sway together and against each other. Of the same loudness
/// they would be silent once in every sway, which a held note must not be.
#[test]
fn no_held_note_beats_down_to_nothing() {
    let bank = classic_bank("tx81z").unwrap().unwrap();
    const STEP: usize = 4_800;
    for (i, program) in bank.programs().iter().enumerate() {
        // The sea comes and goes, the coin is a square wave of two notes, and arpeggios have rests.
        let moving = ["Shore", "Coin Door", "Loom of Wood", "Night Gallop"];
        if moving.contains(&program.name.as_str()) {
            continue;
        }
        for key in [48, 60, 72] {
            let sounds = LiveSounds::new().program(0, program.banks[0], program.program);
            let options = SynthOptions::default();
            let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &options).unwrap();
            let start = [cc(0, 91, 0), cc(0, 93, 0), on(key)].map(|m| (0, m));
            let sound = play(&mut synth, 6 * 48_000, &start);
            let levels: Vec<f32> = sound[2 * STEP..]
                .as_chunks::<STEP>()
                .0
                .iter()
                .map(|x| 10.0 * (x.iter().map(|x| x * x).sum::<f32>() / STEP as f32 + 1e-9).log10())
                .collect();
            let dip = dip(&levels);
            assert!(dip < 7.5, "{i} {} at {key}: {dip:.1} dB", program.name);
        }
    }
}
