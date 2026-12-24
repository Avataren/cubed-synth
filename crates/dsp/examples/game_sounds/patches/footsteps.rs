//! One note is one step: the heel, and the ball of the foot a tenth of a second
//! after it.

use serde_json::{json, Value};

use super::{luck, rounded, softer, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("footstep_gravel", gravel),
    ("footstep_wood", wood),
    ("footstep_stone", stone),
    ("footstep_snow", snow),
    ("footstep_water", water),
];

/// The weight of the body coming down, on macro 0: louder and lower with more.
fn weight(p: &mut Patch, settings: Value) -> Node {
    let foot = p.add(
        "percussion",
        "Weight",
        json!({
            "tone_type": "Skin", "tone_mix": 0.2, "sweep": 6, "sweep_time": 0.012,
            "click": 0, "strikes": 2, "strike_gap": 105, "strike_swell": -0.35,
            "variation": 0.4, "vel_tone": 0.6, "gain": 0.12,
        }),
    );
    p.set(&foot, settings);
    p.turn(0, &foot, port::GAIN, By::Add, 0.27);
    p.turn_bent(0, &foot, port::M1, By::Add, 0.06, bend::INVERT);
    p.start(0, 0.5);
    p.out(&foot, 1.0);
    foot
}

/// What gives way under the heel, and then under the ball of the foot: grains.
fn ground(p: &mut Patch, settings: Value, (heel, ball): (Value, Value)) -> [Node; 2] {
    [("Heel", heel), ("Ball", ball)].map(|(name, part)| {
        let grains = p.add("particles", name, json!({"mode": "Burst"}));
        p.set(&grains, settings.clone());
        p.set(&grains, part);
        p.out(&grains, 1.0);
        grains
    })
}

fn gravel(p: &mut Patch) {
    p.level(0.79);
    weight(
        p,
        json!({
            "tone_freq": 85, "tone_decay": 0.04, "noise_level": 0.6,
            "noise_filter": "Low pass", "noise_color": 500, "noise_decay": 0.03,
            "gain": 0.06,
        }),
    );
    let stones = ground(
        p,
        json!({
            "cluster": 0.6, "pitch": 2100, "spread": 3, "ring": 4, "tone": 0.3,
            "range": 0.85, "bounce": 0.2, "wash": 0.08,
        }),
        (
            json!({"density": 420, "build": 0.3, "time": 0.16, "gain": 0.8}),
            json!({"density": 520, "build": 0.8, "time": 0.26, "delay": 0.1, "gain": 0.7}),
        ),
    );
    let luck = luck(p);
    for stones in &stones {
        p.turn_bent(0, stones, port::M2, By::Add, 0.07, bend::INVERT);
        softer(p, stones, port::M2, -0.07);
        p.connect(
            (&luck, port::OUT2),
            (stones, port::M2),
            By::Add,
            0.025,
            bend::NONE,
        );
    }
    // Dragged, the foot takes more of it along.
    p.turn(1, &stones[1], port::GAIN, By::Add, 0.35);
    p.turn(1, &stones[1], port::M1, By::Add, 0.1);
}

fn wood(p: &mut Patch) {
    p.level(0.77);
    let foot = weight(
        p,
        json!({
            "tone_type": "Wood", "tone_freq": 105, "tone_ratio": 2.1, "tone_decay": 0.09,
            "tone_mix": 0.4, "click": 0.35, "click_color": 1500, "noise_level": 0.35,
            "noise_filter": "Band pass", "noise_color": 900, "noise_decay": 0.02,
            "gain": 0.3,
        }),
    );
    // The boards between the joists.
    let boards = p.add(
        "modal",
        "Boards",
        json!({
            "model": "Plate", "material": "Wood", "strike": 0, "decay": 0.9,
            "brightness": 0.45, "variation": 0.8, "input": 0.6, "gain": 0.15,
        }),
    );
    p.wire(&foot, &boards, port::IN, By::Add, 1.0);
    p.turn(1, &boards, port::GAIN, By::Add, 0.7);
    p.start(1, 0.4);
    let luck = luck(p);
    p.connect(
        (&luck, port::OUT2),
        (&boards, port::DETUNE),
        By::Add,
        1.2,
        bend::NONE,
    );
    p.out(&boards, 1.6);
}

