//! Strings and ensembles: programs 40 to 55.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

/// The `performance` node's vibrato.
const VIBRATO: PortId = PortId::AudioOutput0;

pub fn add(bank: &mut Bank) {
    solo(bank);
    plucked(bank);
    timpani(bank);
    section(bank);
    tremolo(bank);
    synth_strings(bank);
    choir(bank);
    synth_voice(bank);
    orchestra_hit(bank);
}

/// A solo string: the size of its body (1 is a violin), the bow's place (1 is at the
/// bridge) and what else sets it apart.
struct Solo {
    program: u8,
    gain: f32,
    size: f32,
    position: f32,
    brightness: f32,
    /// How the bow presses, and how much more for a hard note.
    pressure: [f32; 2],
    /// Seconds until the bow has the string.
    attack: f32,
    /// How long the string rings when the bow has left it.
    release: f32,
    /// The left hand's vibrato: Hz, and how wide (0.5 is 17 cents to each side).
    rate: f32,
    depth: f32,
    /// How long a bow lasts, in seconds.
    stroke: f32,
    /// How much of the velocity goes into the level; the bow's pressure follows it too.
    dynamics: f32,
}

/// Violin, viola, cello and contrabass: a string under a bow, in a body of wood whose
/// resonances stay where they are while the note and its vibrato move over them.
fn solo(bank: &mut Bank) {
    let mut p = Patch::new("strings_solo");
    let bow = p.add(
        "blown_bowed",
        "Bow",
        json!({"model": "Violin", "body": 1.0, "bite": 0.5, "noise": 0.06}),
    );
    // The left hand: a vibrato that waits until the note is there. The wheel makes it
    // twice as wide.
    let hand = p.add(
        "performance",
        "Hand",
        json!({"delay": 0.16, "fade": 0.35, "human": 0.7, "drift_rate": 0.8}),
    );
    let pitch = p.pitch();
    let sway = (&hand, VIBRATO);
    p.connect(sway, (&pitch, PortId::DetuneMod), By::Add, 0.35, 0);
    p.knob(knob::WHEEL, &hand, PortId::ParamMod1, By::Add, 0.5);
    // The hand shakes the string under the bow as well.
    p.connect(sway, (&bow, PortId::ParamMod1), By::Add, 0.09, 0);
    let velocity = p.velocity();
    p.wire(&velocity, &bow, PortId::ParamMod2, By::Add, 0.45);
    p.knob(knob::BRIGHTNESS, &bow, PortId::ParamMod2, By::Add, 0.6);
    p.out(&bow, 1.0);
    let patch = bank.patch(p);

    #[rustfmt::skip]
    let solos = [
        Solo { program: 40, gain: 0.83, size: 1.0, position: 0.75, brightness: 0.25, pressure: [0.6, 0.7], attack: 0.055, release: 0.4, rate: 5.8, depth: 0.5, stroke: 3.0, dynamics: 0.7 },
        Solo { program: 41, gain: 0.55, size: 1.3, position: 0.7, brightness: 0.17, pressure: [0.6, 0.7], attack: 0.055, release: 0.4, rate: 5.5, depth: 0.45, stroke: 3.0, dynamics: 0.6 },
        Solo { program: 42, gain: 0.455, size: 2.4, position: 0.65, brightness: 0.04, pressure: [0.57, 0.6], attack: 0.06, release: 0.4, rate: 5.3, depth: 0.45, stroke: 3.2, dynamics: 0.5 },
        Solo { program: 43, gain: 0.7, size: 3.6, position: 0.55, brightness: 0.0, pressure: [0.48, 0.5], attack: 0.065, release: 0.4, rate: 4.8, depth: 0.35, stroke: 2.8, dynamics: 0.45 },
    ];
    for s in &solos {
        bank.program(solo_program(s, &patch));
    }
    let slow = Solo {
        gain: 0.8,
        attack: 0.35,
        stroke: 4.5,
        ..solos[0]
    };
    bank.program(variation(solo_program(&slow, &patch), "Slow Violin", 8, 1));
}

fn solo_program(s: &Solo, patch: &str) -> Value {
    json!({"program": s.program, "patch": patch, "gain": s.gain, "dynamics": s.dynamics, "polyphony": 6,
        "vibrato": {"wheel": 0}, "chorus": 0.3, "set": [
        ["Bow", "size", s.size], ["Bow", "position", s.position], ["Bow", "brightness", s.brightness],
        ["Bow", "pressure", s.pressure[0]],
        ["Bow", "vel_pressure", s.pressure[1]], ["Bow", "attack", s.attack], ["Bow", "release", s.release], ["Bow", "stroke", s.stroke],
        ["Hand", "rate", s.rate], ["Hand", "depth", s.depth]]})
}

