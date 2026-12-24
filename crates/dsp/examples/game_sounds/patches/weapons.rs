//! What shoots, blows up or is swung.

use serde_json::json;

use super::{distance, luck, softer, velocity_is_level, Maker};
use crate::patch::{bend, port, By, Patch};

pub const SOUNDS: &[Maker] = &[
    ("explosion", explosion),
    ("artillery", artillery),
    ("gunshot", gunshot),
    ("machine_gun", machine_gun),
    ("laser", laser),
    ("plasma_cannon", plasma_cannon),
    ("sword_swing", sword_swing),
    ("sword_clash", sword_clash),
];

fn explosion(p: &mut Patch) {
    p.level(0.88);
    let blast = p.add(
        "blast",
        "Blast",
        json!({"size": 0.05, "decay": 1.5, "drive": 0.5, "echoes": 0.35}),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &blast, port::M1, By::Add, 0.35);
    p.turn(1, &blast, port::M1, By::Add, 0.5);
    p.start(1, 0.5);
    p.turn(0, &blast, port::M2, By::Add, 1.0);
    p.out(&blast, 0.9);
    let debris = p.add(
        "particles",
        "Debris",
        json!({
            "mode": "Burst", "density": 170, "cluster": 0.2, "pitch": 1300, "spread": 3.5,
            "ring": 14, "tone": 0.35, "range": 0.6, "bounce": 0.35, "delay": 0.25,
            "build": 0.6, "time": 2.2, "gain": 0,
        }),
    );
    // Heard close by only.
    p.turn(2, &debris, port::GAIN, By::Add, 0.45);
    p.turn_bent(0, &debris, port::GAIN, By::Times, 1.0, bend::INVERT);
    p.start(2, 0.5);
    p.out(&debris, 1.0);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 3.5, "high_decay": 0.25, "low_decay": 1.3,
            "predelay": 30, "high_cut": 6000, "mix": 0.14,
        }),
    );
}

fn artillery(p: &mut Patch) {
    p.level(0.76);
    p.voices(1);
    // Guns too far off to be more than a push of air, when they please.
    let guns = p.add(
        "particles",
        "Guns",
        json!({
            "density": 0.6, "cluster": 0.7, "pitch": 62, "spread": 1.2, "ring": 90,
            "tone": 0.4, "range": 0.55, "width": 1,
        }),
    );
    let roll = p.add(
        "particles",
        "Roll",
        json!({
            "density": 1.5, "cluster": 0.7, "pitch": 110, "spread": 1.5, "ring": 420,
            "tone": 0, "range": 0.6, "width": 1,
        }),
    );
    p.turn(0, &guns, port::M1, By::Add, 0.2);
    p.turn(0, &roll, port::M1, By::Add, 0.2);
    p.start(0, 0.4);
    p.start(1, 0.4);
    distance(p, 1, &[(&guns, 0.9), (&roll, 0.65)], 90.0, 0.4);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 5, "low_decay": 1.4, "high_decay": 0.2,
            "low_cut": 20, "high_cut": 2500, "mix": 0.4,
        }),
    );
}

fn gunshot(p: &mut Patch) {
    p.level(0.94);
    let shot = p.add(
        "blast",
        "Shot",
        json!({
            "size": 0.3, "blast_ms": 0.6, "crack": 0.5, "body": 0.9, "bright": 9000,
            "fall": 0.4, "decay": 0.3, "boil": 0.2, "rumble": 0.35, "rumble_hz": 105,
            "echoes": 0.4, "drive": 0.85, "variation": 0.3,
        }),
    );
    p.turn(0, &shot, port::M2, By::Add, 1.0);
    p.turn(1, &shot, port::M1, By::Add, 0.4);
    p.start(1, 0.3);
    p.out(&shot, 1.1);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 1.8, "high_decay": 0.35, "predelay": 25,
            "low_cut": 80, "high_cut": 7000, "mix": 0.12,
        }),
    );
}

