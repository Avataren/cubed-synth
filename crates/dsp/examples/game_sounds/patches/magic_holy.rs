//! Healing, light and shields.
//!
//! The four of light are in G and D major, of voices, glass and bells; the three of
//! the shield are one pane of glass over a hum, in E, with no third in it.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::{distance, luck, rounded, size, softer, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("heal", heal),
    ("holy_smite", holy_smite),
    ("blessing", blessing),
    ("resurrection", resurrection),
    ("shield_raise", shield_raise),
    ("shield_hit", shield_hit),
    ("shield_break", shield_break),
];

/// The semitones a level of 1 stands for.
const STEP: f32 = 48.0;

/// Levels in time, once through: where "to", "in" how many seconds, and on what "curve"
/// (above 0 it hurries first, below it hurries last; without any, all are straight).
fn course(p: &mut Patch, name: &str, points: Value) -> Node {
    let count = points["to"].as_array().map_or(0, Vec::len);
    let mut settings = json!({"count": count, "sustain": 0});
    for i in 0..count {
        for (what, key) in [("to", "level"), ("in", "time"), ("curve", "curve")] {
            settings[format!("{key}{}", i + 1)] = json!(points[what][i].as_f64().unwrap_or(0.0));
        }
    }
    p.add("stages", name, settings)
}

/// A course for the level of what would sound for ever. A note is over when nothing
/// has more to say, and the way down to nothing does not count: so it ends just short
/// of it.
fn swell(p: &mut Patch, name: &str, mut points: Value) -> Node {
    for (what, last) in [("to", 0.0005), ("in", 0.0005), ("curve", 0.0)] {
        let list = points[what].as_array_mut().expect("a list");
        list.push(json!(last));
    }
    course(p, name, points)
}

/// A body that is struck once a note: notes in semitones over the patch's, and how
/// long until the next one. At most four; the last one rings on.
fn figure(p: &mut Patch, name: &str, body: Value, notes: &[(i32, f64)]) -> Node {
    let last = notes[notes.len() - 1].0;
    let (mut to, mut within) = (Vec::new(), Vec::new());
    for (semitones, seconds) in notes {
        to.extend([(semitones - last) as f64 / STEP as f64; 2]);
        within.extend([0.0005, *seconds]);
    }
    let tune = course(p, "Figure", json!({"to": to, "in": within}));
    let node = p.add("modal", name, json!({"strike": 0}));
    p.set(&node, body);
    at(p, &node, last);
    p.wire(&tune, &node, port::DETUNE, By::Add, STEP);
    // Each stage begins with a pulse: the mallet.
    strike(p, (&tune, port::OUT2), &node, 0.5);
    node
}

/// Tunes a node that many semitones over the note.
fn at(p: &mut Patch, node: &Node, semitones: i32) {
    let (octave, semi) = (semitones.div_euclid(12), semitones.rem_euclid(12));
    p.set(node, json!({"detune_oct": octave, "detune_semi": semi}));
}

/// A control signal as the mallet of a body, as hard as the note.
fn strike(p: &mut Patch, from: (&Node, PortId), body: &Node, amount: f32) {
    let (velocity, mallet) = (p.velocity(), p.add("combine", "Mallet", json!({})));
    p.connect(from, (&mallet, port::IN), By::Add, 1.0, bend::NONE);
    p.wire(&velocity, &mallet, port::IN2, By::Add, 1.0);
    softer(p, body, port::M4, -0.2);
    p.wire(&mallet, body, port::IN, By::Add, amount);
}

/// Many throats on one note, from "ooh" (0) to "aah" (1).
fn choir(p: &mut Patch, name: &str, semitones: i32, open: f64) -> Node {
    let node = p.add(
        "spectral_pad",
        name,
        json!({
            "sound": "Choir ooh", "morph_to": "Choir aah", "morph": open, "velocity": 0,
            "layers": 1, "motion": 0.35, "width": 1,
        }),
    );
    at(p, &node, semitones);
    node
}

