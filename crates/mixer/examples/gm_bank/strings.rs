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
    /// How it bites into the string. (On a thick one, a short stroke is little but the bite.)
    bite: f32,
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
        json!({"model": "Violin", "body": 1.0, "noise": 0.06}),
    );
    // The left hand: a vibrato that waits until the note is there. The wheel makes it
    // more than twice as wide.
    let hand = p.add(
        "performance",
        "Hand",
        json!({"delay": 0.16, "fade": 0.35, "human": 0.7, "drift_rate": 0.8}),
    );
    let pitch = p.pitch();
    let sway = (&hand, VIBRATO);
    p.connect(sway, (&pitch, PortId::DetuneMod), By::Add, 0.35, 0);
    p.knob(knob::WHEEL, &hand, PortId::ParamMod1, By::Add, 0.65);
    // The hand shakes the string under the bow as well.
    p.connect(sway, (&bow, PortId::ParamMod1), By::Add, 0.09, 0);
    let velocity = p.velocity();
    p.wire(&velocity, &bow, PortId::ParamMod2, By::Add, 0.45);
    p.knob(knob::BRIGHTNESS, &bow, PortId::ParamMod2, By::Add, 0.6);
    p.out(&bow, 1.0);
    let patch = bank.patch(p);

    #[rustfmt::skip]
    let solos = [
        Solo { program: 40, gain: 0.83, size: 1.0, position: 0.75, brightness: 0.25, pressure: [0.6, 0.7], attack: 0.055, release: 0.4, rate: 5.8, depth: 0.5, stroke: 3.0, bite: 0.5, dynamics: 0.7 },
        Solo { program: 41, gain: 0.55, size: 1.3, position: 0.7, brightness: 0.13, pressure: [0.6, 0.7], attack: 0.055, release: 0.4, rate: 5.5, depth: 0.45, stroke: 3.0, bite: 0.5, dynamics: 0.6 },
        Solo { program: 42, gain: 0.475, size: 2.4, position: 0.65, brightness: 0.09, pressure: [0.57, 0.6], attack: 0.06, release: 0.4, rate: 5.3, depth: 0.45, stroke: 3.2, bite: 0.5, dynamics: 0.5 },
        Solo { program: 43, gain: 0.79, size: 3.6, position: 0.45, brightness: 0.02, pressure: [0.48, 0.5], attack: 0.045, release: 0.4, rate: 4.8, depth: 0.35, stroke: 2.8, bite: 0.2, dynamics: 0.45 },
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
        ["Bow", "vel_pressure", s.pressure[1]], ["Bow", "attack", s.attack], ["Bow", "release", s.release], ["Bow", "stroke", s.stroke], ["Bow", "bite", s.bite],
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
    let pizzicato = json!({"position": 0.22, "hardness": 0.8, "vel_hardness": 0.8, "vel_level": 0.0,
        "damping": 0.55, "decay": 1.2, "decay_key": 0.0, "strings": 4, "spread": 5.0, "scatter": 13.0,
        "stiffness": 0.05, "body": 1.0, "body_type": "Violin", "body_key": 1.0, "knock": 0.4,
        "noise": 1.0, "release": 3.0, "width": 0.9});
    let (mut p, plucked) = strung("strings_pizzicato", pizzicato);
    // The thick strings of the basses lose their highs first.
    let pitch = (&p.pitch(), PortId::GlobalFrequency);
    let damping = PortId::ParamMod2;
    p.connect(pitch, (&plucked, damping), By::Add, -0.0004, 0);
    // And they are plucked with no more force than the thin ones.
    p.connect(pitch, (&plucked, PortId::GainMod), By::Add, 0.00015, 0);
    p.out(&plucked, 1.0);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 45, "patch": patch, "gain": 2.2, "polyphony": 10, "reverb": 1.2,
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

/// A section of players, all over the program's range: the bow's hair is in it, no noise
/// beside it. The wheel makes the vibrato wider.
fn players(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let players = p.add("section", "Players", settings);
    p.set(
        &players,
        json!({"velocity": 0.0, "brightness": 0.36, "vel_brightness": 1.0}),
    );
    p.knob(knob::WHEEL, &players, PortId::ParamMod2, By::Add, 0.16);
    p.knob(knob::BRIGHTNESS, &players, PortId::ParamMod1, By::Add, 0.4);
    p.out(&players, 1.0);
    (p, players)
}

/// The string ensembles: a dozen players on every note, the second time with a slow bow.
fn section(bank: &mut Bank) {
    let (p, _) = players(
        "strings_section",
        json!({"players": 12, "attack": 0.055, "release": 0.5, "bite": 0.3, "rosin": 0.15}),
    );
    let patch = bank.patch(p);
    let program = |number: u8, gain: f32, set: Value| {
        json!({"program": number, "patch": patch, "gain": gain, "polyphony": 12, "reverb": 1.2,
            "chorus": 0.7, "vibrato": {"wheel": 0}, "set": set})
    };
    bank.program(program(48, 0.54, json!([])));
    let slow = json!([
        ["Players", "attack", 0.43],
        ["Players", "release", 0.8],
        ["Players", "bite", 0.05],
        ["Players", "brightness", 0.44],
        ["Players", "rosin", 0.1],
        ["Players", "stagger", 0.06]
    ]);
    bank.program(program(49, 0.68, slow));
    // Fewer players near one microphone, on tape.
    let sixties = json!([
        ["Players", "players", 6],
        ["Players", "width", 0.35],
        ["Players", "vibrato", 17.0],
        ["Players", "vibrato_rate", 6.1],
        ["Players", "spread", 9.0],
        ["Players", "size", 0.85],
        ["Players", "rosin", 0.1],
        ["Players", "brightness", 0.25]
    ]);
    bank.program(variation(program(48, 0.51, sixties), "60s Strings", 8, 2));
}

/// The same section with short strokes, uneven and at every desk at another moment.
fn tremolo(bank: &mut Bank) {
    let (p, _) = players(
        "strings_tremolo",
        json!({"players": 12, "attack": 0.03, "release": 0.45, "bite": 0.3, "tremolo": 0.8,
            "strokes": 11.0, "vibrato": 6.0}),
    );
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 44, "patch": patch, "gain": 0.69, "polyphony": 12, "reverb": 1.2,
        "chorus": 0.7, "vibrato": {"wheel": 0}}),
    );
}

