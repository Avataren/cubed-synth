//! Reeds: oboe, clarinet, bassoon, saxophones, accordions, mouth organs, bagpipes and their
//! relatives, all of them the `reed` node.
//!
//! What makes one of them is what a maker and a player decide. The tube: a cone (oboe,
//! bassoon, saxophone) or a cylinder (clarinet), how wide it begins (`throat`), from what pitch
//! on its open holes let the sound out (`holes`). The reed: how stiff it is, and how far open the
//! lips leave it (`lip`: a hard bite is a narrow slit). Free reeds have how many there are to a
//! key, their octaves and how they beat.
//!
//! The numbers were found by laying what the node makes beside recordings of the instruments,
//! soft and loud, over their compass.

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

/// How loud a program is, and how much of its level follows the velocity beside the breath.
pub type Loud = (f64, f64);

/// A program as the bank keeps it, before what is its own is added.
pub fn entry_of(number: u8, patch: &str, (gain, dynamics): Loud) -> Value {
    json!({"program": number, "patch": patch, "gain": gain, "dynamics": dynamics,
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
    // One breath for a line of notes, which gives way so many dB between them.
    let line = |mut entry: Value| {
        entry["line"] = json!(11);
        entry
    };
    let sings = |mut entry: Value, cents: f64| {
        entry["vibrato"] = json!({"depth": cents, "delay": 0.35});
        line(entry)
    };
    program(
        bank,
        sings(entry_of(68, double, (0.885, 0.91)), 10.0),
        json!({"throat": 0.17, "holes": 1450, "bell": 0.8, "facing": 0.95, "strength": 0.75,
            "lip": 0.25, "breath": 0.73, "velocity": 0.8, "lowest": 58, "register": 74,
            "attack": 0.025, "release": 0.12, "air": 0.018, "chamber": 0.65}),
    );
    program(
        bank,
        sings(entry_of(69, double, (0.640, 0.88)), 10.0),
        json!({"throat": 0.61, "holes": 1190, "bell": 0.96, "facing": 0.9, "strength": 0.66,
            "lip": 0.0, "breath": 0.85, "velocity": 0.3, "lowest": 52, "register": 67,
            "attack": 0.014, "tongue": 0.027, "release": 0.027, "air": 0.001, "chamber": 0.21}),
    );
    program(
        bank,
        sings(entry_of(70, double, (1.580, 0.58)), 6.0),
        json!({"throat": 0.03, "holes": 660, "bell": 0.51, "facing": 1.0, "strength": 0.67,
            "lip": 0.0, "breath": 0.43, "velocity": 0.84, "lowest": 34, "register": 53,
            "attack": 0.02, "tongue": 0.03, "release": 0.038, "air": 0.002, "chamber": 0.57}),
    );
    let clarinet = json!({"bore": 0.0, "throat": 0.14, "holes": 2270, "bell": 0.56,
        "facing": 0.08, "strength": 0.43, "lip": 1.0, "breath": 0.88, "velocity": 0.6,
        "lowest": 50, "register": 70, "attack": 0.024, "tongue": 0.98, "release": 0.11,
        "air": 0.004, "chamber": 0.43});
    program(bank, line(entry_of(71, single, (0.550, 0.66))), clarinet);
    let mut bass = line(entry_of(71, single, (0.669, 0.92)));
    bass["bank"] = json!(8);
    bass["also"] = json!([[121, 1]]);
    bass["name"] = json!("Bass Clarinet");
    program(
        bank,
        bass,
        json!({"bore": 0.0, "holes": 2150, "bell": 0.45, "facing": 0.5, "strength": 0.22,
            "lip": 0.8, "breath": 0.88, "velocity": 0.62, "lowest": 34, "register": 58,
            "attack": 0.03, "release": 0.12, "air": 0.03, "throat": 0.2, "chamber": 0.32}),
    );
}

fn saxophones(bank: &mut Bank, patch: &str) {
    let sax = |number: u8, loud: Loud, cents: f64| {
        let mut entry = entry_of(number, patch, loud);
        entry["vibrato"] = json!({"depth": cents, "delay": 0.35, "rate": 5.2, "wheel": 0.5});
        entry["line"] = json!(10);
        entry
    };
    program(
        bank,
        sax(64, (0.562, 0.47), 12.0),
        json!({"throat": 0.85, "holes": 1900, "bell": 0.95, "facing": 0.8, "strength": 0.36,
            "lip": 0.7, "breath": 0.88, "velocity": 0.75, "lowest": 56, "register": 75,
            "attack": 0.025, "release": 0.1, "air": 0.02, "chamber": 0.14}),
    );
    program(
        bank,
        sax(65, (0.54, 0.57), 12.0),
        json!({"throat": 0.5, "holes": 2400, "bell": 0.88, "facing": 1.0, "strength": 0.25,
            "lip": 0.5, "breath": 0.92, "velocity": 0.65, "lowest": 49, "register": 68,
            "attack": 0.025, "release": 0.1, "air": 0.022, "chamber": 0.12}),
    );
    program(
        bank,
        sax(66, (0.656, 0.6), 12.0),
        json!({"throat": 0.5, "holes": 2350, "bell": 0.75, "facing": 1.0, "strength": 0.35,
            "lip": 0.35, "breath": 0.92, "velocity": 0.62, "lowest": 44, "register": 63,
            "attack": 0.03, "release": 0.11, "air": 0.03, "chamber": 0.12}),
    );
    program(
        bank,
        sax(67, (0.459, 0.44), 9.0),
        json!({"throat": 0.42, "holes": 2400, "bell": 0.28, "facing": 0.65, "strength": 0.5,
            "lip": 0.3, "breath": 0.86, "velocity": 0.7, "lowest": 36, "register": 55,
            "attack": 0.03, "release": 0.12, "air": 0.03, "chamber": 0.39}),
    );
}

/// Free reeds, and bellows or lungs.
fn squeezed(bank: &mut Bank, patch: &str) {
    let free = |number: u8, loud: Loud| {
        let mut entry = entry_of(number, patch, loud);
        entry["vibrato"] = json!({"wheel": 0.5});
        entry
    };
    // Two reeds to a key, one an octave above the other, which hardly beat against it.
    program(
        bank,
        free(21, (1.53, 0.67)),
        json!({"ranks": 2, "beating": 3, "stops": "Unison and octave", "holes": 2940,
            "lip": 0.16, "strength": 0.9, "breath": 0.4, "velocity": 0.64, "attack": 0.003,
            "release": 0.033, "width": 0.3, "tongue": 1.0, "sink": 0.15, "air": 0.0}),
    );
    // The reeds of a bandoneon do not beat: one of each pair is an octave above the other.
    program(
        bank,
        free(23, (0.92, 0.62)),
        json!({"ranks": 2, "beating": 1.5, "stops": "Unison and octave", "holes": 3200,
            "lip": 0.3, "strength": 0.4, "breath": 0.75, "velocity": 0.7, "attack": 0.005,
            "tongue": 1.0, "release": 0.05, "width": 0.3, "air": 0.015}),
    );
    let mut harp = free(22, (1.215, 0.96));
    harp["vibrato"] = json!({"depth": 6, "delay": 0.5, "rate": 5.2, "wheel": 0.7});
    program(
        bank,
        harp,
        json!({"ranks": 1, "holes": 2300, "lip": 0.12, "strength": 1.0, "breath": 0.62,
            "velocity": 0.7, "attack": 0.01, "release": 0.06, "air": 0.03, "sink": 0.4, "tongue": 0.7}),
    );
}

/// Pipes that are blown by a bag, and those that are blown to be heard across a village.
fn pipers(bank: &mut Bank, double: &str) {
    let (p, _) = blown(
        "reed_bagpipe",
        json!({"reed": "Double", "throat": 0.3, "holes": 2300, "bell": 0.9, "facing": 0.65,
            "strength": 0.6, "lip": 0.25, "breath": 0.85, "velocity": 0.0, "lowest": 55,
            "register": 80, "attack": 0.012, "tongue": 0.4, "release": 0.08, "waver": 0.2,
            "air": 0.02, "chamber": 0.25}),
    );
    // Only the chanter: a drone stays on one note, and songs that want it have written it.
    let bagpipe = bank.patch(p);
    let entry = entry_of(109, &bagpipe, (0.562, 0.0));
    program(bank, entry, json!({}));
    let mut shanai = entry_of(111, double, (0.555, 0.6));
    shanai["vibrato"] = json!({"rate": 5.2, "depth": 18, "delay": 0.4});
    program(
        bank,
        shanai,
        json!({"throat": 0.3, "holes": 2600, "bell": 0.95, "facing": 0.9, "strength": 0.45,
            "lip": 0.2, "breath": 0.85, "velocity": 0.5, "lowest": 55, "register": 74,
            "scoop": 80, "attack": 0.02, "tongue": 0.4, "release": 0.07, "waver": 0.5,
            "air": 0.03, "chamber": 0.3}),
    );
}
