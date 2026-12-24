//! What is struck, by what it is made of.

use serde_json::json;

use super::{luck, rounded, size, Maker};
use crate::patch::{bend, port, By, Patch};

pub const SOUNDS: &[Maker] = &[
    ("impact_wood", impact_wood),
    ("impact_metal", impact_metal),
    ("impact_stone", impact_stone),
    ("impact_ceramic", impact_ceramic),
    ("impact_plastic", impact_plastic),
    ("glass_break", glass_break),
    ("body_thud", body_thud),
];

fn impact_wood(p: &mut Patch) {
    p.level(0.73);
    let side = p.add(
        "modal",
        "Side of the crate",
        json!({
            "model": "Plate", "material": "Wood", "hardness": 0.4, "position": 0.35,
            "noise": 0.35, "variation": 0.8,
        }),
    );
    let board = p.add(
        "modal",
        "Board",
        json!({
            "model": "Bar", "material": "Wood", "hardness": 0.6, "position": 0.6,
            "noise": 0.2, "variation": 1, "detune_oct": 1, "detune_semi": 7,
        }),
    );
    let luck = luck(p);
    p.connect(
        (&luck, port::OUT2),
        (&side, port::DETUNE),
        By::Add,
        0.8,
        bend::NONE,
    );
    p.connect(
        (&luck, port::OUT2),
        (&board, port::DETUNE),
        By::Add,
        -1.6,
        bend::NONE,
    );
    size(p, 0, 14.0);
    p.out(&side, 0.56);
    p.out(&board, 0.22);
    // The air inside.
    let inside = p.add(
        "percussion",
        "Air inside",
        json!({
            "tone_type": "Wood", "tone_freq": 95, "tone_ratio": 1.7, "tone_mix": 0.3,
            "tone_decay": 0.16, "sweep": 3, "sweep_time": 0.03, "click": 0,
            "velocity": 1, "gain": 0,
        }),
    );
    p.turn(2, &inside, port::GAIN, By::Add, 0.45);
    p.turn_bent(0, &inside, port::M1, By::Add, 0.12, bend::INVERT);
    p.start(2, 0.4);
    p.out(&inside, 0.75);
    let splinters = p.add(
        "particles",
        "Splinters",
        json!({
            "mode": "Burst", "density": 110, "cluster": 0.6, "pitch": 1300, "spread": 2.6,
            "ring": 8, "tone": 0.5, "range": 0.8, "bounce": 0.35, "time": 0.7, "gain": 0,
        }),
    );
    p.turn(1, &splinters, port::GAIN, By::Add, 0.6);
    p.turn(1, &splinters, port::M1, By::Add, 0.12);
    p.turn_bent(0, &splinters, port::M2, By::Add, 0.1, bend::INVERT);
    p.out(&splinters, 0.75);
}

fn impact_metal(p: &mut Patch) {
    let plate = p.add(
        "modal",
        "Plate",
        json!({
            "model": "Plate", "material": "Metal", "hardness": 0.65, "position": 0.6,
            "decay": 0.1, "beat": 1.3, "brightness": 0.5, "noise": 0.3, "variation": 0.8,
        }),
    );
    let rim = p.add(
        "modal",
        "Rim",
        json!({
            "model": "Bar", "material": "Metal", "hardness": 0.8, "position": 0.4,
            "decay": 0.1, "beat": 2.1, "variation": 1, "detune_oct": 1, "detune_semi": 3,
        }),
    );
    let luck = luck(p);
    for (node, amount) in [(&plate, 0.3), (&rim, 0.7)] {
        p.connect(
            (&luck, port::OUT2),
            (node, port::DETUNE),
            By::Add,
            amount,
            bend::NONE,
        );
        p.turn_bent(1, node, port::M3, By::Add, 0.42, bend::INVERT);
    }
    p.start(1, 0.4);
    size(p, 0, 14.0);
    p.out(&plate, 0.56);
    p.out(&rim, 0.28);
    let rattle = p.add(
        "particles",
        "Rattle",
        json!({
            "mode": "Burst", "density": 40, "cluster": 0.2, "pitch": 2300, "spread": 1.5,
            "ring": 40, "tone": 1, "range": 0.6, "bounce": 0.75, "time": 0.9,
            "delay": 0.02, "gain": 0,
        }),
    );
    p.turn(2, &rattle, port::GAIN, By::Add, 0.45);
    p.out(&rattle, 0.93);
}

