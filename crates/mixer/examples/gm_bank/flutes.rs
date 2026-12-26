//! What is blown over an edge, programs 72 to 79: piccolo, flute, recorder, pan pipes, a
//! bottle, a shakuhachi, somebody who whistles and an ocarina.
//!
//! All but the whistle are the `flute` node, a jet of air on a pipe, and differ in what a
//! maker and a player decide: whether the pipe is stopped at the far end, how far the lips are
//! from the edge and how thin they make the jet, from what pitch on the holes let the sound
//! out, and how much air goes before the tone.
//!
//! The numbers were found by laying what the node makes beside notes of a Roland SC-55 and
//! recordings of the instruments over their compass, from the first breath on.

use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId::*;
use serde_json::{json, Value};

pub fn add(bank: &mut Bank) {
    let flute = bank.patch(blown());
    let mut program = |number: u8, (gain, dynamics): (f64, f64), settings: Value| {
        let settings = settings.as_object().expect("settings of the flute");
        let set: Vec<Value> = settings
            .iter()
            .map(|(key, v)| json!(["Flute", key, v]))
            .collect();
        bank.program(
            json!({"program": number, "patch": flute, "gain": gain, "dynamics": dynamics,
            "polyphony": 8, "reverb": 1.2, "vibrato": {"wheel": 0}, "set": set}),
        );
    };
    // Small and high, and tongued: hardly any air goes before it.
    program(
        72,
        (1.077, 0.82),
        json!({"lowest": 74, "breath": 0.7, "velocity": 0.6, "gap": 0.24, "focus": 0.72,
            "aim": 0.28, "holes": 650, "ring": 0.75, "lows": 0.28, "brightness": 0.93,
            "air": 0.14, "hiss": 2340, "chiff": 0.19, "chiff_time": 0.013, "attack": 0.05,
            "tongue": 0.19, "accent": 0.26, "settle": 0.17, "waver": 0.2, "vibrato": 0.25,
            "vibrato_delay": 0.35, "release": 0.06}),
    );
    // A breath, the octave for a moment, then the note. Its low notes are full of overtones,
    // the high ones nearly pure.
    program(
        73,
        (0.86, 0.63),
        json!({"lowest": 60, "breath": 0.7, "velocity": 0.6, "gap": 0.5, "focus": 0.4,
            "aim": 0.79, "holes": 1880, "ring": 0.0, "lows": 0.21, "brightness": 0.1,
            "air": 0.18, "hiss": 4480, "chiff": 0.56, "chiff_time": 0.028, "attack": 0.038,
            "tongue": 0.65, "accent": 0.36, "settle": 0.048, "waver": 0.25, "vibrato": 0.3,
            "vibrato_delay": 0.35, "release": 0.2}),
    );
    // A windway makes the jet, and always the same one: it speaks at once, with a chirp, and
    // has hardly any vibrato. Its high notes are thinner than its low ones.
    program(
        74,
        (0.83, 0.55),
        json!({"lowest": 60, "breath": 0.7, "velocity": 0.6, "gap": 0.61, "focus": 0.99,
            "aim": 0.1, "holes": 300, "ring": 0.74, "lows": 0.62, "brightness": 0.94,
            "air": 0.09, "hiss": 2500, "chiff": 0.45, "chiff_time": 0.038, "attack": 0.017,
            "tongue": 0.67, "accent": 0.12, "settle": 0.067, "waver": 0.2, "vibrato": 0.1,
            "vibrato_delay": 0.5, "release": 0.05, "key_level": -1.3}),
    );
    // Stopped at the end: odd partials. (Its air stays under the tone: more of it is a hiss
    // that a melody does not get rid of.)
    program(
        75,
        (0.717, 0.57),
        json!({"pipe": "Stopped", "lowest": 55, "breath": 0.7, "velocity": 0.6, "gap": 0.2,
            "focus": 0.12, "aim": 0.51, "holes": 2230, "ring": 0.21, "lows": 0.51,
            "brightness": 0.93, "air": 0.1, "hiss": 3970, "chiff": 0.28, "chiff_time": 0.055,
            "attack": 0.017, "tongue": 0.19, "accent": 0.3, "settle": 0.38, "waver": 0.25,
            "vibrato": 0.12, "vibrato_delay": 0.35, "release": 0.06}),
    );
    // A bottle is stopped as well, and has a wide mouth: much air, then a hollow tone.
    program(
        76,
        (0.91, 0.92),
        json!({"pipe": "Stopped", "lowest": 45, "breath": 0.7, "velocity": 0.6, "gap": 0.2,
            "focus": 0.48, "aim": 0.34, "holes": 310, "ring": 0.005, "lows": 0.38,
            "brightness": 0.59, "air": 0.14, "hiss": 2750, "chiff": 0.7, "chiff_time": 0.081,
            "attack": 0.026, "tongue": 0.36, "accent": 0.7, "settle": 0.14, "waver": 0.25,
            "vibrato": 0.12, "vibrato_delay": 0.4, "release": 0.1}),
    );
    // Blown freely over a sharp edge: a breath first, then the note, which is never quite
    // steady, with a slow vibrato from the shaken head.
    program(
        77,
        (0.438, 0.37),
        json!({"lowest": 64, "breath": 0.7, "velocity": 0.6, "gap": 0.36, "focus": 0.33,
            "aim": 0.5, "holes": 1400, "ring": 0.048, "lows": 0.0, "brightness": 0.55,
            "air": 0.22, "hiss": 5730, "chiff": 0.6, "chiff_time": 0.093, "attack": 0.067,
            "tongue": 0.051, "accent": 0.23, "settle": 0.33, "waver": 0.45, "vibrato": 0.45,
            "vibrato_rate": 4.8, "vibrato_delay": 0.4, "release": 0.13}),
    );
    // A vessel with holes: nearly a sine, and there at once.
    program(
        79,
        (1.37, 0.88),
        json!({"pipe": "Stopped", "lowest": 69, "breath": 0.7, "velocity": 0.6, "gap": 0.48,
            "focus": 0.1, "aim": 0.13, "holes": 310, "ring": 0.83, "lows": 0.59,
            "brightness": 0.1, "air": 0.1, "hiss": 3790, "chiff": 0.049, "chiff_time": 0.013,
            "attack": 0.01, "tongue": 0.47, "accent": 0.63, "settle": 0.03, "waver": 0.25,
            "vibrato": 0.12, "vibrato_delay": 0.35, "release": 0.05}),
    );
    let whistle = bank.patch(whistle());
    bank.program(
        json!({"program": 78, "patch": whistle, "gain": 0.3925, "dynamics": 1.0, "polyphony": 8,
            "reverb": 1.2, "vibrato": {"wheel": 0}}),
    );
}

