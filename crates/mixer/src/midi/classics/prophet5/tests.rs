use serde_json::{json, Value};

use super::super::super::{voice_bank, MidiBank};
use super::panel::Panel;
use super::*;

/// The bytes of a dump of 2020 around the settings.
fn dump(settings: &[u8], name: &str) -> Vec<u8> {
    let mut bytes = settings.to_vec();
    bytes.resize(65, 127);
    bytes.extend(name.bytes().chain(std::iter::repeat(b' ')).take(20));
    bytes.resize(133, 0);
    let mut file = vec![0xf0, 0x01, 0x32, 0x02, 9, 3];
    for seven in bytes.chunks(7) {
        let high = seven.iter().enumerate();
        file.push(high.fold(0, |sum, (i, b)| sum | (b >> 7) << i));
        file.extend(seven.iter().map(|b| b & 0x7f));
    }
    file.push(0xf7);
    file
}

fn setting(voice: &Value, key: &str) -> Value {
    let entry = program(voice).unwrap();
    let set = entry["set"].as_array().unwrap();
    let found = set.iter().find(|s| s[1] == key);
    found.unwrap_or_else(|| panic!("no {key}"))[2].clone()
}

#[test]
fn a_dump_of_2020_is_read_setting_by_setting() {
    let mut settings = [0u8; 55];
    // A at 38, B at 49 and a little: a sound of the instrument's sheets, "octave + fifth" and
    // "two octaves" over the lowest.
    settings[..3].copy_from_slice(&[38, 49, 64]);
    (settings[3], settings[17], settings[19], settings[20]) = (1, 60, 2, 1);
    (settings[12], settings[50], settings[51]) = (1, 72, 1);
    let mut file = dump(&settings, "Mine");
    file.extend(dump(&settings, "Second"));
    let voices = reader::read(&file).unwrap();
    assert_eq!(voices.len(), 2);
    assert_eq!((&*voices[0].name, &*voices[1].name), ("Mine", "Second"));
    let voice = &voices[0].voice;
    assert_eq!(voice["a_freq"], 38);
    assert_eq!(voice["a_saw"], 1);
    assert_eq!(setting(voice, "a_semi"), json!(19 - 24));
    assert_eq!(setting(voice, "b_semi"), json!(0));
    assert_eq!(setting(voice, "b_fine"), json!(50.0));
    assert_eq!(setting(voice, "cutoff"), json!(5.0));
    assert_eq!(setting(voice, "filter_keys"), json!(1.0));
    assert_eq!(setting(voice, "v_release"), json!(6.0));
    // What was read is written and read again.
    let again = Panel::from_json(voice).unwrap();
    assert_eq!(again.json(), *voice);
    let bank = voice_bank("two", &file).unwrap();
    assert_eq!(bank.programs().len(), 2);
}

#[test]
fn the_memory_of_1978_is_read_bit_by_bit() {
    let mut program = [0u8; 24];
    program[1] = 0x80 | 41; // A's saw; the filter's decay
    program[6] = 0x80 | 96; // B on the keys; the sustain
    program[8] = 0x80 | 7; // poly mod to the pitch; the cutoff
    program[14] = 0x80; // the filter on the keys
    program[15] = 0x80 | 30; // the release; the resonance
    program[21] = 0x80 | 48; // B low; A's pitch
    program[22] = 71;
    program[23] = 100;
    let hexadecimal = super::super::hexadecimal(&program);
    let panel = reader::original(&program).unwrap().json();
    for (key, want) in [
        ("a_saw", 1),
        ("f_decay", 41),
        ("v_sustain", 96),
        ("pm_pitch", 1),
        ("cutoff", 7),
        ("filter_keys", 2),
        ("resonance", 30),
        ("b_low", 1),
        ("b_freq", 71),
        ("b_fine", 100),
    ] {
        assert_eq!(panel[key], want, "{key}");
    }
    assert_eq!(setting(&hexadecimal, "b_semi"), json!(47));
    assert_eq!(setting(&hexadecimal, "a_semi"), json!(0));
    let file: Vec<u8> = std::iter::repeat_n(program, 40).flatten().collect();
    let voices = reader::read(&file).unwrap();
    assert_eq!(voices.len(), 40);
    assert_eq!(voices[39].name, "Program 1-5-8");
    assert_eq!(voices[39].voice, panel);
    // One with a switch where there is none is something else of that size.
    let mut other = file.clone();
    other[22] |= 0x80;
    assert!(reader::read(&other).unwrap().is_empty());
}