fn machine_gun(p: &mut Patch) {
    p.voices(1);
    velocity_is_level(p);
    // One stage is a shot, the next the time to the one after; let go, the last
    // shot dies away. At 1 the time is 55 ms, at 0 two and a half times that.
    let shots = p.add(
        "stages",
        "Shots",
        json!({
            "count": 3, "loop": true, "loop_start": 1, "loop_end": 2,
            "level1": 1, "time1": 0.0005, "curve1": 0,
            "level2": 0, "time2": 0.055, "curve2": 7,
            "level3": 0, "time3": 0.12, "curve3": 5,
        }),
    );
    p.turn_bent(0, &shots, port::M1, By::Add, 0.153, bend::INVERT);
    p.start(0, 0.6);
    // Each its own strength and colour.
    let wander = p.add(
        "performance",
        "Wander",
        json!({"depth": 0, "drift_rate": 5}),
    );
    let each = p.add("combine", "Each shot", json!({"op": "Sample and hold"}));
    p.connect(
        (&wander, port::OUT4),
        (&each, port::IN),
        By::Add,
        1.0,
        bend::NONE,
    );
    p.connect(
        (&shots, port::OUT2),
        (&each, port::IN2),
        By::Add,
        1.0,
        bend::NONE,
    );
    // The powder.
    let noise = p.add(
        "noise",
        "Powder",
        json!({"noiseType": "White", "is_enabled": true, "gain": 1, "quality": "Clean"}),
    );
    let tone = p.add(
        "zdf_filter",
        "Muzzle",
        json!({"model": "Clean 24 dB", "cutoff": 260, "resonance": 0.15, "gain": 2}),
    );
    p.pair(&noise, &tone, 1.0);
    p.wire(&shots, &tone, port::CUTOFF, By::Add, 0.5);
    p.wire(&each, &tone, port::CUTOFF, By::Add, 0.05);
    p.wire(&shots, &tone, port::GAIN, By::Times, 1.0);
    p.wire(&each, &tone, port::GAIN, By::Swing, 0.2);
    let hard = p.add(
        "shaper",
        "Overload",
        json!({"shape": "Soft", "drive": 0.45, "bias": 0.15}),
    );
    p.pair(&tone, &hard, 1.0);
    // The blow, and the bolt.
    let blow = p.add(
        "modal",
        "Blow",
        json!({
            "model": "Drum", "strike": 0, "detune_oct": -1, "detune_semi": -7,
            "decay": 0.25, "position": 0.2,
        }),
    );
    let bolt = p.add(
        "modal",
        "Bolt",
        json!({
            "model": "Bar", "material": "Metal", "strike": 0, "detune_oct": 1,
            "detune_semi": 9, "decay": 0.08, "brightness": 0.6,
        }),
    );
    for (node, amount) in [(&blow, 1.0), (&bolt, 1.0)] {
        let pulse = (&shots, port::OUT2);
        let sound = p.add("combine", "Strike", json!({}));
        p.connect(pulse, (&sound, port::IN), By::Add, amount, bend::NONE);
        p.wire(&sound, node, port::IN, By::Add, 1.0);
    }
    distance(
        p,
        1,
        &[(&hard, 0.95), (&blow, 0.5), (&bolt, 0.22)],
        350.0,
        0.7,
    );
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 1.2, "high_decay": 0.3, "predelay": 20,
            "low_cut": 100, "high_cut": 6000, "mix": 0.12,
        }),
    );
}

fn laser(p: &mut Patch) {
    p.level(0.78);
    // Down four octaves in a fifth of a second.
    let fall = p.add(
        "stages",
        "Fall",
        json!({
            "count": 2, "sustain": 0, "level1": 1, "time1": 0.0005, "level2": 0,
            "time2": 0.3, "curve2": 4.5,
        }),
    );
    let level = p.add(
        "stages",
        "Level",
        json!({
            "count": 3, "sustain": 0, "level1": 1, "time1": 0.001, "level2": 0.45,
            "time2": 0.09, "level3": 0, "time3": 0.2, "curve3": 3,
        }),
    );
    let ray = p.add(
        "va_oscillator",
        "Ray",
        json!({
            "saw": 0.35, "pulse": 0.8, "pulse_width": 0.22, "phase_reset": true,
            "drift": 0, "velocity": 0.8, "unison": 2, "detune": 9, "blend": 0.5,
            "width": 0.4,
        }),
    );
    p.wire(&fall, &ray, port::DETUNE, By::Add, 48.0);
    p.wire(&level, &ray, port::GAIN, By::Times, 1.0);
    let luck = luck(p);
    let pitch = p.pitch();
    p.connect(
        (&luck, port::OUT2),
        (&pitch, port::DETUNE),
        By::Add,
        0.7,
        bend::NONE,
    );
    p.turn(0, &pitch, port::DETUNE, By::Add, 12.0);
    for node in [&fall, &level] {
        p.turn(1, node, port::M1, By::Add, 0.17);
    }
    // Harder is brighter; grit is noise in its pitch.
    let noise = p.add(
        "noise",
        "Grit",
        json!({"noiseType": "White", "is_enabled": true, "gain": 1, "quality": "Clean"}),
    );
    p.wire(&noise, &ray, port::IN, By::Add, 0.6);
    p.turn(2, &ray, port::M4, By::Add, 0.5);
    let tone = p.add(
        "zdf_filter",
        "Tone",
        json!({"model": "Clean 12 dB", "cutoff": 2500}),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &tone, port::CUTOFF, By::Add, 0.22);
    p.pair(&ray, &tone, 1.0);
    p.out(&tone, 1.2);
    let zap = p.add(
        "percussion",
        "Zap",
        json!({
            "tone_level": 0, "noise_level": 1, "noise_filter": "Band pass",
            "noise_color": 5000, "noise_sweep": 24, "noise_decay": 0.05, "click": 0.4,
        }),
    );
    p.out(&zap, 0.35);
    p.add(
        "space",
        "",
        json!({"style": "Plate", "decay": 0.7, "mix": 0.14}),
    );
}

