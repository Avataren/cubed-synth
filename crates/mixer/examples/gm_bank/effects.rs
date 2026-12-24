//! Synth effects and sound effects: programs 96 to 103 and 120 to 127.

use cubed_dsp::PortId::*;
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

#[path = "effects_gestures.rs"]
mod gestures;
#[path = "effects_machines.rs"]
mod machines;
#[path = "effects_sounds.rs"]
mod sounds;

/// What a wire into the pitch of `particles` carries for an octave: its range is from
/// 30 to 14000 Hz.
pub(super) const GRAIN_OCTAVE: f32 = 0.112_786;

pub fn add(bank: &mut Bank) {
    musical(bank);
    sounds::add(bank);
}

fn musical(bank: &mut Bank) {
    let patch = bank.patch(rain());
    bank.program(
        json!({"program": 96, "patch": patch, "gain": 0.916, "polyphony": 8, "reverb": 1.2}),
    );
    let patch = bank.patch(soundtrack());
    bank.program(
        json!({"program": 97, "patch": patch, "gain": 0.544, "polyphony": 8, "reverb": 1.2}),
    );
    let patch = bank.patch(crystal());
    bank.program(
        json!({"program": 98, "patch": patch, "gain": 2.21, "polyphony": 10, "reverb": 1.2}),
    );
    let patch = bank.patch(atmosphere());
    bank.program(
        json!({"program": 99, "patch": patch, "gain": 1.09, "polyphony": 8, "reverb": 1.2}),
    );
    let patch = bank.patch(brightness());
    bank.program(
        json!({"program": 100, "patch": patch, "gain": 0.822, "polyphony": 8, "reverb": 1.2}),
    );
    let patch = bank.patch(goblins());
    bank.program(
        json!({"program": 101, "patch": patch, "gain": 0.473, "polyphony": 8, "reverb": 1.2}),
    );
    let patch = bank.patch(echoes());
    bank.program(
        json!({"program": 102, "patch": patch, "gain": 1.77, "polyphony": 8, "reverb": 1.0}),
    );
    let patch = bank.patch(sci_fi());
    bank.program(
        json!({"program": 103, "patch": patch, "gain": 1.01, "polyphony": 8, "reverb": 1.2}),
    );
}

/// Opens and closes a filter by an octave each way: its own cutoff is an octave
/// under what is heard at rest.
fn filter_knobs(p: &mut Patch, filter: &Node) {
    p.knob(knob::BRIGHTNESS, filter, CutoffMod, By::Add, 0.2);
    p.knob(knob::RESONANCE, filter, ResonanceMod, By::Times, 2.0);
}

/// The warm half of most of these: detuned saws through a filter that a harder note
/// opens further and that closes slowly. `level` is what goes to the mixer.
fn pad(p: &mut Patch, saws: Value, tone: Value, level: f32) -> (Node, Node) {
    let osc = p.add(
        "va_oscillator",
        "Saws",
        json!({"velocity": 0, "unison": 5, "detune": 16, "blend": 0.4, "width": 0.9, "drift": 0.3}),
    );
    p.set(&osc, saws);
    let filter = p.add(
        "zdf_filter",
        "Tone",
        json!({"model": "Clean 12 dB", "key_track": 0.6}),
    );
    p.set(&filter, tone);
    p.pair(&osc, &filter, 1.0);
    let velocity = p.velocity();
    p.wire(&velocity, &filter, CutoffMod, By::Add, 0.15);
    filter_knobs(p, &filter);
    p.out(&filter, level);
    (osc, filter)
}

/// The settings of an FM voice: those that are given, and for each operator its ratio,
/// its detuning in cents, its level, what velocity does to it, and its envelope's
/// rates and levels.
#[allow(clippy::type_complexity)]
fn operators(mut set: Value, ops: [(f64, f64, i32, i32, [i32; 4], [i32; 4]); 6]) -> Value {
    for (i, (ratio, detune, level, velocity, rates, levels)) in ops.into_iter().enumerate() {
        let op = |key: &str| format!("op{}_{key}", i + 1);
        set[op("ratio")] = json!(ratio);
        set[op("detune")] = json!(detune);
        set[op("level")] = json!(level);
        set[op("vel")] = json!(velocity);
        for k in 0..4 {
            set[op(&format!("r{}", k + 1))] = json!(rates[k]);
            set[op(&format!("l{}", k + 1))] = json!(levels[k]);
        }
    }
    set
}