fn impact_stone(p: &mut Patch) {
    p.level(0.75);
    let stone = p.add(
        "modal",
        "Stone",
        json!({
            "model": "Plate", "material": "Stone", "hardness": 0.85, "position": 0.5,
            "decay": 0.5, "brightness": 0.55, "noise": 0.5, "variation": 1,
        }),
    );
    let other = p.add(
        "modal",
        "Other stone",
        json!({
            "model": "Bar", "material": "Stone", "hardness": 0.9, "position": 0.3,
            "decay": 0.45, "noise": 0.4, "variation": 1, "detune_semi": 9,
        }),
    );
    let luck = luck(p);
    p.connect(
        (&luck, port::OUT2),
        (&stone, port::DETUNE),
        By::Add,
        1.6,
        bend::NONE,
    );
    p.connect(
        (&luck, port::OUT2),
        (&other, port::DETUNE),
        By::Add,
        -2.2,
        bend::NONE,
    );
    size(p, 0, 12.0);
    rounded(p, &[(&stone, 0.75), (&other, 0.4)], 0.35, 1.15);
    // The weight behind it.
    let weight = p.add(
        "percussion",
        "Weight",
        json!({
            "tone_type": "Two modes", "tone_freq": 95, "tone_ratio": 1.8, "tone_mix": 0.3,
            "tone_decay": 0.07, "sweep": 12, "sweep_time": 0.01, "click": 0,
            "noise_level": 0.4, "noise_filter": "Low pass", "noise_color": 900,
            "noise_decay": 0.04, "gain": 0.08,
        }),
    );
    p.turn(0, &weight, port::GAIN, By::Add, 0.25);
    p.out(&weight, 0.88);
    let crumbs = p.add(
        "particles",
        "Crumbs",
        json!({
            "mode": "Burst", "density": 130, "cluster": 0.5, "pitch": 1900, "spread": 3,
            "ring": 4, "tone": 0.35, "range": 0.85, "bounce": 0.4, "time": 0.9,
            "gain": 0.04,
        }),
    );
    p.turn(1, &crumbs, port::GAIN, By::Add, 0.45);
    p.start(1, 0.3);
    p.turn(1, &crumbs, port::M1, By::Add, 0.12);
    p.turn_bent(0, &crumbs, port::M2, By::Add, 0.13, bend::INVERT);
    p.out(&crumbs, 0.88);
}

fn impact_ceramic(p: &mut Patch) {
    p.level(0.76);
    let pot = p.add(
        "modal",
        "Pot",
        json!({
            "model": "Bowl", "material": "Ceramic", "hardness": 0.8, "position": 0.5,
            "decay": 0.3, "beat": 2.5, "noise": 0.35, "variation": 0.8,
        }),
    );
    let luck = luck(p);
    p.connect(
        (&luck, port::OUT2),
        (&pot, port::DETUNE),
        By::Add,
        0.8,
        bend::NONE,
    );
    // A broken pot does not ring.
    p.turn_bent(1, &pot, port::M3, By::Add, 0.27, bend::INVERT);
    size(p, 0, 9.0);
    rounded(p, &[(&pot, 0.8)], 0.2, 0.9);
    let crack = p.add(
        "percussion",
        "Crack",
        json!({
            "tone_level": 0, "noise_level": 1, "noise_filter": "Band pass",
            "noise_color": 3200, "noise_res": 0.05, "noise_decay": 0.045, "click": 1,
            "click_color": 4000, "gain": 0,
        }),
    );
    p.turn(1, &crack, port::GAIN, By::Add, 0.3);
    p.out(&crack, 0.78);
    let shards = p.add(
        "particles",
        "Shards",
        json!({
            "mode": "Burst", "density": 75, "cluster": 0.4, "pitch": 2500, "spread": 2.4,
            "ring": 26, "tone": 0.95, "range": 0.8, "bounce": 0.55, "time": 0.9,
            "gain": 0,
        }),
    );
    p.turn(1, &shards, port::GAIN, By::Add, 0.45);
    p.turn_bent(0, &shards, port::M2, By::Add, 0.12, bend::INVERT);
    p.out(&shards, 0.78);
}