fn plasma_cannon(p: &mut Patch) {
    p.voices(2);
    velocity_is_level(p);
    // Held, it charges; let go, it fires what it has.
    let charge = p.add(
        "stages",
        "Charge",
        json!({
            "count": 2, "sustain": 1, "level1": 1, "time1": 1.6, "curve1": 1,
            "level2": 0, "time2": 1.2, "curve2": -6,
        }),
    );
    let trigger = p.add(
        "stages",
        "Trigger",
        json!({
            "count": 3, "sustain": 1, "level1": 0, "time1": 0.0005, "level2": 1,
            "time2": 0.002, "curve2": 0, "level3": 0, "time3": 1.1, "curve3": 4,
        }),
    );
    let armed = p.add(
        "envelope",
        "Armed",
        json!({"attack": 0.05, "decay": 0, "sustain": 1, "release": 0.04}),
    );
    // The coil.
    let coil = p.add(
        "harmonic",
        "Coil",
        json!({
            "mode": "Spectrum", "partials": 28, "tilt": 7, "odd_even": 0.3,
            "comb_depth": 0.8, "comb_spacing": 7, "comb_drift": 3, "shimmer": 0.5,
            "shimmer_rate": 7, "attack": 0.02, "gated": false, "width": 0.7, "gain": 0,
        }),
    );
    p.wire(&charge, &coil, port::DETUNE, By::Add, 26.0);
    p.wire(&charge, &coil, port::GAIN, By::Add, 0.9);
    p.wire(&armed, &coil, port::GAIN, By::Times, 1.0);
    softer(p, &coil, port::M1, 0.25);
    p.turn(0, &coil, port::DETUNE, By::Add, 12.0);
    p.turn(1, &coil, port::M4, By::Add, 0.3);
    p.out(&coil, 0.28);
    let sparks = p.add(
        "particles",
        "Sparks",
        json!({
            "density": 8, "cluster": 0.7, "pitch": 3800, "spread": 2.5, "ring": 3,
            "tone": 0.3, "range": 0.7, "gain": 0,
        }),
    );
    p.wire(&charge, &sparks, port::M1, By::Add, 0.25);
    p.wire(&charge, &sparks, port::GAIN, By::Add, 0.2);
    p.turn(1, &sparks, port::GAIN, By::Add, 0.22);
    p.out(&sparks, 0.85);
    // The shot, as strong as the charge was.
    let shot = p.add("combine", "Shot", json!({}));
    p.wire(&trigger, &shot, port::IN, By::Add, 1.0);
    p.wire(&charge, &shot, port::IN2, By::Add, 1.0);
    let bolt = p.add(
        "va_oscillator",
        "Bolt",
        json!({
            "saw": 1, "pulse": 0.5, "sub": 0.7, "unison": 5, "detune": 45, "drift": 0.4,
            "velocity": 0, "detune_oct": -1,
        }),
    );
    p.connect(
        (&shot, port::OUT),
        (&bolt, port::DETUNE),
        By::Add,
        40.0,
        bend::SQUARE,
    );
    p.wire(&shot, &bolt, port::GAIN, By::Times, 1.0);
    let noise = p.add(
        "noise",
        "Air",
        json!({"noiseType": "White", "is_enabled": true, "gain": 1, "quality": "Clean"}),
    );
    let tone = p.add(
        "zdf_filter",
        "Muzzle",
        json!({"model": "Ladder 24 dB", "cutoff": 160, "resonance": 0.35, "drive": 0.4}),
    );
    p.wire(&noise, &tone, port::IN, By::Add, 0.5);
    p.connect(
        (&noise, port::OUT2),
        (&tone, port::IN2),
        By::Add,
        0.5,
        bend::NONE,
    );
    p.pair(&bolt, &tone, 1.0);
    p.wire(&shot, &tone, port::CUTOFF, By::Add, 0.62);
    p.wire(&shot, &tone, port::GAIN, By::Times, 1.0);
    p.out(&tone, 1.6);
    p.add(
        "space",
        "",
        json!({"style": "Hall", "decay": 1.8, "mix": 0.18, "high_decay": 0.35}),
    );
}

