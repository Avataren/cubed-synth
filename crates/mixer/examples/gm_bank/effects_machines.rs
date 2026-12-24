//! Sound effects of things that strike, turn and burst: steps, a telephone, motors, shots.

use cubed_dsp::PortId::*;
use serde_json::json;

use super::super::patch::{knob, By, Patch};
use super::super::Bank;
use super::sounds::{small_keys, sound, stages, with, OUT};
use super::{filter_knobs, GRAIN_OCTAVE};

pub fn add(bank: &mut Bank) {
    steps(bank);
    phone(bank);
    engines(bank);
    blasts(bank);
}

/// A rhythm of blows, each with a puff of dust: hooves, feet, a heart, an engine's
/// steam, shots.
fn step() -> Patch {
    let mut p = Patch::new("fx_steps");
    let rhythm = p.add(
        "stages",
        "Rhythm",
        json!({"mode": "Steps", "count": 4, "rate": 8, "length": 0.05}),
    );
    // As hard as the step is high.
    let blow = p.add("combine", "Blow", json!({"low": 0}));
    p.wire(&rhythm, &blow, AudioInput0, By::Add, 1.0);
    p.connect(
        (&rhythm, AudioOutput1),
        (&blow, AudioInput1),
        By::Add,
        1.0,
        0,
    );
    let luck = small_keys(
        &mut p,
        "Luck",
        json!({"shape": "Random steps", "rate": 9, "depth": 0.1}),
    );
    let body = p.add(
        "modal",
        "Body",
        json!({"model": "Drum", "strike": 0, "input": 1}),
    );
    p.wire(&blow, &body, AudioInput0, By::Add, 1.0);
    p.wire(&luck, &body, DetuneMod, By::Add, 12.0);
    p.out(&body, 1.0);
    let puff = p.add(
        "combine",
        "Puff",
        json!({"low": 0, "rise": 0.001, "fall": 0.03}),
    );
    p.wire(&rhythm, &puff, AudioInput0, By::Add, 1.0);
    let noise = p.add(
        "noise",
        "Noise",
        json!({"is_enabled": true, "noiseType": "White", "gain": 1}),
    );
    let dust = p.add(
        "zdf_filter",
        "Dust",
        json!({"model": "Clean 12 dB", "cutoff": 1000, "key_track": 0.3}),
    );
    p.pair(&noise, &dust, 1.0);
    p.wire(&puff, &dust, GainMod, By::Times, 1.0);
    p.wire(&luck, &dust, CutoffMod, By::Add, 0.1);
    let velocity = p.velocity();
    p.wire(&velocity, &dust, CutoffMod, By::Add, 0.15);
    p.wire(&velocity, &body, ParamMod4, By::Add, 0.2);
    filter_knobs(&mut p, &dust);
    p.out(&dust, 1.0);
    p.amp(
        "Amp",
        json!({"attack": 0.0, "decay": 0.0, "sustain": 1, "release": 0.2}),
    );
    p
}