fn impact_plastic(p: &mut Patch) {
    p.level(0.94);
    let wall = p.add(
        "modal",
        "Wall",
        json!({
            "model": "Plate", "material": "Plastic", "hardness": 0.45, "position": 0.4,
            "decay": 1, "noise": 0.2, "variation": 0.8,
        }),
    );
    let luck = luck(p);
    p.connect(
        (&luck, port::OUT2),
        (&wall, port::DETUNE),
        By::Add,
        1.0,
        bend::NONE,
    );
    size(p, 0, 14.0);
    let inside = p.add(
        "modal",
        "Air inside",
        json!({
            "model": "Wood block", "material": "Plastic", "hardness": 0.35, "decay": 1.2,
            "noise": 0, "variation": 0.5, "detune_semi": 5, "gain": 0,
        }),
    );
    p.turn(1, &inside, port::GAIN, By::Add, 0.6);
    p.start(1, 0.5);
    rounded(p, &[(&wall, 0.8), (&inside, 1.0)], 0.35, 1.35);
    let rattle = p.add(
        "particles",
        "Rattle",
        json!({
            "mode": "Burst", "density": 40, "cluster": 0.3, "pitch": 1900, "spread": 1.4,
            "ring": 6, "tone": 0.7, "range": 0.7, "bounce": 0.65, "time": 0.4,
            "delay": 0.02, "gain": 0,
        }),
    );
    p.turn(2, &rattle, port::GAIN, By::Add, 0.5);
    p.out(&rattle, 1.0);
}

fn glass_break(p: &mut Patch) {
    p.level(0.9);
    let pane = p.add(
        "modal",
        "Pane",
        json!({
            "model": "Plate", "material": "Glass", "hardness": 0.9, "position": 0.3,
            "decay": 0.25, "stretch": 0.2, "noise": 0.6, "variation": 1,
        }),
    );
    let crack = p.add(
        "percussion",
        "Crack",
        json!({
            "tone_level": 0, "noise_level": 1, "noise_filter": "High pass",
            "noise_color": 2200, "noise_decay": 0.05, "click": 1, "click_color": 6000,
        }),
    );
    let shards = p.add(
        "particles",
        "Shards",
        json!({
            "mode": "Burst", "density": 110, "cluster": 0.4, "pitch": 4300, "spread": 2.4,
            "ring": 60, "tone": 1, "range": 0.8, "bounce": 0.45, "time": 0.8, "gain": 0.1,
        }),
    );
    let tinkle = p.add(
        "particles",
        "On the floor",
        json!({
            "mode": "Burst", "density": 28, "cluster": 0.5, "pitch": 5600, "spread": 2,
            "ring": 90, "tone": 1, "range": 0.85, "bounce": 0.7, "delay": 0.3,
            "build": 0.6, "time": 1.6, "gain": 0.05,
        }),
    );
    let luck = luck(p);
    p.connect(
        (&luck, port::OUT2),
        (&pane, port::DETUNE),
        By::Add,
        2.0,
        bend::NONE,
    );
    size(p, 0, 9.0);
    for node in [&shards, &tinkle] {
        p.turn(1, node, port::GAIN, By::Add, 0.55);
        p.turn(1, node, port::M1, By::Add, 0.08);
        p.turn_bent(0, node, port::M2, By::Add, 0.09, bend::INVERT);
    }
    p.start(1, 0.6);
    p.out(&pane, 0.54);
    p.out(&crack, 0.41);
    p.out(&shards, 0.81);
    p.out(&tinkle, 0.72);
}

fn body_thud(p: &mut Patch) {
    p.level(0.9);
    // A shoulder and then the rest of it.
    let body = p.add(
        "percussion",
        "Body",
        json!({
            "tone_type": "Skin", "tone_freq": 66, "tone_mix": 0.25, "tone_decay": 0.11,
            "sweep": 10, "sweep_time": 0.02, "click": 0, "noise_level": 0.55,
            "noise_filter": "Low pass", "noise_color": 420, "noise_decay": 0.07,
            "strikes": 2, "strike_gap": 95, "strike_swell": -0.45, "attack": 0.004,
            "vel_tone": 0.7, "variation": 0.35,
        }),
    );
    p.turn_bent(0, &body, port::M1, By::Add, 0.09, bend::INVERT);
    p.turn_bent(0, &body, port::M2, By::Add, 0.1, bend::INVERT);
    p.start(0, 0.5);
    p.out(&body, 0.72);
    let cloth = p.add(
        "particles",
        "Cloth",
        json!({
            "mode": "Burst", "density": 900, "cluster": 0.5, "pitch": 750, "spread": 2.5,
            "ring": 2.5, "tone": 0, "range": 0.4, "wash": 0.5, "build": 0.5,
            "time": 0.28, "gain": 0.12,
        }),
    );
    p.out(&cloth, 0.9);
    let mail = p.add(
        "particles",
        "Armour",
        json!({
            "mode": "Burst", "density": 90, "cluster": 0.5, "pitch": 3000, "spread": 2,
            "ring": 38, "tone": 0.95, "range": 0.8, "bounce": 0.5, "time": 0.45,
            "gain": 0,
        }),
    );
    p.turn(1, &mail, port::GAIN, By::Add, 0.5);
    p.out(&mail, 0.9);
}