/// Holds back what piles up when one follows the other: last in the chain.
fn held_under(p: &mut Patch, release_ms: f64) {
    p.add(
        "limiter",
        "",
        json!({"mode": "True peak", "ceilingDb": -1.2, "releaseMs": release_ms}),
    );
}

/// All of it a few cents up or down, so that no two are the same.
fn untuned(p: &mut Patch, semitones: f32) {
    let (luck, pitch) = (luck(p), p.pitch());
    let (random, tune) = ((&luck, port::OUT2), (&pitch, port::DETUNE));
    p.connect(random, tune, By::Add, semitones, bend::NONE);
}

/// As loud as its course says and as the note was played.
fn led(p: &mut Patch, node: &Node, by: &Node) {
    let velocity = p.velocity();
    p.wire(by, node, port::GAIN, By::Times, 1.0);
    p.wire(&velocity, node, port::GAIN, By::Times, 1.0);
}

fn heal(p: &mut Patch) {
    p.level(0.8);
    p.voices(2);
    untuned(p, 0.12);
    let rise = json!({"to": [1, 0.75, 0], "in": [0.7, 0.4, 1.5], "curve": [-1, 1, 2]});
    let rise = swell(p, "Swell", rise);
    // Up the chord, a little slower with every note.
    let glass = json!({
        "model": "Glass", "decay": 0.45, "brightness": 0.45, "beat": 1.2, "width": 0.7,
        "gain": 0.12,
    });
    for (name, notes) in [
        ("Glass", vec![(5, 0.25), (12, 0.33), (21, 1.0)]),
        ("Other glass", vec![(0, 0.12), (9, 0.28), (17, 1.0)]),
    ] {
        let node = figure(p, name, glass.clone(), &notes);
        p.wire(&rise, &node, port::GAIN, By::Add, 0.65);
        p.out(&node, 0.95);
    }
    // Breath that becomes voices, and warmth under them. They come from a tone below.
    let lift = json!({"to": [-1, 0], "in": [0.0005, 0.5], "curve": [0, 0.5]});
    let lift = course(p, "Lift", lift);
    let air = p.add(
        "zdf_filter",
        "Air",
        json!({"model": "Clean 12 dB", "cutoff": 1000, "gain": 0.5}),
    );
    led(p, &air, &rise);
    p.wire(&rise, &air, port::CUTOFF, By::Add, 0.2);
    softer(p, &air, port::CUTOFF, -0.15);
    p.turn(0, &air, port::CUTOFF, By::Add, 0.18);
    p.turn(0, &air, port::GAIN, By::Add, 0.35);
    for (name, semitones, level) in [("Voices", 0, 0.6), ("Third", 9, 0.6)] {
        let voices = choir(p, name, semitones, 0.1);
        if name == "Third" {
            p.set(&voices, json!({"sound": "Breath"}));
        }
        p.wire(&rise, &voices, port::M1, By::Add, 0.6);
        p.wire(&lift, &voices, port::DETUNE, By::Add, 2.0);
        p.pair(&voices, &air, level);
    }
    let warmth = p.add(
        "harmonic",
        "Warmth",
        json!({
            "mode": "Spectrum", "partials": 5, "tilt": 9, "gated": false, "width": 0.4,
            "shimmer": 0.5, "shimmer_rate": 2.5,
        }),
    );
    at(p, &warmth, -7);
    p.wire(&lift, &warmth, port::DETUNE, By::Add, 2.0);
    p.pair(&warmth, &air, 0.35);
    p.out(&air, 0.7);
    let motes = p.add(
        "particles",
        "Sparkle",
        json!({
            "mode": "Burst", "density": 45, "cluster": 0.1, "pitch": 3600, "spread": 1.8,
            "ring": 100, "tone": 1, "glide": 0.05, "range": 0.45, "delay": 0.25, "build": 0.5,
            "time": 1.3, "width": 1, "gain": 0.05,
        }),
    );
    p.turn(1, &motes, port::GAIN, By::Add, 0.35);
    p.start(0, 0.5);
    p.start(1, 0.4);
    p.out(&motes, 1.5);
    let space =
        json!({"style": "Hall", "decay": 2, "high_decay": 0.4, "shimmer": 0.2, "mix": 0.28});
    p.add("space", "", space);
}

