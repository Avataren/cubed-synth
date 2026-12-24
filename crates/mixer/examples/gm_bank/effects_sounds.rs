//! The sound effects, programs 120 to 127, and the GS variations of them: eight
//! patches, each of which is several sounds. Here what they share, winds, water and
//! grains.
//!
//! None of them follows the keyboard all the way: an octave up is a smaller dog, not
//! one twice as fast in every way.

use cubed_dsp::PortId::{self, *};
use serde_json::{json, Value};

use super::super::patch::{knob, By, Node, Patch};
use super::super::Bank;
use super::{filter_knobs, gestures, machines, GRAIN_OCTAVE};

pub(super) const OUT: PortId = AudioOutput0;

pub fn add(bank: &mut Bank) {
    airs(bank);
    grains(bank);
    gestures::add(bank);
    machines::add(bank);
}

/// The settings of a sound, as a bank's `set` lists them.
fn set(nodes: Value) -> Value {
    let mut list = Vec::new();
    for (node, settings) in nodes.as_object().expect("nodes by name") {
        for (key, value) in settings.as_object().expect("settings by name") {
            list.push(json!([node, key, value]));
        }
    }
    Value::Array(list)
}

/// Stages of an envelope: (level, seconds, curve) each.
pub(super) fn stages(list: &[(f64, f64, f64)]) -> Value {
    let mut out = json!({"count": list.len()});
    for (i, (level, time, curve)) in list.iter().enumerate() {
        out[format!("level{}", i + 1)] = json!(level);
        out[format!("time{}", i + 1)] = json!(time);
        out[format!("curve{}", i + 1)] = json!(curve);
    }
    out
}

/// Settings with others over them.
pub(super) fn with(mut settings: Value, more: Value) -> Value {
    let all = settings.as_object_mut().expect("settings");
    all.extend(more.as_object().expect("settings").clone());
    settings
}

/// One program of a patch. `entry` is what it has besides; its `set` is by node.
pub(super) fn sound(
    bank: &mut Bank,
    patch: &str,
    program: u8,
    variation: u8,
    name: &str,
    entry: Value,
) {
    let mut entry = entry;
    entry["program"] = json!(program);
    entry["patch"] = json!(patch);
    if variation > 0 {
        entry["bank"] = json!(variation);
        entry["name"] = json!(name);
    }
    entry["set"] = set(entry["set"].clone());
    if entry.get("polyphony").is_none() {
        entry["polyphony"] = json!(3);
    }
    bank.program(entry);
}

/// The key, held back: the voice moves by four semitones an octave. Its node also
/// gives a wandering and a number of the note's own.
pub(super) fn small_keys(p: &mut Patch, name: &str, settings: Value) -> Node {
    let luck = p.add(
        "performance",
        name,
        json!({"delay": 0, "fade": 0, "human": 1}),
    );
    p.set(&luck, settings);
    let pitch = p.pitch();
    p.connect((&luck, AudioOutput2), (&pitch, DetuneMod), By::Add, -8.0, 0);
    luck
}

/// Two things that spin or rush, driven by one row of stages and shaken by one
/// wandering: a helicopter and its turbine, two winds, the water of a wave and its foam.
fn air() -> Patch {
    let mut p = Patch::new("fx_air");
    let drive = p.add(
        "stages",
        "Drive",
        json!({"count": 1, "sustain": 1, "time1": 0.001}),
    );
    let luck = small_keys(
        &mut p,
        "Luck",
        json!({"shape": "Random curve", "rate": 0.3, "depth": 0}),
    );
    let velocity = p.velocity();
    for name in ["Low", "High"] {
        let rotor = p.add("rotor", name, json!({"speed": 0}));
        p.wire(&drive, &rotor, ParamMod1, By::Add, 1.0);
        p.wire(&luck, &rotor, ParamMod1, By::Swing, 1.0);
        p.connect(
            (&luck, AudioOutput2),
            (&rotor, ParamMod1),
            By::Swing,
            0.12,
            0,
        );
        // Softer is slower too, which is duller.
        p.connect((&velocity, OUT), (&rotor, ParamMod1), By::Swing, -0.25, 1);
        p.knob(knob::BRIGHTNESS, &rotor, ParamMod1, By::Swing, 0.3);
        p.out(&rotor, 1.0);
    }
    p.amp(
        "Amp",
        json!({"attack": 0.05, "decay": 0.0, "sustain": 1, "release": 0.5}),
    );
    p
}

