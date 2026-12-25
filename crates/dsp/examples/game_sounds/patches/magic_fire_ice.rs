//! Fire and ice.

use serde_json::{json, Value};

use super::{luck, rounded, softer, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("fireball", fireball),
    ("fire_burst", fire_burst),
    ("fire_breath", fire_breath),
    ("ice_spear", ice_spear),
    ("frost_nova", frost_nova),
    ("ice_shatter", ice_shatter),
];

/// Pink: a flame is darker than a hiss.
fn gas(p: &mut Patch) -> Node {
    p.add(
        "noise",
        "Gas",
        json!({"noiseType": "Pink", "is_enabled": true, "gain": 1, "quality": "Clean"}),
    )
}

/// Noise has no end of its own: the voice's, `seconds` after the note's. The bands'
/// envelopes have closed by then.
fn lasts(p: &mut Patch, seconds: f64) {
    p.amp(json!({
        "attack": 0, "decay": 0, "sustain": 1, "release": seconds, "shape": "Exponential",
        "releaseCurve": 9,
    }));
}

/// What flaps by chance, half as often as `hz` on the whole, from `wait` seconds on.
fn flap(p: &mut Patch, hz: f64, wait: f64) -> Node {
    p.add(
        "performance",
        "Flap",
        json!({
            "shape": "Random curve", "rate": hz, "delay": wait, "fade": 0.15, "human": 1,
            "depth": 1, "drift_rate": 3.5,
        }),
    )
}

/// A band of burning gas under an envelope that opens it by so many `octaves`. It
/// flaps in its level and its colour, each band by itself: together they would be one
/// hiss that goes up and down. What is low is the same at both sides.
fn flame(
    p: &mut Patch,
    (gas, env, flap): (&Node, &Node, &Node),
    name: &str,
    tone: Value,
    (octaves, deep): (f32, f32),
) -> Node {
    let low = tone["cutoff"].as_f64().is_some_and(|hz| hz < 150.0);
    let band = p.add("zdf_filter", name, tone);
    p.wire(gas, &band, port::IN, By::Add, 1.0);
    let right = (gas, if low { port::OUT } else { port::OUT2 });
    p.connect(right, (&band, port::IN2), By::Add, 1.0, bend::NONE);
    p.wire(env, &band, port::GAIN, By::Times, 1.0);
    p.wire(env, &band, port::CUTOFF, By::Add, 0.1 * octaves);
    p.wire(flap, &band, port::GAIN, By::Swing, deep);
    p.wire(flap, &band, port::CUTOFF, By::Add, 0.09 * deep);
    let slow = (flap, port::OUT4);
    p.connect(slow, (&band, port::GAIN), By::Swing, 0.25, bend::NONE);
    band
}

/// All of a fire at once: what is loud presses on the rest, as heat does, and nothing
/// gets past full scale.
fn heat(p: &mut Patch, from: &[(&Node, f32)], amount: f32) {
    let hot = p.add("shaper", "Heat", json!({"drive": 0.3, "bias": 0.1}));
    for (node, level) in from {
        p.pair(node, &hot, *level);
    }
    p.out(&hot, amount);
}

