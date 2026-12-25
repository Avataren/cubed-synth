//! Pipes and percussive instruments: programs 72 to 79 and 112 to 119.

use super::drums::{skin, skins};
use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId::*;
use serde_json::{json, Value};

pub fn add(bank: &mut Bank) {
    pipes(bank);
    struck(bank);
    let patch = bank.patch(reverse_cymbal());
    bank.program(json!({"program": 119, "patch": patch, "gain": 0.2, "polyphony": 6}));
}

// ---- Pipes

/// How the player's vibrato is shared out: semitones and pressure at full depth.
const VIBRATO_PITCH: f32 = 0.35;
const VIBRATO_PRESSURE: f32 = 0.3;

/// Who blows: a vibrato that comes in late, on the pitch and (as the caller wires it)
/// the breath. The wheel widens it.
fn player(p: &mut Patch) -> Node {
    let player = p.add(
        "performance",
        "Player",
        json!({"rate": 5.2, "depth": 0.3, "delay": 0.35, "fade": 0.6, "human": 0.4,
            "key_centre": 72, "key_amount": 0.0}),
    );
    let pitch = p.pitch();
    p.wire(&player, &pitch, DetuneMod, By::Add, VIBRATO_PITCH);
    p.knob(knob::WHEEL, &player, ParamMod1, By::Add, 1.0);
    player
}

/// An air jet over an edge. Its noise goes through the bore and has the note's pitch;
/// `Puff` is the burst of it when the tongue lets go.
fn pipe() -> Patch {
    let mut p = Patch::new("pipe");
    let player = player(&mut p);
    let jet = p.add(
        "blown_bowed",
        "Jet",
        json!({"model": "Flute", "gain": 1.0, "release": 0.25, "vel_pressure": 0.8}),
    );
    p.wire(&player, &jet, ParamMod1, By::Add, VIBRATO_PRESSURE);
    // The second partial is strong in the low notes and gone in the high ones.
    p.connect((&player, AudioOutput2), (&jet, ParamMod4), By::Add, 0.2, 0);
    let puff = p.add(
        "stages",
        "Puff",
        json!({"count": 2, "sustain": 0, "level1": 1.0, "time1": 0.004, "level2": 0.0,
            "time2": 0.1, "velocity": 0.6, "gain": 0.3}),
    );
    p.wire(&puff, &jet, ParamMod3, By::Add, 1.0);
    p.knob(knob::BRIGHTNESS, &jet, ParamMod2, By::Times, 2.0);
    p.knob(knob::BREATH, &jet, ParamMod1, By::Add, 0.25);
    p.out_mono(&jet, 1.0);
    // The hiss at the lips is not what is heard some steps away.
    p.add("equalizer", "", json!({"high_cut": 7500.0}));
    p
}