fn steps(bank: &mut Bank) {
    let s = &bank.patch(step());
    let rhythm = |rate: f64, levels: &[f64]| {
        let mut out = json!({"count": levels.len(), "rate": rate});
        for (i, level) in levels.iter().enumerate() {
            out[format!("level{}", i + 1)] = json!(level);
        }
        out
    };
    // One blow, or the blow and the latch after it.
    let once = |list: &[(f64, f64, f64)]| with(stages(list), json!({"mode": 0, "sustain": 0}));
    sound(
        bank,
        s,
        123,
        2,
        "Horse Gallop",
        json!({
            "gain": 0.822, "chorus": 0.5,
            "set": {
                "Rhythm": rhythm(9.0, &[0.6, 0.75, 1.0, 0.0]),
                "Body": {"model": 15, "detune_oct": 1, "detune_semi": 0, "decay": 0.7, "brightness": 0.35, "gain": 0.6},
                "Dust": {"cutoff": 350, "gain": 0.3},
                "Luck": {"depth": 0.25},
            },
        }),
    );
    sound(
        bank,
        s,
        126,
        4,
        "Heart Beat",
        json!({
            "gain": 0.543, "chorus": 0.3, "reverb": 0.5,
            "set": {
                "Rhythm": rhythm(3.6, &[1.0, 0.7, 0.0]),
                "Body": {"model": 12, "detune_oct": -2, "detune_semi": -3, "decay": 0.35, "brightness": 0.2, "gain": 0.9},
                "Dust": {"cutoff": 60, "gain": 0.4},
                "Puff": {"rise": 0.02, "fall": 0.05},
                "Luck": {"depth": 0.03},
            },
        }),
    );
    sound(
        bank,
        s,
        126,
        5,
        "Footsteps",
        json!({
            "gain": 0.776, "chorus": 0.5,
            "set": {
                "Rhythm": rhythm(8.0, &[1.0, 0.45, 0.0, 0.0, 0.85, 0.5, 0.0, 0.0]),
                "Body": {"model": 17, "material": 1, "detune_oct": -1, "decay": 0.5, "brightness": 0.35, "gain": 0.5},
                "Dust": {"cutoff": 900, "gain": 0.4},
                "Luck": {"depth": 0.2},
            },
        }),
    );
    let string = once(&[(1.0, 0.0005, 0.0), (0.0, 0.015, 0.0)]);
    sound(
        bank,
        s,
        120,
        2,
        "String Slap",
        json!({
            "gain": 0.661, "one_shot": true, "chorus": 0.5,
            "set": {
                "Rhythm": string,
                "Body": {"model": 19, "detune_oct": -2, "detune_semi": 4, "decay": 0.12, "brightness": 0.6, "gain": 0.6},
                "Puff": {"fall": 0.012},
                "Dust": {"cutoff": 1200, "gain": 0.5},
            },
        }),
    );
    sound(
        bank,
        s,
        121,
        1,
        "Flute Key Click",
        json!({
            "gain": 1.95, "one_shot": true, "chorus": 0.5,
            "set": {
                "Rhythm": once(&[(1.0, 0.0005, 0.0), (0.0, 0.01, 0.0)]),
                "Body": {"model": 15, "detune_oct": 1, "detune_semi": 5, "decay": 0.6, "brightness": 0.45, "gain": 0.6},
                "Puff": {"fall": 0.01},
                "Dust": {"cutoff": 700, "gain": 0.4},
            },
        }),
    );
    // Four strokes of steam a turn, the first the heaviest.
    sound(
        bank,
        s,
        125,
        6,
        "Train",
        json!({
            "gain": 1.07, "chorus": 0.5,
            "set": {
                "Rhythm": with(rhythm(5.0, &[1.0, 0.6, 0.75, 0.6]), json!({"length": 0.35})),
                "Body": {"model": 17, "material": 2, "detune_oct": -1, "decay": 0.15, "brightness": 0.4, "gain": 0.15},
                "Puff": {"rise": 0.02, "fall": 0.06},
                "Dust": {"cutoff": 500, "gain": 0.8},
            },
        }),
    );
    sound(
        bank,
        s,
        127,
        1,
        "Machine Gun",
        json!({
            "gain": 0.389, "chorus": 0.5,
            "set": {
                "Rhythm": rhythm(10.5, &[1.0]),
                "Body": {"model": 12, "detune_oct": -1, "detune_semi": -7, "decay": 0.25, "position": 0.2, "gain": 0.8},
                "Puff": {"fall": 0.022},
                "Dust": {"cutoff": 1500, "gain": 1.2},
                "Luck": {"depth": 0.08},
                "Amp": {"release": 0.35},
            },
        }),
    );
    sound(
        bank,
        s,
        124,
        3,
        "Door",
        json!({
            "gain": 0.871, "one_shot": true, "chorus": 0.5,
            "set": {
                "Rhythm": once(&[(1.0, 0.0005, 0.0), (0.0, 0.02, 0.0), (0.0, 0.07, 0.0), (0.45, 0.0005, 0.0), (0.0, 0.01, 0.0)]),
                "Body": {"model": 17, "material": 1, "detune_oct": -1, "detune_semi": -5, "decay": 1.2, "brightness": 0.4, "gain": 0.7},
                "Puff": {"fall": 0.05},
                "Dust": {"cutoff": 500, "gain": 0.6},
            },
        }),
    );
    sound(
        bank,
        s,
        126,
        3,
        "Punch",
        json!({
            "gain": 0.668, "one_shot": true, "chorus": 0.5,
            "set": {
                "Rhythm": once(&[(1.0, 0.0005, 0.0), (0.0, 0.02, 0.0)]),
                "Body": {"model": 12, "detune_oct": -1, "detune_semi": -4, "decay": 0.25, "brightness": 0.4, "bend": 0, "gain": 0.8},
                "Puff": {"rise": 0.004, "fall": 0.035},
                "Dust": {"cutoff": 900, "gain": 0.9},
            },
        }),
    );
}