/// The same program under another name, in the banks of the GS and the GM2 variations.
fn variation(mut program: Value, name: &str, gs: u8, gm2: u8) -> Value {
    program["name"] = json!(name);
    program["bank"] = json!(gs);
    program["also"] = json!([[121, gm2]]);
    program
}

/// Pizzicato: four players a note who pluck almost together, each a little out of tune
/// with the others and in another place, on bodies as large as the note asks for (violins
/// above, double basses at the bottom). And the harp, which is
/// plucked a third of the way along, firmly, and left to ring: a sampled one that is
/// nearly a sine is no example for it, a tune on that sounds muffled.
fn plucked(bank: &mut Bank) {
    // A finger lets go with a snap, the short string dies away by itself (a pizzicato is
    // over before its key is up), and the wood knocks along.
    let pizzicato = json!({"position": 0.28, "hardness": 0.8, "vel_hardness": 0.8, "vel_level": 0.0,
        "damping": 0.55, "decay": 1.2, "decay_key": 0.0, "strings": 4, "spread": 5.0, "scatter": 13.0,
        "stiffness": 0.05, "body": 1.0, "body_type": "Violin", "body_key": 1.0, "knock": 0.4,
        "noise": 1.0, "release": 3.0, "width": 0.9});
    let (mut p, plucked) = strung("strings_pizzicato", pizzicato);
    // The thick strings of the basses lose their highs first.
    let pitch = (&p.pitch(), PortId::GlobalFrequency);
    let damping = PortId::ParamMod2;
    p.connect(pitch, (&plucked, damping), By::Add, -0.0003, 0);
    p.out(&plucked, 1.0);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 45, "patch": patch, "gain": 2.35, "polyphony": 10, "reverb": 1.2,
        "chorus": 0.5}),
    );
    let harp = json!({"position": 0.31, "hardness": 0.67, "vel_hardness": 0.8, "vel_level": 0.0,
        "damping": 0.45, "decay": 8.75, "decay_key": 0.4, "strings": 1, "stiffness": 0.08,
        "noise": 0.3, "body": 0.5, "body_size": 1.02, "knock": 0.17, "release": 8.0, "width": 1.0});
    let mut p = string("strings_harp", harp);
    // Its narrow board gives the low strings little of their fundamental.
    p.add("equalizer", "", json!({"low_cut": 125.0}));
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 46, "patch": patch, "gain": 1.32, "polyphony": 16, "reverb": 1.2,
        "chorus": 0.5}),
    );
}

/// A string under a finger, which plucks nearer to its tip the harder it plays.
fn string(name: &str, settings: Value) -> Patch {
    let (mut p, string) = strung(name, settings);
    p.out(&string, 1.0);
    p
}

/// [`string`] before it goes to the voice's output.
fn strung(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let string = p.add("string", "String", settings);
    let velocity = p.velocity();
    p.wire(&velocity, &string, PortId::ParamMod2, By::Add, -0.25);
    p.knob_down(knob::BRIGHTNESS, &string, PortId::ParamMod2, By::Add, 0.3);
    (p, string)
}

fn timpani(bank: &mut Bank) {
    let mut p = Patch::new("timpani");
    let drum = p.add(
        "modal",
        "Drum",
        json!({"model": "Timpani", "hardness": 0.7, "vel_hardness": 0.8, "vel_level": 0.0,
            "brightness": 0.2, "damping": 0.28, "noise": 0.4, "bend": 0.2, "damper": true,
            "release": 2.5}),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &drum, PortId::ParamMod4, By::Add, 0.35);
    p.knob(knob::BRIGHTNESS, &drum, PortId::ParamMod4, By::Add, 0.3);
    p.out(&drum, 1.0);
    // The felt on the skin, and the many modes of the skin that make no note.
    let skin = p.add(
        "percussion",
        "Skin",
        json!({"tone_level": 0.0, "click": 0.0, "noise_level": 0.8, "noise_filter": "Low pass",
            "noise_color": 790.0, "noise_decay": 1.4, "noise_res": 0.0, "velocity": 0.0,
            "vel_tone": 0.6, "width": 0.8}),
    );
    p.out(&skin, 0.4);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 47, "patch": patch, "gain": 1.45, "polyphony": 6, "chorus": 0.0}),
    );
}

