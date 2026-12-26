//! Percussive instruments: programs 112 to 119.

use super::drums::{skin, skins};
use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId::*;
use serde_json::{json, Value};

pub fn add(bank: &mut Bank) {
    struck(bank);
    let patch = bank.patch(reverse_cymbal());
    bank.program(json!({"program": 119, "patch": patch, "gain": 0.216, "polyphony": 6}));
}

// ---- What is struck

/// A low-pass that a harder stroke and the brightness knob open: `cutoff` is where it
/// stands for the hardest, at the A below middle C.
fn felt(p: &mut Patch, body: &Node, cutoff: f32, key_track: f32) {
    // In octaves (0.1 each): what the knob adds, 0 to all of it, and the velocity.
    const KNOB: f32 = 0.3;
    const TOUCH: f32 = 0.2;
    let low = cutoff * (-10.0 * (0.5 * KNOB + TOUCH)).exp2();
    let felt = p.add(
        "zdf_filter",
        "Felt",
        json!({"model": "Clean 12 dB", "cutoff": low, "resonance": 0.1, "key_track": key_track}),
    );
    p.pair(body, &felt, 1.0);
    let velocity = p.velocity();
    p.wire(&velocity, &felt, CutoffMod, By::Add, TOUCH);
    p.knob(knob::BRIGHTNESS, &felt, CutoffMod, By::Add, KNOB);
    p.knob(knob::RESONANCE, &felt, ResonanceMod, By::Times, 2.0);
    p.out(&felt, 1.0);
}

/// One stroke on a skin, a block or a shell, with its noise.
fn stroke(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let hit = p.add("percussion", "Hit", settings);
    p.set(&hit, json!({"velocity": 0.0, "vel_tone": 0.8, "gain": 1.0}));
    (p, hit)
}

/// A piece of metal that follows the key.
fn metal(name: &str, settings: Value) -> Patch {
    let mut p = Patch::new(name);
    let plate = p.add("metal", "Metal", settings);
    p.set(
        &plate,
        json!({"keytrack": 1.0, "velocity": 0.0, "vel_tone": 0.55, "gain": 1.0}),
    );
    p.knob(knob::BRIGHTNESS, &plate, ParamMod2, By::Add, 0.5);
    p.out(&plate, 1.0);
    p
}