fn holy_smite(p: &mut Patch) {
    p.voices(2);
    untuned(p, 0.3);
    const HIT: f64 = 0.09;
    // It falls out of the sky in a moment and burns where it lands.
    let fall = json!({"to": [1, 0], "in": [0.0005, HIT], "curve": [0, -1.5]});
    let fall = course(p, "Fall", fall);
    let light = json!({
        "to": [0.25, 1, 0.42, 0], "in": [HIT, 0.012, 0.3, 1.6],
        "curve": [-3, 0, 2, 2.5],
    });
    let light = swell(p, "Light", light);
    let beam = p.add(
        "harmonic",
        "Beam",
        json!({
            "mode": "Spectrum", "partials": 40, "tilt": 4.5, "comb_depth": 0.9,
            "comb_spacing": 7, "comb_drift": 3, "shimmer": 0.8, "shimmer_rate": 8,
            "gated": false, "width": 1,
        }),
    );
    at(p, &beam, 12);
    p.wire(&fall, &beam, port::DETUNE, By::Add, 30.0);
    led(p, &beam, &light);
    softer(p, &beam, port::M1, 0.3);
    let flash = p.add(
        "zdf_filter",
        "Flash",
        json!({"model": "Clean 12 dB", "cutoff": 1000, "gain": 0.75}),
    );
    led(p, &flash, &light);
    p.wire(&light, &flash, port::CUTOFF, By::Add, 0.35);
    softer(p, &flash, port::CUTOFF, -0.2);
    for (name, semitones, level) in [("Voices", 12, 0.8), ("Third", 28, 0.65)] {
        let voices = choir(p, name, semitones, 1.0);
        p.pair(&voices, &flash, level);
    }
    // And the ground feels it. The first of its two strokes is hardly one: it is there
    // so that the second comes as late as the light.
    let hit = p.add(
        "percussion",
        "Earth",
        json!({
            "strikes": 2, "strike_gap": 1000.0 * HIT, "strike_swell": 1, "variation": 0.1,
            "tone_type": "Skin", "tone_freq": 46, "tone_decay": 0.4, "sweep": 22,
            "sweep_time": 0.04, "click": 0.2, "noise_level": 0.9, "noise_filter": "Low pass",
            "noise_color": 2600, "noise_sweep": -36, "noise_decay": 0.3, "noise_tail": 0.5,
            "drive": 0.45, "width": 0.5, "gain": 0.2,
        }),
    );
    p.turn(0, &hit, port::GAIN, By::Add, 0.45);
    p.turn(0, &hit, port::M3, By::Add, 0.12);
    p.turn(0, &flash, port::GAIN, By::Add, 0.25);
    p.start(0, 0.5);
    let embers = p.add(
        "particles",
        "Embers",
        json!({
            "mode": "Burst", "density": 70, "cluster": 0.2, "pitch": 4600, "spread": 1.8,
            "ring": 70, "tone": 1, "glide": -0.3, "range": 0.55, "delay": HIT, "time": 1.3,
            "width": 1, "gain": 0.1,
        }),
    );
    p.turn(1, &embers, port::GAIN, By::Add, 0.5);
    p.turn(1, &embers, port::M1, By::Add, 0.1);
    p.turn_bent(1, &beam, port::M1, By::Add, 0.12, bend::INVERT);
    p.wire(&light, &embers, port::GAIN, By::Times, 1.0);
    p.turn(1, &flash, port::CUTOFF, By::Add, 0.2);
    p.start(1, 0.5);
    distance(
        p,
        2,
        &[(&beam, 0.5), (&flash, 0.9), (&hit, 1.0), (&embers, 0.7)],
        450.0,
        0.5,
    );
    let space = json!({"style": "Vast", "decay": 2.8, "shimmer": 0.5, "mix": 0.25});
    p.add("space", "", space);
    held_under(p, 80.0);
}

