//! What there is no real one of.

use serde_json::json;

use super::{softer, velocity_is_level, Maker};
use crate::patch::{bend, port, By, Patch};

pub const SOUNDS: &[Maker] = &[
    ("force_field", force_field),
    ("portal", portal),
    ("magic_spell", magic_spell),
    ("electric_arc", electric_arc),
];

fn force_field(p: &mut Patch) {
    p.voices(1);
    velocity_is_level(p);
    p.amp(json!({"attack": 0.15, "decay": 0, "sustain": 1, "release": 0.5}));
    let hum = p.add(
        "harmonic",
        "Hum",
        json!({
            "mode": "Spectrum", "partials": 40, "tilt": 9, "odd_even": 0.35,
            "comb_depth": 0.9, "comb_spacing": 6, "comb_drift": 0.35, "shimmer": 0.6,
            "shimmer_rate": 2.5, "gated": false, "width": 0.8,
        }),
    );
    // Strained, its overtones come out and spread.
    p.set(&hum, json!({"tilt": 4}));
    p.turn_bent(0, &hum, port::M1, By::Add, 0.3, bend::INVERT);
    softer(p, &hum, port::M1, 0.3);
    p.turn(0, &hum, port::M4, By::Add, 0.1);
    let pitch = p.pitch();
    p.turn(1, &pitch, port::DETUNE, By::Add, 12.0);
    p.out(&hum, 0.42);
    let field = p.add(
        "rotor",
        "Field",
        json!({
            "speed": 0.25, "load": 0.6, "low": 55, "high": 440, "blades": 3, "tone": 0.5,
            "sharp": 0.75, "uneven": 0.5, "jet": 0.35, "jet_hz": 1500, "whistle": 0.6,
            "chop": 0.7, "boil": 0.4, "inertia": 0.08, "start": 0.3, "stop": 0.5,
        }),
    );
    p.turn(0, &field, port::M1, By::Add, 0.5);
    p.turn(1, &field, port::M1, By::Add, 0.25);
    p.out(&field, 0.5);
    let sparks = p.add(
        "particles",
        "Sparks",
        json!({
            "density": 3, "cluster": 0.8, "pitch": 3500, "spread": 2, "ring": 3,
            "tone": 0.3,
        }),
    );
    p.turn(0, &sparks, port::M1, By::Add, 0.6);
    p.out(&sparks, 0.6);
}

fn portal(p: &mut Patch) {
    p.level(0.94);
    p.voices(1);
    velocity_is_level(p);
    p.amp(json!({"attack": 0.8, "decay": 0, "sustain": 1, "release": 1.2}));
    let core = p.add(
        "harmonic",
        "Core",
        json!({
            "mode": "Spectrum", "partials": 56, "tilt": 4, "odd_even": -0.2,
            "comb_depth": 0.95, "comb_spacing": 9, "comb_drift": 0.9, "shimmer": 0.7,
            "shimmer_rate": 1.7, "gated": false, "width": 1, "gain": 0.45,
        }),
    );
    p.turn_bent(0, &core, port::M1, By::Add, 0.35, bend::INVERT);
    softer(p, &core, port::M1, 0.3);
    p.turn(0, &core, port::GAIN, By::Add, 0.4);
    p.start(0, 0.6);
    p.out(&core, 0.7);
    // Air going round and in, twice in three seconds.
    let round = p.add(
        "performance",
        "Round",
        json!({
            "rate": 0.65, "delay": 0, "fade": 0, "human": 0.8, "depth": 1,
            "drift_rate": 0.4,
        }),
    );
    let swirl = p.add(
        "rotor",
        "Swirl",
        json!({
            "speed": 0.4, "load": 0.8, "tone": 0, "jet": 1, "jet_hz": 1700,
            "whistle": 0.35, "boil": 0.4, "inertia": 0.1, "width": 1, "gain": 0.5,
        }),
    );
    p.wire(&round, &swirl, port::M1, By::Swing, 0.4);
    p.turn(0, &swirl, port::M1, By::Add, 0.3);
    p.turn(0, &round, port::M2, By::Add, 0.12);
    p.out(&swirl, 1.0);
    // Unstable, its pitch wanders, its partials come apart and it spits.
    let shake = p.add(
        "performance",
        "Shake",
        json!({
            "shape": "Random curve", "rate": 6, "delay": 0, "fade": 0, "depth": 0,
            "drift_rate": 0.4,
        }),
    );
    p.turn(1, &shake, port::M1, By::Add, 1.0);
    p.wire(&shake, &core, port::DETUNE, By::Add, 4.0);
    p.connect(
        (&shake, port::OUT4),
        (&core, port::DETUNE),
        By::Add,
        0.35,
        bend::NONE,
    );
    p.turn(1, &core, port::M4, By::Add, 0.35);
    let spit = p.add(
        "particles",
        "Sparks",
        json!({
            "density": 9, "cluster": 0.85, "pitch": 2600, "spread": 3, "ring": 6,
            "tone": 0.6, "glide": -1, "range": 0.8, "gain": 0,
        }),
    );
    p.turn(1, &spit, port::GAIN, By::Add, 0.5);
    p.out(&spit, 1.0);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 4, "shimmer": 0.35, "high_decay": 0.4, "mix": 0.3,
        }),
    );
}

