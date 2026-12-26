//! The Juno-106's own form of a sound: the 18 bytes it sends for a patch.
//!
//! Sixteen sliders and two bytes of switches, from Roland's Service Notes for the JUNO-106
//! (July 1984), "MIDI implementation":
//!
//! | message | |
//! |---|---|
//! | `F0 41 30 0n pp` 18 bytes `F7` | patch `pp` (0 to 127: A11 to B88) on channel `n` |
//! | `F0 41 31 0n 00` 18 bytes `F7` | the panel as it stands |
//! | `F0 41 32 0n cc vv F7` | one slider or switch that was moved |
//!
//! Two of the switches are told the other way round in some places of the web (what moves the
//! pulse's width, and envelope or gate). They are as Roland prints them: the organs among the
//! factory's patches have a sustain of nothing and would be silent otherwise, and its string
//! patches with the chorus on have their pulse moved by the LFO.

use serde_json::{json, Value};

use super::super::{hexadecimal, messages, Voice};

/// Bytes of a patch.
pub const SIZE: usize = 18;

const ROLAND: u8 = 0x41;
const PATCH: u8 = 0x30;
const PANEL: u8 = 0x31;

/// What the node calls the sliders, in the order of the bytes.
pub const SLIDERS: [&str; 16] = [
    "lfo_rate",
    "lfo_delay",
    "pitch_lfo",
    "width",
    "noise",
    "cutoff",
    "resonance",
    "filter_env",
    "filter_lfo",
    "filter_key",
    "level",
    "attack",
    "decay",
    "sustain",
    "release",
    "sub",
];

/// The patches in a file, by their places on the panel: the format has no names.
pub fn read(file: &[u8]) -> Result<Vec<Voice>, String> {
    let mut voices = Vec::new();
    for message in messages(file) {
        let (kind, rest) = match message {
            [ROLAND, kind @ (PATCH | PANEL), rest @ ..] => (*kind, rest),
            _ => continue,
        };
        let [_channel, place, patch @ ..] = rest else {
            return Err("a patch of a Juno-106 that ends in its first bytes".into());
        };
        let name = if kind == PANEL {
            "Panel".to_string()
        } else {
            place_name(*place)
        };
        if patch.len() != SIZE {
            let n = patch.len();
            return Err(format!(
                "{name}: a patch of a Juno-106 has {SIZE} bytes, this one {n}"
            ));
        }
        voices.push(Voice {
            name,
            voice: hexadecimal(patch),
        });
    }
    Ok(voices)
}

/// The place of a patch on the panel: bank A or B, group and number from 1 to 8.
fn place_name(place: u8) -> String {
    let place = place & 127;
    let bank = if place < 64 { 'A' } else { 'B' };
    format!("{bank}{}{}", place / 8 % 8 + 1, place % 8 + 1)
}

/// The settings of the voice's node and of the chorus for a patch: `(parameter, value)`, and
/// the chorus's mode, or none.
pub fn settings(
    patch: &[u8],
) -> Result<(Vec<(&'static str, Value)>, Option<&'static str>), String> {
    if patch.len() != SIZE || patch.iter().any(|b| *b > 127) {
        return Err(format!("a patch is {SIZE} bytes of 0 to 127"));
    }
    let slider = |(key, value): (&&'static str, &u8)| (*key, json!(value));
    let mut set: Vec<(&str, Value)> = SLIDERS.iter().zip(patch).map(slider).collect();
    let (first, second) = (patch[16], patch[17]);
    let is = |byte: u8, bit: u8| byte >> bit & 1 == 1;
    // One of three bits is on; the higher octave wins, should there be two.
    let range = match first & 7 {
        0b100.. => "4'",
        0b010.. => "8'",
        0b001 => "16'",
        _ => "8'",
    };
    set.push(("range", json!(range)));
    set.push(("pulse", json!(is(first, 3))));
    set.push(("saw", json!(is(first, 4))));
    set.push(("pwm", json!(if is(second, 0) { "Hand" } else { "LFO" })));
    set.push(("env_sign", json!(if is(second, 1) { "Down" } else { "Up" })));
    let amplifier = if is(second, 2) { "Gate" } else { "Envelope" };
    set.push(("amplifier", json!(amplifier)));
    // The switch counts from its lowest position, the bytes from the highest.
    set.push(("high_pass", json!(3 - (second >> 3 & 3))));
    let chorus = match (is(first, 5), is(first, 6)) {
        (true, _) => None,
        (false, true) => Some("I"),
        (false, false) => Some("II"),
    };
    Ok((set, chorus))
}
