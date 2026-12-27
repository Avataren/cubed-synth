//! Strings that are plucked, or struck with light hammers, on the bodies they stand on.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

/// Settings over others: those of `more` win.
fn with(mut base: Value, more: Value) -> Value {
    let map = base.as_object_mut().expect("settings are an object");
    map.extend(more.as_object().expect("settings are an object").clone());
    base
}

/// One instrument, `plucked` with these settings while the controllers rest. Controller 74 is
/// the hand (harder, and the highs less damped), 71 where it plays: up is nearer the bridge.
fn strung(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let mut settings = with(json!({"vel_level": 0.0, "gain": 0.5}), settings);
    // A controller rests at a half: what it adds there is taken off the setting.
    let mut turn = |key: &str, lowest: f64, most: f64| {
        let rest = settings[key].as_f64().expect("a number");
        let way = most.min(2.0 * (rest - lowest));
        settings[key] = json!(rest - 0.5 * way);
        way as f32
    };
    let ways = [
        turn("hardness", 0.0, 0.35),
        turn("damping", 0.0, 0.35),
        turn("position", 0.02, 0.2),
    ];
    let string = p.add("plucked", "String", settings);
    p.knob(
        knob::BRIGHTNESS,
        &string,
        PortId::ParamMod3,
        By::Add,
        ways[0],
    );
    if ways[1] > 0.0 {
        p.knob_down(
            knob::BRIGHTNESS,
            &string,
            PortId::ParamMod2,
            By::Add,
            ways[1],
        );
    }
    p.knob_down(
        knob::RESONANCE,
        &string,
        PortId::ParamMod1,
        By::Add,
        ways[2],
    );
    p.out(&string, 1.0);
    (p, string)
}

/// Strings beside those that are played, for the whole instrument.
fn free_strings(p: &mut Patch, settings: Value) {
    p.add("sympathetic", "Free strings", settings);
}

/// The wheel is the hand that strikes again and again, up to `most` times a second.
fn rolls(p: &mut Patch, string: &Node, most: f32) {
    // (The setting goes up to 24, and what comes in is a part of its way.)
    p.knob(knob::WHEEL, string, PortId::AttackMod, By::Add, most / 24.0);
}