fn fireball(p: &mut Patch) {
    p.level(0.71);
    lasts(p, 3.0);
    // It draws breath for half a second, holds it for a moment, is thrown and flies.
    let gather = p.add(
        "stages",
        "Gather",
        json!({
            "count": 3, "sustain": 0, "level1": 0.25, "time1": 0.2, "curve1": -1,
            "level2": 1, "time2": 0.22, "curve2": -2.5, "level3": 0, "time3": 0.06,
            "curve3": 2, "velocity": 0.6,
        }),
    );
    let fly = p.add(
        "stages",
        "Fly",
        json!({
            "count": 5, "sustain": 0, "level1": 0, "time1": 0.46, "level2": 1, "time2": 0.03,
            "curve2": -1, "level3": 0.62, "time3": 0.2, "curve3": 2, "level4": 0.4,
            "time4": 0.45, "curve4": 0, "level5": 0, "time5": 1, "curve5": 2.5,
            "velocity": 0.6,
        }),
    );
    let away = p.add(
        "stages",
        "Away",
        json!({
            "count": 2, "sustain": 0, "level1": 0, "time1": 0.6, "level2": 1, "time2": 1.4,
            "curve2": 0,
        }),
    );
    let gas = gas(p);
    let (quick, slow) = (flap(p, 10.0, 0.0), flap(p, 18.0, 0.55));
    // Faster and faster.
    p.wire(&gather, &quick, port::M2, By::Add, 0.13);
    p.wire(&fly, &quick, port::M2, By::Add, 0.1);
    let breath = flame(
        p,
        (&gas, &gather, &quick),
        "Breath in",
        json!({
            "model": "Clean 24 dB", "mode": "Band", "cutoff": 260, "resonance": 0.3,
            "gain": 2,
        }),
        (3.0, 0.5),
    );
    p.out(&breath, 1.0);
    let roar = flame(
        p,
        (&gas, &fly, &slow),
        "Roar",
        json!({
            "model": "Ladder 24 dB", "cutoff": 110, "resonance": 0.25, "drive": 0.35,
            "gain": 2,
        }),
        (3.3, 0.6),
    );
    let rush = flame(
        p,
        (&gas, &fly, &quick),
        "Rush",
        json!({
            "model": "Clean 24 dB", "mode": "Band", "cutoff": 260, "resonance": 0.1,
            "gain": 2,
        }),
        (2.9, 0.8),
    );
    let push = flame(
        p,
        (&gas, &fly, &slow),
        "Push",
        json!({"model": "Clean 24 dB", "cutoff": 45, "resonance": 0.3, "gain": 2}),
        (1.4, 0.35),
    );
    let fire = p.add(
        "nature",
        "Fire",
        json!({"model": "Fire", "amount": 1, "detail": 0.3, "character": 0.35, "gain": 2}),
    );
    let burn = p.add("combine", "Burn", json!({"op": "Add"}));
    p.wire(&gather, &burn, port::IN, By::Add, 0.5);
    p.wire(&fly, &burn, port::IN2, By::Add, 1.0);
    p.wire(&burn, &fire, port::GAIN, By::Times, 1.0);
    p.wire(&away, &fire, port::M4, By::Add, 0.6);
    let all = [(&roar, 0.75), (&push, 0.75), (&rush, 0.95), (&fire, 0.8)];
    heat(p, &all, 1.2);
    // A big one is slower and lower.
    for band in [&roar, &rush, &breath] {
        p.turn_bent(0, band, port::CUTOFF, By::Add, 0.13, bend::INVERT);
    }
    p.turn(0, &push, port::GAIN, By::Add, 0.4);
    p.set(&push, json!({"gain": 1.0}));
    for env in [&gather, &fly, &away] {
        p.turn(0, env, port::M1, By::Add, 0.05);
    }
    p.start(0, 0.5);
    p.turn(1, &fire, port::M2, By::Add, 0.7);
    p.start(1, 0.5);
}

