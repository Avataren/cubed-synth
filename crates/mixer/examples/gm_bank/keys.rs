//! Pianos and chromatic percussion: programs 0 to 15.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

const OUT: PortId = PortId::AudioOutput0;
const RIGHT: PortId = PortId::AudioOutput1;

/// An input that follows the pitch, by `amount` for each hertz: it is the upper octaves
/// that it moves.
fn by_hertz(p: &mut Patch, to: &Node, port: PortId, by: By, amount: f32) {
    let pitch = p.pitch();
    p.connect((&pitch, PortId::GlobalFrequency), (to, port), by, amount, 0);
}

/// A string sounds from its first sample; what it drives, a board or a box, takes
/// `attack` seconds to answer.
fn swell(p: &mut Patch, string: &Node, attack: f32) {
    let settings = json!({
        "attack": attack, "decay": 0.0, "sustain": 1.0, "release": 10.0,
    });
    let swell = p.add("envelope", "Swell", settings);
    p.wire(&swell, string, PortId::GainMod, By::Times, 1.0);
}

/// Three strings to a note under a felt hammer, the thump of the action, and the
/// soundboard as an equaliser. All four pianos are this one.
fn piano() -> Patch {
    let mut p = Patch::new("piano");
    let string = p.add(
        "string",
        "String",
        json!({
            "exciter": "Strike", "position": 0.115, "hardness": 0.24, "vel_hardness": 0.5,
            "vel_level": 0.0, "stiffness": 0.5, "strings": 3, "spread": 0.5,
            "coupling": 0.5, "decay": 28.0, "decay_key": 0.85, "damping": 0.53,
            // The last damper is over E6 (key 88, 1319 Hz).
            "release": 0.45, "free_above": 1350.0, "knock": 0.1, "body": 0.4,
            "body_size": 0.92, "width": 1.0, "tension": 0.0, "noise": 0.0, "gain": 0.5,
        }),
    );
    let knock = p.add(
        "percussion",
        "Knock",
        json!({
            "tone_type": "Wood", "tone_level": 0.45, "tone_freq": 102.0, "tone_ratio": 2.1,
            "tone_mix": 0.5, "tone_decay": 0.4, "sweep": 0.0, "noise_level": 0.55,
            "noise_filter": "Low pass", "noise_color": 1500.0, "noise_decay": 0.42,
            "click": 0.0, "velocity": 0.25, "width": 0.6, "gain": 0.085,
        }),
    );
    let velocity = p.velocity();
    // From felt to wood as it is struck harder.
    p.wire(&velocity, &string, PortId::ParamMod3, By::Add, 0.45);
    // A hammer is bright enough on a short string, and the treble loud enough.
    by_hertz(&mut p, &string, PortId::ParamMod3, By::Add, -1e-4);
    by_hertz(&mut p, &string, PortId::ParamMod2, By::Add, 2e-5);
    by_hertz(&mut p, &string, PortId::GainMod, By::Swing, -1e-4);
    by_hertz(&mut p, &knock, PortId::GainMod, By::Swing, -2e-4);
    p.knob(knob::BRIGHTNESS, &string, PortId::ParamMod3, By::Add, 0.5);
    p.knob_down(knob::BRIGHTNESS, &string, PortId::ParamMod2, By::Times, 2.0);
    swell(&mut p, &string, 0.015);
    // The bass on the left, as the player hears it, and the treble to the right.
    let mixer = p.mixer();
    p.wire(&string, &mixer, PortId::AudioInput0, By::Add, 1.12);
    p.connect(
        (&string, RIGHT),
        (&mixer, PortId::AudioInput1),
        By::Add,
        0.9,
        0,
    );
    by_hertz(&mut p, &mixer, PortId::ParamMod1, By::Add, 8e-5);
    p.out(&knock, 1.0);
    p.add(
        "equalizer",
        "Soundboard",
        json!({
            "mid1_freq": 900.0, "mid1_gain": -5.5, "mid2_freq": 3000.0, "mid2_gain": 5.0,
            "high_freq": 9000.0, "high_gain": -6.0,
        }),
    );
    p.add("stereo_width", "Lid", json!({"width": 1.6}));
    p
}

