//! Strings that are plucked or struck with light hammers, on the bodies they stand on.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

/// One instrument: `plucked` with these settings. What the velocity does is in the node.
/// Controller 74 is the hand (harder, nearer the bridge, less damped), 71 is the palm.
fn strung(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let string = p.add("plucked", "String", settings);
    p.knob(knob::BRIGHTNESS, &string, PortId::ParamMod3, By::Add, 0.35);
    p.knob_down(knob::BRIGHTNESS, &string, PortId::ParamMod2, By::Add, 0.35);
    p.out(&string, 1.0);
    (p, string)
}

fn nylon() -> Patch {
    strung(
        "plucked_nylon",
        json!({"body_type": "Guitar", "vel_level": 0.0, "hardness": 0.45, "position": 0.26, "damping": 0.3,
            "decay": 11.0, "decay_key": 0.8, "load": 0.2, "knock": 1.0, "body": 0.8, "noise": 0.3,
            "angle": 0.7}),
    )
    .0
}

pub fn add(bank: &mut Bank) {
    let nylon = bank.patch(nylon());
    let (sitar, _) = strung(
        "plucked_sitar",
        json!({"body_type": "Gourd", "vel_level": 0.8, "hardness": 0.9, "position": 0.12, "damping": 0.1,
            "decay": 14.0, "decay_key": 0.5, "load": 0.2, "buzz": 1.0, "gap": -0.06, "buzz_at": 0.016,
            "release": 3.0}),
    );
    let sitar = bank.patch(sitar);
    bank.program(json!({"program": 104, "bank": 99, "name": "x", "patch": sitar, "polyphony": 8, "gain": 1.0, "dynamics": 0}));
    bank.program(
        json!({"program": 24, "bank": 99, "name": "x", "patch": nylon, "polyphony": 8, "gain": 1.0,
        "vibrato": {"wheel": 0.6}}),
    );
}