/// Ice rain: a pad that was struck, and drops in tune with it.
fn rain() -> Patch {
    let mut p = Patch::new("fx_rain");
    let (_, filter) = pad(
        &mut p,
        json!({}),
        json!({"cutoff": 150, "resonance": 0.08}),
        1.0,
    );
    let amp = p.amp(
        "Amp",
        json!({"attack": 0.008, "decay": 6.0, "sustain": 0.25, "release": 1.5}),
    );
    p.wire(&amp, &filter, CutoffMod, By::Add, 0.15);
    // Eight a second for four seconds, two octaves up, no two as hard.
    let drops = p.add(
        "percussion",
        "Drops",
        json!({
            "tone_type": "Bell", "tone_freq": 880, "keytrack": 1, "tone_decay": 0.16, "tone_mix": 0.25, "sweep": 0,
            "click": 0.1, "click_color": 6000, "strikes": 32, "strike_gap": 124, "strike_swell": -0.4, "variation": 0.9,
            "width": 0.9, "gain": 0.12,
        }),
    );
    p.knob(knob::BRIGHTNESS, &drops, GainMod, By::Times, 2.0);
    p.out(&drops, 1.0);
    p
}

/// Two choirs of saws a fifth apart that swell and close again.
fn soundtrack() -> Patch {
    let mut p = Patch::new("fx_soundtrack");
    let (_, filter) = pad(
        &mut p,
        json!({"gain": 0.45}),
        json!({"cutoff": 240, "resonance": 0.13}),
        1.0,
    );
    let fifth = p.add(
        "va_oscillator",
        "Fifth",
        json!({
            "velocity": 0, "unison": 3, "detune": 14, "blend": 0.7, "width": 1, "drift": 0.4, "detune_semi": 7,
            "gain": 0.45,
        }),
    );
    p.pair(&fifth, &filter, 1.0);
    let amp = p.amp(
        "Amp",
        json!({"attack": 0.25, "decay": 2.5, "sustain": 0.55, "release": 3.0}),
    );
    p.wire(&amp, &filter, CutoffMod, By::Add, 0.15);
    p
}

/// Two small bells a little apart, of odd partials alone, and a splinter of glass at
/// the start.
fn crystal() -> Patch {
    let mut p = Patch::new("fx_crystal");
    let set = operators(
        json!({"algorithm": 5, "width": 0.7, "mod_depth": 0.8}),
        [
            (1.0, -1.0, 99, 1, [90, 45, 32, 38], [99, 88, 0, 0]),
            (2.0, 0.0, 82, 3, [96, 20, 25, 38], [99, 88, 0, 0]),
            (1.0, 3.0, 92, 1, [90, 36, 28, 36], [99, 88, 0, 0]),
            (6.98, 0.0, 73, 5, [96, 50, 34, 40], [99, 70, 0, 0]),
            (4.0, 4.0, 64, 4, [96, 44, 36, 40], [99, 80, 0, 0]),
            (13.75, 0.0, 86, 5, [96, 60, 45, 45], [99, 60, 0, 0]),
        ],
    );
    let bells = p.add("fm6", "Bells", set);
    p.knob(knob::BRIGHTNESS, &bells, ParamMod1, By::Add, 0.2);
    p.out(&bells, 1.0);
    p
}

/// A nylon string and the air it leaves standing.
fn atmosphere() -> Patch {
    let mut p = Patch::new("fx_atmosphere");
    let string = p.add(
        "string",
        "String",
        json!({
            "position": 0.2, "hardness": 0.4, "damping": 0.45, "decay": 5, "release": 0.5, "body": 0.5, "noise": 0.12,
            "vel_level": 0, "width": 0.6, "gain": 0.45,
        }),
    );
    p.knob(knob::BRIGHTNESS, &string, ParamMod3, By::Add, 0.4);
    p.out(&string, 0.9);
    let (saws, _) = pad(&mut p, json!({}), json!({"cutoff": 280}), 0.8);
    let swell = p.add(
        "envelope",
        "Swell",
        json!({"attack": 0.18, "decay": 5.0, "sustain": 0.5, "release": 2.5}),
    );
    p.wire(&swell, &saws, GainMod, By::Times, 1.0);
    p
}