fn blessing(p: &mut Patch) {
    p.level(0.75);
    p.voices(2);
    untuned(p, 0.12);
    let open = json!({
        "to": [0.5, 0.4, 1, 0.75, 0], "in": [0.45, 0.6, 0.45, 0.7, 1.9],
        "curve": [0, 0, -0.5, 0, 1.5],
    });
    let open = swell(p, "Open", open);
    let air = p.add(
        "zdf_filter",
        "Air",
        json!({"model": "Clean 12 dB", "cutoff": 650, "gain": 0.6}),
    );
    led(p, &air, &open);
    p.wire(&open, &air, port::CUTOFF, By::Add, 0.25);
    softer(p, &air, port::CUTOFF, -0.15);
    p.turn(0, &air, port::CUTOFF, By::Add, 0.18);
    p.turn(0, &air, port::GAIN, By::Add, 0.35);
    p.start(0, 0.5);
    // The two chords of an amen: the upper voices step down into the last one, not
    // quite together.
    for (name, semitones, step, when, level) in [
        ("Low voices", -12, 0.0, 0.0, 0.95),
        ("Middle voices", -5, 2.0, 1.16, 0.55),
        ("High voices", 4, 1.0, 1.08, 0.5),
    ] {
        let voices = choir(p, name, semitones, 0.0);
        p.wire(&open, &voices, port::M1, By::Add, 0.7);
        if step > 0.0 {
            let down = json!({"to": [1, 1, 0], "in": [0.0005, when, 0.16]});
            let down = course(p, "Step down", down);
            p.wire(&down, &voices, port::DETUNE, By::Add, step);
        }
        p.pair(&voices, &air, level);
    }
    p.out(&air, 0.72);
    let bell = figure(
        p,
        "Bell",
        json!({"model": "Hand bell", "decay": 0.4, "brightness": 0.45, "beat": 0.8, "gain": 0.1}),
        &[(0, 1.14), (12, 1.0)],
    );
    p.turn(1, &bell, port::GAIN, By::Add, 0.6);
    p.start(1, 0.5);
    p.out(&bell, 1.0);
    let dust = p.add(
        "particles",
        "Dust",
        json!({
            "mode": "Burst", "density": 34, "cluster": 0.1, "pitch": 3300, "spread": 1.5,
            "ring": 90, "tone": 1, "glide": -0.1, "range": 0.6, "delay": 1.15, "build": 0.4,
            "time": 1.2, "width": 1, "gain": 0.02,
        }),
    );
    p.turn(1, &dust, port::GAIN, By::Add, 0.35);
    p.out(&dust, 1.2);
    let space =
        json!({"style": "Hall", "decay": 3.2, "high_decay": 0.35, "predelay": 25, "mix": 0.33});
    p.add("space", "", space);
    held_under(p, 200.0);
}

