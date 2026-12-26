//! Strings and the orchestra: programs 40 to 51 and 55.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::drums::{skin, skins};
use super::patch::{knob, By, Node, Patch};
use super::Bank;

pub fn add(bank: &mut Bank) {
    solo(bank);
    plucked(bank);
    timpani(bank);
    section(bank);
    tremolo(bank);
    synth_strings(bank);
    orchestra_hit(bank);
}

/// A solo string: its instrument and what its player does.
struct Solo {
    program: u8,
    gain: f32,
    instrument: &'static str,
    /// How large it is among its kind.
    size: f32,
    brightness: f32,
    /// How rough the hair is: what hisses under the tone.
    hair: f32,
    /// How it bites into the string, and seconds until it has it.
    bite: f32,
    attack: f32,
    /// How far the arm leans into the note after that.
    accent: f32,
    /// How long the string rings when the bow has left it.
    release: f32,
    /// The left hand's vibrato: Hz, and cents to each side.
    rate: f32,
    depth: f32,
    /// How long a bow lasts, in seconds.
    stroke: f32,
    /// How much of the velocity goes into the level; the bow's force follows it too.
    dynamics: f32,
}

/// Violin, viola, cello and contrabass: a string under a bow, on one body whose resonances
/// stay where they are while the note and its vibrato move over them. The wheel makes the
/// vibrato more than twice as wide.
fn solo(bank: &mut Bank) {
    let mut p = Patch::new("strings_solo");
    let bow = p.add(
        "bowed",
        "Bow",
        json!({"players": 1, "spread": 0.0, "drift": 3.0, "stagger": 0.0,
            "vibrato_delay": 0.22, "velocity": 0.0, "vel_brightness": 1.0, "room": 0.45, "width": 0.5}),
    );
    p.knob(knob::WHEEL, &bow, PortId::ParamMod2, By::Add, 0.25);
    p.knob(knob::BRIGHTNESS, &bow, PortId::ParamMod1, By::Add, 0.4);
    p.out(&bow, 1.0);
    let patch = bank.patch(p);

    #[rustfmt::skip]
    let solos = [
        Solo { program: 40, gain: 0.455, instrument: "Violin", size: 1.0, brightness: 0.36, hair: 0.33, bite: 0.4, attack: 0.035, accent: 0.5, release: 0.14, rate: 5.5, depth: 17.0, stroke: 3.0, dynamics: 1.0 },
        Solo { program: 41, gain: 0.337, instrument: "Viola", size: 1.0, brightness: 0.36, hair: 0.33, bite: 0.4, attack: 0.038, accent: 0.6, release: 0.14, rate: 5.2, depth: 15.0, stroke: 3.0, dynamics: 0.95 },
        Solo { program: 42, gain: 0.277, instrument: "Cello", size: 1.0, brightness: 0.36, hair: 0.35, bite: 0.3, attack: 0.03, accent: 0.25, release: 0.16, rate: 5.3, depth: 15.0, stroke: 3.2, dynamics: 0.78 },
        Solo { program: 43, gain: 0.353, instrument: "Bass", size: 0.8, brightness: 0.5, hair: 0.45, bite: 0.3, attack: 0.028, accent: 0.2, release: 0.16, rate: 4.8, depth: 12.0, stroke: 2.8, dynamics: 0.68 },
    ];
    for s in &solos {
        bank.program(solo_program(s, &patch));
    }
    let slow = Solo {
        gain: 0.45,
        attack: 0.3,
        bite: 0.1,
        accent: 0.15,
        release: 0.25,
        stroke: 4.5,
        ..solos[0]
    };
    bank.program(variation(solo_program(&slow, &patch), "Slow Violin", 8, 1));
}