fn sword_swing(p: &mut Patch) {
    let air = p.add(
        "rotor",
        "Air",
        json!({
            "speed": 0, "load": 1, "tone": 0, "jet": 1, "jet_hz": 2300, "whistle": 0.25,
            "boil": 0.3, "inertia": 0, "stop": 0.6,
        }),
    );
    // The arm: up in a tenth of a second, and through in twice that.
    let arm = p.add(
        "stages",
        "Arm",
        json!({
            "count": 2, "sustain": 0, "level1": 1, "time1": 0.11, "curve1": 2,
            "level2": 0, "time2": 0.24, "curve2": -1.5,
        }),
    );
    p.wire(&arm, &air, port::M1, By::Add, 0.95);
    // A harder swing is a faster one: higher, louder and shorter.
    let velocity = p.velocity();
    let speed = p.add(
        "combine",
        "Strength",
        json!({"a_amount": 0.55, "offset": 0.45}),
    );
    p.wire(&velocity, &speed, port::IN, By::Add, 1.0);
    p.wire(&speed, &air, port::M1, By::Times, 1.0);
    p.connect(
        (&velocity, port::OUT),
        (&arm, port::M1),
        By::Add,
        0.1,
        bend::INVERT,
    );
    let luck = luck(p);
    p.connect(
        (&luck, port::OUT2),
        (&air, port::M1),
        By::Swing,
        0.05,
        bend::NONE,
    );
    p.connect(
        (&luck, port::OUT2),
        (&arm, port::M1),
        By::Add,
        0.03,
        bend::NONE,
    );
    p.turn(0, &air, port::M3, By::Add, 0.45);
    // A heavy one is slower and moves more air.
    p.turn(1, &arm, port::M1, By::Add, 0.13);
    p.out(&air, 1.0);
}

fn sword_clash(p: &mut Patch) {
    p.level(0.93);
    // Two blades: many close partials that beat, struck by something as hard.
    let blade = p.add(
        "modal",
        "Blade",
        json!({
            "model": "Plate", "material": "Metal", "hardness": 0.95, "position": 0.7,
            "decay": 0.35, "damping": 0.35, "brightness": 0.75, "stretch": 0.3,
            "beat": 4, "noise": 0.5, "variation": 0.8, "vel_hardness": 0.6,
        }),
    );
    let other = p.add(
        "modal",
        "Other blade",
        json!({
            "model": "Bar", "material": "Metal", "hardness": 0.95, "position": 0.35,
            "decay": 0.5, "damping": 0.4, "brightness": 0.7, "beat": 6, "noise": 0.3,
            "variation": 0.9, "detune_semi": 7, "vel_hardness": 0.6,
        }),
    );
    let luck = luck(p);
    for (node, amount) in [(&blade, 0.5), (&other, 1.3)] {
        p.connect(
            (&luck, port::OUT2),
            (node, port::DETUNE),
            By::Add,
            amount,
            bend::NONE,
        );
        p.turn(2, node, port::M3, By::Add, 0.2);
    }
    p.start(2, 0.4);
    super::size(p, 0, 9.0);
    p.out(&blade, 0.59);
    p.out(&other, 0.42);
    // Edge along edge.
    let scrape = p.add(
        "particles",
        "Scrape",
        json!({
            "mode": "Burst", "density": 900, "cluster": 0.5, "pitch": 5200, "spread": 1.6,
            "ring": 9, "tone": 0.75, "range": 0.6, "build": 0.7, "time": 0.4, "gain": 0,
        }),
    );
    p.turn(1, &scrape, port::GAIN, By::Add, 0.5);
    p.start(1, 0.25);
    p.out(&scrape, 0.85);
    p.add(
        "space",
        "",
        json!({"style": "Chamber", "decay": 0.7, "mix": 0.1}),
    );
}