fn resurrection(p: &mut Patch) {
    p.level(0.72);
    p.voices(2);
    untuned(p, 0.12);
    let velocity = p.velocity();
    // The heart: two beats and a rest. The fourth pair falls on the bloom.
    let beat = p.add(
        "stages",
        "Heartbeat",
        json!({
            "mode": "Steps", "on_release": "Play on", "count": 5, "rate": 6, "length": 0.05,
            "level1": 1, "level2": 0.55, "level3": 0,
        }),
    );
    let life = json!({"to": [1, 0.8, 0.4, 1, 0.3, 0], "in": [0.001, 1.2, 1.1, 0.1, 0.6, 2.2]});
    let life = course(p, "Life", life);
    let push = p.add("combine", "Push", json!({}));
    p.wire(&beat, &push, port::IN, By::Add, 1.0);
    p.wire(&life, &push, port::IN2, By::Add, 1.0);
    let heart = p.add(
        "modal",
        "Heart",
        json!({
            "model": "Drum", "strike": 0, "detune_oct": -1, "decay": 0.5, "position": 0.1,
            "brightness": 0.2, "width": 0.1,
        }),
    );
    p.wire(&push, &heart, port::IN, By::Add, 0.09);
    p.wire(&velocity, &heart, port::GAIN, By::Times, 1.0);
    p.set(&heart, json!({"gain": 0.3}));
    p.turn(2, &heart, port::GAIN, By::Add, 0.7);
    p.start(2, 0.6);
    p.out(&heart, 1.2);
    // Out of the dark, in minor, higher and higher; a breath; and the light.
    let rise = json!({"to": [-0.5, 0], "in": [0.0005, 2.45], "curve": [0, -1.5]});
    let rise = course(p, "Rise", rise);
    let light = json!({
        "to": [0.3, 0.6, 0.02, 0.02, 1, 0.7, 0], "in": [0.6, 1.5, 0.33, 0.03, 0.07, 0.7, 2.3],
        "curve": [0, -1.5, 1, 0, 0, 1, 1.5],
    });
    let light = swell(p, "Light", light);
    let air = p.add(
        "zdf_filter",
        "Air",
        json!({"model": "Clean 12 dB", "cutoff": 420, "gain": 0.45}),
    );
    led(p, &air, &light);
    p.wire(&light, &air, port::CUTOFF, By::Add, 0.42);
    softer(p, &air, port::CUTOFF, -0.4);
    softer(p, &heart, port::M4, -0.2);
    p.turn(0, &air, port::CUTOFF, By::Add, 0.18);
    p.turn(0, &air, port::GAIN, By::Add, 0.5);
    p.start(0, 0.5);
    // The third is a minor one, hangs over it for a moment, and is a major one.
    let third = json!({"to": [-1, -1, 1, 1, 0], "in": [0.0005, 2.46, 0.02, 0.45, 0.14]});
    let third = course(p, "Minor to major", third);
    for (name, semitones, level) in [("Voices", 12, 0.8), ("Third", 16, 0.65)] {
        let voices = choir(p, name, semitones, 0.0);
        p.wire(&light, &voices, port::M1, By::Add, 0.9);
        softer(p, &voices, port::M1, -0.5);
        p.wire(&rise, &voices, port::DETUNE, By::Add, 24.0);
        if name == "Third" {
            p.wire(&third, &voices, port::DETUNE, By::Add, 1.0);
        }
        p.pair(&voices, &air, level);
    }
    p.out(&air, 1.0);
    let breath = json!({"to": [0, 1, 0], "in": [1.95, 0.42, 0.1], "curve": [0, -1, 0]});
    let breath = course(p, "Breath", breath);
    let noise = json!({"noiseType": "White", "is_enabled": true, "gain": 1, "quality": "Clean"});
    let lungs = p.add("noise", "Lungs", noise);
    let mouth = p.add(
        "formant",
        "Mouth",
        json!({"model": "Vowel", "vowel": 2, "voice": 0.7, "resonance": 1.2, "width": 0.5}),
    );
    led(p, &mouth, &breath);
    p.pair(&lungs, &mouth, 0.9);
    p.out(&mouth, 0.85);
    let motes = p.add(
        "particles",
        "Motes",
        json!({
            "mode": "Burst", "density": 90, "cluster": 0.1, "pitch": 3000, "spread": 2.2,
            "ring": 80, "tone": 1, "glide": 0.25, "range": 0.45, "delay": 0.7, "build": 1,
            "time": 2.2, "width": 1, "gain": 0.05,
        }),
    );
    p.turn(1, &motes, port::GAIN, By::Add, 0.5);
    p.start(1, 0.4);
    led(p, &motes, &light);
    p.out(&motes, 1.8);
    let space =
        json!({"style": "Vast", "decay": 3, "shimmer": 0.35, "high_decay": 0.4, "mix": 0.3});
    p.add("space", "", space);
    held_under(p, 200.0);
}