fn fire_burst(p: &mut Patch) {
    p.level(0.81);
    lasts(p, 4.0);
    let boom = p.add(
        "stages",
        "Boom",
        json!({
            "count": 4, "sustain": 0, "level1": 1, "time1": 0.04, "curve1": -1,
            "level2": 0.4, "time2": 0.24, "curve2": 0.5, "level3": 0.1, "time3": 0.4,
            "level4": 0, "time4": 1.2, "curve4": 3, "velocity": 0.6,
        }),
    );
    // The front rolls out over the ground after it.
    let roll = p.add(
        "stages",
        "Roll",
        json!({
            "count": 5, "sustain": 0, "level1": 0.1, "time1": 0.1, "level2": 0.8,
            "time2": 0.17, "curve2": -1, "level3": 0.4, "time3": 0.35, "level4": 0.2,
            "time4": 0.5, "level5": 0, "time5": 1.2, "curve5": 2.5, "velocity": 0.7,
        }),
    );
    let gas = gas(p);
    let quick = flap(p, 16.0, 0.1);
    let blast = p.add(
        "blast",
        "Whoomp",
        json!({
            "size": 0.45, "blast": 0, "body": 1, "bright": 600, "fall": 0.3,
            "decay": 1.2, "boil": 0.8, "rumble": 1, "rumble_hz": 60,
            "roll": 0.2, "echoes": 0.15, "drive": 0.4, "variation": 0.3, "width": 0.6,
        }),
    );
    // Gas that catches, not dynamite: it has no edge.
    p.wire(&boom, &blast, port::GAIN, By::Times, 1.0);
    let ball = flame(
        p,
        (&gas, &boom, &quick),
        "Fireball",
        json!({"model": "Clean 24 dB", "cutoff": 80, "resonance": 0.3, "gain": 2}),
        (3.9, 0.45),
    );
    let front = flame(
        p,
        (&gas, &roll, &quick),
        "Front",
        json!({
            "model": "Clean 24 dB", "mode": "Band", "cutoff": 210, "resonance": 0.1,
            "gain": 2,
        }),
        (2.8, 0.85),
    );
    let fire = p.add(
        "nature",
        "Flames",
        json!({"model": "Fire", "amount": 1, "detail": 0.1, "character": 0.35, "gain": 2}),
    );
    p.wire(&roll, &fire, port::GAIN, By::Times, 1.0);
    let embers = p.add(
        "particles",
        "Embers",
        json!({
            "mode": "Burst", "density": 80, "cluster": 0.6, "pitch": 3600, "spread": 2.8,
            "ring": 1, "tone": 0.15, "range": 0.55, "bounce": 0.2, "delay": 0.35,
            "build": 0.8, "time": 2.4, "width": 1, "gain": 0.1,
        }),
    );
    // They go out with the fire: one that clicks alone after it is a stray tick.
    p.wire(&roll, &embers, port::GAIN, By::Times, 1.0);
    p.turn(1, &embers, port::GAIN, By::Add, 0.55);
    p.turn(1, &embers, port::M1, By::Add, 0.14);
    p.turn(1, &fire, port::M2, By::Add, 0.7);
    p.start(1, 0.5);
    let all = [
        (&blast, 1.0),
        (&ball, 1.2),
        (&front, 0.7),
        (&fire, 0.5),
        (&embers, 2.4),
    ];
    heat(p, &all, 1.1);
    p.turn(0, &blast, port::M1, By::Add, 0.22);
    for env in [&boom, &roll] {
        p.turn(0, env, port::M1, By::Add, 0.08);
    }
    for band in [&ball, &front] {
        p.turn_bent(0, band, port::CUTOFF, By::Add, 0.12, bend::INVERT);
    }
    p.start(0, 0.5);
}