/// Air in a cavity with one small hole, which has one resonance and no others: a mouth
/// that whistles. The tone is nearly a sine, with a trace of the octave and the twelfth, more
/// of them when it is blown harder; it slides up into each note. The breath is heard around
/// the note and, darker than the tone, at the lips.
fn whistle() -> Patch {
    let mut p = Patch::new("whistle");
    let player = player(&mut p);
    p.set(
        &player,
        json!({"rate": 5.6, "depth": 0.28, "delay": 0.12, "fade": 0.35, "human": 0.3}),
    );
    let velocity = p.velocity();
    let scoop = p.add(
        "stages",
        "Scoop",
        json!({"count": 4, "sustain": 0, "level1": -1.0, "time1": 0.0005, "level2": -1.0,
            "time2": 0.03, "level3": -0.35, "time3": 0.05, "curve3": 0.0, "level4": 0.0,
            "time4": 0.07, "curve4": 3.0}),
    );
    let pitch = p.pitch();
    p.wire(&scoop, &pitch, DetuneMod, By::Add, 0.8);
    let swell = p.add(
        "envelope",
        "Swell",
        json!({"attack": 0.11, "attackCurve": 1.5, "decay": 0.1, "sustain": 1.0,
            "release": 0.5636, "releaseCurve": -10.0}),
    );
    let tone = p.add(
        "oscillator",
        "Tone",
        json!({"waveform": "Sine", "gain": 0.5987}),
    );
    p.wire(&swell, &tone, GainMod, By::Times, 1.0);
    p.wire(&player, &tone, GainMod, By::Swing, 0.12);
    p.out(&tone, 1.0);
    for (name, semitones, cents, gain) in [("Octave", 0, 0.0, 0.0075), ("Twelfth", 7, 2.0, 0.04215)]
    {
        let partial = p.add(
            "oscillator",
            name,
            json!({"waveform": "Sine", "gain": gain, "detune_oct": 1, "detune_semi": semitones,
                "detune_cents": cents}),
        );
        p.wire(&swell, &partial, GainMod, By::Times, 1.0);
        p.wire(&velocity, &partial, GainMod, By::Times, 1.0);
        p.out(&partial, 1.0);
    }
    let puff = p.add(
        "envelope",
        "Puff",
        json!({"attack": 0.05, "decay": 0.2, "sustain": 0.3, "release": 0.12}),
    );
    let breath = p.add(
        "noise",
        "Breath",
        json!({"is_enabled": true, "noiseType": "White", "gain": 0.2}),
    );
    p.wire(&puff, &breath, GainMod, By::Times, 1.0);
    p.wire(&velocity, &breath, GainMod, By::Times, 1.0);
    let cavity = p.add(
        "zdf_filter",
        "Cavity",
        json!({"model": "Clean 12 dB", "mode": "Band", "cutoff": 220.0, "resonance": 0.6,
            "key_track": 1.0, "gain": 0.16}),
    );
    p.mono(&breath, &cavity, 1.0);
    p.out_mono(&cavity, 1.0);
    let lips = p.add(
        "zdf_filter",
        "Lips",
        json!({"model": "Clean 24 dB", "mode": "Low", "cutoff": 700.0, "resonance": 0.0,
            "key_track": 0.5, "gain": 0.1}),
    );
    p.mono(&breath, &lips, 1.0);
    // An octave either way.
    p.knob(knob::BRIGHTNESS, &lips, CutoffMod, By::Add, 0.2);
    p.out_mono(&lips, 1.0);
    let mixer = p.mixer();
    p.knob(knob::BREATH, &mixer, GainMod, By::Swing, 0.4);
    p
}