/// Tines or an FM chip: up to six operators by their settings.
fn electric_piano(name: &str, operators: &Value) -> Patch {
    let mut p = Patch::new(name);
    let mut settings = json!({"algorithm": 5, "gain": 0.5});
    for (operator, values) in operators.as_object().expect("operators") {
        for (key, value) in values.as_object().expect("an operator") {
            settings[format!("{operator}_{key}")] = value.clone();
        }
    }
    let fm = p.add("fm6", "Tines", settings);
    p.knob(knob::BRIGHTNESS, &fm, PortId::ParamMod1, By::Times, 2.0);
    p.out(&fm, 1.0);
    // The wheel turns up the stereo tremolo of a suitcase piano.
    let sway = motor(&mut p, "Tremolo", 0.0, 5.2);
    let mixer = p.mixer();
    p.connect((&sway, OUT), (&mixer, PortId::ParamMod1), By::Add, 0.35, 0);
    p
}

/// A slow swing that the wheel turns up, from `depth` to all of it, the same for all
/// notes.
fn motor(p: &mut Patch, name: &str, depth: f32, rate: f32) -> Node {
    let settings = json!({
        "depth": depth, "delay": 0.0, "fade": 0.0, "rate": rate, "human": 0.0,
        "drift_amount": 0.0, "retrigger": false,
    });
    let motor = p.add("performance", name, settings);
    p.knob(knob::WHEEL, &motor, PortId::ParamMod1, By::Add, 1.0 - depth);
    motor
}

/// Quills that lift past two choirs of strings: hardly any dynamics, all sheen, and a
/// little rattle when they fall back.
fn harpsichord() -> Patch {
    let mut p = Patch::new("harpsichord");
    let string = p.add(
        "string",
        "String",
        json!({
            "position": 0.21, "hardness": 0.48, "vel_hardness": 0.3, "vel_level": 0.0,
            "stiffness": 0.22, "strings": 2, "spread": 1.2, "coupling": 0.35, "decay": 16.0,
            "decay_key": 0.53, "damping": 0.23, "release": 0.14, "release_noise": 0.4,
            "knock": 0.1, "body": 0.22, "body_size": 0.6, "tension": 0.0, "noise": 0.3,
            "width": 0.8, "gain": 0.5,
        }),
    );
    p.knob(knob::BRIGHTNESS, &string, PortId::ParamMod3, By::Swing, 2.0);
    p.knob_down(knob::BRIGHTNESS, &string, PortId::ParamMod2, By::Times, 2.0);
    by_hertz(&mut p, &string, PortId::GainMod, By::Swing, -1e-4);
    p.out(&string, 1.0);
    p.add(
        "equalizer",
        "Case",
        json!({
            "low_freq": 180.0, "low_gain": -2.0, "mid2_freq": 5500.0, "mid2_gain": 4.5,
            "high_freq": 7000.0, "high_gain": 2.5,
        }),
    );
    p
}

/// A rubber tip pins the string to an anvil under a pickup; wool stops it at once.
fn clavinet() -> Patch {
    let mut p = Patch::new("clavinet");
    let string = p.add(
        "string",
        "String",
        json!({
            "exciter": "Strike", "position": 0.07, "hardness": 0.23, "vel_hardness": 0.6,
            "vel_level": 0.0, "stiffness": 0.31, "coupling": 0.17, "decay": 11.0,
            "decay_key": 0.5, "damping": 0.43, "release": 0.04, "release_noise": 0.3,
            "knock": 0.12, "body": 0.0, "pickup": 0.4, "noise": 0.0, "width": 0.0,
            "gain": 0.5,
        }),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &string, PortId::ParamMod3, By::Add, 0.45);
    p.knob(knob::BRIGHTNESS, &string, PortId::ParamMod3, By::Add, 0.5);
    p.knob_down(knob::BRIGHTNESS, &string, PortId::ParamMod2, By::Times, 2.0);
    p.out(&string, 1.0);
    // The coil's own peak, and the treble switch down.
    p.add(
        "equalizer",
        "Pickups",
        json!({
            "low_cut": 105.0, "mid1_freq": 530.0, "mid1_gain": -2.0,
            "mid2_freq": 1500.0, "mid2_gain": 7.0, "mid2_q": 0.9,
        }),
    );
    p
}

