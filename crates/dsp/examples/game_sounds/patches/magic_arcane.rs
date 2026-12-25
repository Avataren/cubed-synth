//! Bare magic: bolts, beams, time and place.

use cubed_dsp::PortId;
use serde_json::json;

use super::{luck, rounded, size, softer, velocity_is_level, Maker};
use crate::patch::bend::{INVERT, NONE, SQUARE};
use crate::patch::port::{CUTOFF, DETUNE, GAIN, IN, IN2, M1, M2, M3, M4, OUT, OUT2, OUT4};
use crate::patch::{By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("arcane_missile", arcane_missile),
    ("magic_beam", magic_beam),
    ("arcane_charge", arcane_charge),
    ("teleport", teleport),
    ("levitate", levitate),
    ("slow_time", slow_time),
    ("dispel", dispel),
    ("spell_fizzle", spell_fizzle),
];

/// `Patch::add` in fewer lines.
macro_rules! node {
    ($p:ident, $kind:literal, $name:literal, { $($settings:tt)* }) => {
        $p.add($kind, $name, json!({ $($settings)* }))
    };
}

/// An envelope that plays through once: `[level, seconds to it, curve]`, a curve below
/// 0 being slow first. After the last a voice is taken for silent, so a level that nobody
/// hears comes after it, or the last fade would be cut off.
macro_rules! course {
    ($p:ident, $name:literal, $([$level:expr, $time:expr, $curve:expr])*) => {
        course($p, $name, &[$([$level as f64, $time as f64, $curve as f64]),*])
    };
}

fn course(p: &mut Patch, name: &str, points: &[[f64; 3]]) -> Node {
    let mut points = points.to_vec();
    if points.len() < 8 {
        points.push([1e-4, 0.005, 0.0]);
    }
    let node = p.add("stages", name, json!({"count": points.len(), "sustain": 0}));
    for (i, point) in points.iter().enumerate() {
        for (what, value) in ["level", "time", "curve"].iter().zip(point) {
            p.set(&node, json!({format!("{what}{}", i + 1): value}));
        }
    }
    node
}

/// A wire that adds, from any output and bent.
fn add(p: &mut Patch, from: (&Node, PortId), to: (&Node, PortId), amount: f32, bend: i32) {
    p.connect(from, to, By::Add, amount, bend);
}

/// To the voice's output, as loud as an envelope says.
fn heard(p: &mut Patch, node: &Node, level: &Node, amount: f32) {
    p.wire(level, node, GAIN, By::Times, 1.0);
    p.out(node, amount);
}

fn white(p: &mut Patch) -> Node {
    node!(p, "noise", "Noise", {"noiseType": "White", "is_enabled": true, "gain": 1, "quality": "Clean"})
}

/// Control pulses as a blow that a `modal` takes, each as strong as `level` is then.
fn blows(p: &mut Patch, pulses: &Node, level: &Node) -> Node {
    let blow = p.add("combine", "Blow", json!({}));
    add(p, (pulses, OUT2), (&blow, IN), 1.0, NONE);
    p.wire(level, &blow, IN2, By::Add, 1.0);
    blow
}

/// A note of its own for every hit, up to so many semitones off.
fn off_pitch(p: &mut Patch, semitones: f32) -> Node {
    let (luck, pitch) = (luck(p), p.pitch());
    add(p, (&luck, OUT2), (&pitch, DETUNE), semitones, NONE);
    luck
}

