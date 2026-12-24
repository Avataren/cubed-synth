//! What menus and rewards sound like: short, on pitch, the same every time.

use serde_json::json;

use super::{rounded, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("coin", coin),
    ("menu_click", menu_click),
    ("menu_confirm", menu_confirm),
    ("power_up", power_up),
    ("fail", fail),
];

/// Macro 0 an octave up: a row of coins that climbs.
fn pitch(p: &mut Patch) {
    let pitch = p.pitch();
    p.turn(0, &pitch, port::DETUNE, By::Add, 12.0);
}

/// The semitones a level of 1 stands for.
const STEP: f32 = 48.0;

/// Pitches in semitones over the note, one after the other; the last stays.
fn tune(p: &mut Patch, semitones: &[f64], seconds: f64) -> Node {
    let mut settings = json!({"count": 2 * semitones.len().min(4), "sustain": 0});
    for (i, up) in semitones.iter().take(4).enumerate() {
        for (k, time) in [(2 * i + 1, 0.0005), (2 * i + 2, seconds)] {
            settings[format!("level{k}")] = json!(up / STEP as f64);
            settings[format!("time{k}")] = json!(time);
            settings[format!("curve{k}")] = json!(0);
        }
    }
    p.add("stages", "Tune", settings)
}

fn coin(p: &mut Patch) {
    pitch(p);
    let tune = tune(p, &[0.0, 5.0], 0.07);
    let level = p.add(
        "stages",
        "Level",
        json!({
            "count": 4, "sustain": 0, "level1": 0.8, "time1": 0.001, "level2": 0.7,
            "time2": 0.069, "level3": 1, "time3": 0.001, "level4": 0, "time4": 0.7,
            "curve4": 5, "velocity": 0.8,
        }),
    );
    let bell = p.add(
        "harmonic",
        "Bell",
        json!({
            "mode": "Spectrum", "partials": 12, "tilt": 5, "odd_even": 0.8,
            "gated": false, "gain": 1,
        }),
    );
    p.wire(&tune, &bell, port::DETUNE, By::Add, STEP);
    p.wire(&level, &bell, port::GAIN, By::Times, 1.0);
    let velocity = p.velocity();
    p.connect(
        (&velocity, port::OUT),
        (&bell, port::M1),
        By::Add,
        0.3,
        bend::INVERT,
    );
    p.out(&bell, 0.6);
    let sparkle = p.add(
        "particles",
        "Sparkle",
        json!({
            "mode": "Burst", "density": 40, "cluster": 0.1, "pitch": 7500, "spread": 1,
            "ring": 60, "tone": 1, "range": 0.6, "delay": 0.07, "time": 0.4, "gain": 0,
        }),
    );
    p.turn(1, &sparkle, port::GAIN, By::Add, 0.35);
    p.start(1, 0.3);
    p.out(&sparkle, 1.0);
}

fn menu_click(p: &mut Patch) {
    pitch(p);
    let tick = p.add(
        "modal",
        "Tick",
        json!({
            "model": "Wood block", "material": "Plastic", "hardness": 0.25, "decay": 1.4,
            "noise": 0.25, "variation": 0, "width": 0.2,
        }),
    );
    // A soft one is duller.
    let velocity = p.velocity();
    p.wire(&velocity, &tick, port::M1, By::Add, 0.5);
    p.wire(&velocity, &tick, port::M4, By::Add, 0.2);
    rounded(p, &[(&tick, 1.0)], 0.3, 2.0);
}

fn menu_confirm(p: &mut Patch) {
    pitch(p);
    let tune = tune(p, &[0.0, 7.0], 0.085);
    let level = p.add(
        "stages",
        "Level",
        json!({
            "count": 4, "sustain": 0, "level1": 0.7, "time1": 0.002, "level2": 0.25,
            "time2": 0.083, "level3": 1, "time3": 0.002, "level4": 0, "time4": 0.6,
            "curve4": 5, "velocity": 0.7,
        }),
    );
    let bell = p.add(
        "harmonic",
        "Bell",
        json!({
            "mode": "Spectrum", "partials": 6, "tilt": 11, "gated": false, "width": 0.3,
        }),
    );
    p.wire(&tune, &bell, port::DETUNE, By::Add, STEP);
    p.wire(&level, &bell, port::GAIN, By::Times, 1.0);
    let velocity = p.velocity();
    p.connect(
        (&velocity, port::OUT),
        (&bell, port::M1),
        By::Add,
        0.3,
        bend::INVERT,
    );
    p.out(&bell, 0.8);
    p.add(
        "space",
        "",
        json!({"style": "Plate", "decay": 0.8, "mix": 0.12}),
    );
}

