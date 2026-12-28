//! What has a motor.

use serde_json::{json, Value};

use super::{distance, softer, velocity_is_level, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("v8_muscle", v8_muscle),
    ("motorbike_vtwin", motorbike_vtwin),
    ("diesel_truck", diesel_truck),
    ("electric_car", electric_car),
    ("chainsaw", chainsaw),
    ("propeller_plane", propeller_plane),
    ("helicopter", helicopter),
    ("jet_turbine", jet_turbine),
    ("rocket", rocket),
];

/// One voice: a machine that is started again while it runs down picks up from
/// there.
fn machine(p: &mut Patch) {
    p.voices(1);
    velocity_is_level(p);
}

/// An engine on the first two macros, its revs and its load. It runs from the note's start:
/// "starter" would have it cranked first.
fn engine(p: &mut Patch, settings: Value) -> Node {
    machine(p);
    let engine = p.add("engine", "Engine", json!({"load": 0.1, "starter": false}));
    p.set(&engine, settings);
    p.turn(0, &engine, port::M1, By::Add, 1.0);
    p.turn(1, &engine, port::M2, By::Add, 0.9);
    softer(p, &engine, port::M4, 0.5);
    p.start(0, 0.3);
    p.start(1, 0.4);
    engine
}

fn v8_muscle(p: &mut Patch) {
    p.level(0.97);
    let e = engine(
        p,
        json!({
            "cylinders": 8, "layout": "Cross-plane", "idle": 700, "redline": 6500,
            "inertia": 0.12, "start": 0.5, "pipe": 2.8, "muffler": 0.15, "rough": 0.3,
            "lope": 0.45, "edge": 0.85, "noise": 0.35, "clatter": 0.22, "resonance": 0.7,
        }),
    );
    p.turn(2, &e, port::M4, By::Add, 0.6);
    p.turn(3, &e, port::M3, By::Add, 1.0);
    p.start(3, 0.6);
    p.out(&e, 0.56);
}

fn motorbike_vtwin(p: &mut Patch) {
    p.level(0.86);
    let e = engine(
        p,
        json!({
            "cylinders": 2, "layout": "Two banks", "uneven": 0.25, "idle": 950,
            "redline": 6000, "inertia": 0.09, "start": 0.4, "displacement": 0.8, "pipe": 1.1, "muffler": 0.1,
            "rough": 0.35, "lope": 0.2, "edge": 0.85, "noise": 0.27, "clatter": 0.25,
        }),
    );
    p.turn(2, &e, port::M4, By::Add, 0.6);
    p.turn(3, &e, port::M3, By::Add, 1.0);
    p.start(3, 0.4);
    p.out(&e, 0.85);
}

fn diesel_truck(p: &mut Patch) {
    let e = engine(
        p,
        json!({
            "cylinders": 6, "idle": 600, "redline": 2300, "inertia": 0.35, "start": 0.8,
            "displacement": 2, "pipe": 3.6, "muffler": 0.2, "clatter": 0.6,
            "intake": 0.55, "rough": 0.3, "edge": 0.9, "noise": 0.4,
        }),
    );
    p.turn(2, &e, port::M4, By::Add, 0.5);
    // The turbo: it spins up behind the exhaust it lives on.
    let turbo = p.add(
        "rotor",
        "Turbo",
        json!({
            "speed": 0.05, "load": 0.2, "low": 1400, "high": 8500, "blades": 12,
            "tone": 0.4, "sharp": 0, "uneven": 0.1, "jet": 0.3, "jet_hz": 3500,
            "whistle": 0.15, "inertia": 0.7, "start": 1.5, "stop": 1.5, "gain": 0,
        }),
    );
    p.turn(0, &turbo, port::M1, By::Add, 0.45);
    p.turn(1, &turbo, port::M1, By::Add, 0.45);
    p.turn(1, &turbo, port::M2, By::Add, 0.8);
    p.turn(3, &turbo, port::GAIN, By::Add, 0.25);
    p.start(3, 0.4);
    p.out(&e, 1.0);
    p.out(&turbo, 1.0);
}

