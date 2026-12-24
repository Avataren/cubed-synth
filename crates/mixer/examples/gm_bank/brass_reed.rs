//! Brass and reeds: programs 56 to 71.
//!
//! The solo instruments are the lips, the cone and the reed of `blown_bowed`. A
//! section and the synths that stand in for one are saws through a filter.

use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId;
use serde_json::{json, Value};

/// What playing harder does to a blown instrument.
struct Force {
    /// How much of the breath's pressure follows the velocity.
    pressure: f32,
    /// How much brightness its cube adds: loud turns to blaring in the last third of
    /// the way.
    edge: f32,
}

/// Lips or a reed and the bore behind them.
fn blown(name: &str, model: &str, force: Force, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let blow = p.add(
        "blown_bowed",
        "Blow",
        // The pressure follows the velocity by a wire, from a floor of its own.
        json!({"model": model, "vel_pressure": 0.0}),
    );
    p.set(&blow, settings);
    let velocity = p.velocity();
    // Nobody blows two notes with quite the same force.
    p.set(&velocity, json!({"randomize": 0.08}));
    p.wire(&velocity, &blow, PortId::ParamMod1, By::Add, force.pressure);
    let cubed = 3;
    let (from, to) = (PortId::AudioOutput0, PortId::ParamMod2);
    p.connect((&velocity, from), (&blow, to), By::Add, force.edge, cubed);
    p.knob(knob::BREATH, &blow, PortId::ParamMod1, By::Add, 0.2);
    (p, blow)
}

/// An instrument whose bore and body are all there is to its tone.
fn plain(name: &str, model: &str, force: Force, settings: Value) -> Patch {
    let (mut p, blow) = blown(name, model, force, settings);
    p.knob(knob::BRIGHTNESS, &blow, PortId::ParamMod2, By::Times, 2.0);
    p.out(&blow, 1.0);
    p
}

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

/// An instrument with a formant that stays where it is and little above it. The
/// velocity moves it by `open` (0.1 is an octave).
fn voiced(
    name: &str,
    model: &str,
    force: Force,
    settings: Value,
    open: f32,
    filter: Value,
) -> (Patch, Node) {
    let (mut p, blow) = blown(name, model, force, settings);
    let tone = p.add("zdf_filter", "Tone", json!({"model": "Clean 24 dB"}));
    p.set(&tone, filter);
    let velocity = p.velocity();
    p.wire(&velocity, &tone, PortId::CutoffMod, By::Add, open);
    p.knob(knob::BRIGHTNESS, &blow, PortId::ParamMod2, By::Times, 2.0);
    knobs(&mut p, &tone, 1.0);
    p.pair(&blow, &tone, 1.0);
    p.out(&tone, 1.0);
    (p, blow)
}

/// A round attack: the lips speak at once, the bell takes a moment.
fn round(mut patch: Patch) -> Patch {
    patch.amp(
        "Amp",
        json!({"attack": 0.055, "decay": 0.0, "sustain": 1.0, "release": 0.12}),
    );
    patch
}

/// The player hums into the horn: the wheel chops the sound 40 times a second.
fn growl(p: &mut Patch, blow: &Node) {
    let hum = p.add(
        "stages",
        "Growl",
        json!({"mode": "Steps", "count": 1, "rate": 40.0, "length": 0.5, "glide": 0.4}),
    );
    p.knob(knob::WHEEL, &hum, PortId::GainMod, By::Times, 1.0);
    p.wire(&hum, blow, PortId::GainMod, By::Swing, -0.7);
}

/// Detuned saws through a filter that opens with the attack, and further the harder
/// the note. They start flat by `scoop` semitones and are in tune once they are loud.
fn saws(name: &str, scoop: f32, filter: Value) -> Patch {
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
    let amp = p.amp(
        "Amp",
        json!({"attack": 0.035, "decay": 0.3, "sustain": 1.0, "release": 0.2}),
    );
    if scoop > 0.0 {
        let one_less = 1;
        let (from, to) = (PortId::AudioOutput0, PortId::DetuneMod);
        p.connect((&amp, from), (&osc, to), By::Add, -scoop, one_less);
    }
    p.pair(&osc, &tone, 1.0);
    p.out(&tone, 1.0);
    p
}