fn power_up(p: &mut Patch) {
    pitch(p);
    // Up a chord over two octaves, fourteen notes a second: the notes of the chord,
    // and the octave they are in.
    let notes = |levels: [f64; 3]| levels.map(|up| up / STEP as f64);
    let [a, b, c] = notes([0.0, 4.0, 7.0]);
    let chord = p.add(
        "stages",
        "Chord",
        json!({"mode": "Steps", "on_release": "Play on", "count": 3, "rate": 14, "level1": a, "level2": b, "level3": c}),
    );
    let [a, b, c] = notes([0.0, 12.0, 24.0]);
    let octave = p.add(
        "stages",
        "Octave",
        json!({
            "mode": "Steps", "on_release": "Play on", "count": 3, "rate": 14.0 / 3.0, "level1": a, "level2": b,
            "level3": c,
        }),
    );
    let climb = p.add(
        "harmonic",
        "Climb",
        json!({
            "mode": "Spectrum", "partials": 16, "tilt": 6, "odd_even": 0.6,
            "gated": false, "width": 0.3,
        }),
    );
    for steps in [&chord, &octave] {
        p.wire(steps, &climb, port::DETUNE, By::Add, STEP);
    }
    let run = p.add(
        "stages",
        "Run",
        json!({
            "count": 3, "sustain": 0, "level1": 0.6, "time1": 0.003, "level2": 0.9,
            "time2": 0.42, "curve2": -1, "level3": 0, "time3": 0.02, "velocity": 0.7,
        }),
    );
    p.wire(&run, &climb, port::GAIN, By::Times, 1.0);
    p.out(&climb, 0.5);
    // And there it stays.
    let top = p.add(
        "stages",
        "Top",
        json!({
            "count": 3, "sustain": 0, "level1": 0, "time1": 0.4286, "level2": 1,
            "time2": 0.004, "level3": 0, "time3": 1.1, "curve3": 4, "velocity": 0.7,
        }),
    );
    let velocity = p.velocity();
    for (name, oct, semi, level) in [("Top", 2, 0, 0.42), ("Fifth", 2, 7, 0.28)] {
        let bell = p.add(
            "harmonic",
            name,
            json!({
                "mode": "Spectrum", "partials": 10, "tilt": 7, "shimmer": 0.5,
                "shimmer_rate": 6, "gated": false, "detune_oct": oct,
                "detune_semi": semi, "width": 0.6,
            }),
        );
        p.wire(&top, &bell, port::GAIN, By::Times, 1.0);
        p.connect(
            (&velocity, port::OUT),
            (&bell, port::M1),
            By::Add,
            0.3,
            bend::INVERT,
        );
        p.out(&bell, level);
    }
    p.connect(
        (&velocity, port::OUT),
        (&climb, port::M1),
        By::Add,
        0.3,
        bend::INVERT,
    );
    let sparkle = p.add(
        "particles",
        "Sparkle",
        json!({
            "mode": "Burst", "density": 45, "cluster": 0.1, "pitch": 6500, "spread": 1.6,
            "ring": 80, "tone": 1, "range": 0.6, "delay": 0.42, "time": 0.9, "gain": 0,
        }),
    );
    p.turn(1, &sparkle, port::GAIN, By::Add, 0.2);
    p.start(1, 0.4);
    p.out(&sparkle, 1.0);
    p.add(
        "space",
        "",
        json!({"style": "Plate", "decay": 1.2, "mix": 0.16}),
    );
}

fn fail(p: &mut Patch) {
    pitch(p);
    // Three notes down, and the last one sinks.
    let down = |semitones: f64| -semitones / STEP as f64;
    let tune = p.add(
        "stages",
        "Tune",
        json!({
            "count": 6, "sustain": 0,
            "level1": 0, "time1": 0.15, "level2": down(2.0), "time2": 0.001,
            "level3": down(2.0), "time3": 0.149, "level4": down(6.0), "time4": 0.001,
            "level5": down(6.0), "time5": 0.12, "level6": down(9.0), "time6": 0.45,
            "curve6": -1,
        }),
    );
    let level = p.add(
        "stages",
        "Level",
        json!({
            "count": 7, "sustain": 0, "velocity": 0.7,
            "level1": 0.9, "time1": 0.004, "level2": 0.35, "time2": 0.142,
            "level3": 0.95, "time3": 0.006, "level4": 0.35, "time4": 0.142,
            "level5": 1, "time5": 0.006, "level6": 0.7, "time6": 0.2, "level7": 0,
            "time7": 0.5, "curve7": 2,
        }),
    );
    let voice = p.add(
        "va_oscillator",
        "Voice",
        json!({
            "saw": 0.4, "pulse": 0.8, "pulse_width": 0.3, "unison": 2, "detune": 14,
            "blend": 0.6, "width": 0.4, "drift": 0.1, "velocity": 0, "phase_reset": true,
        }),
    );
    p.wire(&tune, &voice, port::DETUNE, By::Add, STEP);
    let tone = p.add(
        "zdf_filter",
        "Mouth",
        json!({"model": "Ladder 24 dB", "cutoff": 260, "resonance": 0.3, "drive": 0.2}),
    );
    p.pair(&voice, &tone, 1.0);
    p.wire(&level, &tone, port::CUTOFF, By::Add, 0.32);
    p.wire(&level, &tone, port::GAIN, By::Times, 1.0);
    p.out(&tone, 0.9);
}