/// Seven players on one note: each a little out of tune by an amount of its own that
/// moves, so that no two moments and no two notes are alike, the hair on the strings
/// (some 26 dB under them: a held chord hisses when it is at 14),
/// and the bodies, which are warm and pass little above 3 kHz until the bow digs in.
/// Gives the node to listen to.
fn players(p: &mut Patch) -> Node {
    let players = p.add(
        "va_oscillator",
        "Players",
        json!({"unison": 7, "detune": 11.0, "blend": 1.0, "width": 1.0, "drift": 1.0, "velocity": 0.0}),
    );
    let hair = p.add(
        "noise",
        "Hair",
        json!({"is_enabled": true, "noiseType": "White", "gain": 0.02}),
    );
    let bodies = p.add(
        "zdf_filter",
        "Bodies",
        json!({"model": "Clean 12 dB", "cutoff": 370.0, "key_track": 0.8}),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &bodies, PortId::CutoffMod, By::Add, 0.2);
    p.knob(knob::BRIGHTNESS, &bodies, PortId::CutoffMod, By::Add, 0.2);
    p.knob(knob::RESONANCE, &bodies, PortId::ResonanceMod, By::Add, 0.4);
    p.pair(&players, &bodies, 1.0);
    p.pair(&hair, &bodies, 1.0);
    bodies
}

/// The string ensembles: one sound, the second with a slow bow.
fn section(bank: &mut Bank) {
    let mut p = Patch::new("strings_section");
    let bodies = players(&mut p);
    p.out(&bodies, 1.0);
    // The hair catches the string before the note is there.
    let bite = p.add(
        "envelope",
        "Bite",
        json!({"attack": 0.01, "decay": 0.25, "sustain": 0.0, "release": 0.1}),
    );
    p.wire(&bite, &bodies, PortId::CutoffMod, By::Add, 0.08);
    let amp = p.amp(
        "Amp",
        json!({"attack": 0.16, "decay": 0.6, "sustain": 0.88, "release": 0.7}),
    );
    // Played hard they speak at once: in 65 ms, against 130 at velocity 40.
    let velocity = p.velocity();
    p.wire(&velocity, &amp, PortId::AttackMod, By::Swing, -0.6);
    let patch = bank.patch(p);
    let program = |number: u8, gain: f32, set: Value| {
        json!({"program": number, "patch": patch, "gain": gain, "polyphony": 12, "reverb": 1.2,
            "chorus": 0.7, "vibrato": {"wheel": 0.6}, "set": set})
    };
    bank.program(program(48, 0.68, json!([])));
    let slow = json!([
        ["Amp", "attack", 0.6],
        ["Amp", "release", 1.1],
        ["Bodies", "cutoff", 330.0]
    ]);
    bank.program(program(49, 0.68, slow));
    // Fewer players near one microphone, on tape.
    let sixties = json!([
        ["Players", "unison", 4],
        ["Players", "detune", 14.0],
        ["Players", "width", 0.4],
        ["Hair", "gain", 0.03],
        ["Bodies", "cutoff", 480.0],
        ["Bodies", "key_track", 0.2],
        ["Amp", "attack", 0.11]
    ]);
    bank.program(variation(program(48, 0.57, sixties), "60s Strings", 8, 2));
}

/// The same section with short strokes, uneven and in every voice at another moment.
fn tremolo(bank: &mut Bank) {
    let mut p = Patch::new("strings_tremolo");
    let bodies = players(&mut p);
    let strokes = p.add(
        "performance",
        "Strokes",
        json!({"shape": "Triangle", "rate": 11.0, "delay": 0.0, "fade": 0.05, "human": 0.5, "retrigger": false}),
    );
    p.wire(&strokes, &bodies, PortId::GainMod, By::Swing, 0.5);
    p.wire(&strokes, &bodies, PortId::CutoffMod, By::Add, 0.03);
    p.out(&bodies, 1.0);
    p.amp(
        "Amp",
        json!({"attack": 0.05, "decay": 0.5, "sustain": 0.9, "release": 0.4}),
    );
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 44, "patch": patch, "gain": 0.65, "polyphony": 12, "reverb": 1.2,
        "chorus": 0.7, "vibrato": {"wheel": 0.6}}),
    );
}