/// What is heard of the frame and the case around whatever is struck: a short noise
/// that is the same for every key.
fn thump(p: &mut Patch, gain: f32, color: f32, decay: f32) {
    let settings = json!({
        "tone_level": 0.0, "noise_level": 1.0, "noise_filter": "Low pass",
        "noise_color": color, "noise_decay": decay, "click": 0.0, "velocity": 0.25,
        "width": 0.6, "gain": gain,
    });
    let thump = p.add("percussion", "Thump", settings);
    p.out(&thump, 1.0);
}

/// Bars, tongues and tubes under a mallet; `set` says which. Wood damps short bars
/// sooner than a good instrument does: `longer` gives them back some of their ring.
fn mallets(name: &str, longer: f32) -> Patch {
    let mut p = Patch::new(name);
    let bar = p.add(
        "modal",
        "Bar",
        json!({"vel_level": 0.0, "vel_hardness": 0.8, "hardness": 0.5, "gain": 0.5}),
    );
    if longer > 0.0 {
        by_hertz(&mut p, &bar, PortId::ParamMod3, By::Add, longer);
    }
    p.knob(knob::BRIGHTNESS, &bar, PortId::ParamMod4, By::Times, 2.0);
    p.out(&bar, 1.0);
    thump(&mut p, 0.05, 1600.0, 0.18);
    p
}

/// The tongues of a comb and the pins that pluck them. Each rings at one, four and eight times
/// its note: `Bar` has the first two, `Tip` the third.
fn music_box() -> Patch {
    let mut p = mallets("music_box", 1.0e-4);
    let tip = p.add(
        "modal",
        "Tip",
        json!({"vel_level": 0.0, "vel_hardness": 0.8}),
    );
    by_hertz(&mut p, &tip, PortId::ParamMod3, By::Add, 8.0e-4);
    p.knob(knob::BRIGHTNESS, &tip, PortId::GainMod, By::Times, 2.0);
    p.out(&tip, 1.0);
    p
}

/// Metal bars over tubes whose lids turn: the wheel is the motor, which idles.
fn vibraphone() -> Patch {
    let mut p = Patch::new("vibraphone");
    let bar = p.add(
        "modal",
        "Bar",
        json!({
            "model": "Vibraphone", "vel_level": 0.0, "vel_hardness": 0.8, "hardness": 0.45,
            "brightness": 0.53, "damping": 0.6, "decay": 0.45, "noise": 0.3,
            "position": 0.55, "damper": true, "release": 0.6, "gain": 0.5,
        }),
    );
    p.knob(knob::BRIGHTNESS, &bar, PortId::ParamMod4, By::Times, 2.0);
    let motor = motor(&mut p, "Motor", 0.15, 5.0);
    p.connect((&motor, OUT), (&bar, PortId::GainMod), By::Swing, 0.5, 0);
    p.out(&bar, 1.0);
    thump(&mut p, 0.12, 2900.0, 0.16);
    p
}

/// Courses of three strings, two light wooden hammers and no dampers.
fn dulcimer() -> Patch {
    let mut p = Patch::new("dulcimer");
    let string = p.add(
        "string",
        "String",
        json!({
            "exciter": "Strike", "position": 0.09, "hardness": 0.35, "vel_hardness": 0.6,
            "vel_level": 0.0, "stiffness": 0.3, "strings": 3, "spread": 2.0,
            "coupling": 0.25, "decay": 5.5, "decay_key": 0.25, "damping": 0.22,
            "release": 1.3, "knock": 0.15, "body": 0.1, "body_size": 0.62, "noise": 0.0,
            "width": 0.8, "gain": 0.5,
        }),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &string, PortId::ParamMod3, By::Add, 0.35);
    p.knob(knob::BRIGHTNESS, &string, PortId::ParamMod3, By::Add, 0.5);
    p.knob_down(knob::BRIGHTNESS, &string, PortId::ParamMod2, By::Times, 2.0);
    by_hertz(&mut p, &string, PortId::GainMod, By::Swing, -1.6e-4);
    swell(&mut p, &string, 0.004);
    p.out(&string, 1.0);
    p.add(
        "equalizer",
        "Box",
        json!({
            "mid2_freq": 3800.0, "mid2_gain": 7.0, "high_freq": 5500.0, "high_gain": 3.0,
        }),
    );
    p
}

