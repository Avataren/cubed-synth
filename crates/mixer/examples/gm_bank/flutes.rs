//! What is blown over an edge, programs 72 to 79: piccolo, flute, recorder, pan pipes, a
//! bottle, a shakuhachi, somebody who whistles and an ocarina.
//!
//! All but the recorder and the whistle are the `flute` node, a jet of air on a pipe, and
//! differ in what a maker and a player decide: whether the pipe is stopped at the far end, how
//! far the lips are from the edge and how thin they make the jet, from what pitch on the holes
//! let the sound out, and how much air goes before the tone.
//!
//! The numbers were found by laying what the node makes beside notes of a Roland SC-55 and
//! recordings of the instruments over their compass, from the first breath on.

use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId::*;
use serde_json::{json, Value};

pub fn add(bank: &mut Bank) {
    let flute = bank.patch(blown("flute"));
    let bottle = bank.patch(blown("flute_bottle"));
    let mut program = |number: u8, (gain, dynamics): (f64, f64), settings: Value| {
        let settings = settings.as_object().expect("settings of the flute");
        let mut set: Vec<Value> = settings
            .iter()
            .map(|(key, v)| json!(["Flute", key, v]))
            .collect();
        let mut entry = json!({"program": number, "gain": gain, "dynamics": dynamics,
            "polyphony": 8, "reverb": 1.2, "vibrato": {"wheel": 0}});
        // (A bottle has a name of its own, as no two of its puffs are alike: what plays notes from
        // memory keeps more of them.)
        let patch = if number == 76 { &bottle } else { &flute };
        entry["patch"] = json!(patch);
        // A line of notes is played in one breath, and its colour goes with it. (Each note of
        // pan pipes has a pipe of its own, and the others are seldom played so.)
        if matches!(number, 72 | 73) {
            entry["line"] = json!(13);
            set.push(json!(["Flute", "follow", 1]));
        }
        entry["set"] = json!(set);
        bank.program(entry);
    };
    // Small and high, and tongued: hardly any air goes before it.
    program(
        72,
        (0.960, 0.91),
        json!({"lowest": 74, "breath": 0.7, "velocity": 0.27, "gap": 0.21, "focus": 0.59,
            "aim": 0.22, "purer": 0.003, "holes": 330, "ring": 0.78, "lows": 0.27,
            "brightness": 0.44, "air": 0.23, "hiss": 4800, "chiff": 0.22, "chiff_time": 0.013,
            "attack": 0.019, "tongue": 0.011, "accent": 0.19, "settle": 0.21, "scoop": -8.5,
            "waver": 0.2, "vibrato": 0.25, "vibrato_delay": 0.35, "release": 0.041}),
    );
    // A breath, the octave for a moment, then the note. Its low notes are full of overtones,
    // the high ones nearly pure.
    program(
        73,
        (1.010, 0.67),
        json!({"lowest": 60, "breath": 0.7, "velocity": 0.69, "gap": 0.47, "focus": 0.31,
            "aim": 0.58, "purer": 0.39, "holes": 3010, "ring": 0.61, "lows": 0.065,
            "brightness": 0.05, "air": 0.35, "hiss": 9000, "beside": 0.2, "chiff": 0.37,
            "chiff_time": 0.011, "attack": 0.025, "tongue": 0.25, "accent": 0.16,
            "settle": 0.04, "scoop": -5, "waver": 0.25, "vibrato": 0.3, "vibrato_delay": 0.35,
            "release": 0.25}),
    );
    // Stopped at the end: odd partials. (Its air stays under the tone: more of it is a hiss
    // that a melody does not get rid of.)
    program(
        75,
        (1.305, 0.71),
        json!({"pipe": "Stopped", "lowest": 55, "breath": 0.7, "velocity": 0.62, "gap": 0.16,
            "focus": 0.042, "aim": 0.48, "purer": 0.31, "holes": 2360, "ring": 0.28,
            "lows": 0.79, "brightness": 1.0, "air": 0.13, "hiss": 7000, "chiff": 0.26,
            "chiff_time": 0.082, "attack": 0.012, "tongue": 0.31, "accent": 0.22, "settle": 0.5,
            "scoop": 54, "waver": 0.25, "vibrato": 0.12, "vibrato_delay": 0.35, "release": 0.04}),
    );
    // A bottle is stopped as well, and has a wide mouth. Its next resonance is no partial of the
    // note: the breath rings there for a moment, out of tune, and then the hollow tone stands.
    program(
        76,
        (1.437, 0.55),
        json!({"pipe": "Stopped", "lowest": 45, "breath": 0.426, "velocity": 0.731, "gap": 0.05, "focus": 0.349,
            "aim": 0.0247, "purer": -0.232, "holes": 200, "ring": 0, "lows": 0.966, "brightness": 0.721, "air": 0.0601,
            "hiss": 300, "beside": 0, "chiff": 0.869, "chiff_time": 0.0501, "attack": 0.0587, "tongue": 0.419,
            "accent": 0.254, "settle": 0.564, "scoop": -21.1, "puff": 0.707, "puff_pitch": 3.5, "puff_time": 0.15,
            "key_level": 1.02, "waver": 0.25, "vibrato": 0.12, "vibrato_delay": 0.4, "release": 0.0981}),
    );
    // Blown freely over a sharp edge: a breath first, then the note, which is never quite
    // steady, with a slow vibrato from the shaken head.
    program(
        77,
        (0.900, 0.77),
        json!({"lowest": 64, "breath": 0.7, "velocity": 0.35, "gap": 0.34, "focus": 0.28,
            "aim": 0.66, "purer": 1.0, "holes": 3390, "ring": 0.45, "lows": 0.9,
            "brightness": 0.67, "air": 0.23, "hiss": 3200, "beside": 0.35, "chiff": 0.54,
            "chiff_time": 0.11, "attack": 0.026, "tongue": 0.19, "accent": 0.086,
            "settle": 0.15, "scoop": 19.2, "waver": 0.45, "vibrato": 0.45, "vibrato_rate": 4.8,
            "vibrato_delay": 0.4, "release": 0.19}),
    );
    // A vessel with holes: nearly a sine, and there at once.
    program(
        79,
        (1.280, 0.75),
        json!({"pipe": "Stopped", "lowest": 69, "breath": 0.7, "velocity": 0.55, "gap": 0.52,
            "focus": 0.041, "aim": 0.056, "purer": 0.74, "holes": 270, "ring": 0.95,
            "lows": 0.42, "brightness": 0.05, "air": 0.12, "hiss": 3080, "chiff": 0.13,
            "chiff_time": 0.024, "attack": 0.009, "tongue": 0.35, "accent": 0.31,
            "settle": 0.041, "scoop": 14, "waver": 0.25, "vibrato": 0.12, "vibrato_delay": 0.35,
            "release": 0.04}),
    );
    recorder(bank);
    let whistle = bank.patch(whistle());
    bank.program(
        json!({"program": 78, "patch": whistle, "gain": 0.3925, "dynamics": 1.0, "polyphony": 8,
            "reverb": 1.2, "vibrato": {"wheel": 0}}),
    );
}