/// The string machine: one oscillator a note, its pulse moving, and a chorus for all.
fn synth_strings(bank: &mut Bank) {
    let mut p = Patch::new("strings_synth");
    let osc = p.add(
        "va_oscillator",
        "Osc",
        json!({"saw": 0.9, "pulse": 0.35, "drift": 0.35, "velocity": 0.0}),
    );
    let lfo = p.add(
        "lfo",
        "Width",
        json!({"frequency": 0.6, "waveform": "Triangle", "phaseSpread": 1.0}),
    );
    p.wire(&lfo, &osc, PortId::ParamMod1, By::Add, 0.3);
    let filter = p.add(
        "zdf_filter",
        "Filter",
        json!({"model": "Clean 12 dB", "cutoff": 400.0, "resonance": 0.08, "key_track": 0.43}),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &filter, PortId::CutoffMod, By::Add, 0.15);
    p.knob(knob::BRIGHTNESS, &filter, PortId::CutoffMod, By::Add, 0.2);
    p.knob(knob::RESONANCE, &filter, PortId::ResonanceMod, By::Add, 0.6);
    p.mono(&osc, &filter, 1.0);
    p.out_mono(&filter, 1.0);
    p.amp(
        "Amp",
        json!({"attack": 0.07, "decay": 0.5, "sustain": 0.9, "release": 1.2}),
    );
    p.add("motion", "", json!({"mode": "Ensemble", "mix": 0.6}));
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 50, "patch": patch, "gain": 0.51, "polyphony": 10, "reverb": 1.2}),
    );
    bank.program(json!({"program": 51, "patch": patch, "gain": 0.5, "polyphony": 10, "reverb": 1.2, "set": [
        ["Osc", "saw", 0.6], ["Osc", "pulse", 0.8], ["Width", "frequency", 0.9], ["Filter", "cutoff", 290.0],
        ["Filter", "key_track", 0.6], ["Amp", "attack", 0.12], ["Amp", "release", 1.5]]}));
    let third = json!({"program": 50, "patch": patch, "gain": 0.5, "polyphony": 10, "reverb": 1.2,
        "set": [["Osc", "pulse", 0.0], ["Filter", "cutoff", 900.0]]});
    bank.program(variation(third, "SynthStrings 3", 8, 1));
}

/// Six singers, each a little out of tune, through formants that stay where they are
/// whatever the note.
fn choir(bank: &mut Bank) {
    let mut p = Patch::new("choir");
    let singers = p.add(
        "va_oscillator",
        "Singers",
        json!({"unison": 6, "detune": 15.0, "blend": 1.0, "width": 1.0, "drift": 1.0, "velocity": 0.0}),
    );
    let throat = p.add(
        "formant",
        "Throat",
        json!({"vowel": 2.3, "voice": 0.42, "resonance": 1.1, "shift": -2.9, "breath": 0.08,
            "variation": 0.5, "width": 0.8}),
    );
    p.pair(&singers, &throat, 1.0);
    // Men below and women above: the throat gets shorter with the note, by a semitone at
    // C3 and 2.5 at C5. The pitch comes in Hz.
    let pitch = (&p.pitch(), PortId::GlobalFrequency);
    p.connect(pitch, (&throat, PortId::ParamMod2), By::Add, 0.0002, 0);
    // Who sings louder opens the mouth, and more goes past it as it is.
    let mix = PortId::ParamMod4;
    let velocity = p.velocity();
    p.wire(&velocity, &throat, PortId::ParamMod1, By::Add, -0.15);
    p.wire(&velocity, &throat, mix, By::Add, -0.15);
    p.knob_down(knob::BRIGHTNESS, &throat, mix, By::Add, 0.2);
    p.knob_down(knob::BRIGHTNESS, &throat, PortId::ParamMod1, By::Add, 0.15);
    p.knob(knob::BRIGHTNESS, &throat, PortId::ParamMod2, By::Add, 0.08);
    p.out(&throat, 1.0);
    p.amp(
        "Amp",
        json!({"attack": 0.13, "decay": 0.5, "sustain": 0.9, "release": 0.8}),
    );
    let patch = bank.patch(p);
    let program = |number: u8, gain: f32, set: Value| {
        json!({"program": number, "patch": patch, "gain": gain, "polyphony": 10, "reverb": 1.3,
            "chorus": 0.7, "vibrato": {"wheel": 0.6}, "set": set})
    };
    bank.program(program(52, 0.64, json!([])));
    // One leads and four follow, with a soft "d" before the "oo".
    let oohs = json!([
        ["Singers", "unison", 5],
        ["Singers", "blend", 0.2],
        ["Singers", "drift", 0.4],
        ["Singers", "saw", 0.75],
        ["Singers", "pulse", 0.55],
        ["Throat", "vowel", 4.0],
        ["Throat", "voice", 0.9],
        ["Throat", "shift", -2.0],
        ["Throat", "resonance", 1.7],
        ["Throat", "breath", 0.07],
        ["Throat", "mix", 0.85],
        ["Amp", "attack", 0.06],
        ["Amp", "decay", 0.35],
        ["Amp", "sustain", 0.72],
        ["Amp", "release", 0.6]
    ]);
    bank.program(program(53, 0.75, oohs));
    let ohs = json!([
        ["Throat", "vowel", 2.9],
        ["Amp", "attack", 0.3],
        ["Amp", "release", 1.2]
    ]);
    bank.program(variation(program(52, 0.77, ohs), "Choir Aahs 2", 32, 1));
    // The mouth closed: little is left above the first formant.
    let hum = json!([
        ["Singers", "unison", 5],
        ["Singers", "blend", 0.5],
        ["Singers", "drift", 0.6],
        ["Throat", "vowel", 4.0],
        ["Throat", "voice", 0.5],
        ["Throat", "shift", -7.0],
        ["Throat", "resonance", 0.7],
        ["Throat", "breath", 0.02],
        ["Amp", "attack", 0.1]
    ]);
    bank.program(variation(program(53, 0.55, hum), "Humming", 8, 1));
}

