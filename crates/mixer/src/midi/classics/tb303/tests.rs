//! The instrument played by keys: one voice that remembers.

use cubed_dsp::Beat;
use cubed_midi::Message;
use serde_json::json;

use super::super::super::{LiveSounds, MidiSynth, SynthOptions, BLOCK};
use super::super::Voice;
use super::TB303;
use crate::source::{Source, SourceEvent};
use crate::synth::SynthSource;

const RATE: f32 = 48_000.0;
/// A sixteenth at 125 beats a minute.
const STEP: usize = 5_760;

/// Plays keys of (step, steps, key, velocity) with a panel and gives the sound, a slice a step.
fn play(panel: serde_json::Value, keys: &[(f32, f32, u8, u8)], steps: usize) -> Vec<Vec<f32>> {
    turned(panel, &[], keys, steps)
}

/// The same with controllers turned before the first key.
fn turned(
    panel: serde_json::Value,
    controllers: &[(u8, u8)],
    keys: &[(f32, f32, u8, u8)],
    steps: usize,
) -> Vec<Vec<f32>> {
    let voice = Voice {
        name: "Panel".into(),
        voice: panel,
    };
    let bank = TB303.bank_of_voices("Test", &[voice]).unwrap();
    let sounds = LiveSounds::new().program(0, (0, 0), 0);
    let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
    for &(controller, value) in controllers {
        let channel = 0;
        synth.message(
            0,
            Message::ControlChange {
                channel,
                controller,
                value,
            },
        );
    }
    let mut events = Vec::new();
    for (at, long, key, velocity) in keys {
        let frame = |steps: f32| (steps * STEP as f32) as usize;
        let (channel, key, velocity) = (0, *key, *velocity);
        let (on, off) = (frame(*at), frame(at + long));
        events.push((
            on,
            Message::NoteOn {
                channel,
                key,
                velocity,
            },
        ));
        events.push((
            off,
            Message::NoteOff {
                channel,
                key,
                velocity,
            },
        ));
    }
    events.sort_by_key(|(at, _)| *at);
    let (mut out, mut next) = (Vec::new(), events.into_iter().peekable());
    while out.len() < steps * STEP {
        while let Some((at, message)) = next.next_if(|(at, _)| *at < out.len() + BLOCK) {
            synth.message(at - out.len(), message);
        }
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        synth.render(&mut left, &mut right);
        out.extend(left);
        assert!(synth.voices() <= 1, "two voices of an instrument with one");
    }
    let steps = out.as_chunks::<STEP>().0;
    steps.iter().map(|step| step.to_vec()).collect()
}

fn db(x: &[f32]) -> f32 {
    10.0 * (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).log10()
}

/// The level of the changes from sample to sample: the higher partials.
fn bright(x: &[f32]) -> f32 {
    let steep: Vec<f32> = x.windows(3).map(|w| w[0] - 2.0 * w[1] + w[2]).collect();
    db(&steep)
}

/// A key's note is short, so the voice is let go before the next: what the accents left in the
/// circuit is there all the same.
#[test]
fn a_note_after_accents_is_brighter_than_one_after_plain_notes() {
    let panel = json!({ "resonance": 3, "env_mod": 0, "accent": 10, "cutoff": 3 });
    let row = |velocity: u8| {
        let key = |i: usize| (i as f32, 0.55, 36, if i < 4 { velocity } else { 90 });
        play(panel.clone(), &(0..5).map(key).collect::<Vec<_>>(), 5)
    };
    let (plain, accents) = (row(90), row(120));
    assert!(db(&accents[0]) > db(&plain[0]) + 5.0);
    // The first accent opens the filter less than the third.
    let (first, third) = (bright(&accents[0][..3_000]), bright(&accents[2][..3_000]));
    println!("bright: first accent {first}, third {third}");
    assert!(third > first + 0.4, "{first} {third}");
    let (after, usual) = (bright(&accents[4][..3_000]), bright(&plain[4][..3_000]));
    println!("bright: plain after accents {after}, after plain notes {usual}");
    assert!(after > usual + 3.0, "{after} {usual}");
}

/// Of two notes that overlap the second has no start of its own, but it has its own accent.
#[test]
fn a_note_under_a_held_one_slides_and_has_its_own_accent() {
    let panel = json!({ "accent": 9, "env_mod": 3 });
    let two = |velocity: u8| {
        let keys = [(0.0, 1.1, 36, 90), (1.0, 0.6, 39, velocity)];
        play(panel.clone(), &keys, 2)
    };
    let (plain, accent) = (two(90), two(120));
    let louder = db(&accent[1][..3_000]) - db(&plain[1][..3_000]);
    println!("a tied accent is {louder} dB louder");
    assert!(louder > 2.0, "{louder}");
    // Up to the slide they are the same.
    assert!((db(&accent[0][..5_000]) - db(&plain[0][..5_000])).abs() < 0.01);
}

/// The resonance's controller turned up all the way is the instrument's knob turned up, which rings
/// and does not sing: no sound may grow by it as one that sings would, by 12 dB and more.
#[test]
fn the_resonance_controller_does_not_make_it_sing() {
    let panel = json!({ "cutoff": 2.5, "resonance": 9.5, "env_mod": 8, "decay": 4.5 });
    let key = |i: usize| (i as f32, 0.55, 36, if i % 4 == 1 { 120 } else { 90 });
    let keys: Vec<_> = (0..8).map(key).collect();
    let level = |value: u8| db(&turned(panel.clone(), &[(71, value)], &keys, 8).concat());
    let (rest, full) = (level(64), level(127));
    println!("at rest {rest} dB, turned up {full} dB");
    assert!((full - rest).abs() < 3.0, "{rest} {full}");
}

