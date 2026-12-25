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

/// A patch of singers who shine by so many dB. Who strikes harder makes them sing with
/// more effort, and so does the brightness, which makes them shine more too; the wheel is
/// their vibrato, each singer's own.
fn singers(name: &str, settings: Value, shine: f64, effort: f64, velocity: f32) -> Patch {
    let mut p = Patch::new(name);
    let people = p.add("singers", "Singers", settings);
    // At rest the brightness brings 0.1 and 6 dB.
    p.set(
        &people,
        json!({"effort": effort - 0.1, "shine": shine - 6.0}),
    );
    let struck = p.velocity();
    p.wire(&struck, &people, PortId::ParamMod2, By::Add, velocity);
    p.knob(knob::BRIGHTNESS, &people, PortId::ParamMod2, By::Add, 0.2);
    p.knob(knob::BRIGHTNESS, &people, PortId::ParamMod4, By::Add, 0.4);
    p.knob(knob::WHEEL, &people, PortId::ParamMod3, By::Add, 0.22);
    p.out(&people, 1.0);
    p
}

/// Four women and four men, wide, on an "ah"; a small group, close, on an "oo".
fn choir(bank: &mut Bank) {
    let patch = bank.patch(singers(
        "choir",
        json!({"singers": 8, "vowel": 2.0, "breath": 0.11, "vibrato": 26.0, "vibrato_rate": 5.5,
            "vibrato_delay": 0.25, "scoop": 0.4, "detune": 14.0, "human": 0.7, "variation": 0.7,
            "attack": 0.06, "stagger": 0.03, "onset": 0.2, "release": 0.6, "width": 1.0}),
        2.0,
        0.1,
        0.7,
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
    bank.program(program(0.615, json!([])));
    let slow = json!([
        ["Singers", "vowel", 2.5],
        ["Singers", "attack", 0.3],
        ["Singers", "release", 1.2]
    ]);
    bank.program(variation(program(0.82, slow), "Choir Aahs 2", 32));
    let patch = bank.patch(singers(
        "voice_oohs",
        json!({"singers": 6, "lead": 0.3, "vowel": 4.0, "breath": 0.27, "vibrato": 18.0,
            "vibrato_rate": 5.4, "vibrato_delay": 0.3, "scoop": 0.25, "detune": 8.0, "human": 0.5, "variation": 0.5,
            "attack": 0.015, "stagger": 0.01, "onset": 0.8, "release": 0.45, "width": 0.7}),
        10.0,
        0.1,
        0.7,
    ));
    let program = |gain: f32, set: Value| {
        json!({"program": 53, "patch": patch, "gain": gain, "polyphony": 10, "reverb": 1.3,
            "chorus": 0.7, "vibrato": {"wheel": 0}, "set": set})
    };
    bank.program(program(0.675, json!([])));
    let hum = json!([
        ["Singers", "vowel", 5.0],
        ["Singers", "shine", -2.0],
        ["Singers", "breath", 0.19],
        ["Singers", "vibrato", 14.0],
        ["Singers", "onset", 0.2],
        ["Singers", "attack", 0.05]
    ]);
    bank.program(variation(program(0.705, hum), "Humming", 8));
}

/// One in front and three who follow, with a throat that goes along with the note: every
/// key has the one round "oo", as no throat could and every synthesizer does.
fn synth_voice(bank: &mut Bank) {
    let patch = bank.patch(singers(
        "voice_synth",
        json!({"singers": 4, "lead": 0.85, "track": 0.9, "vowel": 4.3, "shift": -4.0,
            "resonance": 0.5, "voice": 0.7, "follow": 0.3, "breath": 0.28, "vibrato": 9.0,
            "vibrato_rate": 5.2, "vibrato_delay": 0.4, "scoop": 0.0, "detune": 12.0,
            "human": 0.1, "variation": 0.2, "attack": 0.02, "onset": 0.4,
            "stagger": 0.0, "release": 0.5, "width": 1.0}),
        6.0,
        0.1,
        0.6,
    ));
    bank.program(
        json!({"program": 54, "patch": patch, "gain": 0.71, "polyphony": 8,
        "reverb": 1.2, "vibrato": {"wheel": 0}}),
    );
}

/// One alone, half a singer and half a machine.
fn lead(bank: &mut Bank) {
    let patch = bank.patch(singers(
        "voice_lead",
        json!({"singers": 1, "track": 0.6, "vowel": 3.0, "shift": -2.0, "resonance": 0.7,
            "voice": 0.75, "follow": 0.3, "breath": 0.15, "vibrato": 40.0, "vibrato_rate": 5.4,
            "vibrato_delay": 0.35, "scoop": 0.5, "human": 0.6, "attack": 0.035, "release": 0.3}),
        0.0,
        0.1,
        0.7,
    ));
    bank.program(
        json!({"program": 85, "patch": patch, "gain": 0.96, "polyphony": 8,
        "reverb": 1.1, "vibrato": {"wheel": 0}}),
    );
}

/// A choir that comes in softly and takes its time to go, with a lot of air in it.
fn pad(bank: &mut Bank) {
    let patch = bank.patch(singers(
        "choir_pad",
        json!({"singers": 8, "track": 0.5, "vowel": 2.7, "breath": 0.24, "vibrato": 12.0,
            "detune": 18.0, "human": 0.6, "variation": 0.6, "attack": 0.1, "stagger": 0.04, "release": 1.8,
            "width": 1.0}),
        8.0,
        0.2,
        0.7,
    ));
    let program = |gain: f32| {
        json!({"program": 91, "patch": patch, "gain": gain, "polyphony": 12, "reverb": 1.2,
            "chorus": 0.6, "vibrato": {"wheel": 0}})
    };
    bank.program(program(0.92));
    let mut slow = program(0.93);
    slow["bank"] = json!([121, 1]);
    slow["also"] = json!([]);
    slow["name"] = json!("Pad 4a (itopia)");
    slow["reverb"] = json!(1.0);
    slow["set"] = json!([["Singers", "attack", 0.5], ["Singers", "release", 2.5]]);
    bank.program(slow);
}