fn guitars(bank: &mut Bank) {
    // Fingertips and nails on nylon and wound silk. The top takes the swing into it within a
    // few tenths of a second, the swing along it rings on: a note stands out and then stays.
    let (mut fingers, _) = strung(
        "plucked_fingers",
        json!({"body_type": "Guitar", "hardness": 0.295, "position": 0.235, "damping": 0.125,
            "decay": 12.4, "decay_key": 0.9, "load": 0.095, "knock": 0.84, "body": 0.36,
            "body_size": 1.0, "noise": 0.38, "angle": 0.15, "stiffness": 0.41, "release": 0.032,
            "release_noise": 0.07, "tension": 0.047, "prompt": 0.13, "low_cut": 118.0,
            "wound": 0.15, "vel_hardness": 0.31}),
    );
    // The strings that the fretting hand leaves open answer through the top.
    free_strings(
        &mut fingers,
        json!({"tuning": "Guitar", "root": 40, "strings": 6,
        "coupling": 0.43, "decay": 1.4, "damping": 0.48, "level": -7.0, "width": 0.8}),
    );
    let fingers = bank.patch(fingers);
    // A plectrum on steel, which pulls harder at the top: brighter, with a click, and a fall
    // that is deep at first.
    let (mut pick, _) = strung(
        "plucked_pick",
        json!({"body_type": "Flat-top", "hardness": 0.774, "position": 0.217, "damping": 0.156,
            "decay": 13.2, "decay_key": 0.177, "load": 0.051, "knock": 1.27, "body": 0.99,
            "body_size": 0.67, "noise": 0.48, "angle": 0.36, "stiffness": 0.6,
            "release": 0.138, "release_noise": 0.26, "tension": 0.094, "prompt": 0.45,
            "wound": 0.05, "vel_hardness": 0.38}),
    );
    free_strings(
        &mut pick,
        json!({"tuning": "Guitar", "root": 40, "strings": 6,
        "coupling": 0.46, "decay": 1.8, "damping": 0.32, "level": -6.0, "width": 0.9}),
    );
    let pick = bank.patch(pick);
    // What the variations are made of: the same, on tops that hold a note evenly.
    let nylon = strung(
        "plucked_nylon",
        json!({"body_type": "Guitar", "hardness": 0.52, "position": 0.24, "damping": 0.27,
            "decay": 10.0, "decay_key": 0.75, "load": 0.15, "knock": 0.8, "body": 0.38,
            "noise": 0.45, "angle": 0.6, "stiffness": 0.4, "release": 0.12, "tension": 0.1}),
    );
    let nylon = bank.patch(nylon.0);
    let steel = strung(
        "plucked_steel",
        json!({"body_type": "Flat-top", "hardness": 0.95, "position": 0.22, "damping": 0.12,
            "decay": 10.0, "decay_key": 0.45, "load": 0.4, "knock": 0.45, "body": 0.7,
            "body_size": 0.85, "noise": 0.6, "angle": 0.35, "stiffness": 0.26, "release": 0.1,
            "tension": 0.15}),
    );
    let steel = bank.patch(steel.0);
    let guitar = |program: u8, patch: &str, gain: f64| {
        json!({"program": program, "patch": patch, "gain": gain, "polyphony": 8,
            "vibrato": {"wheel": 0.6}})
    };
    bank.program(guitar(24, &fingers, 1.32));
    bank.program(guitar(25, &pick, 1.68));
    let other = |program: Value, gs: u8, gm2: u8, name: &str, set: Value| {
        with(
            program,
            json!({"bank": gs, "also": [[121, gm2]], "name": name, "set": set}),
        )
    };
    // Smaller than a guitar by half: its air is at 190 Hz, its short strings are soon done.
    bank.program(other(
        guitar(24, &nylon, 1.54),
        8,
        1,
        "Ukulele",
        json!([
            ["String", "body_size", 0.5],
            ["String", "decay", 5.0],
            ["String", "damping", 0.1],
            ["String", "position", 0.08],
            ["String", "load", 0.3],
            ["String", "noise", 0.4]
        ]),
    ));
    // The lower courses have a string an octave up beside them, the upper ones a second one.
    bank.program(other(
        with(guitar(25, &steel, 1.47), json!({"dynamics": 0.88})),
        8,
        1,
        "12-string Guitar",
        json!([
            ["String", "strings", 2],
            ["String", "spread", 2.6],
            ["String", "octave_below", 240.0],
            ["String", "width", 0.6]
        ]),
    ));
    bank.program(other(
        guitar(25, &steel, 1.7),
        16,
        2,
        "Mandolin",
        json!([
            ["String", "strings", 2],
            ["String", "spread", 1.8],
            ["String", "body_type", "Lute"],
            ["String", "body_size", 0.62],
            ["String", "decay", 5.0],
            ["String", "position", 0.13],
            ["String", "hardness", 0.85],
            ["String", "load", 0.35],
            ["String", "width", 0.5]
        ]),
    ));
}

fn dulcimer(bank: &mut Bank) {
    // Light wooden hammers on courses of steel, which nobody damps.
    let settings = json!({"exciter": "Hammer", "strings": 3, "spread": 1.6, "body_type": "Plank",
        "body": 0.8, "body_size": 1.2, "hardness": 0.8, "position": 0.27, "damping": 0.28,
        "decay": 6.6, "decay_key": 0.25, "load": 0.45, "knock": 0.5, "noise": 0.0,
        "angle": 0.25, "stiffness": 0.4, "release": 3.0, "release_noise": 0.0, "tension": 0.0,
        "width": 0.7});
    let (p, _) = strung("plucked_dulcimer", settings);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 15, "patch": patch, "polyphony": 12, "gain": 1.65,
        "dynamics": 0.9}),
    );
}