fn magic_spell(p: &mut Patch) {
    // It gathers, rising, and is let go.
    let motes = p.add(
        "particles",
        "Motes",
        json!({
            "mode": "Burst", "density": 42, "cluster": 0.2, "pitch": 1300, "spread": 2.2,
            "ring": 170, "tone": 1, "glide": 0.8, "range": 0.5, "build": 0.7,
            "time": 1.3, "width": 1, "gain": 0.4,
        }),
    );
    p.turn(1, &motes, port::M2, By::Add, 0.2);
    p.turn(0, &motes, port::M1, By::Add, 0.12);
    p.out(&motes, 1.1);
    let rise = p.add(
        "stages",
        "Rise",
        json!({
            "count": 3, "sustain": 0, "level1": 1, "time1": 0.32, "curve1": -2.5,
            "level2": 0.35, "time2": 0.25, "level3": 0, "time3": 0.9,
        }),
    );
    let rush = p.add(
        "rotor",
        "Rush",
        json!({
            "speed": 0.05, "load": 1, "tone": 0, "jet": 1, "jet_hz": 4200,
            "whistle": 0.3, "boil": 0.4, "inertia": 0.02, "stop": 0.9, "width": 1, "gain": 0.7,
        }),
    );
    p.wire(&rise, &rush, port::M1, By::Add, 0.9);
    p.wire(&rise, &rush, port::GAIN, By::Times, 1.0);
    let velocity = p.velocity();
    p.wire(&velocity, &rush, port::GAIN, By::Times, 1.0);
    p.out(&rush, 0.8);
    let up = p.add(
        "stages",
        "Up",
        json!({
            "count": 2, "sustain": 0, "level1": -1, "time1": 0.0005, "level2": 0,
            "time2": 0.32, "curve2": -1,
        }),
    );
    let pitch = p.pitch();
    p.turn(1, &pitch, port::DETUNE, By::Add, 19.0);
    p.wire(&up, &pitch, port::DETUNE, By::Add, 12.0);
    let bloom = p.add(
        "stages",
        "Bloom",
        json!({
            "count": 3, "sustain": 0, "level1": 1, "time1": 0.32, "curve1": -4,
            "level2": 0.5, "time2": 0.2, "level3": 0, "time3": 1.8, "curve3": 3,
            "velocity": 0.8,
        }),
    );
    for (name, semi, level) in [("Chord", 0, 0.4), ("Fifth", 7, 0.26)] {
        let bell = p.add(
            "harmonic",
            name,
            json!({
                "mode": "Spectrum", "partials": 18, "tilt": 8, "stretch": 0.12,
                "shimmer": 0.8, "shimmer_rate": 5, "gated": false, "width": 1,
                "detune_semi": semi,
            }),
        );
        p.wire(&bloom, &bell, port::GAIN, By::Times, 1.0);
        p.connect(
            (&velocity, port::OUT),
            (&bell, port::M1),
            By::Add,
            0.25,
            bend::INVERT,
        );
        p.out(&bell, level);
    }
    // Let go, it pushes the air.
    let noise = p.add(
        "noise",
        "Air",
        json!({"noiseType": "White", "is_enabled": true, "gain": 1, "quality": "Clean"}),
    );
    let force = p.add(
        "zdf_filter",
        "Force",
        json!({"model": "Clean 24 dB", "cutoff": 45, "resonance": 0.2, "gain": 0}),
    );
    p.pair(&noise, &force, 1.0);
    p.wire(&bloom, &force, port::CUTOFF, By::Add, 0.4);
    p.turn(0, &force, port::GAIN, By::Add, 1.0);
    p.connect(
        (&bloom, port::OUT),
        (&force, port::GAIN),
        By::Times,
        1.0,
        bend::SQUARE,
    );
    p.start(0, 0.4);
    p.start(1, 0.5);
    p.out(&force, 1.4);
    p.add(
        "space",
        "",
        json!({"style": "Vast", "decay": 3, "shimmer": 0.4, "mix": 0.28}),
    );
}

fn electric_arc(p: &mut Patch) {
    p.level(0.94);
    p.voices(1);
    // It burns a hundred times a second, whenever the mains is high enough.
    let arc = p.add(
        "rotor",
        "Arc",
        json!({
            "speed": 0.5, "load": 0.8, "low": 100, "high": 100, "blades": 1,
            "tone": 0.35, "sharp": 1, "uneven": 0, "jet": 1, "jet_hz": 6500, "chop": 1,
            "boil": 1, "width": 0.4,
        }),
    );
    p.turn(0, &arc, port::M1, By::Add, 0.45);
    let snaps = p.add(
        "particles",
        "Snaps",
        json!({
            "density": 60, "cluster": 0.95, "pitch": 5000, "spread": 3, "ring": 0.9,
            "tone": 0.1, "range": 0.9, "width": 0.5,
        }),
    );
    p.turn(0, &snaps, port::M1, By::Add, 0.25);
    p.start(0, 0.5);
    // The arc jumps and goes out and strikes again.
    let flicker = p.add(
        "performance",
        "Flicker",
        json!({
            "shape": "Random steps", "rate": 13, "delay": 0, "fade": 0, "human": 1,
            "depth": 0.15,
        }),
    );
    p.turn(1, &flicker, port::M1, By::Add, 0.85);
    p.start(1, 0.4);
    p.wire(&flicker, &arc, port::GAIN, By::Swing, 0.9);
    p.wire(&flicker, &arc, port::M1, By::Swing, 0.25);
    p.out(&arc, 0.45);
    p.out(&snaps, 0.41);
    velocity_is_level(p);
    softer(p, &snaps, port::M2, -0.25);
    softer(p, &arc, port::M1, -0.3);
    p.amp(json!({"attack": 0.003, "decay": 0, "sustain": 1, "release": 0.04}));
}