fn arcane_missile(p: &mut Patch) {
    let luck = off_pitch(p, 0.8);
    // A string of gut let go, and the thump of it.
    let snap = node!(p, "string", "Snap", {
        "position": 0.12, "hardness": 0.9, "noise": 0.35, "knock": 0.6, "decay": 0.4,
        "damping": 0.35, "tension": 0.8, "stiffness": 0.45, "body": 0.5, "body_size": 0.5,
        "release": 0.08, "detune_oct": -1,
    });
    p.out(&snap, 0.55);
    let thump = node!(p, "percussion", "Thump", {
        "tone_type": "Skin", "tone_freq": 105, "sweep": 20, "sweep_time": 0.012, "tone_decay": 0.11,
        "noise_level": 0.3, "noise_color": 3000, "noise_decay": 0.02, "click": 0.3,
    });
    p.out(&thump, 0.36);
    // What it sent off flutters as it goes, slower and slower.
    let flight = course!(p, "Flight", [0.7, 0.03, 0] [0.55, 0.12, 1] [0, 0.34, 1.5]);
    p.set(&flight, json!({"velocity": 0.8}));
    let wings = node!(p, "stages", "Wings", {
        "count": 2, "loop": true, "loop_end": 2, "on_release": "Play on", "level1": 1,
        "time1": 0.005, "curve1": 2, "level2": 0.02, "time2": 0.013, "curve2": 2,
    });
    add(p, (&flight, OUT), (&wings, M1), 0.13, INVERT);
    add(p, (&luck, OUT2), (&wings, M1), 0.05, NONE);
    let arc = course!(p, "Arc", [-0.7, 0.0005, 0] [1, 0.12, 2] [-1, 0.42, -1.5]);
    let bolt = node!(p, "harmonic", "Bolt", {
        "mode": "Spectrum", "partials": 9, "tilt": 4, "odd_even": 0.5, "stretch": 0.3,
        "shimmer": 0.7, "shimmer_rate": 8, "gated": false, "width": 0.7,
    });
    p.wire(&arc, &bolt, DETUNE, By::Add, 7.0);
    p.wire(&wings, &bolt, DETUNE, By::Add, 2.5);
    softer(p, &bolt, M1, 0.3);
    let fizz = node!(p, "particles", "Fizz", {
        "mode": "Burst", "density": 500, "cluster": 0.5, "pitch": 5600, "spread": 2, "ring": 6,
        "tone": 0.5, "glide": -0.8, "range": 0.6, "time": 0.7, "width": 0.9,
        "gain": 0.3,
    });
    softer(p, &fizz, M2, -0.12);
    for (node, level) in [(&bolt, 0.75), (&fizz, 0.8)] {
        p.wire(&wings, node, GAIN, By::Times, 1.0);
        heard(p, node, &flight, level);
    }
    // The air it pushes.
    let push = node!(p, "zdf_filter", "Push", {
        "model": "Clean 12 dB", "mode": "Band", "cutoff": 220, "resonance": 0.3,
    });
    let noise = white(p);
    p.pair(&noise, &push, 1.0);
    p.wire(&flight, &push, CUTOFF, By::Add, 0.25);
    p.wire(&wings, &push, GAIN, By::Swing, 0.6);
    heard(p, &push, &flight, 0.5);
    // More power is a heavier bolt.
    let pitch = p.pitch();
    p.turn_bent(0, &pitch, DETUNE, By::Add, 9.0, INVERT);
    p.turn(0, &push, GAIN, By::Add, 0.5);
    p.turn(0, &thump, GAIN, By::Add, 0.12);
    p.turn(1, &flight, M1, By::Add, 0.16);
    p.turn(1, &arc, M1, By::Add, 0.16);
    p.turn(2, &fizz, M1, By::Add, 0.12);
    p.turn(2, &fizz, GAIN, By::Add, 0.75);
    for (index, value) in [(0, 0.5), (1, 0.25), (2, 0.4)] {
        p.start(index, value);
    }
    node!(p, "space", "", {"style": "Chamber", "decay": 0.6, "mix": 0.12});
}