/// Bright and wide: saws in octaves, no two of them in the same place.
fn brightness() -> Patch {
    let mut p = Patch::new("fx_brightness");
    let (_, filter) = pad(
        &mut p,
        json!({"detune": 24, "width": 1, "blend": 0.6}),
        json!({"cutoff": 220}),
        0.7,
    );
    let octave = p.add(
        "va_oscillator",
        "Octave",
        json!({
            "velocity": 0, "unison": 4, "detune": 16, "width": 1, "blend": 0.9, "drift": 0.5, "detune_oct": 1, "gain": 0.3,
        }),
    );
    p.pair(&octave, &filter, 1.0);
    let amp = p.amp(
        "Amp",
        json!({"attack": 0.03, "decay": 8.0, "sustain": 0.6, "release": 3.2}),
    );
    p.wire(&amp, &filter, CutoffMod, By::Add, 0.2);
    p
}

/// A hollow tone that comes out of the dark, and voices that mutter behind it.
fn goblins() -> Patch {
    let mut p = Patch::new("fx_goblins");
    let tone = p.add(
        "harmonic",
        "Tone",
        json!({
            "mode": "Spectrum", "partials": 2, "tilt": 0, "gated": false, "gain": 0.5,
        }),
    );
    p.out(&tone, 1.0);
    let voice = p.add(
        "va_oscillator",
        "Voice",
        json!({"velocity": 0, "saw": 0.6, "pulse": 0.6, "pulse_width": 0.2, "unison": 3, "detune": 25, "drift": 0.8}),
    );
    let mouth = p.add(
        "zdf_filter",
        "Mouth",
        json!({"model": "Clean 12 dB", "mode": "Band", "cutoff": 650, "resonance": 0.5, "key_track": 0.4, "gain": 1.4}),
    );
    p.mono(&voice, &mouth, 1.0);
    let words = p.add(
        "performance",
        "Words",
        json!({"shape": "Random curve", "rate": 11, "delay": 0, "fade": 0, "human": 1}),
    );
    p.wire(&words, &mouth, CutoffMod, By::Add, 0.13);
    p.wire(&words, &mouth, GainMod, By::Swing, 0.8);
    p.knob(knob::BRIGHTNESS, &mouth, GainMod, By::Times, 2.0);
    let velocity = p.velocity();
    p.wire(&velocity, &mouth, GainMod, By::Times, 1.0);
    p.out(&mouth, 0.4);
    p.amp(
        "Amp",
        json!({"attack": 0.9, "decay": 0.0, "sustain": 1, "release": 2.6}),
    );
    p
}

/// A drop that comes back from left and right.
fn echoes() -> Patch {
    let mut p = Patch::new("fx_echoes");
    let (_, filter) = pad(
        &mut p,
        json!({"saw": 0.8, "triangle": 0.6, "detune": 16}),
        json!({"cutoff": 200, "resonance": 0.3}),
        1.0,
    );
    let drop = p.add(
        "envelope",
        "Drop",
        json!({"attack": 0.004, "decay": 0.3, "sustain": 0.0, "release": 0.3}),
    );
    p.wire(&drop, &filter, CutoffMod, By::Add, 0.35);
    p.amp(
        "Amp",
        json!({"attack": 0.006, "decay": 1.2, "sustain": 0.4, "release": 0.7}),
    );
    p.add(
        "tape_delay",
        "Echo",
        json!({
            "mode": "Digital", "time": 320, "feedback": 0.55, "ping_pong": 1, "wow": 0.1, "drive": 0, "high_cut": 4000,
            "low_cut": 150, "mix": 0.45,
        }),
    );
    p
}

/// A voice from another star: the partials about the ninth ring out of a dark pad.
fn sci_fi() -> Patch {
    let mut p = Patch::new("fx_sci_fi");
    let (saws, filter) = pad(
        &mut p,
        json!({}),
        json!({"cutoff": 150, "resonance": 0.2}),
        0.8,
    );
    let amp = p.amp(
        "Amp",
        json!({"attack": 0.02, "decay": 7.0, "sustain": 0.3, "release": 2.8}),
    );
    p.wire(&amp, &filter, CutoffMod, By::Add, 0.2);
    // Nine times the note, for as long as the cube of the level lasts.
    let star = p.add(
        "zdf_filter",
        "Star",
        json!({"model": "Clean 12 dB", "mode": "Band", "cutoff": 1980, "key_track": 1, "resonance": 0.8, "gain": 0.4}),
    );
    p.mono(&saws, &star, 1.0);
    p.connect((&amp, AudioOutput0), (&star, GainMod), By::Times, 1.0, 3);
    let velocity = p.velocity();
    p.wire(&velocity, &star, GainMod, By::Times, 1.0);
    p.knob(knob::BRIGHTNESS, &star, GainMod, By::Times, 2.0);
    p.out(&star, 1.0);
    p
}
