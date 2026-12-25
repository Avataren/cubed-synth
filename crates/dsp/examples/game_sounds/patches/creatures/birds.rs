//! Birds.

use serde_json::json;

use super::super::{luck, Maker};
use super::{afar, grows, mood, throat};
use crate::patch::{port, By, Patch};

pub const SOUNDS: &[Maker] = &[
    ("crow_caw", crow_caw),
    ("songbird", songbird),
    ("owl_hoot", owl_hoot),
    ("seagulls", seagulls),
];

fn crow_caw(p: &mut Patch) {
    p.voices(2);
    let crow = throat(
        p,
        "Crow",
        json!({
            "call": "Caw", "size": 4, "push": 0.65, "rasp": 0.2, "breath": 0.12, "mouth": 1,
            "lips": 1, "tongue": 0.3, "close": 0.75, "repeats": 2, "whole": true, "chance": 0.45,
        }),
    );
    grows(p, 0, &[&crow], 1.0, 8.0);
    mood(
        p,
        1,
        0.5,
        &[(&crow, port::RASP, 0.6), (&crow, port::BREATH, 0.12)],
    );
    afar(p, 2, &[(&crow, 0.52, 0.52)], 1_100.0, 0.75);
}

fn songbird(p: &mut Patch) {
    p.voices(2);
    // Two membranes, each with its own way through the song (Laje and Mindlin).
    let bird = throat(
        p,
        "Bird",
        json!({
            "kind": "Syrinx", "call": "Bird song", "size": 2.2, "push": 0.5, "breath": 0.12,
            "repeats": 0, "chance": 0.8, "mood": 0.25, "second": 0.12, "interval": 7,
            "falsetto": 0.25, "pace": 0.7,
        }),
    );
    grows(p, 0, &[&bird], 1.2, 12.0);
    mood(
        p,
        1,
        0.5,
        &[(&bird, port::MOOD, 0.6), (&bird, port::PUSH, 0.12)],
    );
    afar(p, 2, &[(&bird, 0.63, 0.63)], 4_000.0, 0.8);
}

fn owl_hoot(p: &mut Patch) {
    p.voices(2);
    let owl = throat(
        p,
        "Owl",
        json!({
            "call": "Hoot", "size": 10, "push": 0.45, "falsetto": 0.45, "breath": 0.25,
            "mouth": 0.25, "lips": 0.25, "repeats": 3, "whole": true, "chance": 0.4,
        }),
    );
    grows(p, 0, &[&owl], 1.0, 10.0);
    let shiver = p.add(
        "performance",
        "Tremble",
        json!({"rate": 11.0, "depth": 0.4, "delay": 0.12, "fade": 0.2, "human": 0.6}),
    );
    p.wire(&shiver, &owl, port::DETUNE, By::Add, 1.0);
    p.wire(&shiver, &owl, port::PUSH, By::Add, 0.12);
    mood(
        p,
        1,
        0.2,
        &[(&shiver, port::M1, 0.5), (&owl, port::RASP, 0.08)],
    );
    afar(p, 2, &[(&owl, 4.0, 4.0)], 450.0, 0.75);
}

fn seagulls(p: &mut Patch) {
    p.voices(1);
    // One near, one further off that answers it, and both quarrel.
    let gull = |p: &mut Patch, name: &str, size: f64, tune: f64, pace: f64| {
        throat(
            p,
            name,
            json!({
                "call": "Gull", "size": size, "push": 0.5, "breath": 0.3, "mouth": 0.9,
                "ring": 0.6, "repeats": 0, "chance": 0.8, "mood": 0.3, "tune": tune,
                "pace": pace, "close": 0.6,
            }),
        )
    };
    let near = gull(p, "Gull", 6.5, 0.0, 0.95);
    let far = gull(p, "Another", 7.2, -2.0, 0.55);
    grows(p, 0, &[&near, &far], 0.9, 8.0);
    let own = luck(p);
    p.wire(&own, &far, port::DETUNE, By::Add, 1.0);
    let quarrel = [
        (&near, port::MOOD, 0.55),
        (&far, port::MOOD, 0.6),
        (&near, port::RASP, 0.35),
        (&far, port::RASP, 0.35),
        (&near, port::PUSH, 0.2),
    ];
    mood(p, 1, 0.3, &quarrel);
    afar(
        p,
        2,
        &[(&near, 0.5, 0.37), (&far, 0.1, 0.24)],
        1_500.0,
        0.75,
    );
}