fn magic_beam(p: &mut Patch) {
    p.level(0.71);
    p.voices(1);
    velocity_is_level(p);
    p.amp(json!({"attack": 0.004, "decay": 0, "sustain": 1, "release": 0.8, "releaseCurve": -2}));
    // Struck it leaps up, let go it sags.
    let sag = node!(p, "stages", "Sag", {
        "count": 3, "sustain": 2, "level1": 0.6, "time1": 0.0005, "level2": 0, "time2": 0.22,
        "curve2": 4, "level3": -1, "time3": 0.8, "curve3": -1,
    });
    let pitch = p.pitch();
    p.wire(&sag, &pitch, DETUNE, By::Add, 15.0);
    let hit = node!(p, "percussion", "Strike", {
        "tone_type": "Skin", "tone_freq": 62, "sweep": 30, "sweep_time": 0.03, "tone_decay": 0.35,
        "noise_level": 0.8, "noise_color": 1800, "noise_sweep": 24, "noise_decay": 0.3,
        "click": 0.4, "drive": 0.3, "width": 0.8,
    });
    p.out(&hit, 0.4);
    let churn = node!(p, "performance", "Churn", {
        "shape": "Random curve", "rate": 1.4, "delay": 0, "fade": 0, "human": 1, "depth": 0.35,
        "drift_rate": 0.7,
    });
    // It beats thirty times a second, never quite evenly.
    let beat = node!(p, "stages", "Beat", {
        "count": 2, "loop": true, "loop_end": 2, "on_release": "Play on", "level1": 1,
        "time1": 0.008, "curve1": 0, "level2": 0.35, "time2": 0.022, "curve2": 2,
    });
    add(p, (&churn, OUT4), (&beat, M1), 0.07, NONE);
    let core = node!(p, "va_oscillator", "Core", {
        "saw": 0.8, "pulse": 0.5, "pulse_width": 0.3, "sub": 0.4, "unison": 3, "detune": 30,
        "blend": 0.8, "drift": 0.6, "width": 0.9, "velocity": 0,
    });
    p.wire(&churn, &core, M1, By::Add, 0.25);
    add(p, (&churn, OUT4), (&core, DETUNE), 0.35, NONE);
    // Its own echo a moment behind, nearer and further: the churning.
    let comb = node!(p, "zdf_filter", "Churning", {
        "model": "Comb", "cutoff": 210, "resonance": 0.55, "morph": 0.35,
    });
    p.pair(&core, &comb, 1.0);
    p.wire(&churn, &comb, CUTOFF, By::Add, 0.16);
    let throat = node!(p, "formant", "Throat", {
        "vowel": 1.8, "voice": 0.3, "resonance": 1.2, "width": 0.9, "variation": 0.8, "mix": 0.75,
    });
    p.pair(&comb, &throat, 1.0);
    p.turn(0, &throat, GAIN, By::Add, 0.15);
    heard(p, &throat, &beat, 0.5);
    // The light in it: a fifth, two octaves and a fifth above those, none of them clean.
    let light = node!(p, "fm6", "Light", {
        "algorithm": 5, "feedback": 4, "mod_depth": 0.5, "width": 0.8,
        "op1_ratio": 3, "op1_level": 93, "op1_detune": -8, "op2_ratio": 7.03, "op2_level": 74,
        "op3_ratio": 4.01, "op3_level": 90, "op3_detune": 9, "op4_ratio": 1.01, "op4_level": 80,
        "op5_ratio": 6.02, "op5_level": 86, "op6_ratio": 2.99, "op6_level": 76,
    });
    for i in 1..=6 {
        for (key, value) in [("r1", 90), ("l1", 99), ("l2", 99), ("l3", 99), ("r4", 60)] {
            p.set(&light, json!({format!("op{i}_{key}"): value}));
        }
    }
    p.wire(&churn, &light, M1, By::Add, 0.35);
    p.wire(&beat, &light, M1, By::Add, 0.12);
    p.wire(&beat, &light, GAIN, By::Swing, 0.6);
    p.turn(0, &light, M1, By::Add, 0.15);
    add(p, (&churn, OUT4), (&light, DETUNE), 0.35, INVERT);
    p.out(&light, 0.2);
    // A rushing edge that the beat cuts, and what flies off it.
    let edge = node!(p, "rotor", "Edge", {
        "speed": 0.45, "load": 0.8, "tone": 0, "jet": 1, "jet_hz": 6200, "whistle": 0.25,
        "boil": 0.8, "stop": 0.9, "width": 1,
    });
    p.turn(0, &edge, M1, By::Add, 0.4);
    p.wire(&churn, &edge, M1, By::Swing, 0.4);
    heard(p, &edge, &beat, 0.8);
    let spit = node!(p, "particles", "Spit", {
        "density": 20, "cluster": 0.9, "pitch": 3900, "spread": 2.6, "ring": 5, "tone": 0.45,
        "range": 0.7, "glide": -1.2, "width": 1,
    });
    softer(p, &spit, M2, -0.15);
    p.turn(2, &spit, M1, By::Add, 0.2);
    p.turn(2, &spit, GAIN, By::Add, 0.2);
    p.out(&spit, 0.7);
    p.turn(1, &churn, M1, By::Add, 0.65);
    p.turn(1, &churn, M2, By::Add, 0.25);
    for (index, value) in [(0, 0.5), (1, 0.4), (2, 0.4)] {
        p.start(index, value);
    }
    node!(p, "space", "", {"style": "Hall", "decay": 1.4, "mix": 0.14});
}

