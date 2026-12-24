//! Weather, fire and water.

use serde_json::json;

use super::{distance, softer, velocity_is_level, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("campfire", campfire),
    ("rain", rain),
    ("thunder", thunder),
    ("wind", wind),
    ("sea", sea),
    ("brook", brook),
];

/// One voice that fades in and out: it is always there somewhere.
fn ambience(p: &mut Patch, attack: f64, release: f64) {
    p.voices(1);
    p.amp(json!({"attack": attack, "decay": 0, "sustain": 1, "release": release}));
}

fn campfire(p: &mut Patch) {
    p.level(0.92);
    ambience(p, 0.2, 0.6);
    let pops = p.add(
        "particles",
        "Pops",
        json!({
            "density": 3.5, "cluster": 0.9, "pitch": 1500, "spread": 3, "ring": 5,
            "tone": 0.35, "range": 0.9,
        }),
    );
    let crackle = p.add(
        "particles",
        "Crackle",
        json!({
            "density": 22, "cluster": 0.85, "pitch": 3800, "spread": 3.2, "ring": 1.6,
            "tone": 0.1, "range": 1, "wash": 0.1,
        }),
    );
    for grains in [&pops, &crackle] {
        p.turn(1, grains, port::M1, By::Add, 0.22);
        p.start(1, 0.4);
    }
    p.turn(0, &pops, port::M1, By::Add, 0.08);
    p.turn_bent(0, &pops, port::M2, By::Add, 0.09, bend::INVERT);
    // Flames flap a few times a second.
    let flames = p.add(
        "rotor",
        "Flames",
        json!({"speed": 0.4, "load": 0.8, "tone": 0, "jet": 1, "jet_hz": 330, "boil": 1}),
    );
    p.turn(0, &flames, port::M1, By::Add, 0.5);
    p.start(0, 0.4);
    let hiss = p.add(
        "rotor",
        "Hiss",
        json!({
            "speed": 0.8, "tone": 0, "jet": 1, "jet_hz": 5200, "boil": 0.6,
            "whistle": 0.35, "gain": 0,
        }),
    );
    let sap = p.add(
        "performance",
        "Sap",
        json!({"shape": "Random curve", "rate": 0.7, "delay": 0, "fade": 0}),
    );
    p.turn(2, &hiss, port::GAIN, By::Add, 0.22);
    // Particles know how hard they are played: these fall with it, the fine ones
    // twice as fast.
    let velocity = p.velocity();
    softer(p, &flames, port::M1, -0.2);
    for node in [&flames, &hiss, &crackle] {
        p.wire(&velocity, node, port::GAIN, By::Times, 1.0);
    }
    p.wire(&sap, &hiss, port::GAIN, By::Swing, 0.9);
    p.out(&pops, 0.56);
    p.out(&crackle, 0.48);
    p.out(&flames, 0.71);
    p.out(&hiss, 0.75);
}

fn rain(p: &mut Patch) {
    p.level(0.9);
    ambience(p, 0.3, 0.6);
    let far = p.add(
        "particles",
        "All of it",
        json!({
            "density": 260, "cluster": 0.15, "pitch": 4500, "spread": 4, "ring": 3,
            "tone": 0.1, "range": 0.6, "wash": 0.7, "gain": 0.7,
        }),
    );
    let near = p.add(
        "particles",
        "Drops nearby",
        json!({
            "density": 14, "cluster": 0.2, "pitch": 1500, "spread": 2.6, "ring": 30,
            "tone": 0.9, "glide": 0.4, "range": 0.5, "gain": 0,
        }),
    );
    p.turn(0, &far, port::M1, By::Add, 0.27);
    p.turn(0, &far, port::GAIN, By::Add, 0.15);
    p.turn(0, &near, port::M1, By::Add, 0.25);
    p.turn(2, &near, port::GAIN, By::Add, 0.55);
    softer(p, &far, port::M2, -0.12);
    p.start(0, 0.4);
    p.start(2, 0.5);
    p.out(&far, 0.41);
    p.out(&near, 0.65);
    // Each drop strikes the sheet somewhere else, and it rings but briefly.
    let falling = p.add(
        "particles",
        "On the roof",
        json!({
            "density": 45, "cluster": 0.15, "pitch": 2500, "spread": 2, "ring": 1,
            "tone": 0, "range": 0.8,
        }),
    );
    p.turn(0, &falling, port::M1, By::Add, 0.27);
    let roof = p.add(
        "modal",
        "Roof",
        json!({
            "model": "Plate", "material": "Metal", "strike": 0, "decay": 0.09,
            "brightness": 0.7, "position": 0.8, "stretch": 0.3, "gain": 0, "width": 1,
        }),
    );
    p.wire(&falling, &roof, port::IN, By::Add, 1.0);
    p.turn(1, &roof, port::GAIN, By::Add, 1.0);
    p.out(&roof, 0.49);
}

fn thunder(p: &mut Patch) {
    p.level(0.81);
    p.voices(2);
    let bolt = p.add(
        "blast",
        "Bolt",
        json!({
            "size": 0.4, "blast": 0.35, "blast_ms": 10, "crack": 1, "tear": 0.9,
            "body": 0.7, "bright": 2800, "fall": 0.3, "decay": 3.5, "boil": 0.9,
            "rumble": 0.9, "rumble_hz": 55, "roll": 1, "echoes": 0.8, "drive": 0.3,
        }),
    );
    p.turn(0, &bolt, port::M2, By::Add, 1.0);
    p.turn(1, &bolt, port::M1, By::Add, 0.22);
    p.start(1, 0.5);
    p.out(&bolt, 0.85);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 6, "high_decay": 0.2, "low_decay": 1.4,
            "predelay": 60, "low_cut": 30, "high_cut": 4000, "mix": 0.2,
        }),
    );
}