fn world(bank: &mut Bank) {
    let on = |program: u8, patch: &str, more: Value| {
        with(
            json!({"program": program, "patch": patch, "polyphony": 8, "gain": 1.0}),
            more,
        )
    };
    // The string lies on a bridge as wide as a finger and all but flat, and lifts off it the
    // more the harder it is struck.
    let settings = json!({"body_type": "Gourd", "vel_level": 0.9, "hardness": 1.0,
        "position": 0.16, "damping": 0.05, "decay": 30.0, "decay_key": 0.0, "load": 0.095,
        "buzz": 0.42, "gap": -0.0026, "buzz_at": 0.025, "knock": 0.0, "body": 1.0,
        "body_size": 1.15, "noise": 0.2, "angle": 0.15, "stiffness": 0.53, "release": 4.6,
        "release_noise": 0.0, "tension": 0.0, "width": 0.15});
    let (p, _) = strung("plucked_sitar", settings);
    let sitar = bank.patch(p);
    bank.program(on(104, &sitar, json!({"dynamics": 0, "gain": 1.51})));

    // A skin instead of wood: loud, bright and soon over.
    let settings = json!({"body_type": "Banjo", "hardness": 0.6, "position": 0.15,
        "damping": 0.02, "decay": 9.0, "decay_key": 0.7, "load": 0.4, "knock": 0.05,
        "body": 0.85, "body_size": 0.85, "noise": 0.12, "angle": 0.6, "stiffness": 0.3, "release": 0.5,
        "tension": 0.1});
    let (p, _) = strung("plucked_banjo", settings);
    let banjo = bank.patch(p);
    bank.program(on(105, &banjo, json!({"gain": 1.75})));

    // A plectrum as broad as a hand, which strikes the skin with the string; and the lowest
    // string grazes the neck.
    let settings = json!({"body_type": "Shamisen", "vel_level": 0.12, "hardness": 0.95, "position": 0.1,
        "damping": 0.24, "decay": 10.0, "decay_key": 0.7, "load": 0.25, "knock": 0.05,
        "body": 0.95, "body_size": 0.7, "noise": 0.5, "angle": 0.85, "stiffness": 0.35, "release": 0.3,
        "tension": 0.25, "buzz": 0.6, "gap": 0.03, "buzz_at": 0.02, "width": 0.1});
    let (p, _) = strung("plucked_shamisen", settings);
    let shamisen = bank.patch(p);
    bank.program(on(106, &shamisen, json!({"gain": 2.2})));

    // Ivory picks near the bridge, long strings over a hollow plank that nobody damps. The plank
    // is too narrow to carry the lowest of them: those are heard by their overtones.
    let settings = json!({"body_type": "Plank", "hardness": 0.985, "position": 0.11,
        "damping": 0.385, "decay": 30.0, "decay_key": 0.83, "load": 0.11, "knock": 0.19,
        "body": 1.0, "body_size": 1.23, "noise": 0.063, "angle": 0.15, "stiffness": 0.105,
        "release": 7.3, "release_noise": 0.03, "tension": 0.15, "width": 0.37, "prompt": 0.2,
        "low_cut": 250.0, "wound": 0.5});
    let (p, _) = strung("plucked_koto", settings);
    let koto = bank.patch(p);
    bank.program(on(107, &koto, json!({"gain": 1.765})));
}

/// Adds a patch as a variation: its bank in Roland's GS, or 64 and up where that has none.
fn more(bank: &mut Bank, program: u8, gs: u8, name: &str, patch: Patch, rest: Value) {
    let patch = bank.patch(patch);
    let entry = json!({"program": program, "bank": gs, "name": name, "patch": patch,
        "polyphony": 10, "gain": 1.0});
    bank.program(with(entry, rest));
}