/// A clapper between two gongs, for as long as the line is rung.
fn telephone() -> Patch {
    let mut p = Patch::new("fx_telephone");
    let clapper = p.add(
        "stages",
        "Clapper",
        json!({"mode": "Steps", "count": 2, "rate": 38, "level1": 1, "level2": -1}),
    );
    let line = p.add("stages", "Line", json!({}));
    let ring = stages(&[
        (1.0, 0.002, 0.0),
        (1.0, 1.1, 0.0),
        (0.0, 0.002, 0.0),
        (0.0, 1.6, 0.0),
    ]);
    p.set(
        &line,
        with(ring, json!({"loop": true, "loop_start": 1, "loop_end": 4})),
    );
    let strike = p.add("combine", "Strike", json!({}));
    p.connect(
        (&clapper, AudioOutput1),
        (&strike, AudioInput0),
        By::Add,
        1.0,
        0,
    );
    p.wire(&line, &strike, AudioInput1, By::Add, 1.0);
    small_keys(&mut p, "Key", json!({"depth": 0}));
    // No clapper is so even that its strokes add up in one key and cancel in the next.
    let hand = p.add(
        "performance",
        "Uneven",
        json!({"shape": "Random steps", "rate": 19, "delay": 0, "fade": 0}),
    );
    p.wire(&hand, &clapper, ParamMod2, By::Add, 0.005);
    // What the clapper pushes and does not ring stays out.
    let body = p.add(
        "zdf_filter",
        "Body",
        json!({"model": "Clean 24 dB", "mode": "High", "cutoff": 800}),
    );
    p.out(&body, 1.0);
    let velocity = p.velocity();
    for (name, side, oct, semi) in [("Gong", 1.0, 2, 5), ("Other gong", -1.0, 2, 8)] {
        // The side the clapper is on: the other one's strikes are under 0.
        let hit = p.add("combine", &format!("{name} hit"), json!({"low": 0}));
        p.wire(&strike, &hit, AudioInput0, By::Add, side);
        p.wire(&clapper, &hit, AudioInput1, By::Add, 1.0);
        let gong = p.add(
            "modal",
            name,
            json!({
                "model": "Hand bell", "strike": 0, "input": 1, "detune_oct": oct, "detune_semi": semi, "decay": 0.5,
                "brightness": 0.35, "gain": 0.4,
            }),
        );
        p.wire(&hit, &gong, AudioInput0, By::Add, 1.0);
        p.wire(&velocity, &gong, ParamMod4, By::Add, 0.3);
        p.knob(knob::BRIGHTNESS, &gong, ParamMod4, By::Add, 0.2);
        p.pair(&gong, &body, 1.0);
    }
    p.amp(
        "Amp",
        json!({"attack": 0.0, "decay": 0.0, "sustain": 1, "release": 0.8}),
    );
    p
}

fn phone(bank: &mut Bank) {
    let t = &bank.patch(telephone());
    sound(
        bank,
        t,
        124,
        0,
        "",
        json!({"gain": 0.624, "polyphony": 2, "chorus": 0.5, "set": {}}),
    );
}

