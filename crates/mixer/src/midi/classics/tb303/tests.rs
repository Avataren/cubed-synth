//! The instrument played by keys: one voice that remembers.

use cubed_midi::Message;
use serde_json::json;

use super::super::super::{LiveSounds, MidiSynth, SynthOptions, BLOCK};
use super::super::Voice;
use super::TB303;

const RATE: f32 = 48_000.0;
/// A sixteenth at 125 beats a minute.
const STEP: usize = 5_760;

/// Plays keys of (step, steps, key, velocity) with a panel and gives the sound, a slice a step.
fn play(panel: serde_json::Value, keys: &[(f32, f32, u8, u8)], steps: usize) -> Vec<Vec<f32>> {
    let voice = Voice {
        name: "Panel".into(),
        voice: panel,
    };
    let bank = TB303.bank_of_voices("Test", &[voice]).unwrap();
    let sounds = LiveSounds::new().program(0, (0, 0), 0);
    let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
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
