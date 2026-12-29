//! Reeds beyond the General MIDI ones, each a variation of the program it is nearest to:
//! instruments that are not on that list, and players who play those that are in their own way.

use super::patch::{knob, By, Node, Patch};
use super::reeds::{blown, entry_of, program, Loud};
use super::Bank;
use cubed_dsp::PortId;
use serde_json::{json, Value};

/// A variation: `number` and its bank, a name, the patch, how loud it is, what the entry says
/// besides, and what is set of the reed.
#[allow(clippy::too_many_arguments)]
fn own(
    bank: &mut Bank,
    (number, variation): (u8, u8),
    name: &str,
    patch: &str,
    loud: Loud,
    more: Value,
    reed: Value,
) {
    let mut entry = entry_of(number, patch, loud);
    entry["bank"] = json!(variation);
    entry["name"] = json!(name);
    for (key, value) in more.as_object().expect("an entry's settings") {
        entry[key] = value.clone();
    }
    program(bank, entry, reed);
}

/// A tune by one player: a new key while the last is down slurs into it.
fn alone(vibrato: Value) -> Value {
    json!({"mono": true, "legato": true, "polyphony": 2, "vibrato": vibrato})
}

/// Reeds that hold one note under whatever is played: each a number of semitones from `key`.
/// (A tune whose notes do not hang together starts them again: they must be back at once.)
fn drones(p: &mut Patch, key: u8, reeds: &[(&str, f32, Value)]) {
    let still = p.add("performance", "Still", json!({"key_centre": key}));
    for (name, amount, settings) in reeds {
        let drone = p.add("reed", name, settings.clone());
        // The key's distance from the drone's, taken off again.
        let from = (&still, PortId::AudioOutput2);
        p.connect(from, (&drone, PortId::DetuneMod), By::Add, -12.0, 0);
        p.out(&drone, *amount);
    }
}

pub fn add(bank: &mut Bank, double: &str, growling: &str, free: &str) {
    pipes(bank, double, growling);
    saxophones(bank, growling);
    boxes(bank, free);
    let (long, _) = long_pipe();
    let long = bank.patch(long);
    let slow = json!({"polyphony": 6, "vibrato": {"depth": 0, "wheel": 0.3}});
    // A reed on a pipe that nobody could build: 30 feet of it and more for the lowest keys.
    own(
        bank,
        (70, 65),
        "Foghorn",
        &long,
        (0.53, 0.4),
        slow,
        json!({}),
    );
}

fn pipes(bank: &mut Bank, double: &str, growling: &str) {
    let sung = json!({"depth": 26, "rate": 5.7, "delay": 0.12, "wheel": 0.6});
    own(
        bank,
        (71, 64),
        "Klezmer Clarinet",
        growling,
        (0.539, 0.54),
        alone(sung),
        json!({"bore": 0.0, "throat": 0.4, "holes": 2300, "bell": 0.8, "facing": 0.45,
            "strength": 0.3, "lip": 0.45, "breath": 0.85, "velocity": 0.7, "lowest": 50,
            "register": 70, "scoop": 110, "slur": 0.045, "attack": 0.03, "release": 0.09,
            "waver": 0.4, "air": 0.04}),
    );
    own(
        bank,
        (70, 64),
        "Contrabassoon",
        double,
        (0.701, 0.72),
        json!({"vibrato": {"depth": 5, "delay": 0.4}, "line": 11}),
        json!({"throat": 0.6, "holes": 380, "bell": 0.25, "facing": 0.5, "strength": 0.2,
            "lip": 0.4, "breath": 0.75, "velocity": 0.6, "lowest": 22, "register": 41,
            "attack": 0.04, "release": 0.16, "air": 0.04, "keys": 0.4}),
    );
    own(
        bank,
        (68, 64),
        "Shawm",
        double,
        (0.789, 1.25),
        json!({"vibrato": {"depth": 14, "delay": 0.2, "rate": 6.0}, "line": 11}),
        json!({"throat": 0.35, "holes": 2600, "bell": 1.0, "facing": 0.8, "strength": 0.6,
            "lip": 0.15, "breath": 0.9, "velocity": 0.35, "lowest": 55, "register": 72,
            "attack": 0.015, "tongue": 0.8, "release": 0.07, "waver": 0.5, "air": 0.03}),
    );
    let slow = json!({"depth": 30, "rate": 4.7, "delay": 0.3, "wheel": 0.6});
    own(
        bank,
        (68, 65),
        "Duduk",
        double,
        (1.42, 0.99),
        alone(slow),
        json!({"bore": 0.06, "holes": 1100, "bell": 0.35, "facing": 0.1, "strength": 0.15,
            "lip": 0.6, "breath": 0.6, "velocity": 0.7, "lowest": 50, "register": 90,
            "scoop": 60, "slur": 0.07, "attack": 0.06, "tongue": 0.1, "release": 0.2,
            "waver": 0.5, "air": 0.07}),
    );
    own(
        bank,
        (68, 66),
        "Crumhorn",
        double,
        (0.434, 0.15),
        json!({"vibrato": {"depth": 0}, "line": 11}),
        json!({"bore": 0.0, "holes": 3200, "bell": 0.6, "facing": 0.55, "strength": 0.5,
            "lip": 0.45, "breath": 0.8, "velocity": 0.1, "lowest": 41, "register": 100,
            "attack": 0.012, "tongue": 0.9, "release": 0.05, "waver": 0.15, "air": 0.02}),
    );
    // The chanter of a pipe with a bellows, and its drones: they go on under a tune whose notes
    // hang together.
    let (mut p, _) = blown(
        "reed_uilleann",
        json!({"reed": "Double", "throat": 0.1, "holes": 2200, "bell": 0.7, "facing": 0.5,
            "strength": 0.45, "lip": 0.3, "breath": 0.75, "velocity": 0.1, "lowest": 62,
            "register": 74, "attack": 0.012, "tongue": 0.6, "slur": 0.012, "release": 0.08,
            "waver": 0.3, "air": 0.02}),
    );
    // A tenor and a bass drone. Their tongues of cane mind their tubes as little as a tongue of
    // brass does its frame.
    let two = json!({"reed": "Free", "ranks": 2, "stops": "Unison and octave below",
        "beating": 1.5, "holes": 1600, "lip": 0.3, "strength": 0.6, "breath": 0.7,
        "velocity": 0.0, "tune": -12, "attack": 0.004, "tongue": 1.0, "release": 0.6,
        "waver": 0.3, "width": 0.3, "air": 0.02});
    drones(&mut p, 62, &[("Drones", 0.35, two)]);
    let uilleann = bank.patch(p);
    let turns = alone(json!({"depth": 14, "rate": 5.5, "delay": 0.3, "wheel": 0.5}));
    own(
        bank,
        (109, 64),
        "Uilleann Pipes",
        &uilleann,
        (0.83, 0.3),
        turns,
        json!({}),
    );
}

