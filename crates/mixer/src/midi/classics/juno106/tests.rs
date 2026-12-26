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