/// The shield's own sound: a hum with a gap that travels through its overtones.
fn field(p: &mut Patch) -> Node {
    p.add(
        "harmonic",
        "Field",
        json!({
            "mode": "Spectrum", "partials": 32, "tilt": 7, "odd_even": 0.35, "comb_depth": 0.9,
            "comb_spacing": 6, "comb_drift": 1.5, "shimmer": 0.5, "shimmer_rate": 4,
            "gated": false, "width": 0.8, "detune_oct": -1,
        }),
    )
}

/// And what it is made of: a bowl of glass, big enough to hum.
fn pane(p: &mut Patch, settings: Value) -> Node {
    let pane = p.add(
        "modal",
        "Pane",
        json!({
            "model": "Bowl", "material": "Glass", "decay": 0.7, "beat": 3, "noise": 0.1,
            "variation": 0.5, "width": 0.8, "brightness": 0.45, "vel_level": 1,
        }),
    );
    p.set(&pane, settings);
    pane
}

/// One pulse, `delay` seconds after the note.
fn knock(p: &mut Patch, name: &str, delay: f64, body: &Node, amount: f32) {
    let pulse = json!({"to": [0, 1, 0], "in": [delay, 0.0005, 0.0005]});
    let pulse = course(p, name, pulse);
    strike(p, (&pulse, port::OUT), body, amount);
}

fn shield_raise(p: &mut Patch) {
    p.level(0.95);
    p.voices(2);
    untuned(p, 0.4);
    const LOCK: f64 = 0.32;
    // Up an octave, a little too far, and in place.
    let up = json!({"to": [-1, 0.15, 0], "in": [0.0005, LOCK, 0.09], "curve": [0, -1.5, 0]});
    let up = course(p, "Up", up);
    let level = json!({
        "to": [0.6, 1, 0.35, 0], "in": [LOCK - 0.02, 0.02, 0.2, 1.5],
        "curve": [-2, 0, 2, 1.5],
    });
    let level = course(p, "Level", level);
    let field = field(p);
    p.wire(&up, &field, port::DETUNE, By::Add, 12.0);
    led(p, &field, &level);
    p.wire(&up, &field, port::M2, By::Add, 1.0);
    softer(p, &field, port::M1, 0.25);
    let ripple = p.add(
        "performance",
        "Ripple",
        json!({"rate": 6.5, "delay": 0.3, "fade": 0.1, "human": 0.3}),
    );
    p.wire(&ripple, &field, port::GAIN, By::Swing, 0.35);
    p.out(&field, 0.75);
    // Air, one and a half times round the head.
    let rush = p.add(
        "rotor",
        "Rush",
        json!({
            "speed": 0.1, "load": 1, "tone": 0, "jet": 1, "jet_hz": 3200, "whistle": 0.6,
            "boil": 0.2, "inertia": 0.01, "stop": 1, "width": 0.2,
        }),
    );
    let sweep = json!({"to": [1, 0], "in": [LOCK - 0.05, 0.1], "curve": [-1, 0]});
    let sweep = course(p, "Sweep", sweep);
    p.wire(&sweep, &rush, port::M1, By::Add, 0.75);
    led(p, &rush, &sweep);
    let round = p.add(
        "performance",
        "Round",
        json!({"rate": 4.7, "delay": 0, "fade": 0, "human": 0, "phase": 0.75}),
    );
    let turn = p.add("combine", "Turn", json!({}));
    p.wire(&round, &turn, port::IN, By::Add, 1.0);
    let mixer = p.mixer();
    for (name, side, amount) in [("Left", port::IN, 1.0), ("Right", port::IN2, -1.0)] {
        let depth = json!({"mode": "Amplitude", "depth": 0.95});
        let ear = p.add("ring_mod", name, depth);
        p.wire(&rush, &ear, port::IN, By::Add, 1.0);
        p.wire(&turn, &ear, port::IN2, By::Add, amount);
        p.wire(&ear, &mixer, side, By::Add, 2.0);
    }
    let pane = pane(
        p,
        json!({"strike": 0, "decay": 0.45, "brightness": 0.35, "gain": 0.55}),
    );
    knock(p, "Lock", LOCK, &pane, 0.6);
    p.out(&pane, 0.6);
    // Its passes are felt, and the last one is the bolt going home.
    let thump = p.add(
        "percussion",
        "Thump",
        json!({
            "strikes": 4, "strike_gap": 1000.0 * LOCK / 3.0, "strike_swell": 0.8,
            "variation": 0.05, "tone_type": "Skin", "tone_freq": 62, "tone_decay": 0.18,
            "sweep": 16, "sweep_time": 0.02, "click": 0.1, "noise_level": 0.4,
            "noise_filter": "Low pass", "noise_color": 700, "noise_decay": 0.06, "drive": 0.2,
            "gain": 0.2,
        }),
    );
    p.turn(0, &thump, port::GAIN, By::Add, 0.4);
    p.out(&thump, 0.8);
    p.turn_bent(0, &field, port::M1, By::Add, 0.2, bend::INVERT);
    p.turn(0, &rush, port::M1, By::Add, 0.15);
    p.start(0, 0.5);
    size(p, 1, 14.0);
    p.turn(2, &pane, port::M3, By::Add, 0.33);
    p.turn(2, &pane, port::M4, By::Add, 0.35);
    p.turn(2, &pane, port::GAIN, By::Add, 0.45);
    p.start(2, 0.3);
    p.add(
        "space",
        "",
        json!({"style": "Chamber", "decay": 1.2, "mix": 0.18}),
    );
    held_under(p, 80.0);
}