fn saxophones(bank: &mut Bank, growling: &str) {
    let slow = json!({"depth": 22, "rate": 4.8, "delay": 0.35, "wheel": 0.5});
    own(
        bank,
        (66, 8),
        "Breathy Tenor",
        growling,
        (1.61, 0.46),
        alone(slow),
        json!({"throat": 0.55, "chamber": 0.5, "holes": 1300, "bell": 0.6, "facing": 0.4, "strength": 0.15,
            "lip": 0.25, "breath": 0.45, "velocity": 0.75, "lowest": 44, "register": 63,
            "scoop": 45, "slur": 0.035, "attack": 0.07, "tongue": 0.15, "release": 0.22,
            "waver": 0.5, "air": 0.22, "keys": 0.4}),
    );
    let wide = json!({"depth": 30, "rate": 5.6, "delay": 0.15, "wheel": 0.5});
    own(
        bank,
        (65, 9),
        "Screaming Alto",
        growling,
        (0.534, 0.66),
        alone(wide),
        json!({"throat": 0.75, "chamber": 0.1, "holes": 2600, "bell": 0.85, "facing": 0.85, "strength": 0.3,
            "lip": 0.2, "breath": 0.98, "velocity": 0.4, "lowest": 49, "register": 68,
            "growl": 0.22, "growl_hz": 95, "scoop": 90, "slur": 0.03, "attack": 0.02,
            "tongue": 0.7, "release": 0.1, "waver": 0.4, "air": 0.05}),
    );
    // An alto and a tenor on every note, never quite together.
    let mut p = Patch::new("reed_sax_section");
    let chairs = [
        ("Reed", 0.85, 2400, (49, 68), 0.024, 30, (0.75, 0.4)),
        ("Third", 0.55, 2300, (44, 63), 0.036, 45, (0.4, 0.75)),
    ];
    for (name, throat, holes, (lowest, register), attack, scoop, sides) in chairs {
        let sax = p.add(
            "reed",
            name,
            json!({"reed": "Single", "throat": throat, "chamber": 0.22, "holes": holes,
                "bell": 0.8, "facing": 0.65, "strength": 0.15, "lip": 0.3, "breath": 0.88, "velocity": 0.7,
                "lowest": lowest, "register": register, "attack": attack, "scoop": scoop,
                "tongue": 0.6, "release": 0.09, "waver": 0.8, "air": 0.04}),
        );
        knobs(&mut p, &sax);
        let mixer = p.mixer();
        let from = (&sax, PortId::AudioOutput0);
        p.connect(from, (&mixer, PortId::AudioInput0), By::Add, sides.0, 0);
        p.connect(from, (&mixer, PortId::AudioInput1), By::Add, sides.1, 0);
    }
    let section = bank.patch(p);
    let together = json!({"polyphony": 6, "vibrato": {"depth": 7, "delay": 0.4}});
    own(
        bank,
        (65, 64),
        "Sax Section",
        &section,
        (0.64, 0.45),
        together,
        json!({}),
    );
}