fn airs(bank: &mut Bank) {
    let a = &bank.patch(air());
    // A wave breaks at once, runs back, and the next one is on its way.
    let wave = stages(&[
        (0.75, 0.55, 0.0),
        (0.35, 1.3, 1.5),
        (0.25, 1.6, 0.0),
        (0.95, 0.9, -2.0),
        (0.3, 1.9, 1.5),
    ]);
    sound(
        bank,
        a,
        122,
        0,
        "",
        json!({
            "gain": 1.19, "polyphony": 4, "reverb": 0.8, "chorus": 0.5,
            "set": {
                "Low": {"load": 1, "tone": 0, "jet": 1, "jet_hz": 1000, "boil": 0.3, "inertia": 0.1, "stop": 4, "width": 1, "gain": 0.5},
                "High": {"load": 1, "tone": 0, "jet": 1, "jet_hz": 3600, "boil": 0.3, "inertia": 0.2, "stop": 4, "width": 1, "gain": 0.25},
                "Drive": with(wave, json!({"loop": true, "loop_start": 3, "loop_end": 5})),
                "Luck": {"depth": 0.15, "rate": 0.5},
                "Amp": {"attack": 0.15, "release": 1.2},
            },
        }),
    );
    sound(
        bank,
        a,
        122,
        3,
        "Wind",
        json!({
            "gain": 0.923, "polyphony": 4, "chorus": 0.5,
            "set": {
                "Low": {"load": 0.8, "tone": 0, "jet": 1, "jet_hz": 520, "boil": 0.35, "inertia": 0.3, "stop": 4, "width": 1, "gain": 0.6},
                "High": {"load": 0.8, "tone": 0, "jet": 1, "jet_hz": 1250, "whistle": 0.55, "boil": 0.3, "inertia": 0.2, "stop": 4, "gain": 0.4},
                "Drive": {"level1": 0.6},
                "Luck": {"depth": 0.3, "rate": 0.35},
                "Amp": {"attack": 0.6, "release": 1.2},
            },
        }),
    );
    // Four blades, eleven of them a second; the tail rotor and the turbine whine over them.
    sound(
        bank,
        a,
        125,
        0,
        "",
        json!({
            "gain": 0.724, "chorus": 0.5,
            "set": {
                "Low": {
                    "low": 3, "high": 12, "blades": 4, "tone": 0.55, "sharp": 0.85, "uneven": 0.25, "gear": 0.35, "gear_ratio": 5.6,
                    "jet": 1, "jet_hz": 700, "chop": 1, "boil": 0.2, "load": 0.4, "start": 0.8, "stop": 0.8, "gain": 0.7,
                },
                "High": {
                    "low": 60, "high": 145, "blades": 2, "tone": 0.4, "sharp": 0.7, "uneven": 0.4, "jet": 0.25, "jet_hz": 2800,
                    "start": 0.8, "stop": 0.8, "gain": 0.3,
                },
                "Drive": {"level1": 0.9},
                "Luck": {"depth": 0.06, "rate": 0.4},
                "Amp": {"attack": 0.3, "release": 0.8},
            },
        }),
    );
    let pass = stages(&[
        (0.45, 0.02, 0.0),
        (0.95, 1.8, -3.0),
        (0.55, 0.5, 0.0),
        (0.2, 3.0, 2.0),
    ]);
    sound(
        bank,
        a,
        125,
        7,
        "Jetplane",
        json!({
            "gain": 0.923, "chorus": 0.5, "reverb": 1.3,
            "set": {
                "Low": {"load": 1, "tone": 0, "jet": 1, "jet_hz": 700, "boil": 0.6, "crackle": 0.4, "inertia": 0.1, "stop": 5, "width": 1, "gain": 0.7},
                "High": {
                    "low": 700, "high": 3400, "blades": 24, "tone": 0.15, "sharp": 0.3, "uneven": 0.4, "jet": 0.7, "jet_hz": 3500,
                    "load": 0.7, "inertia": 0.1, "stop": 5, "gain": 0.4,
                },
                "Drive": with(pass, json!({"sustain": 4})),
                "Amp": {"attack": 0.4, "release": 1.5},
            },
        }),
    );
    // Air through the holes of a disc.
    let wail = stages(&[(0.15, 0.001, 0.0), (1.0, 1.4, 2.0), (0.2, 1.6, 1.0)]);
    sound(
        bank,
        a,
        125,
        5,
        "Siren",
        json!({
            "gain": 0.324, "chorus": 0.5,
            "set": {
                "Low": {
                    "low": 380, "high": 1250, "blades": 12, "load": 1, "tone": 0.8, "sharp": 0.8, "uneven": 0.03, "jet": 0.05,
                    "jet_hz": 2500, "inertia": 0.15, "stop": 2, "gain": 0.6,
                },
                "High": {"active": false},
                "Drive": with(wail, json!({"loop": true, "loop_start": 2, "loop_end": 3})),
                "Amp": {"attack": 0.02, "release": 0.3},
            },
        }),
    );
    sound(
        bank,
        a,
        125,
        9,
        "Burst Noise",
        json!({
            "gain": 0.716, "chorus": 0.5,
            "set": {
                "Low": {"load": 1, "tone": 0, "jet": 1, "jet_hz": 1500, "boil": 0.2, "inertia": 0, "stop": 1, "width": 1, "gain": 0.5},
                "High": {"load": 1, "tone": 0, "jet": 1, "jet_hz": 7000, "boil": 0.1, "inertia": 0, "stop": 1, "width": 1, "gain": 0.6},
                "Drive": with(stages(&[(1.0, 0.001, 0.0), (0.0, 1.8, 2.0)]), json!({"sustain": 0})),
                "Amp": {"attack": 0.002, "release": 0.4},
            },
        }),
    );
}