fn arcane_charge(p: &mut Patch) {
    p.level(0.58);
    p.voices(2);
    velocity_is_level(p);
    // Held, it gathers; let go, it gives what it has.
    let charge = node!(p, "stages", "Charge", {
        "count": 2, "sustain": 1, "level1": 1, "time1": 2.6, "curve1": 0.8, "level2": 0,
        "time2": 2.4, "curve2": -6,
    });
    let trigger = node!(p, "stages", "Let go", {
        "count": 6, "sustain": 1, "level1": 0, "time1": 0.0005, "level2": 1, "time2": 0.003,
        "curve2": 0, "level3": 0.3, "time3": 0.3, "curve3": 3, "level4": 0.03, "time4": 1.2,
        "curve4": 3, "level5": 0.0005, "time5": 0.7, "curve5": 2, "level6": 0.0001, "time6": 0.01,
    });
    let held = p.add(
        "envelope",
        "Held",
        json!({"attack": 0.12, "decay": 0, "sustain": 1, "release": 0.03}),
    );
    // It trembles, faster and faster.
    let tremble = node!(p, "performance", "Tremble", {
        "rate": 2.6, "delay": 0, "fade": 0, "depth": 0.2, "human": 0.6, "drift_rate": 2,
    });
    p.wire(&charge, &tremble, M2, By::Add, 0.3);
    p.wire(&charge, &tremble, M1, By::Add, 0.5);
    // A choir climbs an octave, and glass to a hair above it, where they rub.
    let choir = node!(p, "spectral_pad", "Choir", {
        "sound": "Choir ooh", "morph_to": "Choir aah", "layers": 2, "detune": 14, "motion": 0.6,
        "velocity": 0,
    });
    p.wire(&charge, &choir, M1, By::Add, 0.9);
    let glass = node!(p, "harmonic", "Glass", {
        "mode": "Spectrum", "partials": 16, "tilt": 9, "odd_even": 0.3, "stretch": 0.1,
        "shimmer": 1, "shimmer_rate": 6, "gated": false, "width": 1, "detune_oct": 1, "gain": 0,
    });
    p.wire(&charge, &glass, DETUNE, By::Add, 13.0);
    p.wire(&charge, &choir, DETUNE, By::Add, 12.0);
    p.wire(&charge, &glass, M1, By::Add, -0.2);
    // Motes that fall in, more and smaller ones.
    let motes = node!(p, "particles", "Motes", {
        "density": 7, "cluster": 0.3, "pitch": 950, "spread": 2, "ring": 50, "tone": 0.95,
        "glide": 1.4, "range": 0.5, "width": 1,
    });
    p.wire(&charge, &motes, M1, By::Add, 0.27);
    p.wire(&charge, &motes, M2, By::Add, 0.26);
    p.turn(2, &motes, GAIN, By::Add, 0.4);
    let louder = node!(p, "combine", "Louder", {"a_amount": 0.5});
    p.wire(&charge, &louder, IN, By::Add, 1.0);
    p.wire(&held, &louder, IN, By::Add, 0.3);
    p.wire(&held, &louder, IN2, By::Add, 1.0);
    p.turn(0, &louder, M1, By::Add, 0.15);
    p.wire(&louder, &glass, GAIN, By::Add, 0.35);
    for (node, level) in [(&choir, 0.36), (&motes, 0.45)] {
        heard(p, node, &louder, level);
    }
    for node in [&choir, &glass, &motes] {
        p.wire(&tremble, node, GAIN, By::Swing, 0.75);
    }
    let pitch = p.pitch();
    p.wire(&tremble, &pitch, DETUNE, By::Add, 0.3);
    p.turn(1, &pitch, DETUNE, By::Add, 7.0);
    // The burst, as strong as the charge was; and the rub comes home.
    let shot = p.add("combine", "Burst", json!({}));
    p.wire(&trigger, &shot, IN, By::Add, 1.0);
    p.wire(&charge, &shot, IN2, By::Add, 1.0);
    p.wire(&trigger, &glass, DETUNE, By::Add, -1.0);
    p.wire(&shot, &glass, GAIN, By::Add, 0.9);
    p.wire(&shot, &glass, M1, By::Add, -0.17);
    p.out(&glass, 0.4);
    let ground = node!(p, "va_oscillator", "Ground", {
        "saw": 0.2, "triangle": 1, "velocity": 0, "drift": 0.3, "detune_oct": -1,
    });
    add(p, (&shot, OUT), (&ground, DETUNE), 36.0, SQUARE);
    heard(p, &ground, &shot, 1.1);
    let blow = node!(p, "zdf_filter", "Blow", {
        "model": "Ladder 24 dB", "cutoff": 150, "resonance": 0.25, "drive": 0.4,
    });
    let noise = white(p);
    p.pair(&noise, &blow, 1.0);
    p.wire(&shot, &blow, CUTOFF, By::Add, 0.8);
    p.turn(0, &blow, GAIN, By::Add, 0.4);
    heard(p, &blow, &shot, 1.3);
    for (index, value) in [(0, 0.5), (1, 0.4), (2, 0.4)] {
        p.start(index, value);
    }
    node!(p, "space", "", {"style": "Hall", "decay": 2.4, "mix": 0.2, "high_decay": 0.4});
}