/// The bank's macros on a reed that has no patch of its own.
fn knobs(p: &mut Patch, reed: &Node) {
    p.knob(knob::BRIGHTNESS, reed, PortId::CutoffMod, By::Times, 2.0);
    p.knob(knob::RESONANCE, reed, PortId::ParamMod2, By::Times, 2.0);
    p.knob(knob::BREATH, reed, PortId::ParamMod1, By::Add, 0.25);
}

/// Free reeds.
fn boxes(bank: &mut Bank, free: &str) {
    own(
        bank,
        (21, 64),
        "Musette",
        free,
        (0.877, 0.54),
        json!({"polyphony": 12, "vibrato": {"depth": 0, "wheel": 0.4}}),
        json!({"ranks": 3, "beating": 21, "stops": "Unison", "holes": 4800, "lip": 0.25,
            "strength": 0.3, "breath": 0.7, "attack": 0.01, "release": 0.07, "width": 0.8, "tongue": 0.7, "air": 0.02}),
    );
    // A harp held to a microphone that a small amplifier cannot keep up with; the wheel is the
    // hand that opens and shuts over both.
    let (mut p, reed) = blown(
        "reed_blues_harp",
        json!({"reed": "Free", "ranks": 1, "holes": 3400, "lip": 0.4, "strength": 0.8,
            "breath": 0.8, "velocity": 0.6, "attack": 0.012, "tongue": 0.7, "release": 0.06,
            "scoop": 130, "slur": 0.05, "waver": 0.4, "sink": 0.5, "air": 0.05}),
    );
    let amplifier = p.add(
        "shaper",
        "Amplifier",
        json!({"shape": "Soft", "drive": 0.35, "bias": 0.2, "tone": 3600.0}),
    );
    p.pair(&reed, &amplifier, 1.0);
    p.out(&amplifier, 0.7);
    let hand = p.add(
        "performance",
        "Hand",
        json!({"rate": 5.2, "depth": 0.0, "delay": 0.0, "fade": 0.05, "human": 0.6}),
    );
    p.wire(&hand, &reed, PortId::CutoffMod, By::Swing, 0.55);
    p.knob(knob::WHEEL, &hand, PortId::ParamMod1, By::Add, 1.0);
    let harp = bank.patch(p);
    let wah = alone(json!({"depth": 8, "rate": 5.4, "delay": 0.3, "wheel": 0.1}));
    own(
        bank,
        (22, 8),
        "Blues Harp",
        &harp,
        (0.795, 1.06),
        wah,
        json!({}),
    );
    own(
        bank,
        (22, 64),
        "Sho",
        free,
        (0.947, 0.4),
        json!({"polyphony": 11, "vibrato": {"depth": 0, "wheel": 0.2}}),
        json!({"ranks": 1, "holes": 4200, "lip": 0.4, "strength": 0.9, "breath": 0.55,
            "velocity": 0.35, "tube": 0.75, "bore": 0.0, "bell": 0.8, "facing": 0.4,
            "attack": 0.12, "tongue": 0.1, "release": 0.3, "waver": 0.6, "sink": 0.1,
            "air": 0.05, "keys": 0.0}),
    );
    // One hand on the bellows, a drone on C and G, and a tune over it.
    let (mut p, _) = blown(
        "reed_harmonium",
        json!({"reed": "Free", "ranks": 2, "stops": "Unison and octave below", "beating": 2,
            "holes": 2600, "lip": 0.4, "strength": 0.4, "breath": 0.7, "velocity": 0.4,
            "attack": 0.06, "tongue": 0.1, "release": 0.15, "slur": 0.02, "waver": 0.6, "air": 0.03}),
    );
    let drone = |tune: i32| {
        json!({"reed": "Free", "ranks": 1, "holes": 1500, "lip": 0.5, "strength": 0.3,
            "breath": 0.6, "velocity": 0.0, "tune": tune, "attack": 0.004, "tongue": 0.5,
            "release": 0.6, "waver": 0.6, "air": 0.02})
    };
    drones(
        &mut p,
        60,
        &[("Drone", 0.4, drone(-12)), ("Fifth", 0.25, drone(-5))],
    );
    let harmonium = bank.patch(p);
    let sung = alone(json!({"depth": 0, "wheel": 0.4}));
    own(
        bank,
        (21, 65),
        "Harmonium with Drone",
        &harmonium,
        (0.684, 0.4),
        sung,
        json!({}),
    );
}

/// Two octaves below what the keys say, from a tube with one hole at its end.
fn long_pipe() -> (Patch, Node) {
    blown(
        "reed_long_pipe",
        json!({"reed": "Single", "bore": 0.8, "throat": 1.0, "holes": 420, "bell": 1.0,
            "facing": 0.75, "strength": 0.1, "lip": 0.3, "breath": 0.95, "velocity": 0.3,
            "lowest": 12, "register": 108, "tune": -12, "attack": 0.12, "tongue": 0.4,
            "release": 0.5, "scoop": 60, "waver": 0.6, "air": 0.06, "keys": 0.0}),
    )
}
