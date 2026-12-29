//! What the sounds of this chip have to hold, beside what holds for every classic synth.

use cubed_midi::gm::PROGRAMS;
use cubed_midi::Message;
use cubed_opl::audition::OplAudition;
use cubed_opl::fm::FmPatch;
use serde_json::Value;

use super::super::{classic_bank, voice_bank};
use super::voice::Registers;
use super::OPL;
use crate::midi::{LiveSounds, MidiBank, MidiSynth, SynthOptions, BLOCK};

const RATE: f32 = 48_000.0;

/// Instruments that use what there is: feedback and a bent sine, half sines, two operators that
/// are both heard, one that dies away and is softer up the keys, and one that dies away faster up
/// the keys. (None has the vibrato or the tremolo, which begin somewhere else in each.)
const INSTRUMENTS: [Registers; 5] = [
    [
        0x21, 0x21, 0x1c, 0x00, 0xf5, 0xf3, 0x47, 0x28, 0x00, 0x00, 0x0c,
    ],
    [
        0x22, 0x21, 0x98, 0x40, 0xa3, 0x92, 0x35, 0x17, 0x01, 0x02, 0x06,
    ],
    [
        0x23, 0x21, 0x0a, 0x02, 0xf4, 0xd2, 0x56, 0x19, 0x00, 0x04, 0x05,
    ],
    [
        0x04, 0x01, 0x1c, 0x80, 0xf6, 0xf5, 0x36, 0xf6, 0x03, 0x00, 0x08,
    ],
    [
        0x12, 0x11, 0x1a, 0x00, 0xf5, 0xf4, 0xf5, 0xf5, 0x00, 0x00, 0x04,
    ],
];
const KEYS: [u8; 3] = [40, 60, 76];
/// Seconds the key is down, and of the whole.
const HOLD: f32 = 0.7;
const LONG: f32 = 1.0;

/// The instrument played as the songs of the time are played here.
fn by_the_player(fm: Registers, key: u8) -> Vec<f32> {
    let patch = FmPatch {
        fm,
        panning: 0,
        finetune: 0,
    };
    let mut player = OplAudition::with_voices(RATE as f64, patch, 1);
    player.note_on(key, 1.0, (HOLD * RATE) as u32);
    let mut left = vec![0.0; (LONG * RATE) as usize];
    let mut right = left.clone();
    player.render(&mut left, &mut right);
    left
}

/// The same from a file of it, by the node in a synth.
fn by_the_node(fm: Registers, key: u8) -> Vec<f32> {
    // How fast envelopes are up the keys is a thing of the tracker's instruments alone, whose
    // file of version 4 has them as they are, 36 bytes.
    let file = if (fm[0] | fm[1]) & 0x10 != 0 {
        [&b"_A2ins_"[..], &[0, 0, 4, 36], &fm, &[0; 25]].concat()
    } else {
        [&b"SBI\x1a"[..], &[0; 32], &fm, &[0; 5]].concat()
    };
    let bank = voice_bank("One", &file).unwrap();
    played(&bank, 0, key)
}

/// A key held for [`HOLD`] on a program of a bank, the banks after the first counted on.
fn played(bank: &MidiBank, sound: usize, key: u8) -> Vec<f32> {
    let (program, msb) = ((sound % 128) as u8, (sound / 128) as u8);
    let sounds = LiveSounds::new().program(0, (msb, 0), program);
    let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
    let mut out = Vec::new();
    let mut play = |synth: &mut MidiSynth, seconds: f32| {
        while out.len() < (seconds * RATE) as usize {
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            synth.render(&mut left, &mut right);
            out.extend(left);
        }
    };
    let velocity = 127;
    let channel = 0;
    for controller in [91, 93] {
        let value = 0;
        synth.message(
            0,
            Message::ControlChange {
                channel,
                controller,
                value,
            },
        );
    }
    synth.message(
        0,
        Message::NoteOn {
            channel,
            key,
            velocity,
        },
    );
    play(&mut synth, HOLD);
    synth.message(
        0,
        Message::NoteOff {
            channel,
            key,
            velocity,
        },
    );
    play(&mut synth, LONG);
    out
}

/// How strong a partial is in dB, where it is loudest within a few cents of its place, and where
/// that is.
fn partial(signal: &[f32], hz: f64) -> (f64, f64) {
    let at = |cents: f64| {
        // A hand that turns a step with each sample, and another once in the whole.
        let hand = |turns: f64| (std::f64::consts::TAU * turns).sin_cos();
        let (step, slow) = (
            hand(hz * (cents / 1200.0).exp2() / RATE as f64),
            hand(1.0 / signal.len() as f64),
        );
        let on = |(s, c): (f64, f64), by: (f64, f64)| (s * by.1 + c * by.0, c * by.1 - s * by.0);
        let (mut at, mut window) = ((0.0, 1.0), (0.0, 1.0));
        let (mut re, mut im) = (0.0, 0.0);
        for x in signal {
            let x = *x as f64 * (0.5 - 0.5 * window.1);
            re += x * at.1;
            im += x * at.0;
            (at, window) = (on(at, step), on(window, slow));
        }
        let power = (re * re + im * im) / (signal.len() as f64).powi(2);
        (10.0 * (power + 1e-20).log10(), cents)
    };
    let around = (-24..=24).map(|c| at(c as f64 * 0.75));
    around.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
}

/// How loud a stretch is in dB, without the standing voltage that some waves have, which the two
/// lose in their own time.
fn level(signal: &[f32]) -> f64 {
    let count = signal.len() as f64;
    let standing = signal.iter().map(|x| *x as f64).sum::<f64>() / count;
    let square = |x: &f32| (*x as f64 - standing).powi(2);
    10.0 * (signal.iter().map(square).sum::<f64>() / count + 1e-14).log10()
}