fn patches(bank: &mut Bank) {
    bank.patch(plain(
        "brass_trumpet",
        "Brass",
        Force {
            pressure: 0.8,
            edge: 0.6,
        },
        json!({"pressure": 0.2, "attack": 0.055, "release": 0.2, "bite": 0.65, "brightness": 0.175,
            "noise": 0.08, "position": 0.95, "size": 0.75, "body": 0.95}),
    ));
    bank.patch(plain(
        "brass_trombone",
        "Brass",
        Force {
            pressure: 0.65,
            edge: 0.5,
        },
        json!({"pressure": 0.17, "attack": 0.1, "release": 0.25, "bite": 0.6, "brightness": 0.39,
            "noise": 0.14, "position": 1.0, "size": 1.65, "body": 1.0}),
    ));
    bank.patch(plain(
        "brass_tuba",
        "Brass",
        Force {
            pressure: 0.5,
            edge: 0.6,
        },
        json!({"pressure": 0.12, "attack": 0.06, "release": 0.25, "bite": 0.12, "brightness": 0.3,
            "noise": 0.04, "position": 0.2, "size": 4.3, "body": 0.9}),
    ));
    bank.patch(round(plain(
        "brass_horn",
        "Brass",
        Force {
            pressure: 0.75,
            edge: 0.4,
        },
        json!({"pressure": 0.2, "attack": 0.11, "release": 0.3, "bite": 0.4, "brightness": 0.175,
            "noise": 0.14, "position": 0.95, "size": 2.6, "body": 0.75}),
    )));
    let (muted, _) = voiced(
        "brass_muted",
        "Brass",
        Force {
            pressure: 0.6,
            edge: 0.2,
        },
        json!({"pressure": 0.42, "attack": 0.055, "release": 0.15, "bite": 0.5, "brightness": 0.65,
            "noise": 0.08, "position": 0.95, "size": 0.65, "body": 0.25}),
        0.15,
        json!({"cutoff": 2400.0, "resonance": 0.15}),
    );
    bank.patch(muted);
    // A band-pass on a saw is level up to the formant and falls off above it, as brass
    // does; the synths have the plain low-pass of theirs.
    let formant = json!({"model": "Clean 12 dB", "mode": "Band", "cutoff": 85.0,
        "resonance": 0.28, "key_track": 0.25});
    bank.patch(saws("brass_section", 0.3, formant));
    let low_pass = json!({"model": "Clean 24 dB"});
    bank.patch(saws("brass_synth", 0.0, low_pass));
    let (mut sax, blow) = voiced(
        "reed_sax",
        "Cone",
        Force {
            pressure: 0.6,
            edge: 0.3,
        },
        json!({"pressure": 0.22, "attack": 0.08, "release": 0.17, "bite": 0.6, "brightness": 0.75,
            "noise": 0.18, "position": 0.2, "size": 1.3, "body": 0.6}),
        0.24,
        json!({}),
    );
    growl(&mut sax, &blow);
    bank.patch(sax);
    bank.patch(plain(
        "reed_double",
        "Cone",
        Force {
            pressure: 0.5,
            edge: 0.35,
        },
        json!({"pressure": 0.24, "attack": 0.05, "release": 0.23, "bite": 0.15, "brightness": 0.175,
            "noise": 0.09, "position": 0.9, "size": 0.8, "body": 0.5}),
    ));
    // The formant near 450 Hz that every note of a bassoon has.
    let (bassoon, _) = voiced(
        "reed_bassoon",
        "Cone",
        Force {
            pressure: 0.5,
            edge: 0.2,
        },
        json!({"pressure": 0.03, "attack": 0.07, "release": 0.23, "bite": 0.25, "brightness": 0.83,
            "noise": 0.12, "position": 0.32, "size": 2.73, "body": 0.7}),
        0.05,
        json!({"model": "Clean 12 dB", "mode": "Band", "cutoff": 220.0, "resonance": 0.05}),
    );
    bank.patch(bassoon);
    let (clarinet, _) = voiced(
        "reed_clarinet",
        "Reed",
        Force {
            pressure: 0.42,
            edge: 0.25,
        },
        json!({"pressure": 0.25, "attack": 0.08, "release": 0.07, "bite": 0.35, "brightness": 0.42,
            "noise": 0.13, "position": 0.6, "size": 0.75, "body": 0.6}),
        0.17,
        json!({"cutoff": 735.0, "resonance": 0.4}),
    );
    bank.patch(clarinet);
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
    reeds(bank);
    variations(bank);
}