fn fire_breath(p: &mut Patch) {
    p.level(0.71);
    p.voices(1);
    lasts(p, 0.8);
    // Let go, it coughs once more and is out.
    let blow = p.add(
        "stages",
        "Blow",
        json!({
            "count": 4, "sustain": 2, "level1": 1, "time1": 0.09, "curve1": -1,
            "level2": 0.6, "time2": 0.45, "level3": 1, "time3": 0.07, "curve3": -1,
            "level4": 0, "time4": 0.6, "curve4": 3, "velocity": 0.6, "gain": 0.6,
        }),
    );
    let gas = gas(p);
    let (quick, slow) = (flap(p, 20.0, 0.1), flap(p, 13.0, 0.1));
    let roar = flame(
        p,
        (&gas, &blow, &quick),
        "Roar",
        json!({"model": "Clean 24 dB", "cutoff": 140, "resonance": 0.25, "gain": 2}),
        (3.2, 0.7),
    );
    let low = flame(
        p,
        (&gas, &blow, &slow),
        "Flap",
        json!({"model": "Clean 24 dB", "cutoff": 55, "resonance": 0.4, "gain": 2}),
        (1.4, 0.9),
    );
    let third = flap(p, 17.0, 0.05);
    let rush = flame(
        p,
        (&gas, &blow, &third),
        "Rush",
        json!({
            "model": "Clean 24 dB", "mode": "Band", "cutoff": 320, "resonance": 0.05,
            "gain": 2,
        }),
        (2.4, 1.0),
    );
    let fire = p.add(
        "nature",
        "Fire",
        json!({"model": "Fire", "amount": 1, "detail": 0.1, "character": 0.4, "gain": 2}),
    );
    p.wire(&blow, &fire, port::GAIN, By::Times, 1.0);
    // A dragon's throat, and what rattles in it.
    let growl = p.add(
        "va_oscillator",
        "Growl",
        json!({
            "saw": 1, "pulse": 0.4, "detune_oct": -2, "detune_semi": -5, "drift": 1,
            "velocity": 0.3, "gain": 0,
        }),
    );
    p.wire(&third, &growl, port::DETUNE, By::Add, 6.0);
    p.turn(1, &growl, port::GAIN, By::Add, 1.0);
    p.wire(&blow, &growl, port::GAIN, By::Times, 1.0);
    let throat = p.add(
        "formant",
        "Throat",
        json!({
            "model": "Vowel", "vowel": 2.4, "voice": 0, "shift": -6, "resonance": 0.5,
            "breath": 0.2, "mix": 0.1,
        }),
    );
    p.wire(&slow, &throat, port::M1, By::Add, 0.2);
    p.pair(&roar, &throat, 0.9);
    p.pair(&growl, &throat, 2.8);
    p.turn(1, &throat, port::M4, By::Add, 0.85);
    p.start(1, 0.3);
    let all = [(&throat, 0.8), (&low, 0.4), (&fire, 0.6), (&rush, 1.4)];
    heat(p, &all, 1.05);
    p.turn(0, &roar, port::CUTOFF, By::Add, 0.1);
    p.turn(0, &rush, port::CUTOFF, By::Add, 0.1);
    p.turn(0, &blow, port::GAIN, By::Add, 0.4);
    p.start(0, 0.6);
    p.turn(2, &fire, port::M2, By::Add, 0.85);
    p.start(2, 0.4);
}