/// What the wind blows round, by how hard it blows.
fn gusts(p: &mut Patch, rate: f64) -> Node {
    p.add(
        "performance",
        "Gusts",
        json!({
            "shape": "Random curve", "rate": rate, "delay": 0, "fade": 0, "human": 1,
            "depth": 0.1, "drift_rate": 0.9,
        }),
    )
}

fn wind(p: &mut Patch) {
    p.level(0.93);
    ambience(p, 1.0, 1.5);
    velocity_is_level(p);
    let body = p.add(
        "rotor",
        "Air",
        json!({
            "speed": 0.25, "load": 0.7, "tone": 0, "jet": 1, "jet_hz": 520, "boil": 0.35,
            "inertia": 0.3, "width": 1,
        }),
    );
    let howl = p.add(
        "rotor",
        "Howl",
        json!({
            "speed": 0.25, "load": 0.7, "tone": 0, "jet": 1, "jet_hz": 1150,
            "whistle": 0.45, "boil": 0.3, "inertia": 0.2, "gain": 0.05,
        }),
    );
    for (node, rate, amount) in [(&body, 0.23, 0.5), (&howl, 0.31, 0.6)] {
        let gusts = gusts(p, rate);
        p.turn(2, &gusts, port::M1, By::Add, 0.8);
        p.wire(&gusts, node, port::M1, By::Swing, amount);
        p.connect(
            (&gusts, port::OUT4),
            (node, port::M1),
            By::Swing,
            0.25,
            bend::NONE,
        );
        p.turn(0, node, port::M1, By::Add, 0.55);
        softer(p, node, port::M1, -0.2);
    }
    p.start(0, 0.5);
    p.start(2, 0.4);
    p.turn(1, &howl, port::M3, By::Add, 0.4);
    p.turn(1, &howl, port::GAIN, By::Add, 0.95);
    p.start(1, 0.3);
    p.out(&body, 0.77);
    p.out(&howl, 0.48);
}

fn sea(p: &mut Patch) {
    ambience(p, 1.0, 2.0);
    let mut parts = Vec::new();
    // Two rows of waves that never fall into step: each draws near, breaks and
    // runs back, and no two take as long.
    for (name, late) in [("Waves", 0.0), ("More waves", 0.045)] {
        let wave = p.add(
            "stages",
            name,
            json!({
                "count": 5, "loop": true, "loop_start": 1, "loop_end": 4,
                "level1": 0.35, "time1": 2.6, "curve1": -2, "level2": 1, "time2": 0.5,
                "curve2": 1, "level3": 0.3, "time3": 1.9, "curve3": 3, "level4": 0.05,
                "time4": 2.4, "curve4": 1, "level5": 0, "time5": 1.5,
            }),
        );
        let wander = p.add(
            "performance",
            "Unevenness",
            json!({"shape": "Random curve", "rate": 0.13, "delay": 0, "fade": 0}),
        );
        p.wire(&wander, &wave, port::M1, By::Add, 0.09);
        p.turn_bent(0, &wave, port::M1, By::Add, 0.03 + late, bend::INVERT);
        let water = p.add(
            "rotor",
            "Water",
            json!({
                "speed": 0.05, "load": 1, "tone": 0, "jet": 1, "jet_hz": 1500,
                "boil": 0.45, "inertia": 0.1, "width": 1,
            }),
        );
        p.wire(&wave, &water, port::M1, By::Add, 0.6);
        p.turn(0, &water, port::M1, By::Swing, 0.5);
        let velocity = p.velocity();
        p.wire(&velocity, &water, port::GAIN, By::Times, 1.0);
        let foam = p.add(
            "particles",
            "Foam",
            json!({
                "density": 1200, "cluster": 0.4, "pitch": 4200, "spread": 3, "ring": 2.5,
                "tone": 0.4, "range": 0.5, "wash": 0.8, "gain": 0.35, "width": 1,
            }),
        );
        p.connect(
            (&wave, port::OUT),
            (&foam, port::GAIN),
            By::Times,
            1.0,
            bend::SQUARE,
        );
        parts.extend([(water, 0.7), (foam, 0.6)]);
    }
    p.start(0, 0.4);
    let parts: Vec<_> = parts.iter().map(|(node, amount)| (node, *amount)).collect();
    distance(p, 1, &parts, 600.0, 0.4);
}

fn brook(p: &mut Patch) {
    p.level(0.97);
    ambience(p, 0.2, 0.5);
    let bubbles = p.add(
        "particles",
        "Bubbles",
        json!({
            "density": 45, "cluster": 0.45, "pitch": 700, "spread": 2.6, "ring": 26,
            "tone": 1, "glide": 1.1, "range": 0.6,
        }),
    );
    let flow = p.add(
        "particles",
        "Flow",
        json!({
            "density": 600, "pitch": 1100, "spread": 3.5, "ring": 4, "tone": 0.2,
            "wash": 0.8, "cluster": 0.4, "gain": 0.25,
        }),
    );
    p.turn(0, &bubbles, port::M1, By::Add, 0.25);
    p.turn(0, &flow, port::GAIN, By::Add, 0.4);
    p.turn_bent(1, &bubbles, port::M2, By::Add, 0.14, bend::INVERT);
    p.turn_bent(1, &flow, port::M2, By::Add, 0.12, bend::INVERT);
    p.start(0, 0.4);
    p.start(1, 0.5);
    let velocity = p.velocity();
    p.wire(&velocity, &flow, port::GAIN, By::Times, 1.0);
    p.out(&bubbles, 0.66);
    p.out(&flow, 0.44);
}