/// Somebody who blows a flute. The breath follows the velocity by itself, and with it the tone
/// and a part of the level: `dynamics` of a program is what is left of it. The wheel is the
/// player's own vibrato, which comes from the belly.
fn blown(name: &str) -> Patch {
    let mut p = Patch::new(name);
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

/// The recorder stays the jet of `blown_bowed`: a windway leaves a player little to decide, and
/// the `flute` node came no nearer to it in songs. It is tongued, with a chirp and hardly any
/// vibrato, and an equalizer takes the edge off its middle.
fn recorder(bank: &mut Bank) {
    let pipe = bank.patch(pipe());
    bank.program(
        json!({"program": 74, "patch": pipe, "gain": 0.3353, "dynamics": 0.6, "polyphony": 8,
        "line": 9, "reverb": 1.2, "vibrato": {"wheel": 0}, "set": [
            ["Jet", "position", 0.055],
            ["Jet", "attack", 0.035],
            ["Jet", "release", 0.02],
            ["Jet", "noise", 0.05],
            ["Jet", "body", 0.02],
            ["Jet", "size", 1.2],
            ["Jet", "pressure", 1.0],
            ["Jet", "brightness", 0.86],
            ["Jet", "bite", 0.3],
            ["Jet", "gain", 0.5317],
            ["Puff", "gain", 0.0],
            ["Puff", "time2", 0.05],
            ["Puff", "time_scale", 0.3985],
            ["Player", "depth", 0.12],
            ["Player", "delay", 0.5],
            ["Player", "key_amount", 0.18],
            ["Equalizer", "low_freq", 350.0],
            ["Equalizer", "low_gain", 2.0],
            ["Equalizer", "mid1_freq", 2200.0],
            ["Equalizer", "mid1_gain", -5.5],
            ["Equalizer", "mid1_q", 0.85],
            ["Equalizer", "high_freq", 6000.0],
            ["Equalizer", "high_gain", 5.5],
        ]}),
    );
}

/// How the player's vibrato is shared out: semitones and pressure at full depth.
const VIBRATO_PITCH: f32 = 0.35;
const VIBRATO_PRESSURE: f32 = 0.3;

/// Who blows: a vibrato that comes in late, on the pitch and (as the caller wires it) the
/// breath. The wheel widens it.
fn player(p: &mut Patch, settings: Value) -> Node {
    let player = p.add(
        "performance",
        "Player",
        json!({"key_centre": 72, "key_amount": 0.0}),
    );
    p.set(&player, settings);
    let pitch = p.pitch();
    p.wire(&player, &pitch, DetuneMod, By::Add, VIBRATO_PITCH);
    p.knob(knob::WHEEL, &player, ParamMod1, By::Add, 1.0);
    player
}

/// An air jet over an edge. Its noise goes through the bore and has the note's pitch;
/// `Puff` is the burst of it when the tongue lets go.
fn pipe() -> Patch {
    let mut p = Patch::new("pipe");
    let player = player(
        &mut p,
        json!({"rate": 5.2, "depth": 0.3, "delay": 0.35, "fade": 0.6, "human": 0.4}),
    );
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
    let player = player(
        &mut p,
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