/// Lutes, guitars and shamisens of other places.
fn necks(bank: &mut Bank) {
    // Gut in pairs over a round back, played with the flesh; the low pairs have an octave.
    let settings = json!({"body_type": "Lute", "hardness": 0.38, "position": 0.18, "strings": 2,
        "spread": 1.6, "octave_below": 121.0, "damping": 0.27, "decay": 5.0, "decay_key": 0.75,
        "load": 0.28, "knock": 0.5, "body": 0.7, "noise": 0.25, "angle": 0.6, "stiffness": 0.35,
        "release": 0.2, "width": 0.45});
    let (p, _) = strung("plucked_lute", settings);
    let hand = json!({"gain": 1.5, "polyphony": 12, "vibrato": {"wheel": 0.4}});
    more(bank, 24, 64, "Lute", p, hand);

    // A spun cone under the bridge, metal picks: loud, nasal and quickly over.
    let settings = json!({"body_type": "Cone", "hardness": 0.88, "position": 0.15,
        "damping": 0.1, "decay": 9.0, "decay_key": 0.5, "load": 0.42, "knock": 0.5, "body": 0.9,
        "noise": 0.5, "angle": 0.75, "stiffness": 0.3, "release": 0.15, "tension": 0.2});
    let (p, _) = strung("plucked_resonator", settings);
    let hand = json!({"gain": 1.6, "polyphony": 8, "vibrato": {"wheel": 0.8}});
    more(bank, 25, 64, "Resonator Guitar", p, hand);

    // Thin steel in pairs, the lower ones in octaves; the wheel is the plectrum's tremolo.
    let settings = json!({"body_type": "Lute", "body_size": 0.9, "hardness": 0.95,
        "position": 0.13, "strings": 2, "spread": 1.8, "octave_below": 215.0, "damping": 0.08,
        "decay": 7.5, "decay_key": 0.4, "load": 0.3, "knock": 0.35, "body": 0.8, "noise": 0.5,
        "angle": 0.4, "stiffness": 0.25, "release": 0.12, "width": 0.5});
    let (mut p, string) = strung("plucked_bouzouki", settings);
    rolls(&mut p, &string, 12.0);
    let hand = json!({"gain": 1.75, "polyphony": 8, "vibrato": {"wheel": 0}});
    more(bank, 25, 65, "Bouzouki", p, hand);

    // No frets, a quill on gut in pairs: a round, dark body with a dry end.
    let settings = json!({"body_type": "Lute", "body_size": 1.2, "hardness": 0.62,
        "position": 0.2, "strings": 2, "spread": 1.4, "damping": 0.3, "decay": 4.5,
        "decay_key": 0.75, "load": 0.38, "knock": 0.7, "body": 0.8, "noise": 0.45,
        "angle": 0.75, "stiffness": 0.35, "release": 0.18, "tension": 0.2, "width": 0.4});
    let (p, _) = strung("plucked_oud", settings);
    let hand = json!({"gain": 1.85, "polyphony": 8, "vibrato": {"wheel": 0.6}});
    more(bank, 105, 24, "Oud", p, hand);

    // The thick-necked one of the north: the plectrum hits the skin like a stick, and the
    // string rattles on the neck.
    let settings = json!({"body_type": "Shamisen", "body_size": 1.25, "hardness": 1.0,
        "position": 0.08, "damping": 0.3, "decay": 9.0, "decay_key": 0.6, "load": 0.35,
        "knock": 0.5, "body": 0.95, "noise": 0.9, "angle": 0.95, "stiffness": 0.35,
        "release": 0.25, "tension": 0.45, "buzz": 1.0, "gap": 0.0, "buzz_at": 0.012,
        "width": 0.1});
    let (mut p, string) = strung("plucked_tsugaru", settings);
    rolls(&mut p, &string, 13.0);
    let hand = json!({"gain": 2.3, "polyphony": 6, "vibrato": {"wheel": 0}});
    more(bank, 106, 1, "Tsugaru Shamisen", p, hand);

    // One steel string on a bow of wood, struck with a stick; a gourd is tied to it, and a
    // coin buzzes on the wire.
    let settings = json!({"exciter": "Hammer", "body_type": "Gourd", "body_size": 0.8,
        "hardness": 0.95, "position": 0.22, "damping": 0.12, "decay": 4.0, "decay_key": 0.2,
        "load": 0.6, "knock": 0.9, "body": 0.95, "noise": 0.5, "angle": 0.9, "stiffness": 0.5,
        "release": 0.6, "tension": 0.25, "buzz": 0.7, "gap": 0.04, "buzz_at": 0.06,
        "width": 0.1});
    let (p, _) = strung("plucked_berimbau", settings);
    let hand = json!({"gain": 2.4, "polyphony": 4, "vibrato": {"wheel": 0.8}});
    more(bank, 105, 64, "Berimbau", p, hand);
}