fn shield_hit(p: &mut Patch) {
    p.level(0.85);
    p.voices(3);
    untuned(p, 0.5);
    let velocity = p.velocity();
    let blow = p.add(
        "percussion",
        "Blow",
        json!({
            "tone_type": "Skin", "tone_freq": 82, "tone_decay": 0.12, "sweep": 12,
            "sweep_time": 0.02, "click": 0, "noise_level": 0.6, "noise_filter": "Low pass",
            "noise_color": 600, "noise_decay": 0.05,
        }),
    );
    let pane = pane(p, json!({"hardness": 0.45, "bend": 3, "decay": 0.35}));
    // Elastic: it swings back and forth until it is still, the wider the harder it
    // was hit.
    let ripple = p.add(
        "performance",
        "Ripple",
        json!({"rate": 7.5, "delay": 0, "fade": 0, "human": 0.3, "depth": 1, "phase": 0.25}),
    );
    let ebb = json!({"to": [1, 0], "in": [0.0005, 1.5], "curve": [0, 2]});
    let ebb = course(p, "Ebb", ebb);
    let swing = p.add("combine", "Swing", json!({}));
    p.wire(&ripple, &swing, port::IN, By::Add, 1.0);
    p.wire(&ebb, &swing, port::IN2, By::Add, 1.0);
    let give = p.add("combine", "Give", json!({}));
    p.wire(&swing, &give, port::IN, By::Add, 1.0);
    p.wire(&velocity, &give, port::IN2, By::Add, 1.0);
    p.wire(&give, &pane, port::DETUNE, By::Add, 1.4);
    let field = field(p);
    p.wire(&give, &field, port::DETUNE, By::Add, 1.4);
    led(p, &field, &ebb);
    p.wire(&swing, &field, port::GAIN, By::Swing, 0.5);
    p.wire(&ebb, &field, port::M2, By::Add, 0.6);
    softer(p, &field, port::M1, 0.25);
    // Worn thin, it crackles, sours and has less to ring with.
    let cracks = p.add(
        "particles",
        "Cracks",
        json!({
            "mode": "Burst", "density": 70, "cluster": 0.8, "pitch": 3600, "spread": 2.2,
            "ring": 14, "tone": 0.7, "range": 0.5, "bounce": 0.4, "time": 0.9, "gain": 0,
        }),
    );
    p.turn(0, &cracks, port::GAIN, By::Add, 1.0);
    p.turn(0, &field, port::M4, By::Add, 0.12);
    p.turn_bent(0, &pane, port::M3, By::Add, 0.16, bend::INVERT);
    p.start(0, 0.2);
    rounded(
        p,
        &[(&blow, 0.6), (&pane, 0.6), (&field, 0.45), (&cracks, 0.7)],
        0.3,
        1.3,
    );
    size(p, 1, 14.0);
    p.add(
        "space",
        "",
        json!({"style": "Chamber", "decay": 1.2, "mix": 0.15}),
    );
}