/// Somebody who blows a flute. The breath follows the velocity by itself, and with it the tone
/// and a part of the level: `dynamics` of a program is what is left of it. The wheel is the
/// player's own vibrato, which comes from the belly.
fn blown() -> Patch {
    let mut p = Patch::new("flute");
    let flute = p.add("flute", "Flute", json!({}));
    let velocity = p.velocity();
    // Nobody blows two notes with quite the same force.
    p.set(&velocity, json!({"randomize": 0.06}));
    p.knob(knob::WHEEL, &flute, ModIndex, By::Add, 0.8);
    p.knob(knob::BRIGHTNESS, &flute, ParamMod2, By::Times, 2.0);
    p.knob(knob::BREATH, &flute, ParamMod1, By::Add, 0.25);
    p.out_mono(&flute, 1.0);
    p
}

/// How far the whistler's vibrato goes, in semitones at full depth.
const VIBRATO_PITCH: f32 = 0.35;

/// A vibrato that comes in late, and that the wheel widens.
fn player(p: &mut Patch) -> Node {
    let player = p.add(
        "performance",
        "Player",
        json!({"rate": 5.6, "depth": 0.28, "delay": 0.12, "fade": 0.35, "human": 0.3,
            "key_centre": 72, "key_amount": 0.0}),
    );
    let pitch = p.pitch();
    p.wire(&player, &pitch, DetuneMod, By::Add, VIBRATO_PITCH);
    p.knob(knob::WHEEL, &player, ParamMod1, By::Add, 1.0);
    player
}

/// Air in a cavity with one small hole, which has one resonance and no others: a mouth
/// that whistles. The tone is nearly a sine, with a trace of the octave and the twelfth, more
/// of them when it is blown harder; it slides up into each note. The breath is heard around
/// the note and, darker than the tone, at the lips.
fn whistle() -> Patch {
    let mut p = Patch::new("whistle");
    let player = player(&mut p);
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