fn struck(bank: &mut Bank) {
    // A small bell is never quite round: its tones are pairs that beat.
    let bell = bank.patch(metal(
        "tinkle_bell",
        json!({"kind": "Small bell", "size": 1.0, "strike": 0.5, "decay": 4.0, "stick": 0.35,
            "stick_color": 6000.0, "width": 0.3}),
    ));
    strikes(bank, 112, &bell, 0.165, 8);

    let agogo = bank.patch(metal(
        "agogo",
        json!({"kind": "Agogo", "size": 0.5, "strike": 1.0, "decay": 0.7, "stick": 0.4,
            "stick_color": 5000.0, "width": 0.2}),
    ));
    strikes(bank, 113, &agogo, 0.75, 6);

    // The block, the drums and the cymbal have a scale of their own: an octave of keys
    // moves them by a part of one, so that every key gives an instrument that exists.
    let settings = json!({"tone_type": "Wood", "tone_freq": 700.0, "tone_mix": 1.0,
        "tone_decay": 0.17, "sweep": 0.0, "click": 0.15, "click_color": 2000.0,
        "noise_level": 0.5, "noise_color": 2300.0, "noise_decay": 0.12, "drive": 0.04,
        "keytrack": 0.2});
    // But a block follows the key all the way, down to a log that is hollowed out: low
    // ones ring longer and louder.
    let (mut keyed, hit) = stroke("woodblock_keyed", settings.clone());
    felt(&mut keyed, &hit, 11000.0, 0.1);
    let key = keyed.add(
        "performance",
        "Key",
        json!({"key_centre": 62, "key_amount": -1.0, "human": 0.0}),
    );
    keyed.connect((&key, AudioOutput2), (&hit, ParamMod3), By::Add, 0.05, 0);
    keyed.connect((&key, AudioOutput2), (&hit, GainMod), By::Add, 0.08, 0);
    let keyed = bank.patch(keyed);
    bank.program(
        json!({"program": 115, "patch": keyed, "gain": 0.1640, "polyphony": 6,
        "one_shot": true, "set": [
            ["Hit", "tone_type", 0],
            ["Hit", "tone_ratio", 2.19],
            ["Hit", "tone_freq", 422.0],
            ["Hit", "keytrack", 1.0],
            ["Hit", "tone_mix", 0.75],
            ["Hit", "noise_level", 0.6],
            ["Hit", "noise_color", 3400.0],
            ["Hit", "noise_res", 0.5],
            ["Felt", "key_track", 1.0],
        ]}),
    );
    let (mut block, hit) = stroke("woodblock", settings);
    felt(&mut block, &hit, 11000.0, 0.1);
    let block = bank.patch(block);
    more(
        bank,
        115,
        1,
        "Castanets",
        &block,
        0.43,
        json!([
            ["Hit", "tone_freq", 1620.0],
            ["Hit", "tone_decay", 0.03],
            ["Hit", "click", 0.6],
            ["Hit", "click_color", 4000.0],
            ["Hit", "noise_color", 4000.0],
            ["Hit", "noise_decay", 0.02],
            ["Hit", "strikes", 2],
            ["Hit", "strike_gap", 9.0],
            ["Hit", "strike_swell", -0.3],
        ]),
    );

    // A wide, deep skin on a trunk of wood, and the thick sticks on it: it rings for
    // seconds. The keys are as far apart as half a keyboard's.
    let drums = bank.patch(skins("deep_drums").0);
    let taiko = "keytrack=0.5 pitch=79 other_head=1.44 air=0.5 uneven=0.5 overtones=0.65
        position=0.12 decay=5 damping=0.68 punch=0.1 bend=6 bend_time=0.028 hardness=0.25
        slap=0.35 slap_color=380 slap_decay=0.35 click=0.04 click_color=3000
        click_decay=0.006 wires=0 drive=0.3 vel_tone=0.7";
    strikes_with(bank, 116, &drums, 0.418, skin(taiko));
    let set = skin(
        "keytrack=0.5 pitch=62 other_head=1.15 air=0.5 uneven=0.45 overtones=0.75 position=0.32
        decay=2.6 damping=0.35 punch=0.3 bend=2.5 bend_time=0.03 hardness=0.3 slap=0.4
        slap_color=480 slap_decay=0.32 click=0.12 click_color=2000 click_decay=0.03 wires=0
        drive=0.15 vel_tone=0.7",
    );
    more(bank, 116, 1, "Concert Bass Drum", &drums, 0.61, set);

    let tom = "keytrack=0.5 pitch=152 other_head=1.4 air=0.32 uneven=0.4 overtones=0.36
        position=0.13 decay=1.7 damping=0.8 punch=0.1 bend=1.5 bend_time=0.015 hardness=0.55
        slap=0.48 slap_color=2700 slap_decay=0.115 click=0.05 click_color=3300
        click_decay=0.006 wires=0 drive=0.12";
    strikes_with(bank, 117, &drums, 0.405, skin(tom));
    let set = skin(
        "keytrack=0.5 pitch=125 other_head=1.4 air=0.3 uneven=0.42 overtones=0.4 position=0.13
        decay=2.8 damping=0.5 punch=0.1 bend=5 bend_time=0.03 hardness=0.6 slap=0.5
        slap_color=3200 slap_decay=0.17 click=0.1 click_color=3300 click_decay=0.006 wires=0
        drive=0.35",
    );
    more(bank, 117, 1, "Power Tom", &drums, 0.51, set);

    // The six-sided drums of 1981: a pure tone that falls an octave behind a tick of noise.
    let (mut synth, hit) = stroke(
        "synth_drum",
        json!({"tone_type": "Two modes", "tone_ratio": 1.0, "tone_mix": 0.0, "tone_freq": 146.0,
            "tone_decay": 0.85, "sweep": 13.5, "sweep_time": 0.085, "click": 0.3, "click_color": 5000.0,
            "noise_level": 0.3, "noise_color": 3800.0, "noise_decay": 0.06, "drive": 0.27,
            "keytrack": 0.5}),
    );
    felt(&mut synth, &hit, 13000.0, 0.2);
    let synth = bank.patch(synth);
    strikes(bank, 118, &synth, 0.64, 6);
    more(
        bank,
        118,
        1,
        "808 Tom",
        &synth,
        0.7,
        json!([
            ["Hit", "tone_freq", 118.0],
            ["Hit", "tone_decay", 0.8],
            ["Hit", "sweep", 4.0],
            ["Hit", "sweep_time", 0.05],
            ["Hit", "noise_level", 0.06],
            ["Hit", "drive", 0.0],
        ]),
    );
    more(
        bank,
        118,
        2,
        "Electric Percussion",
        &synth,
        0.5,
        json!([
            ["Hit", "tone_freq", 190.0],
            ["Hit", "sweep", 30.0],
            ["Hit", "sweep_time", 0.03],
            ["Hit", "tone_decay", 0.3],
            ["Hit", "noise_level", 0.4],
            ["Hit", "noise_color", 4000.0],
            ["Hit", "noise_decay", 0.18],
        ]),
    );
}

/// A program that rings to its end however short the key is held.
fn strikes(bank: &mut Bank, number: u8, patch: &str, gain: f32, polyphony: u8) {
    bank.program(
        json!({"program": number, "patch": patch, "gain": gain, "polyphony": polyphony,
        "one_shot": true}),
    );
}

/// The same with settings of its own.
fn strikes_with(bank: &mut Bank, number: u8, patch: &str, gain: f32, set: Value) {
    bank.program(
        json!({"program": number, "patch": patch, "gain": gain, "polyphony": 6,
        "one_shot": true, "set": set}),
    );
}

/// A variation: General MIDI 2's number `n`, which has the bank 7 + `n` in GS.
fn more(bank: &mut Bank, number: u8, n: u8, name: &str, patch: &str, gain: f32, set: Value) {
    bank.program(
        json!({"program": number, "bank": 7 + n, "also": [[121, n]], "name": name,
        "patch": patch, "gain": gain, "polyphony": 6, "one_shot": true, "set": set}),
    );
}

/// A cymbal played backwards: it grows for a second or more and is cut off at its
/// loudest, sooner on higher keys, as a tape that runs faster has it.
fn reverse_cymbal() -> Patch {
    let mut p = Patch::new("reverse_cymbal");
    let plate = p.add(
        "metal",
        "Metal",
        json!({"kind": "Crash", "size": 1.0, "swell": 1.5, "decay": 0.2, "stick": 0.0,
            "brightness": 0.68, "play": "Damped", "damp_time": 0.08, "width": 0.6,
            "keytrack": 0.7, "velocity": 0.0, "vel_tone": 0.55, "gain": 1.0}),
    );
    p.knob(knob::BRIGHTNESS, &plate, ParamMod2, By::Add, 0.5);
    // A low key is a slow tape: longer and duller.
    let key = p.add("performance", "Key", json!({"human": 0.0}));
    p.connect((&key, AudioOutput2), (&plate, ParamMod2), By::Add, 0.1, 0);
    p.out(&plate, 1.0);
    p
}