/// Grains near and far, and the wash that many more of them add up to: rain, a
/// stream, hands. The grains end with the key; the wash dies away.
fn grain() -> Patch {
    let mut p = Patch::new("fx_grains");
    let luck = p.add(
        "performance",
        "Luck",
        json!({"delay": 0, "fade": 0, "human": 1, "shape": "Random curve", "rate": 0.7, "depth": 0.2}),
    );
    let velocity = p.velocity();
    for name in ["Far", "Near"] {
        let grains = p.add("particles", name, json!({"width": 1}));
        p.connect(
            (&luck, AudioOutput2),
            (&grains, ParamMod2),
            By::Add,
            GRAIN_OCTAVE * 0.4,
            0,
        );
        p.wire(&luck, &grains, ParamMod1, By::Add, 0.1);
        p.connect((&velocity, OUT), (&grains, ParamMod2), By::Add, -0.1, 1);
        p.knob(knob::BRIGHTNESS, &grains, ParamMod2, By::Add, 0.2);
        p.out(&grains, 1.0);
    }
    let noise = p.add(
        "noise",
        "Noise",
        json!({"is_enabled": true, "noiseType": "White", "gain": 1}),
    );
    let wash = p.add(
        "zdf_filter",
        "Wash",
        json!({"model": "Clean 12 dB", "mode": "Band", "key_track": 0.4}),
    );
    p.pair(&noise, &wash, 1.0);
    p.wire(&velocity, &wash, CutoffMod, By::Add, 0.1);
    // The grains know the velocity by themselves; without this only the wash is left of a soft note.
    p.wire(&velocity, &wash, GainMod, By::Times, 1.0);
    p.wire(&luck, &wash, GainMod, By::Swing, 0.5);
    filter_knobs(&mut p, &wash);
    p.out(&wash, 1.0);
    p.amp(
        "Amp",
        json!({"attack": 0.2, "decay": 0.0, "sustain": 1, "release": 0.6}),
    );
    p
}