/// Programs in a row, their `set` written by node.
fn programs(bank: &mut Bank, table: Value) {
    for mut program in table.as_array().expect("a list").iter().cloned() {
        let mut set = Vec::new();
        for (node, values) in program["set"].as_object().into_iter().flatten() {
            for (key, value) in values.as_object().expect("a node's settings") {
                set.push(json!([node, key, value]));
            }
        }
        program["set"] = json!(set);
        bank.program(program);
    }
}

pub fn add(bank: &mut Bank) {
    pianos(bank);
    electric_pianos(bank);
    bars(bank);
    let harpsichord = bank.patch(harpsichord());
    let clavinet = bank.patch(clavinet());
    let vibraphone = bank.patch(vibraphone());
    let dulcimer = bank.patch(dulcimer());
    let table = json!([
        // A quill plucks as loud as it plucks.
        {"program": 6, "patch": harpsichord, "polyphony": 16, "gain": 1.5, "dynamics": 0.5},
        {"program": 7, "patch": clavinet, "polyphony": 12, "gain": 1.1, "reverb": 0.7},
        {"program": 11, "patch": vibraphone, "polyphony": 10, "gain": 1.35,
            "vibrato": {"wheel": 0}},
        {"program": 15, "patch": dulcimer, "polyphony": 12, "gain": 1.7},
    ]);
    programs(bank, table);
}

fn pianos(bank: &mut Bank) {
    let piano = bank.patch(piano());
    let table = json!([
        {"program": 0, "patch": piano, "polyphony": 20, "gain": 1.63},
        // Harder hammers, and a microphone nearer to them.
        {"program": 1, "patch": piano, "polyphony": 20, "gain": 1.62, "set": {
            "String": {"hardness": 0.4, "damping": 0.44, "knock": 0.06},
            "Equalizer": {"mid1_gain": -5.0, "mid2_gain": 6.5, "high_gain": -1.0},
        }},
        // Two strings over a pickup, and no soundboard.
        {"program": 2, "patch": piano, "polyphony": 16, "gain": 1.25, "set": {
            "String": {"strings": 2, "pickup": 0.147, "body": 0.0, "position": 0.138,
                "decay": 12.0, "decay_key": 0.75, "spread": 0.6, "coupling": 0.27},
            "Knock": {"gain": 0.025},
            "Equalizer": {"mid1_gain": 0.0},
            "Stereo width": {"width": 0.6},
        }},
        // The strings of a note spread over 13 cents, and hammers gone hard: two pianos
        // for the price of one.
        {"program": 3, "patch": piano, "polyphony": 16, "gain": 1.72, "set": {
            "String": {"spread": 13.0, "coupling": 0.2, "hardness": 0.4, "decay": 12.0},
            "Equalizer": {"mid1_gain": -2.0},
        }},
        // The variations are where the Sound Canvas has them.
        {"program": 0, "bank": 16, "name": "Mellow Piano", "patch": piano, "polyphony": 20,
            "gain": 1.68, "set": {
            "String": {"hardness": 0.1, "damping": 0.6},
            "Equalizer": {"mid2_gain": 0.0, "high_gain": -9.0},
        }},
    ]);
    programs(bank, table);
}