/// A motor and the road under it.
fn motor() -> Patch {
    let mut p = Patch::new("fx_motor");
    let engine = p.add(
        "engine",
        "Engine",
        json!({"cylinders": 4, "idle": 850, "redline": 6500, "pipe": 2.2, "muffler": 0.3, "rough": 0.35, "load": 0.2}),
    );
    let revs = p.add("stages", "Revs", json!({}));
    p.wire(&revs, &engine, ParamMod1, By::Add, 1.0);
    let foot = p.add("stages", "Throttle", json!({}));
    p.wire(&foot, &engine, ParamMod2, By::Add, 1.0);
    let tone = p.add(
        "zdf_filter",
        "Tone",
        json!({"model": "Clean 12 dB", "cutoff": 1500}),
    );
    p.pair(&engine, &tone, 1.0);
    let road = p.add(
        "rotor",
        "Road",
        json!({"speed": 0, "load": 1, "tone": 0, "jet": 1, "jet_hz": 1500, "boil": 0.3, "inertia": 0.05, "gain": 0}),
    );
    p.wire(&foot, &road, ParamMod1, By::Add, 1.0);
    p.pair(&road, &tone, 1.0);
    p.out(&tone, 1.0);
    let level = p.add(
        "stages",
        "Level",
        json!({"count": 2, "sustain": 1, "level1": 1, "time1": 0.01, "level2": 0, "time2": 0.4}),
    );
    let mixer = p.mixer();
    p.wire(&level, &mixer, GainMod, By::Times, 1.0);
    let key = p.add("performance", "Key", json!({"depth": 0}));
    p.connect((&key, AudioOutput2), (&engine, ParamMod1), By::Add, 0.08, 0);
    // A soft one is far away. The muffler takes little of the tone, so a filter does it.
    let velocity = p.velocity();
    p.wire(&velocity, &tone, CutoffMod, By::Add, 0.3);
    filter_knobs(&mut p, &tone);
    p
}

fn engines(bank: &mut Bank) {
    let m = &bank.patch(motor());
    // It catches, is revved twice and runs on.
    let revs = stages(&[
        (0.0, 0.7, 0.0),
        (0.45, 0.3, 0.0),
        (0.08, 0.7, 2.0),
        (0.6, 0.35, 0.0),
        (0.05, 0.9, 2.0),
        (0.04, 1.5, 0.0),
        (0.05, 1.5, 0.0),
    ]);
    let foot = stages(&[
        (0.2, 0.68, 0.0),
        (0.7, 0.1, 0.0),
        (0.0, 0.25, 0.0),
        (0.8, 0.65, -8.0),
        (0.0, 0.4, 0.0),
        (0.1, 1.5, 0.0),
        (0.1, 1.5, 0.0),
    ]);
    sound(
        bank,
        m,
        125,
        1,
        "Car Engine",
        json!({
            "gain": 1.72, "polyphony": 2, "chorus": 0.5,
            "set": {
                "Engine": {"start": 0.55},
                "Revs": with(revs, json!({"loop": true, "loop_start": 6, "loop_end": 7})),
                "Throttle": with(foot, json!({"loop": true, "loop_start": 6, "loop_end": 7})),
            },
        }),
    );
    // The pitch falls by a third as it goes by.
    let revs = stages(&[
        (0.5, 0.001, 0.0),
        (0.49, 0.9, 0.0),
        (0.37, 0.45, 0.0),
        (0.36, 2.0, 0.0),
    ]);
    let near = stages(&[
        (0.05, 0.02, 0.0),
        (1.0, 1.1, -4.0),
        (0.12, 0.7, 2.0),
        (0.0, 1.5, 1.0),
    ]);
    let foot = stages(&[
        (0.5, 0.001, 0.0),
        (0.9, 1.1, 0.0),
        (0.5, 0.7, 0.0),
        (0.3, 1.5, 0.0),
    ]);
    sound(
        bank,
        m,
        125,
        3,
        "Car Pass",
        json!({
            "gain": 0.996, "polyphony": 2, "one_shot": true, "chorus": 0.5,
            "set": {
                "Engine": {"load": 0},
                "Revs": with(revs, json!({"sustain": 0})),
                "Throttle": with(foot, json!({"sustain": 0})),
                "Road": {"gain": 0.6},
                "Level": with(near, json!({"sustain": 0})),
            },
        }),
    );
}