fn teleport(p: &mut Patch) {
    p.level(0.9);
    let luck = off_pitch(p, 1.0);
    // Pulled into a point, slowly and then all at once; nothing; and it is back.
    let pull = course!(p, "Pull", [1, 0.42, -4.5] [0.3, 0.07, 0] [0, 0.16, 4]);
    let body = course!(p, "Body", [0.3, 0.04, 0] [1, 0.38, -2.5] [0, 0.006, 0] [0, 0.076, 0]
        [0.55, 0.004, 0] [0, 0.3, 2.5]);
    let suction = course!(p, "Suction", [0.2, 0.04, 0] [1, 0.38, -2.5] [0, 0.006, 0]);
    let out = course!(p, "Out", [0, 0.5, 0] [1, 0.002, 0] [0.45, 0.09, 2] [0, 0.36, 2.5]);
    let after = course!(p, "After", [0, 0.5, 0] [1, 0.002, 0] [0, 1.2, 1]);
    let voice = node!(p, "spectral_pad", "Body", {
        "sound": "Choir aah", "morph_to": "Breath", "morph": 0.2, "layers": 2, "detune": 14,
        "bandwidth": 3, "width": 0, "velocity": 0, "motion": 0.8,
    });
    p.wire(&pull, &voice, DETUNE, By::Add, 30.0);
    add(p, (&pull, OUT), (&voice, M3), 1.0, INVERT);
    heard(p, &voice, &body, 0.55);
    let suck = node!(p, "zdf_filter", "Suck", {
        "model": "Clean 12 dB", "mode": "Band", "cutoff": 240, "resonance": 0.5,
    });
    p.wire(&pull, &suck, CUTOFF, By::Add, 0.44);
    p.wire(&pull, &suck, PortId::ResonanceMod, By::Add, 0.3);
    heard(p, &suck, &suction, 0.9);
    // The air it pushes away: a thump, and a gust to all sides.
    let drop = course!(p, "Drop", [1, 0.5, 9] [0.3, 0.05, 4] [0, 0.3, 2]);
    let thump = node!(p, "va_oscillator", "Thump", {
        "saw": 0.1, "triangle": 1, "velocity": 0, "drift": 0, "detune_oct": -2,
    });
    p.wire(&drop, &thump, DETUNE, By::Add, 30.0);
    p.wire(&drop, &thump, GAIN, By::Swing, 1.0);
    p.wire(&out, &thump, GAIN, By::Times, 1.0);
    let gust = node!(p, "zdf_filter", "Gust", {
        "cutoff": 160, "resonance": 0.2, "model": "Clean 12 dB",
    });
    p.wire(&out, &gust, CUTOFF, By::Add, 0.5);
    p.wire(&out, &gust, GAIN, By::Times, 1.0);
    rounded(p, &[(&thump, 0.5), (&gust, 1.5)], 0.4, 0.75);
    let noise = white(p);
    for node in [&suck, &gust] {
        p.pair(&noise, node, 1.0);
    }
    let glint = node!(p, "particles", "Glint", {
        "mode": "Burst", "density": 330, "cluster": 0.2, "pitch": 3600, "spread": 1.8, "ring": 45,
        "tone": 1, "glide": -0.5, "delay": 0.35, "time": 0.9, "width": 1, "gain": 0,
    });
    p.turn(1, &glint, GAIN, By::Add, 0.7);
    heard(p, &glint, &after, 0.7);
    size(p, 0, 12.0);
    let timed = [&pull, &body, &suction, &out, &after, &drop];
    for node in timed {
        p.turn(2, node, M1, By::Add, 0.12);
        p.set(node, json!({"time_scale": 0.78}));
    }
    for node in [&body, &suction, &out, &after] {
        p.set(node, json!({"velocity": 0.8}));
    }
    p.start(1, 0.4);
    p.start(2, 0.35);
    // It leaves on one side and is back on the other.
    let side = course!(p, "Side", [-0.3, 0.0005, 0] [-0.3, 0.46, 0] [0.3, 0.02, 0] [0.3, 1, 0]);
    let mixer = p.mixer();
    p.wire(&side, &mixer, M1, By::Add, 0.5);
    add(p, (&luck, OUT2), (&mixer, M1), 0.05, NONE);
    node!(p, "space", "", {"style": "Room", "decay": 0.35, "mix": 0.08});
}

fn levitate(p: &mut Patch) {
    p.level(1.2);
    p.voices(1);
    velocity_is_level(p);
    p.amp(json!({"attack": 0.6, "decay": 0, "sustain": 1, "release": 1.0}));
    // A turn takes a second and a half, and no two are the same.
    let turn = node!(p, "performance", "Turning", {
        "rate": 0.75, "delay": 0, "fade": 0.6, "depth": 0.3, "human": 0.7, "drift_rate": 0.25,
    });
    let pitch = p.pitch();
    p.wire(&turn, &pitch, DETUNE, By::Add, 1.0);
    add(p, (&turn, OUT4), (&pitch, DETUNE), 0.3, NONE);
    // A choir without a third: it hangs. The turning opens and shuts it.
    let round = node!(p, "zdf_filter", "Round", {
        "model": "Ladder 12 dB", "cutoff": 620, "resonance": 0.35,
    });
    p.wire(&turn, &round, CUTOFF, By::Add, 0.27);
    p.wire(&turn, &round, GAIN, By::Swing, 0.6);
    p.turn(0, &round, CUTOFF, By::Add, 0.2);
    softer(p, &round, CUTOFF, -0.15);
    let choir = node!(p, "spectral_pad", "Choir", {
        "sound": "Choir aah", "layers": 3, "detune": 11, "motion": 0.8, "velocity": 0,
    });
    p.pair(&choir, &round, 0.75);
    let noise = white(p);
    p.pair(&noise, &round, 0.12);
    p.out(&round, 0.6);
    // The overtones of the fifth, that climb and climb, and glints that rise like bubbles.
    let climb = node!(p, "harmonic", "Climb", {
        "mode": "Spectrum", "partials": 36, "tilt": 5, "comb_depth": 0.95, "comb_spacing": 9,
        "comb_drift": -0.45, "shimmer": 0.5, "shimmer_rate": 1.5, "gated": false, "width": 1,
        "detune_semi": 7,
    });
    softer(p, &climb, M1, 0.3);
    p.turn_bent(0, &climb, M1, By::Add, 0.2, INVERT);
    add(p, (&turn, OUT), (&climb, GAIN), 0.3, INVERT);
    p.out(&climb, 0.26);
    let glints = node!(p, "particles", "Glints", {
        "density": 2.2, "cluster": 0.3, "pitch": 900, "spread": 2.2, "ring": 300, "tone": 1,
        "glide": 1, "range": 0.4, "width": 1,
    });
    p.turn(0, &glints, M2, By::Add, 0.1);
    p.out(&glints, 0.12);
    // Its weight.
    let weight = node!(p, "va_oscillator", "Weight", {
        "saw": 0.12, "triangle": 1, "velocity": 0, "drift": 0.6, "detune_oct": -1, "gain": 0.1,
    });
    p.wire(&turn, &weight, GAIN, By::Swing, 0.5);
    p.turn(1, &weight, GAIN, By::Add, 0.9);
    p.out(&weight, 0.42);
    p.turn(0, &pitch, DETUNE, By::Add, 12.0);
    p.turn(2, &turn, M1, By::Add, 0.7);
    for (index, value) in [(0, 0.3), (1, 0.4), (2, 0.4)] {
        p.start(index, value);
    }
    node!(p, "rotary", "", {"speed": "Slow", "horn_slow": 0.55, "drive": 0, "mix": 0.7, "tone": 9000});
    node!(p, "space", "", {"style": "Vast", "decay": 3, "mix": 0.24, "high_decay": 0.35});
}