fn stone(p: &mut Patch) {
    p.level(0.93);
    weight(
        p,
        json!({
            "tone_type": "Two modes", "tone_ratio": 2.3, "tone_freq": 130,
            "tone_decay": 0.03, "noise_level": 0.5, "noise_filter": "Low pass",
            "noise_color": 700, "noise_decay": 0.02, "gain": 0.12,
        }),
    );
    // Leather on stone.
    let heel = p.add(
        "percussion",
        "Heel",
        json!({
            "tone_type": "Two modes", "tone_level": 0.5, "tone_freq": 1450,
            "tone_ratio": 1.83, "tone_mix": 0.6, "tone_decay": 0.025, "sweep": 0,
            "noise_level": 0.6, "noise_filter": "Band pass", "noise_color": 2600,
            "noise_decay": 0.03, "click": 0.4, "click_color": 3200, "strikes": 2,
            "strike_gap": 105, "strike_swell": -0.4, "variation": 0.8, "vel_tone": 0.6,
            "gain": 0.2,
        }),
    );
    p.turn(1, &heel, port::GAIN, By::Add, 0.25);
    p.turn(1, &heel, port::M2, By::Add, 0.06);
    p.start(1, 0.5);
    let luck = luck(p);
    p.connect(
        (&luck, port::OUT2),
        (&heel, port::M1),
        By::Add,
        0.035,
        bend::NONE,
    );
    p.connect(
        (&luck, port::OUT2),
        (&heel, port::M2),
        By::Add,
        0.03,
        bend::NONE,
    );
    rounded(p, &[(&heel, 1.0)], 0.4, 0.85);
    // Crushed as the sole rolls on, not by the blow itself.
    let grit = p.add(
        "particles",
        "Grit",
        json!({
            "mode": "Burst", "density": 260, "cluster": 0.7, "pitch": 4200, "spread": 2.2,
            "ring": 1.5, "tone": 0.1, "range": 0.6, "build": 0.6, "time": 0.22, "delay": 0.006,
            "gain": 0.8,
        }),
    );
    p.out(&grit, 0.9);
    let film = p.add(
        "particles",
        "Water",
        json!({
            "mode": "Burst", "density": 170, "cluster": 0.5, "pitch": 2900, "spread": 2.6,
            "ring": 7, "tone": 0.6, "glide": 0.7, "range": 0.8, "wash": 0.5,
            "build": 0.25, "time": 0.32, "gain": 0,
        }),
    );
    p.turn(2, &film, port::GAIN, By::Add, 0.33);
    p.out(&film, 0.9);
    p.add(
        "space",
        "",
        json!({"style": "Chamber", "decay": 0.8, "mix": 0.08}),
    );
}

fn snow(p: &mut Patch) {
    weight(
        p,
        json!({
            "tone_freq": 80, "tone_decay": 0.05, "tone_level": 0.7, "noise_level": 0.5,
            "noise_filter": "Low pass", "noise_color": 380, "noise_decay": 0.06,
            "attack": 0.006, "gain": 0.06,
        }),
    );
    // Bonds between flakes that break by the thousand, and grate when it is cold.
    let crust = ground(
        p,
        json!({
            "cluster": 0.75, "pitch": 1500, "spread": 2.6, "ring": 1.4, "tone": 0,
            "range": 0.55, "wash": 0.35,
        }),
        (
            json!({"density": 900, "build": 0.7, "time": 0.24, "gain": 0.85}),
            json!({"density": 1400, "build": 1, "time": 0.34, "delay": 0.12, "gain": 0.85}),
        ),
    );
    let luck = luck(p);
    for crust in &crust {
        p.connect(
            (&luck, port::OUT2),
            (crust, port::M2),
            By::Add,
            0.025,
            bend::NONE,
        );
        p.turn_bent(0, crust, port::M2, By::Add, 0.05, bend::INVERT);
        softer(p, crust, port::M2, -0.1);
        p.turn(1, crust, port::M2, By::Add, 0.15);
        p.turn(1, crust, port::M4, By::Add, 0.6);
        p.turn(1, crust, port::M3, By::Add, 0.12);
    }
}

fn water(p: &mut Patch) {
    p.level(0.95);
    // The foot pushes a hollow into the water, which closes: a bubble.
    let plunge = p.add(
        "percussion",
        "Plunge",
        json!({
            "tone_type": "Two modes", "tone_freq": 260, "tone_ratio": 1.45,
            "tone_mix": 0.35, "tone_decay": 0.07, "sweep": -9, "sweep_time": 0.05,
            "click": 0, "noise_level": 0.9, "noise_filter": "Low pass",
            "noise_color": 700, "noise_sweep": 10, "noise_decay": 0.08, "attack": 0.008,
            "variation": 0.9, "vel_tone": 0.6, "gain": 0.35,
        }),
    );
    p.turn_bent(0, &plunge, port::M1, By::Add, 0.13, bend::INVERT);
    p.turn(0, &plunge, port::M3, By::Add, 0.08);
    p.turn(0, &plunge, port::GAIN, By::Add, 0.15);
    p.start(0, 0.4);
    p.out(&plunge, 0.77);
    let sheet = p.add(
        "percussion",
        "Sheet",
        json!({
            "tone_level": 0, "click": 0, "noise_level": 1, "noise_filter": "Band pass",
            "noise_color": 2300, "noise_res": 0, "noise_sweep": -14, "noise_decay": 0.11,
            "noise_tail": 0.4, "attack": 0.015, "vel_tone": 0.7, "variation": 0.8,
            "gain": 0.12,
        }),
    );
    p.turn(1, &sheet, port::GAIN, By::Add, 0.22);
    p.out(&sheet, 0.77);
    let drops = p.add(
        "particles",
        "Drops",
        json!({
            "mode": "Burst", "density": 70, "cluster": 0.4, "pitch": 1500, "spread": 2.6,
            "ring": 13, "tone": 0.9, "glide": 0.7, "range": 0.8, "delay": 0.03,
            "build": 0.6, "time": 0.6, "gain": 0.15,
        }),
    );
    p.turn(1, &drops, port::GAIN, By::Add, 0.35);
    p.turn(1, &drops, port::M1, By::Add, 0.1);
    p.turn_bent(0, &drops, port::M2, By::Add, 0.09, bend::INVERT);
    p.start(1, 0.5);
    p.out(&drops, 0.77);
}