/// Strings over a bridge that they graze, with others under them.
fn drones(bank: &mut Bank) {
    let settings = json!({"body_type": "Gourd", "vel_level": 0.6, "hardness": 0.85,
        "position": 0.14, "damping": 0.03, "decay": 26.0, "decay_key": 0.5, "load": 0.15,
        "buzz": 0.5, "gap": -0.025, "buzz_at": 0.012, "knock": 0.3, "body": 0.65, "noise": 0.2,
        "angle": 0.2, "stiffness": 0.35, "release": 3.0, "release_noise": 0.0,
        "tension": 0.2});
    let (mut p, _) = strung("plucked_taraf", settings);
    // Eleven thin strings under the frets, in the scale that is played.
    free_strings(
        &mut p,
        json!({"tuning": "Taraf", "root": 60, "strings": 11, "coupling": 0.55, "decay": 6.0, "buzz": 0.3,
            "damping": 0.15, "level": 3.0, "width": 1.0}),
    );
    more(
        bank,
        104,
        1,
        "Sitar with Taraf",
        p,
        json!({"polyphony": 6, "gain": 2.0, "dynamics": 0.3}),
    );

    // Long strings stroked in the middle with the flesh of a finger, a thread of cotton under
    // each on the bridge: the buzz climbs and falls through the partials for seconds.
    let settings = json!({"body_type": "Gourd", "body_size": 1.3, "vel_level": 0.5,
        "hardness": 0.3, "position": 0.42, "damping": 0.0, "decay": 40.0, "decay_key": 0.3,
        "load": 0.06, "buzz": 0.5, "gap": -0.02, "buzz_at": 0.009, "knock": 0.1, "body": 0.6,
        "noise": 0.1, "angle": 0.3, "stiffness": 0.15, "release": 8.0, "release_noise": 0.0,
        "tension": 0.1, "width": 0.7});
    let (mut p, _) = strung("plucked_tanpura", settings);
    free_strings(
        &mut p,
        json!({"tuning": "Fifths", "root": 48, "strings": 4, "coupling": 0.4, "decay": 12.0,
            "damping": 0.1, "level": 0.0, "width": 1.0}),
    );
    more(
        bank,
        104,
        8,
        "Tanpura",
        p,
        json!({"polyphony": 6, "gain": 1.4, "dynamics": 0.5}),
    );
}

/// A concert harp: gut and wound steel on a narrow board, pulled aside by a fingertip and left
/// to ring. A sampled one that is nearly a sine is no example for its attack: a tune on that
/// sounds muffled. How a note falls is that of a real one, fast and then slowly.
fn harp(bank: &mut Bank) {
    let settings = json!({"body_type": "Harp", "hardness": 0.435, "position": 0.222,
        "damping": 0.32, "decay": 9.55, "decay_key": 0.064, "load": 0.083, "knock": 0.72,
        "body": 0.34, "body_size": 0.82, "noise": 0.23, "angle": 0.11, "stiffness": 0.32,
        "release": 2.36, "release_noise": 0.073, "tension": 0.039, "width": 0.76, "prompt": 0.08,
        "wound": 0.28, "quick": 0.26, "vel_hardness": 0.43});
    let (mut p, _) = strung("plucked_gut", settings);
    free_strings(
        &mut p,
        json!({"tuning": "All keys", "root": 48, "strings": 12,
        "coupling": 0.5, "decay": 3.2, "damping": 0.31, "level": -1.0, "width": 1.0}),
    );
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 46, "patch": patch, "gain": 1.74, "polyphony": 16, "reverb": 1.2,
        "chorus": 0.5}),
    );
}