fn slow_time(p: &mut Patch) {
    p.voices(2);
    off_pitch(p, 0.6);
    // Each stage is a tick of the clock, later and later, and brakes the world a step.
    let world = course!(p, "World", [1, 0.0005, 0] [0.93, 0.18, 2] [0.85, 0.22, 2] [0.75, 0.29, 2]
        [0.63, 0.39, 2] [0.48, 0.55, 1.5] [0.28, 0.8, 1] [-0.2, 1.15, 0]);
    let tocks = course!(p, "Tocks", [1, 0.09, 0] [0.96, 0.2, 0] [0.9, 0.255, 0] [0.83, 0.34, 0]
        [0.73, 0.47, 0] [0.62, 0.675, 0] [0, 0.975, 0]);
    let clock = node!(p, "modal", "Clock", {
        "model": "Bar", "material": "Metal", "strike": 0, "decay": 0.12, "detune_oct": 1,
        "detune_semi": -5, "brightness": 0.7, "position": 0.6,
    });
    // The world's own sound: it beats with the clock, a tape that stops.
    let tape = node!(p, "spectral_pad", "Tape", {
        "sound": "Bright strings", "morph_to": "Hollow", "layers": 2, "detune": 12, "motion": 0.8,
        "velocity": 0, "detune_oct": -1,
    });
    p.wire(&world, &tape, DETUNE, By::Add, 31.0);
    add(p, (&world, OUT), (&tape, M1), 0.8, INVERT);
    let throb = node!(p, "combine", "Throb", {"offset": 0.12, "rise": 0.004, "fall": 0.35});
    // A tick is higher than a tock: which it was is kept until the next.
    let which = node!(p, "combine", "Tick or tock", {"op": "Sample and hold"});
    add(p, (&world, OUT2), (&which, IN), 1.0, NONE);
    let strike = p.add("combine", "Strike", json!({}));
    for (pulses, force) in [(&world, 1.0), (&tocks, 0.7)] {
        add(p, (pulses, OUT2), (&which, IN2), 1.0, NONE);
        add(p, (pulses, OUT2), (&strike, IN), force, NONE);
    }
    let velocity = p.velocity();
    p.connect((&velocity, OUT), (&clock, GAIN), By::Times, 1.0, SQUARE);
    p.wire(&strike, &throb, IN, By::Add, 1.0);
    p.wire(&strike, &clock, IN, By::Add, 1.0);
    p.wire(&which, &clock, DETUNE, By::Add, 5.0);
    p.wire(&world, &clock, DETUNE, By::Add, 30.0);
    add(p, (&world, OUT), (&clock, M3), 0.24, INVERT);
    softer(p, &clock, M4, -0.3);
    softer(p, &tape, M1, 0.4);
    p.turn(2, &clock, GAIN, By::Times, 1.0);
    p.out(&clock, 3.0);
    let fade = course!(p, "Fade", [1, 0.02, 0] [1, 1.4, 0] [0, 2.15, -1]);
    p.wire(&throb, &tape, GAIN, By::Times, 1.0);
    heard(p, &tape, &fade, 0.42);
    // One last beat, deep.
    let beat = course!(p, "Beat", [0, 3.58, 0] [1, 0.004, 0] [0.4, 0.25, 3] [0, 1.7, 2]);
    let deep = node!(p, "va_oscillator", "Deep", {
        "saw": 0, "triangle": 1, "velocity": 0, "drift": 0.2, "detune_oct": -3, "detune_semi": 7,
    });
    p.wire(&beat, &deep, DETUNE, By::Add, 20.0);
    heard(p, &deep, &beat, 1.0);
    let thud = node!(p, "zdf_filter", "Thud", {"cutoff": 70, "resonance": 0.2});
    let noise = white(p);
    p.pair(&noise, &thud, 1.0);
    p.wire(&beat, &thud, CUTOFF, By::Add, 0.4);
    softer(p, &thud, CUTOFF, -0.15);
    heard(p, &thud, &beat, 0.9);
    for node in [&fade, &beat] {
        p.set(node, json!({"velocity": 1}));
    }
    for node in [&world, &tocks, &fade, &beat] {
        p.set(node, json!({"time_scale": 0.65}));
        p.turn(0, node, M1, By::Add, 0.17);
    }
    for node in [&tape, &deep] {
        p.turn_bent(1, node, DETUNE, By::Add, 12.0, INVERT);
    }
    for (index, value) in [(0, 0.3), (1, 0.7), (2, 0.8)] {
        p.start(index, value);
    }
    node!(p, "space", "", {"style": "Vast", "decay": 3.5, "mix": 0.22, "high_decay": 0.35});
}

