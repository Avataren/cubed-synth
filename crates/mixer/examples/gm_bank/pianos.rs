//! The acoustic pianos, the electric grand and the harpsichord: programs 0 to 3 and 6.

use cubed_dsp::PortId;
use serde_json::json;

use super::keys::programs;
use super::patch::{knob, By, Patch};
use super::Bank;

/// All of them are this one node. The level follows the velocity outside, by the bank.
fn piano() -> Patch {
    let mut p = Patch::new("piano");
    let strings = p.add(
        "piano",
        "Strings",
        json!({"vel_level": 0.0, "release": 0.55, "width": 0.7}),
    );
    p.knob(
        knob::BRIGHTNESS,
        &strings,
        PortId::ParamMod1,
        By::Times,
        2.0,
    );
    p.knob_down(
        knob::BRIGHTNESS,
        &strings,
        PortId::ParamMod4,
        By::Times,
        2.0,
    );
    p.out(&strings, 1.0);
    p
}

pub fn add(bank: &mut Bank) {
    let piano = bank.patch(piano());
    let table = json!([
        {"program": 0, "patch": piano, "polyphony": 28, "gain": 1.83},
        // Harder hammers, struck nearer to the end.
        {"program": 1, "patch": piano, "polyphony": 20, "gain": 1.94, "set": {
            "Strings": {"hardness": 0.96, "vel_hardness": 0.3, "position": 0.105, "damping": 0.45},
        }},
        // Short thick strings, two for a note, over a pickup and no soundboard.
        {"program": 2, "patch": piano, "polyphony": 16, "gain": 1.85, "set": {
            "Strings": {"hardness": 1.0, "damping": 0.58, "position": 0.1, "strings": 2, "spread": 1.0,
                "stiffness": 1.8, "pickup": 0.8, "knock": 0.3, "release": 0.4},
        }},
        // The strings of a note spread over 13 cents, and hammers gone hard: two pianos
        // for the price of one.
        {"program": 3, "patch": piano, "polyphony": 16, "gain": 1.88, "set": {
            "Strings": {"spread": 13.0, "hardness": 0.9, "knock": 0.8, "decay": 0.8, "width": 1.0},
        }},
        // The variations are where the Sound Canvas has them.
        {"program": 0, "bank": 16, "name": "Mellow Piano", "patch": piano, "polyphony": 20,
            "gain": 1.72, "set": {"Strings": {"hardness": 0.36, "damping": 0.5, "knock": 0.4}}},
        // Quills on two choirs of strings and a third an octave up. A quill lets go of its
        // string as it does, however the key is played.
        {"program": 6, "patch": piano, "polyphony": 16, "gain": 1.87, "dynamics": 0.5, "set": {
            "Strings": {"exciter": 1, "position": 0.14, "strings": 2, "octave": 0.7,
                "spread": 1.2, "decay": 0.7, "knock": 0.08, "growl": 0.0, "body": 0.6,
                "vel_hardness": 0.1, "release": 0.3, "release_noise": 0.8},
        }},
    ]);
    programs(bank, table);
}
