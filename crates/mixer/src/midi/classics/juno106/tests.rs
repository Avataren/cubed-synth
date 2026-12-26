use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::Beat;
use cubed_midi::Message;

use super::super::super::{LiveSounds, MidiBank, MidiSynth, SynthOptions, BLOCK};
use super::super::voice_bank;
use super::reader::{read, settings, SIZE, SLIDERS};
use super::*;

/// A patch of our own, no two sliders alike.
const EXAMPLE: [u8; SIZE] = [
    0x11, 0x22, 0x05, 0x41, 0x0b, 0x4a, 0x1c, 0x2f, 0x09, 0x33, 0x46, 0x12, 0x51, 0x60, 0x3d, 0x27,
    0x1a, 0x18,
];

fn message(kind: u8, place: u8, patch: &[u8]) -> Vec<u8> {
    [&[0xf0, 0x41, kind, 0x00, place], patch, &[0xf7]].concat()
}

fn value(patch: &[u8], key: &str) -> Value {
    let (set, _) = settings(patch).unwrap();
    set.into_iter().find(|(k, _)| *k == key).expect(key).1
}

#[test]
fn a_file_of_patches_is_read_in_its_order() {
    let mut file = message(0x30, 0, &EXAMPLE);
    // A slider that was moved, and another maker's message, are no patches.
    file.extend([0xf0, 0x41, 0x32, 0x00, 0x05, 0x40, 0xf7]);
    file.extend([0xf0, 0x43, 0x00, 0x00, 0x01, 0x1b, 0xf7]);
    file.extend(message(0x30, 127, &[1; SIZE]));
    file.extend(message(0x31, 0, &[2; SIZE]));
    let voices = read(&file).unwrap();
    let names: Vec<&str> = voices.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["A11", "B88", "Panel"]);
    assert_eq!(bytes(&voices[0].voice).unwrap(), EXAMPLE);
    let bank = voice_bank("file", &file).unwrap();
    assert_eq!(bank.programs().len(), 3);
}

#[test]
fn the_bytes_are_the_sliders_and_switches_of_the_service_notes() {
    for (i, key) in SLIDERS.iter().enumerate() {
        assert_eq!(value(&EXAMPLE, key), EXAMPLE[i], "{key}");
    }
    // 1A: eight feet, pulse and saw, the chorus on and not I. 18: the pulse by the LFO, the
    // envelope upwards and on the amplifier, the high-pass at the bass boost.
    for (key, wanted) in [
        ("range", json!("8'")),
        ("pulse", json!(true)),
        ("saw", json!(true)),
        ("pwm", json!("LFO")),
        ("env_sign", json!("Up")),
        ("amplifier", json!("Envelope")),
        ("high_pass", json!(0)),
    ] {
        assert_eq!(value(&EXAMPLE, key), wanted, "{key}");
    }
    assert_eq!(settings(&EXAMPLE).unwrap().1, Some("II"));
    let with = |first: u8, second: u8| {
        let mut patch = EXAMPLE;
        (patch[16], patch[17]) = (first, second);
        patch
    };
    assert_eq!(settings(&with(0x5a, 0)).unwrap().1, Some("I"));
    assert_eq!(settings(&with(0x3a, 0)).unwrap().1, None);
    for (bits, range) in [(1, "16'"), (2, "8'"), (4, "4'")] {
        assert_eq!(value(&with(bits, 0), "range"), range);
    }
    let turned = with(0x00, 0x07);
    assert_eq!(value(&turned, "pwm"), "Hand");
    assert_eq!(value(&turned, "env_sign"), "Down");
    assert_eq!(value(&turned, "amplifier"), "Gate");
    assert_eq!(value(&turned, "high_pass"), 3);
    assert_eq!(value(&with(0, 0x08), "high_pass"), 2);
    assert_eq!(value(&with(0, 0x10), "high_pass"), 1);
}

#[test]
fn a_file_of_another_instrument_is_not_read_here() {
    assert_eq!(read(&[]).unwrap(), []);
    // A DX7's cartridge, with and without its header, and Roland's later messages.
    assert_eq!(read(&[0; 4096]).unwrap(), []);
    let mut cartridge = vec![0xf0, 0x43, 0x00, 0x09, 0x20, 0x00];
    cartridge.extend([0; 4097]);
    cartridge.push(0xf7);
    assert_eq!(read(&cartridge).unwrap(), []);
    assert_eq!(
        read(&[0xf0, 0x41, 0x10, 0x42, 0x12, 0x40, 0xf7]).unwrap(),
        []
    );
}

#[test]
fn a_damaged_file_is_an_error_and_never_a_panic() {
    let whole = message(0x30, 3, &EXAMPLE);
    for end in 0..whole.len() {
        let read = read(&whole[..end]);
        // Up to the two bytes that say what it is, it is nobody's; then it is cut.
        match end {
            0..=2 => assert!(read.unwrap().is_empty(), "{end}"),
            // The end mark alone may be missing.
            23 => assert_eq!(read.unwrap().len(), 1),
            _ => assert!(read.is_err(), "{end}"),
        }
    }
    assert!(read(&message(0x30, 0, &[0; 19])).is_err());
    let mut seed = 1u32;
    let mut byte = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    };
    for _ in 0..2000 {
        let mut file: Vec<u8> = (0..60).map(|_| byte()).collect();
        file[..5].copy_from_slice(&[0xf0, 0x41, 0x30, 0x00, 0x00]);
        if let Ok(voices) = read(&file) {
            assert!(voices.iter().all(|v| program(&v.voice).is_ok()));
        }
    }
    assert!(program(&json!("00")).is_err());
    assert!(program(&json!("ff".repeat(18))).is_err());
    assert!(program(&json!(17)).is_err());
}