fn dispel(p: &mut Patch) {
    p.level(0.75);
    off_pitch(p, 1.0);
    // It comes from nothing, faster and faster, and is cut off.
    let swell = course!(p, "Swell", [0.5, 0.004, 0] [0.34, 0.25, 1] [1, 0.42, -2.5] [0, 0.008, 0]);
    let shut = course!(p, "Shut", [0, 0.625, 0] [1, 0.004, 0] [0, 0.16, 3]);
    for node in [&swell, &shut] {
        p.set(node, json!({"velocity": 0.8}));
    }
    let pull = course!(p, "Pull", [1, 0.625, -1.2] [0, 1, 0]);
    // Holes in it, more and more.
    let torn = node!(p, "stages", "Torn", {
        "mode": "Steps", "count": 5, "rate": 34, "order": "Random", "glide": 0.15, "gain": 0,
        "on_release": "Play on", "level1": 0, "level2": -1, "level3": -0.4, "level4": -1, "level5": 0.3,
    });
    p.wire(&pull, &torn, GAIN, By::Add, 1.1);
    // The chord, each note of it pulled its own way.
    for (semitone, away, level) in [(0, -9.0, 0.36), (4, 5.0, 0.28), (11, 13.0, 0.26)] {
        let note = node!(p, "harmonic", "Note", {
            "mode": "Spectrum", "partials": 12, "tilt": 6, "shimmer": 0.9, "shimmer_rate": 7,
            "gated": false, "width": 1, "detune_semi": semitone,
        });
        add(p, (&pull, OUT), (&note, DETUNE), away, SQUARE);
        p.wire(&pull, &note, M4, By::Add, 0.25);
        p.wire(&torn, &note, GAIN, By::Swing, 0.95);
        softer(p, &note, M1, 0.3);
        heard(p, &note, &swell, level);
    }
    let wipe = node!(p, "zdf_filter", "Wipe", {
        "model": "Clean 12 dB", "mode": "Band", "cutoff": 500, "resonance": 0.35,
    });
    let noise = white(p);
    p.pair(&noise, &wipe, 1.0);
    p.wire(&pull, &wipe, CUTOFF, By::Add, 0.4);
    heard(p, &wipe, &swell, 0.55);
    // Dust, falling, and one dull beat of the air that closes.
    let dust = node!(p, "particles", "Dust", {
        "mode": "Burst", "density": 1100, "cluster": 0.15, "pitch": 5600, "spread": 2, "ring": 7,
        "tone": 0.75, "glide": -0.7, "range": 0.4, "delay": 0.5, "time": 0.75, "width": 1,
    });
    p.wire(&pull, &dust, M2, By::Add, 0.12);
    softer(p, &dust, M2, -0.15);
    p.turn(1, &dust, M1, By::Add, 0.15);
    p.turn(1, &dust, GAIN, By::Add, 0.4);
    p.start(1, 0.4);
    let settle = course!(p, "Settle", [1, 0.6, 0] [0.12, 0.6, 1] [0, 0.5, 0]);
    heard(p, &dust, &settle, 0.8);
    let beat = node!(p, "va_oscillator", "Beat", {
        "saw": 0, "triangle": 1, "velocity": 0, "drift": 0, "detune_oct": -3,
    });
    add(p, (&shut, OUT), (&beat, DETUNE), 19.0, SQUARE);
    heard(p, &beat, &shut, 0.5);
    size(p, 0, 9.0);
}