fn electric_pianos(bank: &mut Bank) {
    let tines = bank.patch(electric_piano(
        "tine_piano",
        &json!({
            // The tine's own ring, there on a hard strike and soon gone.
            "op1": {"ratio": 1, "level": 80, "vel": 2, "r1": 96, "r2": 24, "l2": 0, "r4": 57,
                "key_rate": 7},
            "op2": {"ratio": 14, "level": 52, "vel": 5, "r1": 97, "r2": 46, "l2": 0, "r4": 70,
                "key_break": 72, "key_above": -30},
            // The tone bar, and how near it swings to the pickup: the lower the note,
            // the wider.
            "op3": {"ratio": 1, "level": 99, "vel": 0, "r1": 95, "r2": 18, "l2": 0, "r4": 56,
                "key_rate": 5},
            "op4": {"ratio": 1, "level": 85, "vel": 3, "r1": 95, "r2": 20, "l2": 0, "r4": 60,
                "key_rate": 4, "key_break": 60, "key_above": -48, "key_below": 8},
        }),
    ));
    let chip = bank.patch(electric_piano(
        "fm_piano",
        &json!({
            "op1": {"ratio": 1, "level": 63, "vel": 2, "r1": 96, "r2": 29, "l2": 0, "r4": 54,
                "key_rate": 5},
            "op2": {"ratio": 14, "level": 78, "vel": 5, "r1": 97, "r2": 36, "l2": 0, "r4": 70,
                "key_break": 72, "key_above": -20},
            "op3": {"ratio": 1, "level": 99, "vel": 0, "r1": 95, "r2": 18, "l2": 0, "r4": 46,
                "detune": -2, "key_rate": 6},
            "op4": {"ratio": 1, "level": 62, "vel": 3, "r1": 95, "r2": 18, "l2": 0, "r4": 46,
                "key_break": 60, "key_above": -10},
            "op5": {"ratio": 1, "level": 90, "vel": 0, "r1": 95, "r2": 19, "l2": 0, "r4": 46,
                "detune": 7, "key_rate": 4},
            "op6": {"ratio": 1, "level": 88, "vel": 3, "r1": 95, "r2": 18, "l2": 0, "r4": 46,
                "key_break": 60, "key_above": -12},
        }),
    ));
    // The wheel is the tremolo, so it is no vibrato.
    let table = json!([
        {"program": 4, "patch": tines, "polyphony": 16, "gain": 1.17, "vibrato": {"wheel": 0}},
        {"program": 5, "patch": chip, "polyphony": 16, "gain": 1.3, "vibrato": {"wheel": 0},
            "set": {"Tines": {"width": 0.2}}},
        {"program": 4, "bank": 8, "name": "Detuned Electric Piano 1", "patch": tines,
            "polyphony": 16, "gain": 1.77, "vibrato": {"wheel": 0}, "set": {
            "Tines": {"op1_detune": 7, "op1_level": 92, "op3_detune": -5, "width": 1.0},
        }},
        // Reeds: a modulator at the octave leaves out the even partials.
        {"program": 4, "bank": 24, "name": "60s Electric Piano", "patch": tines,
            "polyphony": 16, "gain": 1.4, "vibrato": {"wheel": 0}, "set": {
            "Tines": {"op1_level": 0, "op3_r2": 24, "op4_ratio": 2, "op4_level": 82,
                "op4_vel": 5},
        }},
    ]);
    programs(bank, table);
}

