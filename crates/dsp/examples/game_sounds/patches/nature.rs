//! Weather, fire and water: the `nature` node's six models, each with its own macros.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::{softer, Maker};
use crate::patch::{port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("campfire", campfire),
    ("rain", rain),
    ("thunder", thunder),
    ("wind", wind),
    ("sea", sea),
    ("brook", brook),
];

/// One voice that fades in and out: it is always there somewhere.
fn ambience(p: &mut Patch, attack: f64, release: f64) {
    p.voices(1);
    p.amp(json!({"attack": attack, "decay": 0, "sustain": 1, "release": release}));
}

/// The model that `settings` name, with the knobs that `macros` turn: from 0 to 1, `at` where they start.
fn nature(p: &mut Patch, name: &str, settings: Value, macros: &[(PortId, f64)]) -> Node {
    let node = p.add("nature", name, settings);
    for (index, (input, at)) in macros.iter().enumerate() {
        p.turn(index, &node, *input, By::Add, 1.0);
        p.start(index, *at);
    }
    // Played softly it is further off.
    softer(p, &node, port::M4, 0.5);
    node
}

fn campfire(p: &mut Patch) {
    ambience(p, 0.2, 0.6);
    let fire = nature(
        p,
        "Fire",
        json!({"model": "Fire", "amount": 0, "detail": 0, "character": 0}),
        &[(port::M1, 0.5), (port::M2, 0.55), (port::M3, 0.25)],
    );
    p.out(&fire, 0.76);
}

fn rain(p: &mut Patch) {
    ambience(p, 0.3, 0.8);
    let rain = nature(
        p,
        "Rain",
        json!({"model": "Rain", "amount": 0, "detail": 0, "character": 0, "width": 1}),
        &[(port::M1, 0.5), (port::M3, 0.0), (port::M2, 0.5)],
    );
    p.out(&rain, 0.64);
}

fn thunder(p: &mut Patch) {
    p.voices(2);
    let bolt = nature(
        p,
        "Lightning",
        json!({"model": "Thunder", "amount": 0, "distance": 0, "character": 0.7, "width": 1}),
        &[(port::M4, 0.3), (port::M1, 0.5)],
    );
    p.out(&bolt, 0.52);
}

fn wind(p: &mut Patch) {
    ambience(p, 1.0, 1.5);
    let wind = nature(
        p,
        "Air",
        json!({"model": "Wind", "amount": 0, "detail": 0, "character": 0, "width": 1}),
        &[(port::M1, 0.6), (port::M3, 0.25), (port::M2, 0.4)],
    );
    p.out(&wind, 0.48);
}

fn sea(p: &mut Patch) {
    ambience(p, 1.0, 2.0);
    let sea = nature(
        p,
        "Waves",
        json!({"model": "Sea", "amount": 0, "detail": 0.5, "character": 0.3, "distance": 0, "width": 1}),
        &[(port::M1, 0.55), (port::M4, 0.0)],
    );
    p.out(&sea, 0.52);
}

fn brook(p: &mut Patch) {
    ambience(p, 0.2, 0.5);
    let brook = nature(
        p,
        "Water",
        json!({"model": "Brook", "amount": 0, "detail": 0.5, "character": 0, "width": 1}),
        &[(port::M1, 0.5), (port::M3, 0.4)],
    );
    p.out(&brook, 0.8);
}