fn ice_spear(p: &mut Patch) {
    p.level(0.71);
    lasts(p, 2.2);
    // Freezes for half a second, then flies.
    let freeze = p.add(
        "stages",
        "Freeze",
        json!({
            "count": 3, "sustain": 0, "level1": 0.4, "time1": 0.12, "level2": 1,
            "time2": 0.4, "curve2": -1.5, "level3": 0, "time3": 0.03, "curve3": 1,
            "velocity": 0.8,
        }),
    );
    let fly = p.add(
        "stages",
        "Fly",
        json!({
            "count": 4, "sustain": 0, "level1": 0, "time1": 0.53, "level2": 1,
            "time2": 0.03, "curve2": -1, "level3": 0.4, "time3": 0.16, "curve3": 1,
            "level4": 0, "time4": 0.75, "curve4": 1.5, "velocity": 0.8,
        }),
    );
    // Its pitch falls as it goes.
    let away = p.add(
        "stages",
        "Away",
        json!({
            "count": 3, "sustain": 0, "level1": 0, "time1": 0.5, "level2": 1, "time2": 0.05,
            "level3": -1, "time3": 1.1, "curve3": 1, "velocity": 0.4,
        }),
    );
    // Stress that sticks and slips, in a lump of ice.
    let stress = p.add(
        "va_oscillator",
        "Stress",
        json!({"saw": 1, "drift": 1, "velocity": 0.5, "detune_oct": -4, "gain": 0.8}),
    );
    let uneven = p.add(
        "performance",
        "Uneven",
        json!({"shape": "Random curve", "rate": 18, "delay": 0, "fade": 0, "human": 1}),
    );
    p.wire(&uneven, &stress, port::DETUNE, By::Add, 11.0);
    p.wire(&freeze, &stress, port::DETUNE, By::Add, 20.0);
    p.wire(&freeze, &stress, port::GAIN, By::Times, 1.0);
    let lump = p.add(
        "modal",
        "Lump",
        json!({
            "model": "Plate", "material": "Glass", "strike": 0, "input": 1.5, "decay": 0.05,
            "detune_semi": 7, "brightness": 0.7, "width": 0.5,
        }),
    );
    p.wire(&stress, &lump, port::IN, By::Add, 1.0);
    p.wire(&freeze, &lump, port::DETUNE, By::Add, 9.0);
    // Each slip rings elsewhere: at one pitch they would be a buzz.
    p.wire(&uneven, &lump, port::DETUNE, By::Add, 6.0);
    // It cracks once as it starts, and hard as it breaks loose.
    let loose = p.add("combine", "Loose", json!({}));
    let begins = (&freeze, port::OUT2);
    p.connect(begins, (&loose, port::IN), By::Add, 1.0, bend::NONE);
    p.wire(&freeze, &loose, port::IN2, By::Add, 1.0);
    p.wire(&loose, &lump, port::IN, By::Add, 5.0);
    let crackle = p.add(
        "particles",
        "Crackle",
        json!({
            "mode": "Burst", "density": 90, "cluster": 0.6, "pitch": 2600, "spread": 2.6,
            "ring": 4, "tone": 0.6, "range": 0.8, "build": 0.2, "time": 4, "width": 0.8,
            "gain": 1.4,
        }),
    );
    p.wire(&freeze, &crackle, port::M1, By::Add, 0.2);
    p.wire(&freeze, &crackle, port::M2, By::Add, 0.12);
    p.wire(&freeze, &crackle, port::GAIN, By::Times, 1.0);
    p.turn(1, &crackle, port::M1, By::Add, 0.2);
    p.start(1, 0.4);
    // Air over a glassy edge that wavers as it flies: by chance, for a steady beat
    // would be a motor.
    let air = gas(p);
    let edge = p.add(
        "zdf_filter",
        "Edge",
        json!({
            "model": "Clean 24 dB", "mode": "Band", "cutoff": 900, "resonance": 0.3,
            "gain": 2,
        }),
    );
    p.wire(&air, &edge, port::IN, By::Add, 1.0);
    let right = (&air, port::OUT2);
    p.connect(right, (&edge, port::IN2), By::Add, 1.0, bend::NONE);
    p.wire(&fly, &edge, port::GAIN, By::Times, 1.0);
    p.wire(&fly, &edge, port::CUTOFF, By::Add, 0.18);
    p.wire(&uneven, &edge, port::CUTOFF, By::Add, 0.036);
    // The push behind it.
    let push = p.add(
        "zdf_filter",
        "Push",
        json!({"model": "Clean 12 dB", "cutoff": 55, "resonance": 0.2, "gain": 2}),
    );
    for side in [port::IN, port::IN2] {
        p.wire(&air, &push, side, By::Add, 1.0);
    }
    p.wire(&away, &push, port::GAIN, By::Times, 1.0);
    p.wire(&away, &push, port::CUTOFF, By::Add, 0.25);
    let whistle = p.add(
        "modal",
        "Whistle",
        json!({
            "model": "Bowl", "material": "Glass", "strike": 0, "input": 1, "decay": 0.1,
            "detune_oct": 1, "detune_semi": 6, "brightness": 0.8, "width": 0.7,
        }),
    );
    p.wire(&edge, &whistle, port::IN, By::Add, 1.0);
    p.wire(&away, &whistle, port::DETUNE, By::Add, 9.0);
    p.wire(&uneven, &whistle, port::DETUNE, By::Add, 2.2);
    p.wire(&fly, &whistle, port::GAIN, By::Times, 1.0);
    p.set(&whistle, json!({"gain": 1}));
    let all = [
        (&lump, 0.8),
        (&crackle, 0.9),
        (&edge, 0.9),
        (&push, 0.6),
        (&whistle, 1.2),
    ];
    rounded(p, &all, 0.3, 1.15);
    super::size(p, 0, 9.0);
    p.turn_bent(0, &edge, port::CUTOFF, By::Add, 0.08, bend::INVERT);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 1.8, "high_decay": 0.6, "low_cut": 250, "mod_depth": 0,
            "mix": 0.13,
        }),
    );
}

