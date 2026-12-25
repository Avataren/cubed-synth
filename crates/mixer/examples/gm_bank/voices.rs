//! People: Choir Aahs, Voice Oohs, Synth Voice, the voice lead and the choir pad, with
//! their variations. All of them are the `singers` node: how many there are, what they
//! sing and how carefully.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::patch::{knob, By, Patch};
use super::Bank;

pub fn add(bank: &mut Bank) {
    choir(bank);
    synth_voice(bank);
    lead(bank);
    pad(bank);
}

/// A patch of singers. Who strikes harder makes them sing with more effort, and so does
/// the brightness; the wheel is their vibrato, each singer's own.
fn singers(name: &str, settings: Value, effort: f64, velocity: f32) -> Patch {
    let mut p = Patch::new(name);
    let people = p.add("singers", "Singers", settings);
    // At rest the brightness brings 0.1.
    p.set(&people, json!({"effort": effort - 0.1}));
    let struck = p.velocity();
    p.wire(&struck, &people, PortId::ParamMod2, By::Add, velocity);
    p.knob(knob::BRIGHTNESS, &people, PortId::ParamMod2, By::Add, 0.2);
    p.knob(knob::WHEEL, &people, PortId::ParamMod3, By::Add, 0.5);
    p.out(&people, 1.0);
    p
}

fn choir(bank: &mut Bank) {
    let patch = bank.patch(singers(
        "choir",
        json!({"singers": 8, "vowel": 2.0, "breath": 0.15, "vibrato": 26.0, "vibrato_rate": 5.5,
            "vibrato_delay": 0.25, "scoop": 0.4, "detune": 14.0, "human": 0.7, "variation": 0.7,
            "attack": 0.13, "stagger": 0.05, "release": 0.6, "width": 1.0}),
        0.1,
        0.65,
    ));
    let program = |gain: f32, set: Value| {
        json!({"program": 52, "patch": patch, "gain": gain, "polyphony": 10, "reverb": 1.3,
            "chorus": 0.7, "vibrato": {"wheel": 0}, "set": set})
    };
    let variation = |mut program: Value, name: &str, gs: u8| {
        program["name"] = json!(name);
        program["bank"] = json!(gs);
        program["also"] = json!([[121, 1]]);
        program
    };
    bank.program(program(0.665, json!([])));
    let slow = json!([
        ["Singers", "vowel", 2.5],
        ["Singers", "attack", 0.4],
        ["Singers", "release", 1.2]
    ]);
    bank.program(variation(program(0.80, slow), "Choir Aahs 2", 32));
    let patch = bank.patch(singers(
        "voice_oohs",
        json!({"singers": 6, "lead": 0.3, "vowel": 4.0, "breath": 0.32, "vibrato": 18.0, "vibrato_rate": 5.4,
            "vibrato_delay": 0.3, "scoop": 0.25, "detune": 8.0, "human": 0.5, "variation": 0.5,
            "attack": 0.08, "stagger": 0.03, "release": 0.6, "width": 0.7}),
        0.4,
        0.35,
    ));
    let program = |gain: f32, set: Value| {
        json!({"program": 53, "patch": patch, "gain": gain, "polyphony": 10, "reverb": 1.3,
            "chorus": 0.7, "vibrato": {"wheel": 0}, "set": set})
    };
    bank.program(program(0.56, json!([])));
    let hum = json!([["Singers", "vowel", 5.0], ["Singers", "vibrato", 14.0]]);
    bank.program(variation(program(0.59, hum), "Humming", 8));
}

fn synth_voice(bank: &mut Bank) {
    let patch = bank.patch(singers(
        "voice_synth",
        json!({"singers": 4, "lead": 0.65, "vowel": 3.8, "voice": 0.7, "follow": 0.3, "breath": 0.1,
            "vibrato": 9.0, "vibrato_rate": 5.2, "vibrato_delay": 0.4, "scoop": 0.0, "detune": 12.0,
            "human": 0.1, "variation": 0.2, "resonance": 0.75, "attack": 0.05, "stagger": 0.0,
            "release": 0.7, "width": 1.0}),
        0.4,
        0.35,
    ));
    bank.program(json!({"program": 54, "patch": patch, "gain": 0.68, "polyphony": 8, "reverb": 1.2, "vibrato": {"wheel": 0}}));
}

fn lead(bank: &mut Bank) {
    let patch = bank.patch(singers(
        "voice_lead",
        json!({"singers": 1, "vowel": 2.9, "resonance": 0.8, "voice": 0.75, "follow": 0.3, "breath": 0.15, "vibrato": 40.0, "vibrato_rate": 5.4,
            "vibrato_delay": 0.35, "scoop": 0.5, "human": 0.6, "attack": 0.08, "release": 0.3}),
        0.3,
        0.3,
    ));
    bank.program(json!({"program": 85, "patch": patch, "gain": 0.96, "polyphony": 8, "reverb": 1.1, "vibrato": {"wheel": 0}}));
}

fn pad(bank: &mut Bank) {
    let patch = bank.patch(singers(
        "choir_pad",
        json!({"singers": 8, "vowel": 3.4, "breath": 0.4, "vibrato": 12.0, "detune": 18.0, "human": 0.6, "variation": 0.6,
            "attack": 0.3, "stagger": 0.1, "release": 1.8, "width": 1.0}),
        0.45,
        0.3,
    ));
    let program = |gain: f32, more: Value| {
        let mut entry = json!({"program": 91, "patch": patch, "gain": gain, "polyphony": 12, "reverb": 1.2, "chorus": 0.6, "vibrato": {"wheel": 0}});
        for (key, value) in more.as_object().into_iter().flatten() {
            entry[key] = value.clone();
        }
        entry
    };
    bank.program(program(0.82, json!({})));
    bank.program(program(
        0.86,
        json!({"bank": [121, 1], "also": [], "name": "Pad 4a (itopia)", "reverb": 1.0,
        "set": [["Singers", "attack", 0.8], ["Singers", "release", 2.5]]}),
    ));
}