/// What a bar is by the numbers of its model and material in the node's lists.
fn bars(bank: &mut Bank) {
    const PLAIN: u8 = 0;
    const MARIMBA: u8 = 1;
    const TUNED: u8 = 2;
    const XYLOPHONE: u8 = 3;
    const TONGUE: u8 = 4;
    const COMB: u8 = 5;
    const TUBE: u8 = 6;
    const BELL: u8 = 7;
    const METAL: u8 = 2;
    let metal = bank.patch(mallets("metal_bars", 0.0));
    let wood = bank.patch(mallets("wood_bars", 1.6e-4));
    let comb = bank.patch(music_box());
    let table = json!([
        // A celesta's plates have a first overtone at five times the note, soon gone.
        {"program": 8, "patch": metal, "polyphony": 10, "gain": 1.55, "reverb": 1.2, "set": {
            "Bar": {"model": TONGUE, "material": METAL, "hardness": 0.35, "brightness": 0.6,
                "damping": 0.35, "decay": 0.3, "noise": 0.1, "damper": true, "release": 2.0},
            "Thump": {"gain": 0.09, "noise_color": 4000.0, "noise_decay": 0.2},
        }},
        // Hit in the middle, where the second mode of a bar stands still: the note and
        // the ring at 5.4 times it.
        {"program": 9, "patch": metal, "polyphony": 10, "gain": 1.35, "reverb": 1.2, "set": {
            "Bar": {"model": PLAIN, "hardness": 0.65, "brightness": 0.8, "damping": 0.5,
                "decay": 0.5, "noise": 0.2, "position": 0.04, "width": 0.1},
            "Thump": {"gain": 0.07, "noise_color": 6000.0, "noise_decay": 0.15},
        }},
        // Always plucked at the same place; `Thump` is the pin that lets go.
        {"program": 10, "patch": comb, "polyphony": 10, "gain": 0.5318, "reverb": 1.2, "set": {
            "Bar": {"model": TUNED, "material": METAL, "hardness": 0.72, "vel_hardness": 0.35,
                "brightness": 0.63, "damping": 0.12, "decay": 0.55, "noise": 0.08,
                "position": 0.45, "variation": 0.1, "width": 0.3, "damper": true,
                "release": 4.2, "beat": 0.0, "strike": 1.0, "gain": 0.6},
            "Tip": {"model": COMB, "material": METAL, "detune_oct": 3, "detune_cents": 26.0,
                "hardness": 0.6, "vel_hardness": 0.35, "vel_level": 0.12, "brightness": 0.1,
                "damping": 0.0, "decay": 0.25, "noise": 0.0, "position": 0.5,
                "variation": 0.1, "width": 0.3, "damper": true, "release": 4.2, "gain": 0.19},
            "Thump": {"noise_filter": 1, "noise_color": 3500.0, "noise_decay": 0.05, "noise_res": 0.0, "gain": 0.25, "width": 0.3, "variation": 0.0, "keytrack": 1.0, "sweep": 0.0, "tone_type": 0, "tone_level": 0.65, "tone_freq": 880.0, "tone_ratio": 2.03, "tone_mix": 0.95, "tone_decay": 0.35},
        }},
        {"program": 12, "patch": wood, "polyphony": 10, "gain": 1.6, "set": {
            "Bar": {"model": MARIMBA, "hardness": 0.45, "brightness": 0.57, "damping": 0.25,
                "decay": 0.95, "noise": 0.35, "position": 0.4},
            "Thump": {"gain": 0.063},
        }},
        {"program": 13, "patch": wood, "polyphony": 10, "gain": 1.55, "set": {
            "Bar": {"model": XYLOPHONE, "hardness": 0.55, "brightness": 0.42, "damping": 0.2,
                "decay": 0.8, "noise": 0.2, "position": 0.25},
            "Thump": {"gain": 0.12, "noise_color": 5000.0, "noise_decay": 0.12},
        }},
        {"program": 14, "patch": metal, "polyphony": 10, "gain": 1.2, "reverb": 1.2, "set": {
            "Bar": {"model": TUBE, "hardness": 0.5, "brightness": 0.8, "damping": 0.4,
                "decay": 0.65, "stretch": -0.1, "noise": 0.25, "position": 0.88,
                "width": 0.3},
            "Thump": {"gain": 0.06, "noise_color": 3800.0, "noise_decay": 0.2},
        }},
        {"program": 14, "bank": 8, "name": "Church Bell", "patch": metal, "polyphony": 10,
            "gain": 1.2, "reverb": 1.2, "set": {
            "Bar": {"model": BELL, "hardness": 0.6},
            "Thump": {"gain": 0.04},
        }},
        {"program": 14, "bank": 9, "name": "Carillon", "patch": metal, "polyphony": 10,
            "gain": 1.65, "reverb": 1.2, "set": {
            "Bar": {"model": BELL, "hardness": 0.7, "decay": 0.5, "detune_oct": 1},
            "Thump": {"gain": 0.04},
        }},
    ]);
    programs(bank, table);
}