fn grains(bank: &mut Bank) {
    let g = &bank.patch(grain());
    // A hall, and the people beside us.
    sound(
        bank,
        g,
        126,
        0,
        "",
        json!({
            "gain": 1.1, "polyphony": 4, "dynamics": 0.6, "chorus": 0.5, "reverb": 1.2,
            "set": {
                "Far": {"density": 500, "cluster": 0.15, "pitch": 1050, "spread": 1.4, "ring": 3, "tone": 0.6, "range": 0.6, "gain": 0.4},
                "Near": {"density": 40, "cluster": 0.1, "pitch": 850, "spread": 1.2, "ring": 4, "tone": 0.6, "range": 0.6, "gain": 0.4},
                "Wash": {"cutoff": 700, "resonance": 0.1, "gain": 0.15},
                "Amp": {"attack": 0.5, "release": 1.2},
            },
        }),
    );
    sound(
        bank,
        g,
        122,
        1,
        "Rain",
        json!({
            "gain": 0.75, "polyphony": 4, "dynamics": 0.6, "chorus": 0.5,
            "set": {
                "Far": {"density": 300, "cluster": 0.1, "pitch": 2600, "spread": 3, "ring": 3, "tone": 0.3, "range": 0.6, "gain": 0.4},
                "Near": {"density": 14, "cluster": 0.2, "pitch": 900, "spread": 2.6, "ring": 30, "tone": 0.95, "glide": 0.4, "range": 0.5, "gain": 0.3},
                "Wash": {"cutoff": 2200, "gain": 0.12},
            },
        }),
    );
    sound(
        bank,
        g,
        122,
        4,
        "Stream",
        json!({
            "gain": 0.767, "polyphony": 4, "dynamics": 0.6, "chorus": 0.5,
            "set": {
                "Far": {"density": 90, "cluster": 0.4, "pitch": 900, "spread": 3, "ring": 9, "tone": 0.9, "glide": 0.8, "gain": 0.3},
                "Near": {"density": 45, "cluster": 0.45, "pitch": 420, "spread": 2.6, "ring": 26, "tone": 1, "glide": 1.1, "range": 0.6, "gain": 0.5},
                "Wash": {"cutoff": 500, "gain": 0.12},
            },
        }),
    );
    sound(
        bank,
        g,
        122,
        5,
        "Bubble",
        json!({
            "gain": 0.596, "polyphony": 4, "dynamics": 0.6, "chorus": 0.5,
            "set": {
                "Far": {"density": 5, "cluster": 0.6, "pitch": 250, "spread": 1.2, "ring": 70, "tone": 1, "glide": 1.4, "range": 0.4, "gain": 0.8},
                "Near": {"density": 11, "cluster": 0.6, "pitch": 450, "spread": 1.5, "ring": 45, "tone": 1, "glide": 1.6, "range": 0.5, "gain": 0.8},
                "Wash": {"active": false},
                "Noise": {"is_enabled": false},
                "Amp": {"attack": 0.0, "release": 0.3},
            },
        }),
    );
    sound(
        bank,
        g,
        124,
        5,
        "Wind Chimes",
        json!({
            "gain": 0.422, "polyphony": 4, "dynamics": 0.6, "reverb": 1.3,
            "set": {
                "Far": {"density": 3, "cluster": 0.7, "pitch": 2300, "spread": 1, "ring": 700, "tone": 1, "range": 0.6, "gain": 0.5},
                "Near": {"density": 6, "cluster": 0.7, "pitch": 1500, "spread": 1, "ring": 1100, "tone": 1, "range": 0.6, "gain": 0.6},
                "Wash": {"active": false},
                "Noise": {"is_enabled": false},
                "Amp": {"attack": 0.0, "release": 2.5},
            },
        }),
    );
}