const RATE: f32 = 48_000.0;
/// Frames of an eighth at 120 beats a minute.
const EIGHTH: usize = 12_000;

/// Eight eighths of the bank's first program at 120 beats a minute: C, and D over it from the
/// fifth on.
fn eighths(bank: &MidiBank) -> Vec<f32> {
    let sounds = LiveSounds::new().program(0, (0, 0), 0);
    let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
    let mut sound = Vec::new();
    while sound.len() < 8 * EIGHTH {
        for (at, key) in [(0, 60), (4 * EIGHTH, 62)] {
            if (sound.len()..sound.len() + BLOCK).contains(&at) {
                let on = Message::NoteOn {
                    channel: 0,
                    key,
                    velocity: 100,
                };
                synth.message(at - sound.len(), on);
            }
        }
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        let place = sound.len() as f64 / (2 * EIGHTH) as f64;
        let beat = Beat::running(120.0, place, RATE);
        synth.render_on(Some(beat), &mut left, &mut right);
        sound.extend(left);
    }
    sound
}

/// The key from C to B whose period a sound repeats best.
fn key_of(sound: &[f32]) -> usize {
    let like = |key: usize| {
        let period = RATE / (440.0 * 2f32.powf((key as f32 - 69.0) / 12.0));
        let (a, b) = (sound, &sound[period.round() as usize..]);
        let sum =
            |f: &dyn Fn(f32, f32) -> f32| a.iter().zip(b).map(|(a, b)| f(*a, *b)).sum::<f32>();
        sum(&|a, b| a * b) / (sum(&|a, _| a * a) * sum(&|_, b| b * b)).sqrt()
    };
    (60..72)
        .max_by(|a, b| like(*a).total_cmp(&like(*b)))
        .unwrap()
}

/// An arpeggio plays all six voices of a key together: as a sound of the list says it, and where
/// a person adds an arpeggiator to a patch in unison.
#[test]
fn an_arpeggio_may_be_in_unison() {
    // A saw, the filter open, the amplifier as the key says.
    let mut sliders = [0u8; SIZE];
    (sliders[5], sliders[10], sliders[16], sliders[17]) = (127, 100, 0b0011_0010, 0b0000_0100);
    let hex: String = sliders.iter().map(|b| format!("{b:02x}")).collect();
    let row = json!({"chord": "Major", "octaves": 1, "order": "Up", "division": "1/8", "gate": 0.5, "accent": 0});
    let of = |more: Value, arpeggio: bool| {
        let mut sound = json!({"name": "It", "voice": {"patch": hex, "unison": true}, "reverb": 0, "chorus": 0});
        for (key, value) in more.as_object().unwrap() {
            sound[key] = value.clone();
        }
        if arpeggio {
            sound["arpeggio"] = row.clone();
        }
        JUNO106.bank_of("It", &[sound], Vec::new()).unwrap()
    };
    let listed = |unison: bool, arpeggio: bool| {
        of(json!({"voice": {"patch": hex, "unison": unison}}), arpeggio)
    };
    let struck = of(json!({"legato": false}), true);
    let added = {
        let bank = listed(true, false);
        let mut doc = PatchDoc::from_json(&bank.patch_json(&bank.programs()[0].sound)).unwrap();
        let node = doc.add_node("arpeggiator").unwrap();
        for (key, value) in [
            ("octaves", 1.0),
            ("division", 12.0),
            ("gate", 0.5),
            ("accent", 0.0),
        ] {
            doc.set_param(&node, key, &json!(value)).unwrap();
        }
        let patch: Value = serde_json::from_str(&doc.to_json()).unwrap();
        let gain = bank.programs()[0].playing.gain;
        let program = json!({"program": 0, "name": "It", "patch": "it", "mono": true, "gain": gain, "reverb": 0, "chorus": 0});
        let bank = json!({"name": "It", "patches": {"it": patch}, "programs": [program]});
        MidiBank::read(&bank).unwrap()
    };
    let level = |x: &[f32]| 10.0 * (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).log10();
    let mut levels = Vec::new();
    // One voice each plays both keys at once: there the first four notes say enough. In unison the
    // second key takes over: the row goes on under it, or begins anew where every key strikes.
    let (goes_on, anew) = ([66, 69, 62, 66], [62, 66, 69, 62]);
    for (what, bank, then) in [
        ("one voice", listed(false, true), None),
        ("six", listed(true, true), Some(goes_on)),
        ("six, added", added, Some(goes_on)),
        ("six, not legato", struck, Some(anew)),
    ] {
        let sound = eighths(&bank);
        let steps: Vec<&[f32]> = sound.chunks(EIGHTH).collect();
        let keys: Vec<usize> = steps.iter().map(|x| key_of(&x[1_000..5_000])).collect();
        println!("{what}: {keys:?}");
        assert_eq!(keys[..4], [60, 64, 67, 60], "{what}");
        assert!(
            then.is_none_or(|then| keys[4..] == then),
            "{what}: {keys:?}"
        );
        for (i, step) in steps.iter().enumerate() {
            let (on, off) = (level(&step[1_000..5_000]), level(&step[9_000..]));
            assert!(on > off + 40.0, "{what}, step {i}: {on} dB, then {off}");
        }
        levels.push(level(&sound[..4 * EIGHTH]));
    }
    println!("{levels:.1?} dB");
    let six = levels[1] - levels[0];
    assert!(
        (-10.0..4.0).contains(&six),
        "in unison it is {six} dB louder"
    );
    assert!((levels[2] - levels[1]).abs() < 3.0, "{levels:?}");
}