fn pipes(bank: &mut Bank) {
    let plain = bank.patch(pipe());
    let hollow = bank.patch(whistle());
    let mut program = |number: u8, patch: &str, gain: f32, set: Value| {
        // Pressure has part of the velocity's level in the jet already.
        let dynamics = if patch == plain { 0.6 } else { 1.0 };
        bank.program(
            json!({"program": number, "patch": patch, "gain": gain, "dynamics": dynamics,
            "polyphony": 8, "reverb": 1.2, "vibrato": {"wheel": 0}, "set": set}),
        );
    };
    program(
        72,
        &plain,
        0.44,
        json!([
            ["Jet", "size", 0.5],
            ["Jet", "pressure", 0.5],
            ["Jet", "position", 0.2],
            ["Jet", "brightness", 0.3],
            ["Jet", "noise", 0.14],
            ["Jet", "bite", 0.2],
            ["Jet", "attack", 0.07],
            ["Jet", "release", 0.28],
            ["Puff", "gain", 0.13],
            ["Player", "key_amount", -0.8],
        ]),
    );
    program(
        73,
        &plain,
        0.4,
        json!([
            ["Jet", "size", 1.0],
            ["Jet", "pressure", 0.54],
            ["Jet", "position", 0.21],
            ["Jet", "brightness", 0.28],
            ["Jet", "noise", 0.15],
            ["Jet", "bite", 0.2],
            ["Jet", "attack", 0.08],
            ["Jet", "release", 0.28],
            ["Puff", "gain", 0.12],
            ["Player", "key_amount", -1.05],
        ]),
    );
    // Tongued, with a chirp and hardly any vibrato.
    program(
        74,
        &plain,
        0.385,
        json!([
            ["Jet", "size", 0.8],
            ["Jet", "pressure", 0.55],
            ["Jet", "position", 0.22],
            ["Jet", "brightness", 0.42],
            ["Jet", "noise", 0.11],
            ["Jet", "bite", 0.4],
            ["Jet", "attack", 0.05],
            ["Jet", "release", 0.15],
            ["Puff", "gain", 0.12],
            ["Puff", "time2", 0.05],
            ["Player", "key_amount", -1.1],
            ["Player", "depth", 0.12],
            ["Player", "delay", 0.5],
        ]),
    );
    // Closed at the end: odd partials only. More air than tone when it starts.
    program(
        75,
        &plain,
        0.36,
        json!([
            ["Jet", "size", 1.0],
            ["Jet", "pressure", 0.58],
            ["Jet", "position", 0.0],
            ["Jet", "brightness", 0.78],
            ["Jet", "noise", 0.18],
            ["Jet", "bite", 0.35],
            ["Jet", "attack", 0.08],
            ["Jet", "release", 0.12],
            ["Puff", "gain", 0.35],
            ["Puff", "time2", 0.09],
            ["Player", "depth", 0.15],
        ]),
    );
    // A bottle is closed at the end as well, and is blown softer.
    program(
        76,
        &plain,
        0.36,
        json!([
            ["Jet", "size", 1.0],
            ["Jet", "pressure", 0.58],
            ["Jet", "position", 0.0],
            ["Jet", "brightness", 0.6],
            ["Jet", "noise", 0.08],
            ["Jet", "bite", 0.35],
            ["Jet", "attack", 0.08],
            ["Jet", "release", 0.12],
            ["Puff", "gain", 0.25],
            ["Puff", "time2", 0.09],
            ["Player", "depth", 0.15],
        ]),
    );
    // Blown hard and unevenly, with a slow, wide vibrato from the shaken head.
    program(
        77,
        &plain,
        0.5,
        json!([
            ["Jet", "size", 1.2],
            ["Jet", "pressure", 0.45],
            ["Jet", "position", 0.15],
            ["Jet", "brightness", 0.18],
            ["Jet", "noise", 0.31],
            ["Jet", "bite", 0.85],
            ["Jet", "attack", 0.08],
            ["Jet", "release", 0.26],
            ["Puff", "gain", 0.55],
            ["Puff", "time2", 0.15],
            ["Player", "key_amount", -0.5],
            ["Player", "depth", 0.7],
            ["Player", "rate", 4.6],
            ["Player", "delay", 0.5],
            ["Player", "human", 0.6],
        ]),
    );
    program(78, &hollow, 0.3925, json!([]));
    program(
        79,
        &plain,
        0.35,
        json!([
            ["Jet", "size", 1.0],
            ["Jet", "pressure", 0.6],
            ["Jet", "position", 0.0],
            ["Jet", "brightness", 0.05],
            ["Jet", "noise", 0.12],
            ["Jet", "bite", 0.3],
            ["Jet", "attack", 0.04],
            ["Jet", "release", 0.2],
            ["Puff", "gain", 0.12],
            ["Player", "depth", 0.2],
        ]),
    );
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

/// One partial of a body: its pitch as a part of the key's, its level (0.75 dB a step
/// under 99), how fast it comes and goes (a DX7's rates: six more are twice as fast),
/// how much a hard stroke adds to it and how much sooner it is over higher up (0 to 7).
struct Ring {
    ratio: f32,
    level: f32,
    rise: u8,
    fall: u8,
    hard: f32,
    key: f32,
}

const fn ring(ratio: f32, level: f32, rise: u8, fall: u8, hard: f32, key: f32) -> Ring {
    Ring {
        ratio,
        level,
        rise,
        fall,
        hard,
        key,
    }
}

/// What the partials over the third lose in high notes, on a DX7's scale.
const HIGH: f32 = -20.0;

/// A body whose few partials are known, each a sine with a swell and a fade of its own.
fn rings(name: &str, partials: [Ring; 6]) -> Patch {
    let mut p = Patch::new(name);
    let mut set = json!({"algorithm": 32, "gain": 1.0, "width": 0.4});
    for (i, r) in partials.into_iter().enumerate() {
        let mut op = |what: &str, value: f32| set[format!("op{}_{what}", i + 1)] = json!(value);
        op("ratio", r.ratio);
        op("level", r.level);
        op("vel", r.hard);
        op("key_rate", r.key);
        op("r1", r.rise as f32);
        op("r2", r.fall as f32);
        op("l2", 0.0);
        // High notes keep their body and lose their glare.
        if r.ratio > 2.5 {
            op("key_break", 72.0);
            op("key_above", HIGH);
        }
        op("r4", r.fall as f32);
    }
    let body = p.add("fm6", "Body", set);
    felt(&mut p, &body, 3500.0, 0.7);
    p
}

/// One stroke on a skin, a block or a shell, with its noise.
fn stroke(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let hit = p.add("percussion", "Hit", settings);
    p.set(&hit, json!({"velocity": 0.0, "vel_tone": 0.8, "gain": 1.0}));
    (p, hit)
}

fn struck(bank: &mut Bank) {
    // A small bell is never quite round: its strongest partials are pairs that beat.
    let bell = bank.patch(rings(
        "tinkle_bell",
        [
            ring(1.0, 98.0, 99, 30, 1.0, 7.0),
            ring(1.0045, 80.0, 99, 30, 1.0, 7.0),
            ring(2.88, 79.0, 99, 33, 2.0, 7.0),
            ring(5.46, 95.0, 99, 36, 2.0, 7.0),
            ring(5.475, 82.0, 99, 36, 2.0, 7.0),
            ring(9.44, 84.0, 99, 36, 3.0, 7.0),
        ],
    ));
    strikes(bank, 112, &bell, 0.9, 8);

    let (mut agogo, hit) = stroke(
        "agogo",
        json!({"tone_type": "Bell", "tone_freq": 440.0, "tone_mix": 0.6, "tone_decay": 0.7, "sweep": 0.0,
            "click": 0.3, "click_color": 8000.0, "noise_level": 0.5, "noise_color": 2800.0,
            "noise_decay": 0.25, "drive": 0.36, "keytrack": 1.0}),
    );
    felt(&mut agogo, &hit, 11000.0, 0.3);
    let agogo = bank.patch(agogo);
    strikes(bank, 113, &agogo, 0.55, 6);

    // The octave and its double are fed by the note and swell after it.
    let pan = bank.patch(rings(
        "steel_drums",
        [
            ring(1.0, 97.0, 99, 40, 1.0, 4.0),
            ring(2.0, 94.0, 72, 31, 1.5, 6.0),
            ring(3.04, 85.0, 87, 34, 2.0, 6.0),
            ring(4.0, 91.0, 58, 33, 2.0, 5.0),
            ring(6.0, 82.0, 76, 28, 3.0, 6.0),
            ring(8.0, 77.0, 99, 45, 3.0, 6.0),
        ],
    ));
    strikes(bank, 114, &pan, 1.04, 10);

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
    more(bank, 116, 1, "Concert Bass Drum", &drums, 0.65, set);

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
    more(bank, 117, 1, "Power Tom", &drums, 0.6, set);

    // The six-sided drums of 1981: a pure tone that falls an octave, and a breath of noise.
    let (mut synth, hit) = stroke(
        "synth_drum",
        json!({"tone_type": "Two modes", "tone_ratio": 1.0, "tone_mix": 0.0, "tone_freq": 146.0,
            "tone_decay": 0.62, "sweep": 13.5, "sweep_time": 0.085, "click": 0.1, "click_color": 3000.0,
            "noise_level": 0.13, "noise_color": 1700.0, "noise_decay": 0.31, "drive": 0.27,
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

/// A cymbal played backwards: it grows for more than a second and is cut off at its
/// loudest, sooner on higher keys.
fn reverse_cymbal() -> Patch {
    let mut p = Patch::new("reverse_cymbal");
    let metal = p.add("percussion", "Metal", json!({
        "tone_level": 0.0, "click": 0.0, "metal_level": 1.0, "metal_type": "Cymbal", "metal_freq": 240.0,
        "metal_spread": 0.63, "metal_damp": 0.37, "metal_color": 1450.0, "play": "Held", "width": 0.6, "keytrack": 0.42,
        "velocity": 0.0, "vel_tone": 0.4, "gain": 1.0}));
    // An octave either way.
    p.knob(knob::BRIGHTNESS, &metal, ParamMod2, By::Add, 0.32);
    p.out(&metal, 1.0);
    let swell = p.amp(
        "Swell",
        json!({"attack": 1.47, "attackCurve": 0.4, "decay": 0.04, "sustain": 0.0, "release": 0.05}),
    );
    // Seconds an octave.
    let key = p.add("performance", "Key", json!({"human": 0.0}));
    p.connect((&key, AudioOutput2), (&swell, AttackMod), By::Add, -0.22, 0);
    p
}
