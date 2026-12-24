//! Horns, sirens and pings.

use serde_json::json;

use super::{distance, softer, velocity_is_level, Maker};
use crate::patch::{port, By, Patch};

pub const SOUNDS: &[Maker] = &[
    ("siren", siren),
    ("sonar", sonar),
    ("car_horn", car_horn),
    ("ship_horn", ship_horn),
];

fn siren(p: &mut Patch) {
    p.voices(1);
    velocity_is_level(p);
    let horn = p.add(
        "rotor",
        "Chopper",
        json!({
            "speed": 0.1, "load": 1, "low": 180, "high": 780, "blades": 12, "tone": 0.8,
            "sharp": 0.85, "uneven": 0.05, "jet": 0.12, "jet_hz": 2500, "inertia": 1.6,
            "start": 2, "stop": 4,
        }),
    );
    p.turn(0, &horn, port::M1, By::Add, 0.9);
    p.start(0, 1.0);
    distance(p, 1, &[(&horn, 0.55)], 700.0, 0.6);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 2.2, "high_decay": 0.3, "predelay": 60,
            "low_cut": 150, "mix": 0.15,
        }),
    );
}

fn sonar(p: &mut Patch) {
    p.voices(2);
    // The ping sinks a little as it dies.
    let ping = p.add(
        "harmonic",
        "Ping",
        json!({
            "mode": "Spectrum", "partials": 3, "tilt": 14, "attack": 0.004, "decay": 1.6,
            "sustain": 0, "release": 1.6, "velocity": 0.8,
        }),
    );
    let sink = p.add(
        "stages",
        "Sink",
        json!({
            "count": 2, "sustain": 0, "level1": 1, "time1": 0.0005, "level2": 0,
            "time2": 0.6, "curve2": 2,
        }),
    );
    p.wire(&sink, &ping, port::DETUNE, By::Add, 0.6);
    softer(p, &ping, port::M1, 0.4);
    p.out(&ping, 1.2);
    // What it hit, later the further.
    let back = p.add(
        "stages",
        "Way back",
        json!({
            "count": 3, "sustain": 0, "level1": 0, "time1": 0.5, "level2": 1,
            "time2": 0.03, "level3": 0, "time3": 0.45, "curve3": 4,
        }),
    );
    p.turn(0, &back, port::M1, By::Add, 0.27);
    p.start(0, 0.5);
    let echo = p.add(
        "harmonic",
        "Echo",
        json!({
            "mode": "Spectrum", "partials": 1, "gated": false, "velocity": 0.8,
            "detune_cents": -25, "gain": 0,
        }),
    );
    p.wire(&back, &echo, port::GAIN, By::Times, 1.0);
    p.turn(1, &echo, port::GAIN, By::Add, 1.0);
    p.start(1, 0.5);
    p.out(&echo, 1.3);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 4, "high_decay": 0.4, "low_cut": 250, "mix": 0.45,
            "mod_depth": 0.5,
        }),
    );
}

fn car_horn(p: &mut Patch) {
    p.voices(1);
    // Two discs a third apart, each in its trumpet.
    let mut horns = Vec::new();
    for (name, up, cents) in [("Low", 0, 0), ("High", 4, 9)] {
        horns.push(p.add(
            "blown_bowed",
            name,
            json!({
                "model": "Brass", "size": 0.8, "position": 0.9, "pressure": 0.9,
                "vel_pressure": 0.3, "brightness": 0.75, "noise": 0, "bite": 0,
                "attack": 0.012, "release": 0.05, "detune_semi": up, "detune_cents": cents,
            }),
        ));
    }
    velocity_is_level(p);
    distance(p, 0, &[(&horns[0], 0.5), (&horns[1], 0.5)], 600.0, 0.5);
}

fn ship_horn(p: &mut Patch) {
    p.voices(1);
    velocity_is_level(p);
    let mut horns = Vec::new();
    for (name, cents, position) in [("Horn", 0, 0.4), ("Second horn", 14, 0.55)] {
        horns.push(p.add(
            "blown_bowed",
            name,
            json!({
                "model": "Brass", "size": 7, "position": position, "pressure": 0.9,
                "vel_pressure": 0.4, "brightness": 0.45, "noise": 0.12, "bite": 0.2,
                "attack": 0.3, "release": 0.3, "detune_cents": cents,
            }),
        ));
    }
    distance(p, 0, &[(&horns[0], 0.6), (&horns[1], 0.45)], 200.0, 0.5);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 4.5, "high_decay": 0.3, "predelay": 90,
            "low_cut": 40, "high_cut": 5000, "mix": 0.25,
        }),
    );
}