/// Zithers and harps: a string for every note, which nobody has to stop.
fn boards(bank: &mut Bank) {
    // Four thin steel strings a note, two light mallets of walnut and no damper. The wheel
    // rolls.
    let settings = json!({"exciter": "Hammer", "strings": 4, "spread": 2.2,
        "body_type": "Plank", "body": 0.75, "body_size": 0.7, "hardness": 0.95,
        "position": 0.16, "damping": 0.08, "decay": 9.0, "decay_key": 0.35, "load": 0.25,
        "knock": 0.5, "noise": 0.1, "angle": 0.3, "stiffness": 0.4, "release": 7.0,
        "release_noise": 0.0, "tension": 0.0, "width": 0.9});
    let (mut p, string) = strung("plucked_santoor", settings);
    rolls(&mut p, &string, 14.0);
    free_strings(
        &mut p,
        json!({"tuning": "All keys", "root": 60, "strings": 12, "coupling": 0.5, "decay": 5.0,
            "damping": 0.15, "level": 0.0, "width": 1.0}),
    );
    let hand = json!({"gain": 1.86, "polyphony": 16, "vibrato": {"wheel": 0}});
    more(bank, 15, 1, "Santoor", p, hand);

    // Gut over a hollow box: the fingertip lets go, and the strings beside it answer.
    let settings = json!({"body_type": "Harp", "hardness": 0.44, "position": 0.28,
        "damping": 0.25, "decay": 12.0, "decay_key": 0.85, "load": 0.22, "knock": 0.7,
        "body": 0.55, "noise": 0.1, "angle": 0.8, "stiffness": 0.25, "release": 2.5,
        "release_noise": 0.0, "tension": 0.05, "width": 0.7});
    let (mut p, _) = strung("plucked_harp", settings);
    free_strings(
        &mut p,
        json!({"tuning": "All keys", "root": 48, "strings": 12, "coupling": 0.3, "decay": 5.0,
            "damping": 0.3, "level": -2.0, "width": 1.0}),
    );
    more(
        bank,
        46,
        64,
        "Concert Harp",
        p,
        json!({"gain": 1.25, "polyphony": 16}),
    );

    // Twenty-one strings over a calabash with a skin, played by thumbs and forefingers.
    let settings = json!({"body_type": "Gourd", "hardness": 0.58, "position": 0.17,
        "damping": 0.24, "decay": 6.0, "decay_key": 0.6, "load": 0.25, "knock": 0.6,
        "body": 0.8, "noise": 0.25, "angle": 0.8, "stiffness": 0.2, "release": 1.8,
        "release_noise": 0.0, "tension": 0.15, "width": 0.7});
    let (mut p, _) = strung("plucked_kora", settings);
    free_strings(
        &mut p,
        json!({"tuning": "Major scale", "root": 53, "strings": 12, "coupling": 0.35,
            "decay": 3.0, "damping": 0.35, "level": 0.0, "width": 1.0}),
    );
    more(
        bank,
        46,
        65,
        "Kora",
        p,
        json!({"gain": 1.6, "polyphony": 14}),
    );

    // Strings that the wind sets swinging, now at this partial and now at that.
    let settings = json!({"exciter": "Wind", "strings": 2, "spread": 5.0, "body_type": "Harp",
        "body_size": 1.3, "hardness": 0.36, "position": 0.3, "damping": 0.05, "decay": 9.0,
        "decay_key": 0.2, "load": 0.05, "knock": 0.0, "body": 0.6, "noise": 0.3, "angle": 0.5,
        "stiffness": 0.1, "release": 3.0, "release_noise": 0.0, "variation": 1.0,
        "width": 1.0});
    let (mut p, string) = strung("plucked_aeolian", settings);
    p.knob(knob::BREATH, &string, PortId::GainMod, By::Add, 0.4);
    let hand = json!({"gain": 1.8, "polyphony": 10, "vibrato": {"wheel": 0.2}});
    more(bank, 46, 66, "Aeolian Harp", p, hand);

    // No box and no wood, only threads of glass, stiff enough to sound like small bells.
    let settings = json!({"body_type": "None", "hardness": 0.7, "position": 0.29, "strings": 2,
        "spread": 2.5, "damping": 0.0, "decay": 16.0, "decay_key": 0.3, "load": 0.0,
        "knock": 0.0, "noise": 0.1, "angle": 0.5, "stiffness": 1.0, "release": 5.0,
        "release_noise": 0.0, "tension": 0.0, "width": 1.0});
    let (mut p, string) = strung("plucked_glass", settings);
    rolls(&mut p, &string, 12.0);
    let hand = json!({"gain": 1.2, "polyphony": 14, "vibrato": {"wheel": 0}});
    more(bank, 46, 67, "Glass Strings", p, hand);

    // Steel wound with nylon on a long arched box, bent far behind the bridges.
    let settings = json!({"body_type": "Plank", "body_size": 0.9, "hardness": 0.85,
        "position": 0.1, "damping": 0.12, "decay": 13.0, "decay_key": 0.5, "load": 0.2,
        "knock": 0.25, "body": 0.6, "noise": 0.2, "angle": 0.5, "stiffness": 0.2,
        "release": 3.0, "release_noise": 0.0, "tension": 0.6, "width": 0.6});
    let (mut p, _) = strung("plucked_guzheng", settings);
    free_strings(
        &mut p,
        json!({"tuning": "Pentatonic", "root": 50, "strings": 12, "coupling": 0.4,
            "decay": 6.0, "damping": 0.2, "level": 0.0, "width": 1.0}),
    );
    let hand = json!({"gain": 1.35, "polyphony": 12, "vibrato": {"wheel": 1.0}});
    more(bank, 107, 64, "Guzheng", p, hand);
}

pub fn add(bank: &mut Bank) {
    guitars(bank);
    dulcimer(bank);
    world(bank);
    necks(bank);
    drones(bank);
    boards(bank);
    harp(bank);
}