/// Soft notes are weaker already for being blown with less pressure: `dynamics` leaves
/// that much less of the level to the velocity.
fn brass(bank: &mut Bank) {
    program(
        bank,
        json!({"program": 56, "patch": "brass_trumpet", "gain": 0.68, "dynamics": 0.85,
            "polyphony": 8, "chorus": 0.5, "vibrato": {"depth": 7, "delay": 0.5}}),
        json!({}),
    );
    program(
        bank,
        json!({"program": 57, "patch": "brass_trombone", "gain": 0.62, "dynamics": 0.8,
            "polyphony": 8, "chorus": 0.5, "vibrato": {"depth": 5, "delay": 0.6}}),
        json!({}),
    );
    program(
        bank,
        json!({"program": 58, "patch": "brass_tuba", "gain": 0.74, "dynamics": 0.65,
            "polyphony": 8, "chorus": 0.3, "reverb": 0.7}),
        json!({}),
    );
    program(
        bank,
        json!({"program": 59, "patch": "brass_muted", "gain": 0.72, "dynamics": 0.95,
            "polyphony": 8, "chorus": 0.5, "vibrato": {"depth": 8, "delay": 0.4}}),
        json!({}),
    );
    program(
        bank,
        json!({"program": 60, "patch": "brass_horn", "gain": 0.58, "dynamics": 0.85,
            "polyphony": 8, "chorus": 0.5, "reverb": 1.2}),
        json!({}),
    );
    program(
        bank,
        json!({"program": 61, "patch": "brass_section", "gain": 1.02, "dynamics": 1.1}),
        json!({}),
    );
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

fn reeds(bank: &mut Bank) {
    // Half of a saxophone's wheel is vibrato, the other half the growl.
    let sax = |number: u32, gain: f64, cents: f64| {
        json!({"program": number, "patch": "reed_sax", "gain": gain, "dynamics": 0.85,
            "polyphony": 8, "chorus": 0.5,
            "vibrato": {"depth": cents, "delay": 0.35, "rate": 5.2, "wheel": 0.5}})
    };
    program(
        bank,
        sax(64, 0.57, 12.0),
        json!({
            "Blow": {"size": 1.08, "position": 0.03, "body": 0.4},
            "Tone": {"cutoff": 506, "resonance": 0.18},
        }),
    );
    program(
        bank,
        sax(65, 0.62, 12.0),
        json!({
            "Blow": {"size": 1.38, "position": 0.0, "body": 0.85, "brightness": 0.65},
            "Tone": {"cutoff": 832, "resonance": 0.1},
        }),
    );
    program(
        bank,
        sax(66, 0.62, 12.0),
        json!({
            "Blow": {"size": 1.7, "noise": 0.21, "pressure": 0.3},
            "Tone": {"cutoff": 666, "resonance": 0.05, "key_track": 0.15},
        }),
    );
    program(
        bank,
        sax(67, 0.57, 9.0),
        json!({
            "Blow": {"size": 0.93, "noise": 0.21, "pressure": 0.3},
            "Tone": {"cutoff": 610},
        }),
    );
    let double = |number: u32, gain: f64, dynamics: f64, cents: f64| {
        json!({"program": number, "patch": "reed_double", "gain": gain, "dynamics": dynamics,
            "polyphony": 8, "chorus": 0.5, "vibrato": {"depth": cents, "delay": 0.35}})
    };
    program(bank, double(68, 0.64, 0.85, 10.0), json!({}));
    program(
        bank,
        double(69, 0.66, 0.85, 10.0),
        json!({"Blow": {"size": 1.9, "body": 0.35, "position": 0.35, "brightness": 0.42}}),
    );
    program(
        bank,
        json!({"program": 70, "patch": "reed_bassoon", "gain": 1.2, "dynamics": 0.7,
            "polyphony": 8, "chorus": 0.5, "vibrato": {"depth": 6, "delay": 0.35}}),
        json!({}),
    );
    program(
        bank,
        json!({"program": 71, "patch": "reed_clarinet", "gain": 0.57, "dynamics": 0.85,
            "polyphony": 8, "chorus": 0.5}),
        json!({}),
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
        other(56, 1, "Flugelhorn", "brass_trumpet", 0.66, 6.0),
        json!({"Blow": {"size": 1.3, "brightness": 0.02, "bite": 0.4, "attack": 0.08}}),
    );
    program(
        bank,
        other(57, 2, "Bright Trombone", "brass_trombone", 0.6, 5.0),
        json!({"Blow": {"size": 1.45, "brightness": 0.6}}),
    );
    program(
        bank,
        other(60, 1, "Warm French Horn", "brass_horn", 0.58, 0.0),
        json!({"Blow": {"size": 3.1, "brightness": 0.05}}),
    );
    program(
        bank,
        other(61, 1, "Brass in Octaves", "brass_section", 1.1, 0.0),
        // The square under each saw is an octave down.
        json!({"Osc": {"sub": 0.6, "detune": 14}}),
    );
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
    program(
        bank,
        other(71, 1, "Bass Clarinet", "reed_clarinet", 0.6, 0.0),
        json!({"Blow": {"size": 1.7}, "Tone": {"cutoff": 480, "resonance": 0.3}}),
    );
}