/// The brightness controller has all of the instrument's knob, wherever a sound has set it.
#[test]
fn the_brightness_controller_goes_from_end_to_end() {
    let at = |cutoff: f32, value: u8| {
        let panel = json!({ "cutoff": cutoff, "env_mod": 0, "resonance": 3 });
        bright(&turned(panel, &[(74, value)], &[(0.0, 3.0, 36, 90)], 3).concat())
    };
    for (value, end) in [(0, 0.0), (127, 10.0)] {
        let (low, high, there) = (at(2.0, value), at(8.0, value), at(end, 64));
        println!("{value}: {low} {high}, the knob at {end}: {there}");
        assert!((low - there).abs() < 0.5 && (high - there).abs() < 0.5);
    }
}

/// A sound opened by itself, as an editor plays it, behaves as it does in a song: it slides, its
/// accents pile up, and a plain note after them is brighter.
#[test]
fn a_patch_played_alone_slides_and_remembers_its_accents_too() {
    let panel = json!({ "cutoff": 3, "resonance": 8, "env_mod": 2, "accent": 9 });
    let voice = Voice {
        name: "Panel".into(),
        voice: panel.clone(),
    };
    let bank = TB303.bank_of_voices("Test", &[voice]).unwrap();
    let patch = bank.song_patch(&bank.programs()[0]);
    // Four accents, a plain note, one that runs into the next an octave up, and rest.
    let keys = [
        (0.0, 0.55, 36, 120),
        (1.0, 0.55, 36, 120),
        (2.0, 0.55, 36, 120),
        (3.0, 0.55, 36, 120),
        (4.0, 0.55, 36, 90),
        (5.0, 1.12, 36, 90),
        (6.0, 0.55, 48, 90),
    ];
    let mut alone = SynthSource::from_patch(&patch, RATE).unwrap();
    let mut out = Vec::new();
    for block in 0..7 * STEP / BLOCK {
        let now = block * BLOCK;
        for &(at, long, note, velocity) in &keys {
            let due = |steps: f32| (now..now + BLOCK).contains(&((steps * STEP as f32) as usize));
            if due(at + long) {
                alone.event(SourceEvent::NoteOff { note });
            }
            if due(at) {
                alone.event(SourceEvent::NoteOn {
                    note,
                    velocity: velocity as f32 / 127.0,
                    duration: 0,
                });
            }
        }
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        alone.render(&mut left, &mut right);
        out.extend(left);
    }
    let song = play(panel, &keys, 7);
    let measure = |step: &[f32]| (db(&step[..3_000]), bright(&step[..3_000]));
    let alone: Vec<_> = out
        .as_chunks::<STEP>()
        .0
        .iter()
        .map(|s| measure(s))
        .collect();
    let song: Vec<_> = song.iter().map(|s| measure(s)).collect();
    println!("alone {alone:.1?}\nsong  {song:.1?}");
    let off = alone[0].0 - song[0].0;
    for (a, s) in alone.iter().zip(&song) {
        // (The oscillator never stops, so where in its period a note finds it differs, and with it
        // how much of the first bright moment is heard.)
        assert!((a.0 - s.0 - off).abs() < 1.5, "{a:?} {s:?}");
        assert!((a.1 - s.1 - off).abs() < 3.5, "{a:?} {s:?}");
    }
}

/// The patterns of the list go at the song's tempo, whatever they were written at: in a song at
/// half of it a step takes twice as long. One that is to keep its own says so.
#[test]
fn the_patterns_follow_the_song() {
    let sounds = TB303.listed("sounds").unwrap();
    let patterns = || {
        sounds
            .iter()
            .filter(|s| s["voice"].get("pattern").is_some())
    };
    assert_eq!(patterns().count(), 12);
    for sound in patterns() {
        assert_eq!(sound["voice"]["follows"], "key", "{}", sound["name"]);
        let (own, half) = (sound["voice"]["tempo"].as_f64().unwrap(), 0.5);
        let told = |follows: &str, bpm: f64| {
            let mut voice = sound["voice"].clone();
            voice["follows"] = json!(follows);
            let voices = [Voice {
                name: "Pattern".into(),
                voice,
            }];
            let bank = TB303.bank_of_voices("Test", &voices).unwrap();
            let sounds = LiveSounds::new().program(0, (0, 0), 0);
            let options = SynthOptions::default();
            let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &options).unwrap();
            synth.message(
                0,
                Message::NoteOn {
                    channel: 0,
                    key: 36,
                    velocity: 90,
                },
            );
            // Two beats.
            let mut out = Vec::new();
            while (out.len() as f64) < 120.0 / bpm * f64::from(RATE) {
                let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
                let place = out.len() as f64 / f64::from(RATE) / 60.0 * bpm;
                let beat = Beat::running(bpm, place, RATE);
                synth.render_on(Some(beat), &mut left, &mut right);
                out.extend(left);
            }
            out
        };
        let (key, nothing) = (told("key", own), told("nothing", own));
        let far = key.iter().zip(&nothing).map(|(a, b)| (a - b).abs());
        let far = far.fold(0.0, f32::max);
        let name = &sound["name"];
        assert!(far < 0.02, "{name}: at its own tempo it differs by {far}");
        let slow = told("key", own * half);
        assert_ne!(slow[..key.len()], key[..], "{name} does not follow");
    }
}