fn frost_nova(p: &mut Patch) {
    p.level(0.89);
    let thump = p.add(
        "percussion",
        "Thump",
        json!({
            "tone_type": "Skin", "tone_freq": 48, "tone_mix": 0.25, "tone_decay": 0.45,
            "sweep": 18, "sweep_time": 0.035, "click": 0.1, "attack": 0.003,
            "noise_level": 0.7, "noise_filter": "Low pass", "noise_color": 420,
            "noise_decay": 0.16, "variation": 0.15, "drive": 0.35, "gain": 0.7,
        }),
    );
    // The ground cracks, and frost runs over it: near, further, far out. Many grains
    // of much the same size, so that one hit is as loud as the next.
    let rings = [
        ("Ground", 0.0, 200.0, 620.0, 7.0, 0.55, 0.3, 0.5, 0.0, 1.0),
        ("Near", 0.03, 650.0, 1700.0, 2.5, 0.4, 0.3, 0.45, 0.4, 0.8),
        (
            "Further", 0.14, 750.0, 3000.0, 3.0, 0.5, 0.7, 0.8, 0.35, 0.7,
        ),
        (
            "Far out", 0.38, 450.0, 4800.0, 4.0, 0.7, 1.0, 1.7, 0.45, 0.6,
        ),
    ];
    // How much they swell by chance, how far apart small and large are, how loud.
    let ways = [
        (0.2, 0.45, 0.8),
        (0.25, 0.45, 1.05),
        (0.25, 0.5, 0.65),
        (0.2, 0.5, 0.75),
    ];
    let mut all = vec![(thump.clone(), 1.1)];
    let run = p.add(
        "stages",
        "Run out",
        json!({
            "count": 3, "sustain": 0, "level1": 1, "time1": 0.01, "level2": 0.8,
            "time2": 0.6, "level3": 0, "time3": 1.5, "curve3": 1.5,
        }),
    );
    for (ring, (cluster, range, level)) in rings.into_iter().zip(ways) {
        let (name, delay, density, pitch, ring, tone, width, time, wash, gain) = ring;
        let ice = p.add(
            "particles",
            name,
            json!({
                "mode": "Burst", "density": density, "cluster": cluster, "pitch": pitch,
                "spread": 2, "ring": ring, "tone": tone, "range": range, "delay": delay,
                "build": 0.5, "time": time, "width": width, "wash": wash, "gain": gain,
            }),
        );
        if name != "Ground" {
            p.turn(1, &ice, port::GAIN, By::Add, 0.22);
            p.turn(1, &ice, port::M1, By::Add, 0.1);
        }
        p.turn_bent(0, &ice, port::M2, By::Add, 0.1, bend::INVERT);
        p.wire(&run, &ice, port::GAIN, By::Times, 1.0);
        all.push((ice, level));
    }
    p.start(1, 0.5);
    let cold = p.add(
        "modal",
        "Cold",
        json!({
            "model": "Bowl", "material": "Glass", "hardness": 0.6, "decay": 0.9,
            "detune_oct": 1, "detune_semi": 10, "beat": 5, "stretch": 0.3, "variation": 0.6,
            "width": 1,
        }),
    );
    all.push((cold, 0.14));
    let all: Vec<(&Node, f32)> = all.iter().map(|(node, level)| (node, *level)).collect();
    rounded(p, &all, 0.3, 1.35);
    p.turn(0, &thump, port::GAIN, By::Add, 0.2);
    p.turn_bent(0, &thump, port::M1, By::Add, 0.1, bend::INVERT);
    p.start(0, 0.5);
    p.add(
        "space",
        "",
        json!({"style": "Vast", "decay": 2.2, "high_decay": 0.6, "low_cut": 200, "mix": 0.14}),
    );
}

