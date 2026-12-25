//! Reeds: oboe, clarinet, bassoon, saxophones, accordions, mouth organs, bagpipes and their
//! relatives, all of them the `reed` node.
//!
//! What makes one of them is what a maker and a player decide. The tube: a cone (oboe,
//! bassoon, saxophone) or a cylinder (clarinet), how wide it begins (`throat`), where the row of open holes lets
//! the sound out (`holes`). The reed: how stiff, how wide open the lips leave it. Free reeds
//! have how many to a key, their octaves and how they beat.

use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId;
use serde_json::{json, Value};

/// A reed that is blown. Its breath follows the velocity by itself, and with it the tone
/// and a part of the level: `dynamics` of a program is what is left of it.
fn blown(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let reed = p.add("reed", "Reed", settings);
    let velocity = p.velocity();
    // Nobody blows two notes with quite the same force.
    p.set(&velocity, json!({"randomize": 0.06}));
    p.knob(knob::BRIGHTNESS, &reed, PortId::CutoffMod, By::Times, 2.0);
    p.knob(knob::RESONANCE, &reed, PortId::ParamMod2, By::Times, 2.0);
    p.knob(knob::BREATH, &reed, PortId::ParamMod1, By::Add, 0.25);
    p.out(&reed, 1.0);
    (p, reed)
}

/// Adds a program: its patch, what it changes of the reed, and what the bank keeps of it.
fn program(bank: &mut Bank, mut entry: Value, reed: Value) {
    let settings = reed.as_object().expect("settings of the reed");
    let set = settings.iter().map(|(key, v)| json!(["Reed", key, v]));
    entry["set"] = set.collect();
    entry["polyphony"] = entry.get("polyphony").cloned().unwrap_or(json!(8));
    entry["chorus"] = entry.get("chorus").cloned().unwrap_or(json!(0.5));
    bank.program(entry);
}

pub fn add(bank: &mut Bank) {
    let (double, _) = blown(
        "reed_double",
        json!({"reed": "Double", "breath": 0.75, "velocity": 0.75}),
    );
    let double = bank.patch(double);
    let (single, _) = blown(
        "reed_single",
        json!({"reed": "Single", "breath": 0.75, "velocity": 0.75}),
    );
    let single = bank.patch(single);
    let (mut sax, blow) = blown(
        "reed_sax",
        json!({"reed": "Single", "breath": 0.75, "velocity": 0.75, "bore": 1.0}),
    );
    // Half of a saxophone's wheel is vibrato, the other half the growl.
    sax.knob(knob::WHEEL, &blow, PortId::ParamMod4, By::Add, 0.6);
    let sax = bank.patch(sax);
    let (free, _) = blown(
        "reed_free",
        json!({"reed": "Free", "breath": 0.75, "velocity": 0.6}),
    );
    let free = bank.patch(free);
    woodwinds(bank, &double, &single);
    saxophones(bank, &sax);
    squeezed(bank, &free);
}

fn woodwinds(bank: &mut Bank, double: &str, single: &str) {
    program(
        bank,
        json!({"program": 68, "patch": double, "gain": 0.6, "dynamics": 0.6,
            "vibrato": {"depth": 10, "delay": 0.35}}),
        json!({"throat": 0.155, "holes": 1360, "bell": 0.76, "strength": 0.2, "lip": 0.45,
            "lowest": 58, "register": 74, "attack": 0.03, "release": 0.12, "air": 0.06}),
    );
    program(
        bank,
        json!({"program": 69, "patch": double, "gain": 0.6, "dynamics": 0.6,
            "vibrato": {"depth": 10, "delay": 0.35}}),
        json!({"throat": 0.32, "holes": 1000, "bell": 0.5, "strength": 0.2, "lip": 0.45,
            "lowest": 52, "register": 67, "attack": 0.04, "release": 0.14, "air": 0.07}),
    );
    program(
        bank,
        json!({"program": 70, "patch": double, "gain": 0.6, "dynamics": 0.6,
            "vibrato": {"depth": 6, "delay": 0.35}}),
        json!({"throat": 0.65, "holes": 550, "bell": 0.1, "strength": 0.6, "lip": 0.9,
            "lowest": 34, "register": 53, "attack": 0.035, "release": 0.12, "air": 0.06}),
    );
    program(
        bank,
        json!({"program": 71, "patch": single, "gain": 0.6, "dynamics": 0.6}),
        json!({"bore": 0.0, "throat": 0.4, "holes": 1100, "bell": 0.28, "strength": 0.8, "lip": 0.75,
            "lowest": 50, "register": 70, "attack": 0.03, "release": 0.1, "air": 0.07}),
    );
}

fn saxophones(bank: &mut Bank, patch: &str) {
    let sax = |number: u32, gain: f64, cents: f64| {
        json!({"program": number, "patch": patch, "gain": gain, "dynamics": 0.6,
            "vibrato": {"depth": cents, "delay": 0.35, "rate": 5.2, "wheel": 0.5}})
    };
    program(
        bank,
        sax(64, 0.6, 12.0),
        json!({"throat": 0.34, "holes": 1500, "bell": 0.7, "strength": 0.25, "lip": 0.5,
            "lowest": 56, "register": 75, "attack": 0.03, "release": 0.12, "air": 0.1}),
    );
    program(
        bank,
        sax(65, 0.6, 12.0),
        json!({"throat": 0.66, "holes": 850, "bell": 0.35, "strength": 0.22, "lip": 0.35,
            "lowest": 49, "register": 68, "attack": 0.03, "release": 0.12, "air": 0.1}),
    );
    program(
        bank,
        sax(66, 0.6, 12.0),
        json!({"throat": 0.83, "holes": 680, "bell": 0.25, "strength": 0.2, "lip": 0.25,
            "lowest": 44, "register": 63, "attack": 0.035, "release": 0.13, "air": 0.14}),
    );
    program(
        bank,
        sax(67, 0.6, 9.0),
        json!({"throat": 0.97, "holes": 520, "bell": 0.2, "strength": 0.2, "lip": 0.25,
            "lowest": 36, "register": 55, "attack": 0.035, "release": 0.13, "air": 0.12}),
    );
}

fn squeezed(bank: &mut Bank, patch: &str) {
    let free = |number: u32, gain: f64| {
        json!({"program": number, "patch": patch, "gain": gain, "dynamics": 0.6,
            "vibrato": {"wheel": 0.5}})
    };
    program(
        bank,
        free(21, 0.6),
        json!({"ranks": 3, "beating": 14, "stops": "Unison", "holes": 2200, "attack": 0.03, "release": 0.08}),
    );
    program(
        bank,
        free(23, 0.6),
        json!({"ranks": 2, "beating": 1.5, "stops": "Unison and octave", "holes": 1800, "attack": 0.02, "release": 0.05}),
    );
    program(
        bank,
        free(22, 0.6),
        json!({"ranks": 1, "holes": 3500, "attack": 0.02, "release": 0.06, "air": 0.1}),
    );
}