/// One voice through a mouth that opens with the note.
fn synth_voice(bank: &mut Bank) {
    let mut p = Patch::new("voice_synth");
    let cords = p.add(
        "va_oscillator",
        "Cords",
        json!({"saw": 1.0, "triangle": 0.6, "drift": 0.4, "velocity": 0.0}),
    );
    let throat = p.add(
        "formant",
        "Throat",
        json!({"vowel": 3.3, "voice": 0.85, "variation": 0.2, "width": 1.0, "mix": 0.8}),
    );
    // What goes past the throat is the edge of the sound: little of it when played softly.
    let mix = PortId::ParamMod4;
    let velocity = p.velocity();
    p.wire(&velocity, &throat, PortId::ParamMod1, By::Add, -0.15);
    p.wire(&velocity, &throat, mix, By::Add, -0.35);
    p.knob_down(knob::BRIGHTNESS, &throat, PortId::ParamMod1, By::Add, 0.2);
    p.knob_down(knob::BRIGHTNESS, &throat, mix, By::Add, 0.3);
    p.mono(&cords, &throat, 1.0);
    p.out(&throat, 1.0);
    // From "oo" towards "ah" and a little back, with the level.
    let amp = p.amp(
        "Amp",
        json!({"attack": 0.11, "decay": 0.9, "sustain": 0.8, "release": 0.6}),
    );
    p.wire(&amp, &throat, PortId::ParamMod1, By::Add, -0.25);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 54, "patch": patch, "gain": 0.75, "polyphony": 8, "reverb": 1.2,
        "vibrato": {"rate": 5.2, "depth": 12, "delay": 0.4}}),
    );
}

/// The whole orchestra on one note, in octaves, with the bass drum under it.
fn orchestra_hit(bank: &mut Bank) {
    let mut p = Patch::new("orchestra_hit");
    let tutti = p.add(
        "va_oscillator",
        "Tutti",
        json!({"unison": 4, "detune": 14.0, "blend": 1.0, "width": 0.0, "drift": 1.0, "velocity": 0.0,
            "saw": 1.0, "sub": 1.0}),
    );
    let filter = p.add(
        "zdf_filter",
        "Filter",
        json!({"model": "Clean 12 dB", "cutoff": 300.0, "key_track": 0.4}),
    );
    p.mono(&tutti, &filter, 0.8);
    let velocity = p.velocity();
    p.wire(&velocity, &filter, PortId::CutoffMod, By::Add, 0.2);
    p.knob(knob::BRIGHTNESS, &filter, PortId::CutoffMod, By::Add, 0.2);
    let amp = p.add(
        "envelope",
        "Amp",
        json!({"attack": 0.01, "decay": 2.4, "sustain": 0.0, "release": 0.9}),
    );
    p.wire(&amp, &filter, PortId::CutoffMod, By::Add, 0.2);
    p.wire(&amp, &filter, PortId::GainMod, By::Times, 1.0);
    p.out_mono(&filter, 1.0);
    // Timpani and bass drum: a skin, and what of their noise gets through the band.
    let drums = p.add(
        "percussion",
        "Drums",
        json!({"tone_type": "Skin", "tone_freq": 62.0, "tone_decay": 1.6, "sweep": 4.0, "sweep_time": 0.05,
            "noise_level": 0.55, "noise_filter": "Low pass", "noise_color": 1500.0, "noise_decay": 1.6,
            "click": 0.3, "velocity": 0.0, "width": 0.8}),
    );
    p.out(&drums, 0.7);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 55, "patch": patch, "gain": 1.6, "polyphony": 6, "chorus": 0.3}),
    );
}