fn solo_program(s: &Solo, patch: &str) -> Value {
    json!({"program": s.program, "patch": patch, "gain": s.gain, "dynamics": s.dynamics, "polyphony": 6,
        "vibrato": {"wheel": 0}, "chorus": 0.3, "set": [
        ["Bow", "instrument", s.instrument], ["Bow", "size", s.size],
        ["Bow", "brightness", s.brightness], ["Bow", "hair", s.hair], ["Bow", "bite", s.bite], ["Bow", "attack", s.attack], ["Bow", "accent", s.accent],
        ["Bow", "release", s.release], ["Bow", "vibrato_rate", s.rate], ["Bow", "vibrato", s.depth],
        ["Bow", "stroke", s.stroke]]})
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
        "damping": 0.55, "decay": 1.2, "decay_key": 0.0, "strings": 4, "spread": 5.0, "scatter": 4.5,
        "stiffness": 0.05, "body": 1.0, "body_type": "Violin", "body_key": 1.0, "knock": 0.4,
        "noise": 1.0, "release": 3.0, "width": 0.9});
    let (mut p, plucked) = strung("strings_pizzicato", pizzicato);
    // The thick strings of the basses lose their highs first.
    let pitch = (&p.pitch(), PortId::GlobalFrequency);
    let damping = PortId::ParamMod2;
    p.connect(pitch, (&plucked, damping), By::Add, -0.0004, 0);
    // A short string is plucked nearer to its end, and snaps from the finger.
    p.connect(pitch, (&plucked, PortId::ParamMod1), By::Add, -0.00006, 0);
    p.connect(pitch, (&plucked, PortId::ParamMod3), By::Add, 0.0002, 0);
    // And they are plucked with no more force than the thin ones.
    p.connect(pitch, (&plucked, PortId::GainMod), By::Add, 0.00015, 0);
    p.out(&plucked, 1.0);
    // The bodies of cellos and basses give more under a finger than these do.
    p.add(
        "equalizer",
        "Chest",
        json!({"mid1_freq": 175.0, "mid1_gain": 3.5, "mid1_q": 1.0}),
    );
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 45, "patch": patch, "gain": 2.05, "polyphony": 10, "reverb": 1.2,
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
    let set = skin(
        "body=Kettle keytrack=1 pitch=220 uneven=0.35 overtones=0.45 position=0.76 decay=2.2
        damping=0.3 bend=0.2 bend_time=0.08 hardness=0.68 slap=0.4 slap_color=700 slap_decay=0.7
        click=0.08 click_color=1500 click_decay=0.05 wires=0 drive=0 variation=0.15
        play=Damped damp_time=1.6 vel_tone=1",
    );
    let (mut p, drum) = skins("timpani");
    // The small ones are heard better: half a decibel an octave.
    let key = p.add(
        "performance",
        "Key",
        json!({"key_centre": 45, "key_amount": 1.0, "human": 0.0}),
    );
    p.connect(
        (&key, PortId::AudioOutput2),
        (&drum, PortId::GainMod),
        By::Add,
        -0.06,
        0,
    );
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 47, "patch": patch, "gain": 0.766, "polyphony": 6,
        "chorus": 0.0, "set": set}),
    );
}

/// A section of players, all over the program's range: the bow's hair is in it, no noise
/// beside it. The wheel makes the vibrato wider.
fn players(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let players = p.add("ensemble", "Players", settings);
    p.set(
        &players,
        json!({"velocity": 0.0, "brightness": 0.39, "spread": 9.0}),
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
        json!({"players": 12, "attack": 0.085, "release": 0.57, "bite": 0.3, "width": 0.45}),
    );
    let patch = bank.patch(p);
    let program = |number: u8, gain: f32, set: Value| {
        json!({"program": number, "patch": patch, "gain": gain, "polyphony": 12, "reverb": 1.2,
            "chorus": 0.7, "vibrato": {"wheel": 0}, "set": set})
    };
    bank.program(program(48, 0.44, json!([])));
    let slow = json!([
        ["Players", "attack", 0.7],
        ["Players", "release", 0.92],
        ["Players", "bite", 0.05],
        ["Players", "brightness", 0.39],
        ["Players", "settle", 0.12],
        ["Players", "scrape", 0.2],
        ["Players", "stagger", 0.06]
    ]);
    bank.program(program(49, 0.55, slow));
    // Fewer players near one microphone, on tape.
    let sixties = json!([
        ["Players", "players", 6],
        ["Players", "width", 0.35],
        ["Players", "vibrato", 17.0],
        ["Players", "vibrato_rate", 6.1],
        ["Players", "spread", 9.0],
        ["Players", "size", 0.85],
        ["Players", "brightness", 0.25]
    ]);
    bank.program(variation(program(48, 0.43, sixties), "60s Strings", 8, 2));
}

/// The same section with short strokes, uneven and at every desk at another moment.
fn tremolo(bank: &mut Bank) {
    let (p, _) = players(
        "strings_tremolo",
        json!({"players": 12, "attack": 0.02, "release": 0.53, "bite": 0.15, "tremolo": 0.75,
            "strokes": 12.5, "vibrato": 6.0, "width": 0.45}),
    );
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 44, "patch": patch, "gain": 0.58, "polyphony": 12, "reverb": 1.2,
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