fn electric_car(p: &mut Patch) {
    machine(p);
    let motor = p.add(
        "rotor",
        "Motor",
        json!({
            "low": 30, "high": 1150, "blades": 6, "tone": 0.6, "sharp": 0.45,
            "uneven": 0.15, "gear": 0.2, "gear_ratio": 8.7, "jet": 0, "speed": 0,
            "load": 0.05, "inertia": 0.08,
        }),
    );
    p.start(0, 0.4);
    p.start(1, 0.4);
    p.turn(0, &motor, port::M1, By::Add, 1.0);
    p.turn(1, &motor, port::M2, By::Add, 1.0);
    softer(p, &motor, port::M2, -0.35);
    softer(p, &motor, port::M4, -0.2);
    p.out(&motor, 0.7);
    // The inverter switches at a fixed rate; the motor's currents are sidebands of
    // it that open out as it speeds up.
    let carrier = p.add(
        "oscillator",
        "Inverter",
        json!({"waveform": "Sine", "gain": 1, "detune_oct": 4, "quality": "Clean"}),
    );
    let sidebands = p.add("ring_mod", "Sidebands", json!({"gain": 0}));
    p.wire(&motor, &sidebands, port::IN, By::Add, 1.0);
    p.wire(&carrier, &sidebands, port::IN2, By::Add, 1.0);
    p.turn(1, &sidebands, port::GAIN, By::Add, 0.022);
    p.out_mono(&sidebands, 1.0);
    let road = p.add(
        "rotor",
        "Tyres and wind",
        json!({
            "speed": 0, "load": 1, "tone": 0, "jet": 1, "jet_hz": 900, "boil": 0.3,
            "inertia": 0.1, "gain": 0,
        }),
    );
    p.turn(0, &road, port::M1, By::Add, 1.0);
    p.turn(2, &road, port::GAIN, By::Add, 0.35);
    p.start(2, 0.4);
    p.out(&road, 1.0);
}

fn chainsaw(p: &mut Patch) {
    p.level(0.97);
    let e = engine(
        p,
        json!({
            "cylinders": 1, "cycle": "Two-stroke", "idle": 2700, "redline": 12500,
            "displacement": 0.06, "pipe": 0.35, "resonance": 0.7, "muffler": 0.15,
            "intake": 0.5, "intake_pipe": 0.12, "noise": 0.3, "clatter": 0.3,
            "rough": 0.4, "edge": 0.4, "inertia": 0.05, "start": 0.8,
        }),
    );
    p.out(&e, 0.61);
    // Wood torn out by the chain: only while it turns and bites.
    let chips = p.add(
        "particles",
        "Chips",
        json!({
            "density": 900, "cluster": 0.5, "pitch": 2600, "spread": 3, "ring": 2,
            "tone": 0.15, "range": 0.7, "wash": 0.15, "gain": 0,
        }),
    );
    p.turn(2, &chips, port::GAIN, By::Add, 0.35);
    p.turn(1, &chips, port::GAIN, By::Times, 1.0);
    p.turn(0, &chips, port::M2, By::Add, 0.12);
    p.start(0, 0.6);
    p.start(1, 0.5);
    p.start(2, 0.5);
    p.out(&chips, 0.82);
}

fn propeller_plane(p: &mut Patch) {
    // The propeller is on the crankshaft: three blades pass as often as three of
    // the six cylinders fire.
    let e = engine(
        p,
        json!({
            "cylinders": 6, "idle": 800, "redline": 2700, "inertia": 0.3, "start": 1.2,
            "displacement": 1.6, "pipe": 0.7, "muffler": 0.1, "rough": 0.3,
            "clatter": 0.25, "intake": 0.3, "edge": 0.8, "noise": 0.35,
        }),
    );
    let blades = p.add(
        "rotor",
        "Propeller",
        json!({
            "speed": 0, "load": 0.2, "low": 40, "high": 135, "blades": 3, "tone": 0.8,
            "sharp": 0.95, "uneven": 0.15, "jet": 0.7, "jet_hz": 900, "chop": 0.7,
            "boil": 0.3, "inertia": 0.3, "start": 1.6, "stop": 2.2,
        }),
    );
    p.turn(0, &blades, port::M1, By::Add, 1.0);
    p.turn(1, &blades, port::M2, By::Add, 0.8);
    p.start(0, 0.6);
    p.start(1, 0.6);
    distance(p, 2, &[(&e, 0.4), (&blades, 0.56)], 350.0, 0.75);
}