fn ice_shatter(p: &mut Patch) {
    p.level(0.84);
    let block = p.add(
        "modal",
        "Block",
        json!({
            "model": "Plate", "material": "Glass", "hardness": 0.9, "position": 0.4,
            "decay": 0.07, "noise": 0.7, "variation": 1, "detune_oct": -1,
        }),
    );
    let crack = p.add(
        "percussion",
        "Crack",
        json!({
            "tone_type": "Two modes", "tone_freq": 120, "tone_ratio": 2.3, "tone_mix": 0.4,
            "tone_decay": 0.07, "sweep": 12, "sweep_time": 0.01, "noise_level": 1,
            "noise_filter": "Low pass", "noise_color": 3800, "noise_decay": 0.05,
            "click": 0.8, "click_color": 2600, "strikes": 3, "strike_gap": 19,
            "strike_swell": -0.4, "strike_rush": 0.3, "variation": 0.6,
        }),
    );
    let luck = luck(p);
    let other = (&luck, port::OUT2);
    p.connect(other, (&block, port::DETUNE), By::Add, 2.5, bend::NONE);
    // Crushed, where glass would only ring. The grains come evenly and are much of a
    // size, here and below, so that one hit is as loud as the next.
    let crunch = p.add(
        "particles",
        "Crunch",
        json!({
            "mode": "Burst", "density": 1000, "cluster": 0.12, "pitch": 1500, "spread": 2.6,
            "ring": 1.8, "tone": 0.2, "range": 0.5, "build": 0.2, "time": 0.32, "wash": 0.5,
            "width": 0.5, "gain": 1.2,
        }),
    );
    let lumps = p.add(
        "particles",
        "Lumps",
        json!({
            "mode": "Burst", "density": 60, "cluster": 0.15, "pitch": 820, "spread": 2,
            "ring": 9, "tone": 0.8, "range": 0.38, "bounce": 0.3, "delay": 0.04,
            "build": 0.3, "time": 0.75, "width": 0.7, "gain": 1.2,
        }),
    );
    let bits = p.add(
        "particles",
        "Bits",
        json!({
            "mode": "Burst", "density": 320, "cluster": 0.12, "pitch": 2500, "spread": 2.2,
            "ring": 5, "tone": 0.7, "range": 0.35, "bounce": 0.38, "delay": 0.16,
            "build": 0.6, "time": 0.8, "width": 1, "gain": 0.2,
        }),
    );
    p.turn(1, &bits, port::GAIN, By::Add, 0.7);
    p.turn(1, &bits, port::M1, By::Add, 0.1);
    p.start(1, 0.5);
    let all = [
        (&block, 0.9),
        (&crack, 1.0),
        (&crunch, 1.1),
        (&lumps, 0.7),
        (&bits, 0.6),
    ];
    rounded(p, &all, 0.35, 1.2);
    super::size(p, 0, 9.0);
    for ice in [&lumps, &bits, &crunch] {
        p.turn_bent(0, ice, port::M2, By::Add, 0.12, bend::INVERT);
        softer(p, ice, port::M2, -0.05);
    }
}
