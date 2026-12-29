//! The acoustic pianos, the electric grand and the harpsichord: programs 0 to 3 and 6.

use cubed_dsp::PortId;
use serde_json::json;

use super::keys::programs;
use super::patch::{knob, By, Patch};
use super::Bank;

/// The level follows the velocity outside, by the bank.
fn piano(name: &str) -> Patch {
    let mut p = Patch::new(name);
    let node = p.add(
        "piano",
        "Strings",
        json!({"vel_level": 0.0, "release": 0.55, "width": 0.7}),
    );
    p.knob(knob::BRIGHTNESS, &node, PortId::ParamMod1, By::Times, 2.0);
    p.knob_down(knob::BRIGHTNESS, &node, PortId::ParamMod4, By::Times, 2.0);
    p.out(&node, 1.0);
    p
}

pub fn add(bank: &mut Bank) {
    let direct = bank.patch(piano("piano_direct"));
    // The strings of an octave at the bottom answer through the bridge, with the partials that
    // all the others share. The sustain pedal lifts their dampers even while a key is held. (Found
    // against notes of a real piano with the pedal down and up; `stray` keeps those that a key
    // happens to be in tune with from ringing on alone.)
    let mut grand = piano("piano");
    grand.add(
        "sympathetic",
        "Free strings",
        json!({"tuning": "All keys", "root": 24, "strings": 12, "coupling": 0.643, "damper": 1.0,
            "decay": 10.8, "damping": 0.126, "detune": 49.7, "stray": 0.5, "width": 0.94,
            "level": 17.8}),
    );
    let piano = bank.patch(grand);
    let table = json!([
        {"program": 0, "patch": piano, "polyphony": 28, "gain": 2.14, "set": {
            "Strings": {"bloom": 1.0, "decay": 0.7, "damping": 0.32, "after": 0.4, "release": 0.97},
        }},
        // Harder hammers, struck nearer to the end.
        {"program": 1, "patch": piano, "polyphony": 28, "gain": 2.05, "set": {
            "Strings": {"hardness": 0.9, "vel_hardness": 0.2, "position": 0.115,
                "bloom": 0.36, "decay": 1.16, "damping": 0.4, "after": 0.57, "release": 0.65},
        }},
        // Short thick strings, two for a note, over a pickup and no soundboard.
        {"program": 2, "patch": direct, "polyphony": 20, "gain": 1.85, "set": {
            "Strings": {"hardness": 1.0, "vel_hardness": 0.35, "damping": 0.62, "position": 0.13,
                "strings": 2, "spread": 1.0, "stiffness": 1.8, "pickup": 0.8, "knock": 0.3,
                "release": 0.4},
        }},
        // The strings of a note spread over 13 cents, and hammers gone hard: two pianos
        // for the price of one.
        {"program": 3, "patch": piano, "polyphony": 20, "gain": 1.88, "set": {
            "Strings": {"spread": 13.0, "hardness": 0.9, "knock": 0.8, "decay": 1.4,
                "bloom": 0.68, "release": 0.66, "width": 1.0},
        }},
        // The variations are where the Sound Canvas has them.
        {"program": 0, "bank": 16, "name": "Mellow Piano", "patch": piano, "polyphony": 28,
            "gain": 1.8, "set": {"Strings": {"hardness": 0.25, "vel_hardness": 0.4, "damping": 0.55,
                "knock": 0.4, "bloom": 0.85, "release": 0.79}}},
        // Quills on two choirs of strings and a third an octave up. A quill lets go of its
        // string as it does, however the key is played.
        {"program": 6, "patch": direct, "polyphony": 20, "gain": 1.80, "dynamics": 0.5, "set": {
            "Strings": {"exciter": 1, "position": 0.14, "strings": 2, "octave": 0.7,
                "spread": 1.2, "decay": 0.7, "knock": 0.08, "growl": 0.0, "body": 0.6,
                "vel_hardness": 0.1, "release": 0.3, "release_noise": 0.8},
        }},
    ]);
    programs(bank, table);
}