fn helicopter(p: &mut Patch) {
    machine(p);
    // Geared to it, the tail rotor.
    let blades = p.add(
        "rotor",
        "Main rotor",
        json!({
            "low": 2, "high": 17, "blades": 4, "tone": 0.75, "sharp": 0.95,
            "uneven": 0.25, "gear": 0.35, "gear_ratio": 5.6, "jet": 0.9, "jet_hz": 420,
            "chop": 1, "boil": 0.3, "speed": 0, "load": 0, "start": 2, "stop": 3,
        }),
    );
    let turbine = p.add(
        "rotor",
        "Turbine",
        json!({
            "low": 900, "high": 2600, "blades": 21, "tone": 0.12, "uneven": 0.4,
            "jet": 0.15, "jet_hz": 3000, "speed": 0, "start": 2, "stop": 3,
        }),
    );
    p.turn(0, &blades, port::M1, By::Add, 1.0);
    p.turn(1, &blades, port::M2, By::Add, 1.0);
    p.turn(0, &turbine, port::M1, By::Add, 1.0);
    p.start(0, 1.0);
    p.start(1, 0.3);
    distance(p, 2, &[(&blades, 0.7), (&turbine, 0.6)], 300.0, 0.6);
}

fn jet_turbine(p: &mut Patch) {
    machine(p);
    let whine = p.add(
        "rotor",
        "Fan",
        json!({
            "speed": 0.2, "load": 0.1, "low": 300, "high": 4200, "blades": 24, "tone": 0.08,
            "sharp": 0.3, "uneven": 0.5, "gear": 0.3, "gear_ratio": 1.37, "jet": 0.7,
            "jet_hz": 2600, "inertia": 0.5, "start": 3, "stop": 3, "gain": 0.7,
        }),
    );
    let roar = p.add(
        "rotor",
        "Exhaust",
        json!({
            "speed": 0.25, "load": 0.1, "tone": 0, "jet": 1, "jet_hz": 330, "boil": 0.6,
            "crackle": 0.5, "inertia": 0.8, "start": 3, "stop": 2, "gain": 0.6,
        }),
    );
    for node in [&whine, &roar] {
        p.turn(0, node, port::M1, By::Add, 0.75);
        p.turn(1, node, port::M2, By::Add, 0.9);
    }
    // The fan is heard in front of it, the jet behind.
    p.turn_bent(2, &whine, port::M4, By::Add, 0.4, bend::INVERT);
    p.turn_bent(2, &whine, port::GAIN, By::Add, 0.2, bend::INVERT);
    p.turn(2, &roar, port::GAIN, By::Add, 0.4);
    p.start(0, 0.7);
    p.start(2, 0.5);
    distance(p, 3, &[(&whine, 0.6), (&roar, 0.6)], 300.0, 0.7);
}

fn rocket(p: &mut Patch) {
    p.level(0.81);
    machine(p);
    let fire = p.add(
        "rotor",
        "Fire",
        json!({
            "speed": 0.55, "load": 0, "tone": 0, "jet": 1, "jet_hz": 260, "boil": 0.8,
            "crackle": 0.9, "inertia": 0.3, "start": 1.2, "stop": 1.5,
        }),
    );
    p.turn(0, &fire, port::M1, By::Add, 0.45);
    p.turn(0, &fire, port::M2, By::Add, 1.0);
    let hiss = p.add(
        "rotor",
        "Hiss",
        json!({
            "speed": 0.4, "load": 0.2, "tone": 0, "jet": 1, "jet_hz": 3200, "boil": 0.5,
            "inertia": 0.3, "start": 0.8, "stop": 0.8,
        }),
    );
    p.turn(0, &hiss, port::M1, By::Add, 0.5);
    // Shocks in the plume, some hundred a second.
    let shocks = p.add(
        "particles",
        "Shocks",
        json!({
            "density": 160, "cluster": 0.6, "pitch": 700, "spread": 2.5, "ring": 1.5,
            "tone": 0, "range": 0.8, "gain": 0,
        }),
    );
    p.turn(1, &shocks, port::GAIN, By::Add, 0.9);
    p.turn(0, &shocks, port::GAIN, By::Times, 1.0);
    p.start(0, 0.7);
    p.start(1, 0.5);
    p.amp(json!({"attack": 0.02, "decay": 0, "sustain": 1, "release": 1.8}));
    distance(
        p,
        2,
        &[(&fire, 0.55), (&hiss, 0.35), (&shocks, 0.52)],
        250.0,
        0.7,
    );
}