/// An instrument out of a file is the instrument: as loud beside another, with the same partials,
/// as high, and going the same way from the stroke to its end.
#[test]
fn an_instrument_from_a_file_is_what_the_songs_player_makes_of_it() {
    let mut louder = Vec::new();
    for (i, fm) in INSTRUMENTS.into_iter().enumerate() {
        for key in KEYS {
            let what = format!("instrument {i}, key {key}");
            let (theirs, ours) = (by_the_player(fm, key), by_the_node(fm, key));
            let steady = (0.05 * RATE) as usize..(0.35 * RATE) as usize;
            let f0 = 440.0 * ((key as f64 - 69.0) / 12.0).exp2();
            let all: Vec<_> = (1..=12)
                .map(|n| {
                    let hz = f0 * n as f64;
                    let (a, b) = (&theirs[steady.clone()], &ours[steady.clone()]);
                    (partial(a, hz), partial(b, hz))
                })
                .collect();
            let (loudest, _) = all.iter().max_by(|a, b| a.0 .0.total_cmp(&b.0 .0)).unwrap();
            let top = loudest.0;
            let audible = || all.iter().filter(|(a, _)| a.0 > top - 40.0);
            let apart: Vec<f64> = audible().map(|(a, b)| b.0 - a.0).collect();
            let mean = apart.iter().sum::<f64>() / apart.len() as f64;
            assert!(!apart.is_empty(), "{what}: nothing is heard");
            for (n, d) in apart.iter().enumerate() {
                assert!((d - mean).abs() < 1.0, "{what}: partial {n}: {d} of {mean}");
            }
            // The node is in tune with 440 Hz, the tracker's table of F-numbers some 9 cents under
            // it. (A third of a second tells a bass's lowest partials no better than half a hertz,
            // and a partial whose strength changes turns a little in both.)
            for (n, (a, b)) in all
                .iter()
                .enumerate()
                .filter(|(_, (a, _))| a.0 > top - 40.0)
            {
                let off = |cents: f64| {
                    let hz = f0 * (n + 1) as f64 * ((cents / 1200.0).exp2() - 1.0);
                    cents.abs() < 4.0 || hz.abs() < 0.6
                };
                let apart = b.1 - a.1;
                assert!(off(apart - 9.0), "{what}, partial {n}: {apart} cents");
            }
            louder.push(mean);

            let part = (0.025 * RATE) as usize;
            let loudest = theirs.chunks(part).map(level).fold(f64::MIN, f64::max);
            for (t, (a, b)) in theirs.chunks(part).zip(ours.chunks(part)).enumerate() {
                let (a, b) = (level(a), level(b) - mean);
                // (Partials that lie close meet at other moments, and a step of an envelope falls
                // a little sooner or later.)
                let near = (a - b).abs() < 2.0 || a.max(b) < loudest - 35.0;
                assert!(near, "{what}: {a:.1} and {b:.1} dB, part {t}");
            }
        }
    }
    let (low, high) = louder
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(*x), h.max(*x)));
    assert!(high - low < 0.5, "from {low} to {high} dB louder");
}

/// The set is a General MIDI module's: the programs in their order under their names, and the
/// percussion on its keys.
#[test]
fn the_first_sounds_are_general_midi() {
    let bank = classic_bank("opl").unwrap().unwrap();
    for (program, name) in PROGRAMS.iter().enumerate() {
        let row = &OPL.rows[program];
        assert_eq!((row.name, row.category), (*name, "General MIDI"));
        assert_eq!(row.id, format!("gm-{}", program + 1));
        assert_eq!(bank.programs()[program].program as usize, program);
    }
    let kit = bank.kits().iter().find(|kit| kit.program == 0).unwrap();
    assert!((27..=87).all(|key| kit.keys().any(|k| k == key)));
}

/// The loudest partial of a sound that has one pitch lies where its key says.
#[test]
fn a_sound_is_in_tune() {
    let bank = classic_bank("opl").unwrap().unwrap();
    let file: Value = serde_json::from_str(OPL.sounds).unwrap();
    let sounds = file["sounds"].as_array().unwrap();
    assert_eq!(sounds.len(), OPL.rows.len());
    let mut wrong = Vec::new();
    for (i, (sound, row)) in sounds.iter().zip(OPL.rows).enumerate() {
        let voice = &sound["voice"];
        let moves = ["table", "fixed_note"]
            .iter()
            .any(|k| voice.get(k).is_some());
        let noise = (118..128).contains(&i) || ["Drums", "Effects"].contains(&row.category);
        if moves || noise || sound.get("arpeggio").is_some() {
            continue;
        }
        let whole = played(&bank, i, row.note);
        let part = |from: f32, to: f32| &whole[(from * RATE) as usize..(to * RATE) as usize];
        // (A woodblock is over by then.)
        let steady = match (part(0.01, 0.25), part(0.25, HOLD)) {
            (early, late) if level(late) < level(early) - 50.0 => early,
            (_, late) => late,
        };
        let hz = |n: usize| 440.0 * ((row.note as f64 - 69.0) / 12.0).exp2() * n as f64;
        let loudest = (1..=6).max_by(|a, b| {
            let strength = |n: usize| partial(steady, hz(n)).0;
            strength(*a).total_cmp(&strength(*b))
        });
        let (_, cents) = partial(steady, hz(loudest.unwrap()));
        if cents.abs() > 12.0 {
            wrong.push(format!("{} {cents:+.1}", row.id));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}
