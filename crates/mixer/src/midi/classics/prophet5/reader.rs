//! The programs in a file: the dumps of the Prophet-5 and Prophet-10 of 2020, and the memory of
//! the first ones.
//!
//! **2020** ("Prophet-5 MIDI Implementation", 1.4): `f0 01 32 02`, the group, the program and 152
//! bytes, or `f0 01 32 03` and 152 bytes for the one that is being edited. In the 152 are 128,
//! seven behind a byte that has their highest bits. They are the settings in the order of the
//! instrument's NRPN numbers, a byte each: 0 to 54 the panel, 55 to 64 a chord, 65 to 84 the
//! name.
//!
//! **1978** (technical manual TM1000D, 9-7): 24 bytes for a program, of which the lower seven
//! bits are a knob and the highest a switch. 40 of them, later 120, one after another, without
//! anything around them.

use super::super::Voice;
use super::panel::{Panel, SETTINGS};

/// Sequential, and the numbers of the model: the files have `32`, the document says `31`.
const MAKER: u8 = 0x01;
const MODELS: [u8; 2] = [0x31, 0x32];
const PACKED: usize = 152;
const CHORD: usize = 55;
const NAME: std::ops::Range<usize> = 65..85;

/// The bytes of a program of 1978.
const FIRST: usize = 24;
/// How many programs its memory holds, before and after 1981.
const BANKS: [usize; 2] = [40, 120];

pub fn read(file: &[u8]) -> Result<Vec<Voice>, String> {
    if file.first().is_some_and(|b| *b != 0xf0) && is_memory(file) {
        let program = |(i, bytes): (usize, &[u8])| {
            // Bank, group and number as on the panel, from 1.
            let (group, number) = (i / 8 % 5 + 1, i % 8 + 1);
            let bank = i / 40 + 1;
            Ok(Voice {
                name: format!("Program {bank}-{group}-{number}"),
                voice: original(bytes)?.json(),
            })
        };
        return file.chunks_exact(FIRST).enumerate().map(program).collect();
    }
    let mut voices = Vec::new();
    for message in super::super::messages(file) {
        let [MAKER, model, kind, rest @ ..] = message else {
            continue;
        };
        let packed = match kind {
            0x02 => rest.get(2..),
            0x03 => Some(rest),
            _ => continue,
        };
        if !MODELS.contains(model) {
            continue;
        }
        let packed = packed.filter(|p| p.len() == PACKED);
        let packed = packed.ok_or("a program of the dump is cut short")?;
        voices.push(modern(&unpacked(packed)));
    }
    Ok(voices)
}

/// Whether these are the programs of 1978: as long as its memory, with the two switches that
/// there are not all off.
fn is_memory(file: &[u8]) -> bool {
    BANKS.iter().any(|n| file.len() == n * FIRST)
        && file
            .chunks_exact(FIRST)
            .all(|p| p[22] < 0x80 && p[23] < 0x80)
}

/// Seven bytes of eight.
fn unpacked(packed: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(PACKED);
    for eight in packed.chunks(8) {
        for (i, low) in eight[1..].iter().enumerate() {
            bytes.push(low | (eight[0] >> i & 1) << 7);
        }
    }
    bytes
}

/// From the 133 bytes of a dump, of which the last five are none of it.
fn modern(bytes: &[u8]) -> Voice {
    let mut steps = [0; SETTINGS];
    steps.copy_from_slice(&bytes[..SETTINGS]);
    let chord = std::array::from_fn(|i| bytes[CHORD + i]);
    let letter = |b: &u8| match b {
        0x20..=0x7e => *b as char,
        _ => ' ',
    };
    let name: String = bytes[NAME].iter().map(letter).collect();
    Voice {
        name: name.trim().to_string(),
        voice: Panel::from_steps(&steps, chord).json(),
    }
}

/// Of each byte of a program of 1978 the switch and the knob.
#[rustfmt::skip]
const MEMORY: [(&str, &str); FIRST] = [
    ("a_pulse", "f_attack"), ("a_saw", "f_decay"), ("sync", "f_sustain"), ("b_saw", "f_release"),
    ("b_triangle", "v_attack"), ("b_pulse", "v_decay"), ("b_keys", "v_sustain"), ("unison", "v_release"),
    ("pm_pitch", "cutoff"), ("pm_width", "sweep"), ("pm_filter", "mix_b"), ("lfo_saw", "b_width"),
    ("lfo_triangle", "mix_a"), ("lfo_square", "a_width"), ("filter_keys", "noise"), ("release", "resonance"),
    ("wheel_a", "glide"), ("wheel_b", "lfo_rate"), ("wheel_width_a", "wheel_mix"), ("wheel_width_b", "pm_osc"),
    ("wheel_filter", "pm_env"), ("b_low", "a_freq"), ("", "b_freq"), ("", "b_fine"),
];

/// A program of 1978.
pub fn original(bytes: &[u8]) -> Result<Panel, String> {
    if bytes.len() != FIRST {
        return Err(format!("a program is 24 bytes and not {}", bytes.len()));
    }
    let mut panel = Panel::new();
    for (byte, (switch, knob)) in bytes.iter().zip(MEMORY) {
        panel.set(knob, byte & 0x7f)?;
        let on = byte >> 7;
        match switch {
            "" => {}
            // The filter follows the keys wholly or not at all.
            "filter_keys" => panel.set(switch, 2 * on)?,
            _ => panel.set(switch, on)?,
        }
    }
    Ok(panel)
}