fn spell_fizzle(p: &mut Patch) {
    p.level(0.7);
    off_pitch(p, 1.0);
    // It begins well, up a chord.
    let climb = course!(p, "Climb", [0, 0.09, 0] [0.333, 0.002, 0] [0.333, 0.09, 0]
        [0.583, 0.002, 0] [0.583, 0.09, 0] [1, 0.002, 0] [1.0, 0.14, 0] [0.5, 0.3, 0]);
    let promise = course!(p, "Promise", [0.5, 0.01, 0] [1, 0.38, -1] [0, 0.015, 0] [0, 1.95, 0]
        [0.35, 0.003, 0] [0, 0.3, 4]);
    let glow = node!(p, "harmonic", "Glow", {
        "mode": "Spectrum", "partials": 10, "tilt": 5, "stretch": 0.1, "shimmer": 0.8,
        "shimmer_rate": 7, "gated": false, "width": 0.8, "gain": 0,
    });
    p.wire(&climb, &glow, DETUNE, By::Add, 12.0);
    p.wire(&promise, &glow, GAIN, By::Add, 0.9);
    softer(p, &glow, M1, 0.3);
    p.out(&glow, 0.5);
    // It coughs, twice.
    let cough = course!(p, "Cough", [0, 0.41, 0] [1, 0.008, 0] [0.25, 0.05, 2] [0, 0.07, 1]
        [0, 0.05, 0] [0.8, 0.01, 0] [0, 0.18, 2]);
    let noise = white(p);
    let chest = node!(p, "va_oscillator", "Chest", {
        "saw": 1, "velocity": 0, "drift": 1, "detune_oct": -2, "fm": 0.6,
    });
    p.wire(&noise, &chest, IN, By::Add, 0.8);
    p.wire(&cough, &chest, DETUNE, By::Add, 7.0);
    let throat = node!(p, "formant", "Throat", {
        "vowel": 2.1, "voice": 0.45, "resonance": 1.3, "breath": 0.3, "width": 0.3,
    });
    p.pair(&chest, &throat, 1.0);
    p.pair(&noise, &throat, 0.7);
    heard(p, &throat, &cough, 1.7);
    // Then it sputters, slower, lower and weaker.
    let sputter = course!(p, "Sputter", [0.85, 0.86, 9] [0.8, 0.07, 0] [0.9, 0.1, 0] [0.5, 0.06, 0]
        [0.7, 0.14, 0] [0.35, 0.09, 0] [0.5, 0.2, 0] [0, 0.01, 0]);
    let putt = node!(p, "modal", "Putt", {
        "model": "Drum", "strike": 0, "decay": 0.15, "detune_oct": -1, "brightness": 0.6,
    });
    let blow = blows(p, &sputter, &sputter);
    p.wire(&blow, &putt, IN, By::Add, 1.0);
    p.wire(&sputter, &putt, DETUNE, By::Add, 9.0);
    p.out(&putt, 0.62);
    // What began so well sags, and runs out of air; there is a spark or two.
    let sigh = course!(p, "Sigh", [0, 1.62, 0] [1, 0.05, 0] [0.6, 0.25, 0] [0, 0.24, 1]);
    let fall = course!(p, "Fall", [0, 1.6, 0] [1, 0.06, 0] [-0.4, 0.5, -1.5] [0, 0.02, 0]);
    let wobble = node!(p, "performance", "Wobble", {
        "rate": 8, "delay": 1.65, "fade": 0.5, "human": 0.6,
    });
    p.wire(&sigh, &glow, GAIN, By::Add, 0.4);
    p.wire(&fall, &glow, DETUNE, By::Add, 9.0);
    p.wire(&wobble, &glow, DETUNE, By::Add, 1.3);
    let sparks = course!(p, "Sparks", [0.7, 2.18, 9] [1, 0.05, 0] [0, 0.05, 0]);
    let crackle = blows(p, &sparks, &sparks);
    // All the air there is goes one way: its place and its level.
    let air = node!(p, "zdf_filter", "Air", {
        "model": "Clean 12 dB", "mode": "Band", "cutoff": 450, "resonance": 0.3, "gain": 0,
    });
    p.pair(&noise, &air, 1.0);
    p.wire(&sigh, &air, GAIN, By::Add, 0.35);
    p.wire(&fall, &air, CUTOFF, By::Add, 0.12);
    for (name, from, lasts, up, amount) in [
        ("Pft", &blow, 0.05, 0.25, 0.25),
        ("Crack", &crackle, 0.012, 0.42, 0.5),
    ] {
        let burst = p.add("combine", name, json!({"fall": lasts}));
        p.wire(from, &burst, IN, By::Add, 1.0);
        p.wire(&burst, &air, CUTOFF, By::Add, up);
        p.wire(&burst, &air, GAIN, By::Add, amount);
        let index = if lasts < 0.02 { 2 } else { 1 };
        p.turn(index, &burst, M1, By::Add, 0.2);
    }
    p.turn(1, &putt, GAIN, By::Times, 1.0);
    p.out(&air, 0.9);
    for node in [&promise, &cough, &sputter, &sigh, &sparks] {
        p.set(node, json!({"velocity": 0.8}));
    }
    p.start(1, 0.6);
    p.start(2, 0.5);
    size(p, 0, 12.0);
    node!(p, "space", "", {"style": "Room", "decay": 0.4, "mix": 0.1});
}