/// Synthesizer strings: three saws and a pulse that breathes, a filter that opens as the note
/// swells, and the ensemble of a string machine behind them all. Nothing in it wanders as
/// players do: it is the slow, even swirl of circuits.
fn synth_strings(bank: &mut Bank) {
    let mut p = Patch::new("strings_synth");
    let osc = p.add(
        "va_oscillator",
        "Osc",
        json!({"saw": 0.9, "pulse": 0.3, "unison": 3, "detune": 15.0, "blend": 0.6, "width": 0.0,
            "drift": 0.35, "velocity": 0.0, "phase_reset": true}),
    );
    let lfo = p.add(
        "lfo",
        "Width",
        json!({"frequency": 0.55, "waveform": "Triangle", "phaseSpread": 1.0}),
    );
    p.wire(&lfo, &osc, PortId::ParamMod1, By::Add, 0.3);
    let filter = p.add(
        "zdf_filter",
        "Filter",
        json!({"model": "Clean 12 dB", "cutoff": 205.0, "resonance": 0.05, "key_track": 0.55}),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &filter, PortId::CutoffMod, By::Add, 0.15);
    p.knob(knob::BRIGHTNESS, &filter, PortId::CutoffMod, By::Add, 0.2);
    p.knob(knob::RESONANCE, &filter, PortId::ResonanceMod, By::Add, 0.6);
    p.mono(&osc, &filter, 1.0);
    p.out_mono(&filter, 1.0);
    let amp = p.amp(
        "Amp",
        json!({"attack": 0.2, "decay": 1.5, "sustain": 0.85, "release": 1.2}),
    );
    p.wire(&amp, &filter, PortId::CutoffMod, By::Add, 0.08);
    p.add("motion", "", json!({"mode": "Ensemble", "mix": 0.5}));
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 50, "patch": patch, "gain": 0.62, "polyphony": 10, "reverb": 1.2}),
    );
    // Thinner and closer: mostly pulse, a filter that follows the note less.
    bank.program(
        json!({"program": 51, "patch": patch, "gain": 0.62, "polyphony": 10, "reverb": 1.2, "set": [
        ["Osc", "saw", 0.45], ["Osc", "pulse", 0.8], ["Width", "frequency", 0.8],
        ["Filter", "cutoff", 390.0], ["Filter", "resonance", 0.08], ["Filter", "key_track", 0.2],
        ["Amp", "attack", 0.085], ["Amp", "release", 0.8]]}),
    );
    let third = json!({"program": 50, "patch": patch, "gain": 0.58, "polyphony": 10, "reverb": 1.2,
        "set": [["Osc", "pulse", 0.0], ["Osc", "detune", 20.0], ["Filter", "cutoff", 600.0],
            ["Amp", "attack", 0.07]]});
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

/// The whole orchestra on one short chord of octaves: strings over three of them with the bow
/// thrown at the string, brass that blares for a moment, timpani and bass drum underneath.
fn orchestra_hit(bank: &mut Bank) {
    let mut p = Patch::new("orchestra_hit");
    let strings = p.add(
        "section",
        "Strings",
        json!({"parts": "Three octaves", "tune": -12, "players": 12, "attack": 0.02, "release": 0.8,
            "bite": 1.0, "rosin": 0.45, "brightness": 0.8, "velocity": 0.0, "vibrato_delay": 0.05}),
    );
    p.knob(knob::BRIGHTNESS, &strings, PortId::ParamMod1, By::Add, 0.4);
    p.out(&strings, 0.7);
    let amp = p.add(
        "envelope",
        "Amp",
        json!({"attack": 0.012, "hold": 0.25, "decay": 1.6, "sustain": 0.0, "release": 0.6}),
    );
    p.wire(&amp, &strings, PortId::GainMod, By::Times, 1.0);
    let horns = p.add(
        "va_oscillator",
        "Brass",
        json!({"unison": 2, "detune": 9.0, "blend": 1.0, "width": 0.0, "drift": 0.6, "velocity": 0.0,
            "sub": 0.4}),
    );
    let filter = p.add(
        "zdf_filter",
        "Bell",
        json!({"model": "Clean 12 dB", "cutoff": 700.0, "key_track": 0.2, "resonance": 0.35}),
    );
    p.mono(&horns, &filter, 0.8);
    let velocity = p.velocity();
    p.wire(&velocity, &filter, PortId::CutoffMod, By::Add, 0.2);
    p.wire(&amp, &filter, PortId::CutoffMod, By::Add, 0.15);
    p.wire(&amp, &filter, PortId::GainMod, By::Times, 1.0);
    p.out_mono(&filter, 1.0);
    let drums = p.add(
        "percussion",
        "Drums",
        json!({"tone_type": "Two modes", "tone_freq": 62.0, "tone_decay": 1.6, "sweep": 4.0,
            "sweep_time": 0.05, "noise_level": 0.0, "click": 0.0, "velocity": 0.0}),
    );
    p.out(&drums, 0.7);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 55, "patch": patch, "gain": 1.1, "polyphony": 6, "chorus": 0.3}),
    );
}
