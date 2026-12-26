//! Synthesizer brass: programs 62 and 63, saws through a filter. Brass that is blown is in
//! `brass.rs`, the reeds are in `reeds.rs`.

use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId;
use serde_json::{json, Value};

/// The knobs of a filter. Both add, so that with the knobs at rest the cutoff is
/// `octaves` and the resonance 0.15 above their settings.
fn knobs(p: &mut Patch, tone: &Node, octaves: f32) {
    p.knob(
        knob::BRIGHTNESS,
        tone,
        PortId::CutoffMod,
        By::Add,
        0.2 * octaves,
    );
    p.knob(knob::RESONANCE, tone, PortId::ResonanceMod, By::Add, 0.3);
}

/// Detuned saws through a filter that opens with the attack, and further the harder
/// the note.
fn saws(name: &str, filter: Value) -> Patch {
    let mut p = Patch::new(name);
    let osc = p.add(
        "va_oscillator",
        "Osc",
        json!({"unison": 3, "detune": 20.0, "blend": 0.38, "width": 0.8, "drift": 0.5,
            "phase_reset": true, "velocity": 0.0}),
    );
    let tone = p.add("zdf_filter", "Tone", filter);
    let open = p.add(
        "envelope",
        "Open",
        json!({"attack": 0.025, "decay": 0.3, "sustain": 0.92, "release": 0.3}),
    );
    let velocity = p.velocity();
    p.set(&velocity, json!({"randomize": 0.05}));
    p.wire(&velocity, &open, PortId::ParamMod1, By::Times, 1.0);
    p.wire(&open, &tone, PortId::CutoffMod, By::Add, 0.35);
    knobs(&mut p, &tone, 1.5);
    p.knob(knob::BREATH, &tone, PortId::CutoffMod, By::Add, 0.1);
    p.amp(
        "Amp",
        json!({"attack": 0.035, "decay": 0.3, "sustain": 1.0, "release": 0.2}),
    );
    p.pair(&osc, &tone, 1.0);
    p.out(&tone, 1.0);
    p
}

fn patches(bank: &mut Bank) {
    let low_pass = json!({"model": "Clean 24 dB"});
    bank.patch(saws("brass_synth", low_pass));
}

/// Adds a program, with the settings it changes in its patch node by node.
fn program(bank: &mut Bank, mut entry: Value, changes: Value) {
    let nodes = changes.as_object().expect("nodes and their settings");
    let set = nodes.iter().flat_map(|(node, settings)| {
        let settings = settings.as_object().expect("settings and their values");
        settings.iter().map(move |(key, v)| json!([node, key, v]))
    });
    entry["set"] = set.collect();
    bank.program(entry);
}

pub fn add(bank: &mut Bank) {
    patches(bank);
    brass(bank);
    variations(bank);
}

/// Soft notes are weaker already for being blown with less pressure: `dynamics` leaves
/// that much less of the level to the velocity.
fn brass(bank: &mut Bank) {
    program(
        bank,
        json!({"program": 62, "patch": "brass_synth", "gain": 0.78, "dynamics": 0.9}),
        json!({
            "Osc": {"detune": 8, "blend": 0.3, "pulse": 0.15},
            "Tone": {"cutoff": 240, "key_track": 0.9},
            "Open": {"decay": 0.64, "sustain": 0.75},
            "Amp": {"attack": 0.01, "decay": 0.9, "sustain": 0.65},
        }),
    );
    program(
        bank,
        json!({"program": 63, "patch": "brass_synth", "gain": 0.8, "dynamics": 0.9}),
        json!({
            "Osc": {"detune": 25, "blend": 0.27, "pulse": 0.85},
            "Tone": {"cutoff": 139, "key_track": 0.58},
            "Open": {"attack": 0.045, "decay": 2.8, "sustain": 0.67},
            "Amp": {"attack": 0.025, "sustain": 0.65},
        }),
    );
}

/// What other settings of the same patches are good for, where General Standard has
/// its variations and where General MIDI 2 has them.
fn variations(bank: &mut Bank) {
    let other = |number: u32, gm2: u32, name: &str, patch: &str, gain: f64, cents: f64| {
        json!({"program": number, "bank": 8, "also": [[121, gm2]], "name": name, "patch": patch,
            "gain": gain, "dynamics": 0.9, "vibrato": {"depth": cents, "delay": 0.5}})
    };
    program(
        bank,
        other(62, 3, "Jump Brass", "brass_synth", 0.53, 0.0),
        json!({
            "Osc": {"detune": 12, "blend": 0.6},
            "Tone": {"cutoff": 750, "key_track": 0.6},
            "Open": {"sustain": 0.95},
            "Amp": {"attack": 0.008, "release": 0.12},
        }),
    );
    program(
        bank,
        other(63, 1, "Slow Synth Brass", "brass_synth", 0.56, 0.0),
        json!({
            "Osc": {"detune": 16, "blend": 0.5},
            "Tone": {"cutoff": 240, "resonance": 0.1, "key_track": 0.5},
            "Open": {"attack": 0.35, "decay": 2.0, "sustain": 0.7},
            "Amp": {"attack": 0.08, "release": 0.4},
        }),
    );
}