/// A blast and what falls down after it.
fn blast() -> Patch {
    let mut p = Patch::new("fx_blast");
    let blast = p.add("blast", "Blast", json!({}));
    let key = p.add("performance", "Key", json!({"depth": 0}));
    p.connect((&key, AudioOutput2), (&blast, ParamMod1), By::Add, -0.06, 0);
    let velocity = p.velocity();
    // From further off a shot is duller.
    p.connect((&velocity, OUT), (&blast, ParamMod2), By::Add, 0.4, 1);
    p.knob_down(knob::BRIGHTNESS, &blast, ParamMod2, By::Add, 0.2);
    p.out(&blast, 1.0);
    let debris = p.add(
        "particles",
        "Debris",
        json!({"mode": "Burst", "gain": 0, "width": 1}),
    );
    p.connect(
        (&key, AudioOutput2),
        (&debris, ParamMod2),
        By::Add,
        GRAIN_OCTAVE * 0.4,
        0,
    );
    p.out(&debris, 1.0);
    p
}

fn blasts(bank: &mut Bank) {
    let b = &bank.patch(blast());
    sound(
        bank,
        b,
        127,
        0,
        "",
        json!({
            "gain": 0.624, "polyphony": 4, "one_shot": true, "chorus": 0.5, "dynamics": 0.5,
            "set": {
                "Blast": {
                    "size": 0.2, "blast": 0.7, "blast_ms": 0.8, "crack": 0.4, "body": 1, "bright": 4200, "fall": 0.35, "decay": 1.0,
                    "boil": 0.2, "rumble": 0.35, "rumble_hz": 110, "echoes": 0.15, "drive": 0.8, "variation": 0.3, "gain": 1,
                },
                "Debris": {"active": false},
            },
        }),
    );
    sound(
        bank,
        b,
        122,
        2,
        "Thunder",
        json!({
            "gain": 1.21, "one_shot": true, "chorus": 0.5, "reverb": 1.5, "dynamics": 0.5,
            "set": {
                "Blast": {
                    "size": 0.6, "blast": 0.35, "blast_ms": 10, "crack": 1, "tear": 0.9, "body": 0.7, "bright": 2800, "fall": 0.3,
                    "decay": 2.0, "boil": 0.9, "rumble": 0.9, "rumble_hz": 55, "roll": 1, "echoes": 0.8, "drive": 0.3,
                },
                "Debris": {"active": false},
            },
        }),
    );
    sound(
        bank,
        b,
        127,
        3,
        "Explosion",
        json!({
            "gain": 1.7, "one_shot": true, "chorus": 0.5, "reverb": 1.3, "dynamics": 0.5,
            "set": {
                "Blast": {"size": 0.6, "decay": 1.5, "drive": 0.5, "echoes": 0.35},
                "Debris": {
                    "density": 170, "cluster": 0.2, "pitch": 1300, "spread": 3.5, "ring": 14, "tone": 0.35, "range": 0.6,
                    "bounce": 0.35, "delay": 0.25, "build": 0.6, "time": 2.2, "gain": 0.25,
                },
            },
        }),
    );
    // The blow, and glass.
    sound(
        bank,
        b,
        125,
        4,
        "Car Crash",
        json!({
            "gain": 0.933, "one_shot": true, "chorus": 0.5, "dynamics": 0.5,
            "set": {
                "Blast": {
                    "size": 0.4, "blast": 0.6, "body": 1, "bright": 5000, "decay": 0.7, "boil": 0.9, "rumble": 0.3, "echoes": 0.6,
                    "drive": 0.7, "gain": 0.9,
                },
                "Debris": {
                    "density": 400, "cluster": 0.4, "pitch": 2600, "spread": 4, "ring": 35, "tone": 0.7, "range": 0.6,
                    "bounce": 0.5, "delay": 0.04, "build": 0.25, "time": 1.2, "gain": 0.35,
                },
            },
        }),
    );
}