fn shield_break(p: &mut Patch) {
    p.level(0.92);
    p.voices(2);
    untuned(p, 0.4);
    const CRACK: f64 = 0.4;
    // Higher and higher, and then all the way down.
    let strain = json!({
        "to": [0, 0.22, 0.05, -1], "in": [0.0005, CRACK, 0.02, 1.4],
        "curve": [0, -2, 0, -0.5],
    });
    let strain = course(p, "Strain", strain);
    let level = json!({"to": [1, 0.6, 0], "in": [CRACK, 0.03, 1.4], "curve": [-1, 0, 0.5]});
    let level = swell(p, "Level", level);
    let field = field(p);
    p.set(&field, json!({"tilt": 5}));
    p.wire(&strain, &field, port::DETUNE, By::Add, 32.0);
    led(p, &field, &level);
    softer(p, &field, port::M1, 0.25);
    // It flutters, faster under strain, and slower and slower as it dies.
    let flutter = p.add(
        "performance",
        "Flutter",
        json!({"rate": 11, "delay": 0, "fade": 0.2, "human": 0.5, "shape": "Triangle"}),
    );
    p.wire(&strain, &flutter, port::M2, By::Add, 0.4);
    p.wire(&flutter, &field, port::GAIN, By::Swing, 0.8);
    p.wire(&flutter, &field, port::DETUNE, By::Add, 0.5);
    let overload = p.add(
        "shaper",
        "Overload",
        json!({"shape": "Fold", "drive": 0.1, "gain": 0.5}),
    );
    p.pair(&field, &overload, 0.7);
    p.wire(&level, &overload, port::M1, By::Add, 0.4);
    p.wire(&level, &overload, port::GAIN, By::Add, 0.2);
    p.out(&overload, 1.3);
    let pane = pane(p, json!({"strike": 0, "decay": 0.2, "brightness": 0.9}));
    knock(p, "Crack", CRACK, &pane, 1.0);
    // It gives a little, a little more, and goes.
    let crack = p.add(
        "percussion",
        "Cracks",
        json!({
            "strikes": 3, "strike_gap": 500.0 * CRACK, "strike_swell": 0.6, "variation": 0.05,
            "tone_type": "Wood", "tone_freq": 170, "tone_decay": 0.09, "sweep": 24,
            "sweep_time": 0.01, "click": 0.8, "click_color": 5000, "noise_level": 0.9,
            "noise_filter": "Low pass", "noise_color": 9000, "noise_sweep": -40,
            "noise_decay": 0.12, "noise_tail": 0.6, "drive": 0.4, "width": 0.6, "gain": 1,
        }),
    );
    p.out(&crack, 0.8);
    p.out(&pane, 0.7);
    let shards = p.add(
        "particles",
        "Shards",
        json!({
            "mode": "Burst", "density": 90, "cluster": 0.4, "pitch": 3300, "spread": 2.4,
            "ring": 45, "tone": 1, "glide": -0.15, "range": 0.7, "bounce": 0.4, "delay": CRACK,
            "time": 0.9, "width": 1, "gain": 0.25,
        }),
    );
    p.turn(0, &shards, port::M1, By::Add, 0.2);
    p.turn(0, &shards, port::GAIN, By::Add, 0.25);
    p.wire(&strain, &shards, port::M2, By::Add, 0.16);
    p.out(&shards, 1.3);
    p.start(0, 0.5);
    size(p, 1, 14.0);
    p.add(
        "space",
        "",
        json!({"style": "Chamber", "decay": 1.5, "mix": 0.18}),
    );
    held_under(p, 80.0);
}
