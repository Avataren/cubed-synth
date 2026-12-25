//! Reeds: oboe, clarinet, bassoon, saxophones, accordions, mouth organs, bagpipes and their
//! relatives, all of them the `reed` node.
//!
//! What makes one of them is what a maker and a player decide. The tube: a cone (oboe,
//! bassoon, saxophone) or a cylinder (clarinet), how wide it begins (`throat`), from what pitch
//! on its open holes let the sound out (`holes`). The reed: how stiff it is, and how far open the
//! lips leave it (`lip`: a hard bite is a narrow slit). Free reeds have how many there are to a
//! key, their octaves and how they beat.
//!
//! The numbers were found by laying the partials the node makes beside those of recordings of
//! the instruments, soft and loud over their compass, and of the reference font.

use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId;
use serde_json::{json, Value};

/// A reed that is blown. Its breath follows the velocity by itself, and with it the tone
/// and a part of the level: `dynamics` of a program is what is left of it.
pub fn blown(name: &str, settings: Value) -> (Patch, Node) {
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

/// A program as the bank keeps it, before what is its own is added.
pub fn entry_of(number: u8, patch: &str, gain: f64) -> Value {
    json!({"program": number, "patch": patch, "gain": gain, "dynamics": 0.7,
        "polyphony": 8, "chorus": 0.5})
}

/// Adds a program: what the bank keeps of it, and what it changes of the reed.
pub fn program(bank: &mut Bank, mut entry: Value, reed: Value) {
    let settings = reed.as_object().expect("settings of the reed");
    let set = settings.iter().map(|(key, v)| json!(["Reed", key, v]));
    entry["set"] = set.collect();
    bank.program(entry);
}

pub fn add(bank: &mut Bank) {
    let patch = |bank: &mut Bank, name: &str, reed: &str| {
        let (p, _) = blown(name, json!({"reed": reed}));
        bank.patch(p)
    };
    let double = patch(bank, "reed_double", "Double");
    let single = patch(bank, "reed_single", "Single");
    let free = patch(bank, "reed_free", "Free");
    let (mut sax, reed) = blown("reed_sax", json!({"reed": "Single"}));
    // Half of a saxophone's wheel is vibrato, the other half the growl.
    sax.knob(knob::WHEEL, &reed, PortId::ParamMod4, By::Add, 0.6);
    let sax = bank.patch(sax);
    woodwinds(bank, &double, &single);
    saxophones(bank, &sax);
    squeezed(bank, &free);
    pipers(bank, &double);
    super::reeds_own::add(bank, &double, &sax, &free);
}

fn woodwinds(bank: &mut Bank, double: &str, single: &str) {
    let sings = |mut entry: Value, cents: f64| {
        entry["vibrato"] = json!({"depth": cents, "delay": 0.35});
        entry
    };
    program(
        bank,
        sings(entry_of(68, double, 0.6), 10.0),
        json!({"throat": 0.21, "holes": 1320, "bell": 0.84, "facing": 0.45, "strength": 0.75,
            "lip": 0.2, "breath": 0.65, "velocity": 0.6, "lowest": 58, "register": 74,
            "attack": 0.025, "release": 0.12, "air": 0.04}),
    );
    program(
        bank,
        sings(entry_of(69, double, 0.6), 10.0),
        json!({"throat": 0.1, "holes": 2200, "bell": 0.55, "facing": 0.4, "strength": 0.35,
            "lip": 0.25, "breath": 0.8, "velocity": 0.65, "lowest": 52, "register": 67,
            "attack": 0.03, "release": 0.14, "air": 0.04}),
    );
    program(
        bank,
        sings(entry_of(70, double, 0.6), 6.0),
        json!({"throat": 0.27, "holes": 580, "bell": 0.23, "facing": 0.15, "strength": 0.12,
            "lip": 0.4, "breath": 0.7, "velocity": 0.7, "lowest": 34, "register": 53,
            "attack": 0.025, "release": 0.12, "air": 0.04}),
    );
    let clarinet = json!({"bore": 0.0, "holes": 2050, "bell": 0.75, "facing": 0.2, "strength": 0.3,
        "lip": 0.8, "breath": 0.88, "velocity": 0.8, "lowest": 50, "register": 70,
        "attack": 0.025, "release": 0.1, "air": 0.05});
    program(bank, entry_of(71, single, 0.6), clarinet);
    let mut bass = entry_of(71, single, 0.6);
    bass["bank"] = json!(8);
    bass["also"] = json!([[121, 1]]);
    bass["name"] = json!("Bass Clarinet");
    program(
        bank,
        bass,
        json!({"bore": 0.0, "holes": 1700, "bell": 0.85, "facing": 0.35, "strength": 0.35,
            "lip": 0.8, "breath": 0.88, "velocity": 0.7, "lowest": 34, "register": 58,
            "attack": 0.03, "release": 0.12, "air": 0.06}),
    );
}

fn saxophones(bank: &mut Bank, patch: &str) {
    let sax = |number: u8, gain: f64, cents: f64| {
        let mut entry = entry_of(number, patch, gain);
        entry["vibrato"] = json!({"depth": cents, "delay": 0.35, "rate": 5.2, "wheel": 0.5});
        entry
    };
    program(
        bank,
        sax(64, 0.6, 12.0),
        json!({"throat": 0.55, "holes": 2500, "bell": 0.95, "facing": 0.4, "strength": 0.35,
            "lip": 0.4, "breath": 0.78, "velocity": 0.72, "lowest": 56, "register": 75,
            "attack": 0.025, "release": 0.1, "air": 0.07}),
    );
    program(
        bank,
        sax(65, 0.6, 12.0),
        json!({"throat": 0.64, "holes": 2500, "bell": 0.75, "facing": 0.55, "strength": 0.12,
            "lip": 0.35, "breath": 0.8, "velocity": 0.8, "lowest": 49, "register": 68,
            "attack": 0.025, "release": 0.1, "air": 0.07}),
    );
    program(
        bank,
        sax(66, 0.6, 12.0),
        json!({"throat": 0.43, "holes": 2500, "bell": 0.8, "facing": 0.68, "strength": 0.2,
            "lip": 0.25, "breath": 0.88, "velocity": 0.68, "lowest": 44, "register": 63,
            "attack": 0.03, "release": 0.11, "air": 0.08}),
    );
    program(
        bank,
        sax(67, 0.6, 9.0),
        json!({"throat": 0.35, "holes": 2400, "bell": 0.3, "facing": 0.8, "strength": 0.6,
            "lip": 0.25, "breath": 0.85, "velocity": 0.6, "lowest": 36, "register": 55,
            "attack": 0.03, "release": 0.12, "air": 0.08}),
    );
}

/// Free reeds, and bellows or lungs.
fn squeezed(bank: &mut Bank, patch: &str) {
    let free = |number: u8, gain: f64| {
        let mut entry = entry_of(number, patch, gain);
        entry["vibrato"] = json!({"wheel": 0.5});
        entry
    };
    program(
        bank,
        free(21, 0.6),
        json!({"ranks": 3, "beating": 13, "stops": "Unison", "holes": 4800, "lip": 0.25,
            "strength": 0.3, "breath": 0.65, "velocity": 0.6, "attack": 0.03, "release": 0.07,
            "width": 0.6}),
    );
    // The reeds of a bandoneon do not beat: one of each pair is an octave above the other.
    program(
        bank,
        free(23, 0.6),
        json!({"ranks": 2, "beating": 1.5, "stops": "Unison and octave", "holes": 3500,
            "lip": 0.3, "strength": 0.4, "breath": 0.7, "velocity": 0.7, "attack": 0.02,
            "tongue": 0.6, "release": 0.05, "width": 0.3}),
    );
    let mut harp = free(22, 0.6);
    harp["vibrato"] = json!({"depth": 6, "delay": 0.5, "rate": 5.2, "wheel": 0.7});
    program(
        bank,
        harp,
        json!({"ranks": 1, "holes": 6500, "lip": 0.35, "strength": 0.8, "breath": 0.7,
            "velocity": 0.7, "attack": 0.025, "release": 0.06, "air": 0.1, "sink": 0.4}),
    );
}

/// Pipes that are blown by a bag, and those that are blown to be heard across a village.
fn pipers(bank: &mut Bank, double: &str) {
    let (mut p, _) = blown(
        "reed_bagpipe",
        json!({"reed": "Double", "throat": 0.3, "holes": 3000, "bell": 0.9, "facing": 0.75,
            "strength": 0.6, "lip": 0.25, "breath": 0.85, "velocity": 0.0, "lowest": 55,
            "register": 80, "attack": 0.012, "tongue": 0.4, "release": 0.08, "waver": 0.2,
            "air": 0.04}),
    );
    // Each key brings its drone, an octave below: a single reed on a cylinder.
    let drone = p.add(
        "reed",
        "Drone",
        json!({"reed": "Single", "bore": 0.0, "holes": 1400, "bell": 0.6, "facing": 0.5,
            "strength": 0.3, "lip": 0.6, "breath": 0.75, "velocity": 0.0, "lowest": 30,
            "register": 100, "tune": -12, "attack": 0.12, "release": 0.12, "waver": 0.3,
            "air": 0.04}),
    );
    p.out(&drone, 0.45);
    let bagpipe = bank.patch(p);
    let mut entry = entry_of(109, &bagpipe, 0.6);
    entry["dynamics"] = json!(0);
    program(bank, entry, json!({}));
    let mut shanai = entry_of(111, double, 0.6);
    shanai["vibrato"] = json!({"rate": 5.2, "depth": 18, "delay": 0.4});
    program(
        bank,
        shanai,
        json!({"throat": 0.3, "holes": 2600, "bell": 0.95, "facing": 0.8, "strength": 0.45,
            "lip": 0.2, "breath": 0.85, "velocity": 0.5, "lowest": 55, "register": 74,
            "scoop": 80, "attack": 0.02, "tongue": 0.4, "release": 0.07, "waver": 0.5,
            "air": 0.08}),
    );
}