#[test]
fn what_is_not_of_this_instrument_is_left_and_what_is_cut_is_said() {
    let whole = dump(&[1; 55], "Whole");
    assert!(reader::read(&whole[..80]).is_err());
    for other in [
        &[][..],
        &[0xf0],
        &[0xf0, 0x43, 0, 9, 0x20, 0, 1, 2, 0xf7],
        &[0xf0, 0x01, 0x24, 0x02, 0, 0, 1, 2, 3, 0xf7],
        &[0xf0, 0x01, 0x32, 0x0f, 0, 0, 1, 2, 3, 0xf7],
        &[0x40; 4096],
    ] {
        assert!(reader::read(other).unwrap().is_empty(), "{other:?}");
    }
    // Cut anywhere, or with any byte another: an answer and no panic; and what is read plays.
    let mut random = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random as u8
    };
    for cut in 0..whole.len() {
        let _ = reader::read(&whole[..cut]);
        let mut wrong = whole.clone();
        (0..4).for_each(|_| {
            let at = next() as usize % whole.len();
            wrong[at] = next();
        });
        if let Ok(voices) = reader::read(&wrong) {
            for voice in voices {
                program(&voice.voice).unwrap();
            }
        }
    }
    for size in [0, 23, 24, 156, 159, 960, 2880] {
        let file: Vec<u8> = (0..size).map(|_| next()).collect();
        let _ = reader::read(&file);
    }
}

#[test]
fn a_voice_with_a_mistake_says_which() {
    for (voice, word) in [
        (json!({"cutof": 3}), "cutof"),
        (json!({"cutoff": 300}), "cutoff"),
        (json!({"a_saw": 2}), "a_saw"),
        (json!({"cutoff": "high"}), "cutoff"),
        (json!({"chord": [0, 99]}), "chord"),
        (json!("0102"), "24 bytes"),
        (json!(7), "24 bytes"),
    ] {
        let error = program(&voice).unwrap_err();
        assert!(error.contains(word), "{voice}: {error}");
    }
}

#[test]
fn a_stack_is_one_key_at_a_time_and_glides() {
    let voice = json!({"unison": 1, "unison_voices": 4, "glide": 72});
    let entry = program(&voice).unwrap();
    assert_eq!(entry["mono"], true);
    let glide = entry["glide"].as_f64().unwrap();
    assert!((0.04..0.08).contains(&glide), "{glide} s for a fifth at 6");
    assert_eq!(setting(&voice, "unison"), 5);
    let slowest = json!({"unison": 1, "glide": 120});
    let octave = program(&slowest).unwrap()["glide"].as_f64().unwrap() * 12.0 / 7.0;
    assert!(octave > 5.0, "the manual's test: {octave} s for an octave");
    let chord = json!({"unison": 1, "unison_voices": 10, "chord": [0, 3, 7]});
    assert_eq!(setting(&chord, "unison"), 3);
    assert_eq!(setting(&chord, "interval_3"), 7);
    // With many keys the voices do it, each from its own last note.
    let many = json!({"glide": 72});
    let entry = program(&many).unwrap();
    assert!(!entry.contains_key("mono") && !entry.contains_key("glide"));
    assert_eq!(setting(&many, "glide"), 6.0);
}

/// Whatever a panel says, the node can be set to it.
#[test]
fn every_step_of_every_knob_is_within_the_node() {
    for step in [0, 1, 2, 60, 120, 127] {
        for low in [0, 1] {
            for keys in [0, 1] {
                let mut steps = [step; panel::SETTINGS];
                (steps[11], steps[12]) = (low, keys);
                let voice = Panel::from_steps(&steps, [0, 3, 7, 10, 48]).json();
                let sound = json!({"name": "x", "voice": voice});
                let bank: Result<MidiBank, String> = PROPHET5.bank_of("x", &[sound], Vec::new());
                bank.unwrap();
            }
        }
    }
}

#[test]
fn a_width_of_63_is_a_square() {
    let width = setting(&json!({"a_pulse": 1, "a_width": 63}), "a_width");
    assert!((width.as_f64().unwrap() - 5.0).abs() < 0.05, "{width}");
}

#[test]
fn the_wheel_goes_as_far_as_the_instruments_unless_a_voice_says_less() {
    assert_eq!(setting(&json!({}), "reach"), 1.0);
    let less = setting(&json!({"reach": 8}), "reach");
    assert!((less.as_f64().unwrap() - 0.063).abs() < 1e-3, "{less}");
}
