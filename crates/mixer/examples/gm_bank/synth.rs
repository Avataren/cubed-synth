//! Synth leads and pads, General MIDI programs 80 to 95.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

/// Opens and closes a filter by an octave each way with the brightness: the filter's
/// own cutoff is therefore an octave below what is heard at rest. A tenth of the
/// cutoff's range is an octave. The resonance doubles with its knob up, and above 0.86
/// the filter rings by itself: 0.42 is the most a sound here may ask for.
fn tone_knobs(p: &mut Patch, filter: &Node) {
    p.knob(knob::BRIGHTNESS, filter, PortId::CutoffMod, By::Add, 0.2);
    p.knob(
        knob::RESONANCE,
        filter,
        PortId::ResonanceMod,
        By::Times,
        2.0,
    );
}

/// An analogue synthesizer's voice: two oscillators, a filter with its envelope and
/// one slow movement, of the filter and of the pulses' width. Most of the leads and
/// pads are settings of it.
fn analog() -> Patch {
    let mut p = Patch::new("synth_analog");
    let osc = json!({"velocity": 0.0, "drift": 0.25, "unison": 3, "detune": 11.0, "blend": 0.38, "width": 0.8});
    let a = p.add("va_oscillator", "OscA", osc.clone());
    let b = p.add("va_oscillator", "OscB", osc);
    let filter = p.add(
        "zdf_filter",
        "Filter",
        json!({"model": "Clean 24 dB", "cutoff": 500.0, "resonance": 0.15,
        "key_track": 0.5}),
    );
    p.pair(&a, &filter, 0.7);
    p.pair(&b, &filter, 0.7);
    p.out(&filter, 1.0);
    p.amp(
        "Amp",
        json!({"attack": 0.004, "decay": 1.0, "sustain": 0.85, "release": 0.12}),
    );

    // Four octaves at full velocity: how far a sound is open is the sustain here.
    let velocity = p.velocity();
    let sweep = p.add(
        "envelope",
        "Sweep",
        json!({"attack": 0.002, "decay": 0.6, "sustain": 0.6, "release": 0.6}),
    );
    p.wire(&velocity, &sweep, PortId::ParamMod1, By::Times, 1.0);
    p.wire(&sweep, &filter, PortId::CutoffMod, By::Add, 0.4);
    tone_knobs(&mut p, &filter);

    // Every voice at a place of its own in the movement.
    let slow = p.add(
        "lfo",
        "Slow",
        json!({"waveform": "Triangle", "frequency": 0.3, "gain": 0.0, "phaseSpread": 1.0}),
    );
    p.wire(&slow, &filter, PortId::CutoffMod, By::Add, 0.1);
    p.wire(&slow, &a, PortId::ParamMod1, By::Add, 0.35);
    p.wire(&slow, &b, PortId::ParamMod1, By::Add, -0.35);
    p
}

/// A steam whistle, and a second one that is not quite in tune with it.
fn pipe() -> Patch {
    let mut p = Patch::new("synth_pipe");
    let pipe = p.add("blown_bowed", "Pipe", json!({
        "model": "Flute", "position": 0.1, "brightness": 0.0, "noise": 0.15, "bite": 0.9, "attack": 0.02, "release": 0.4,
        "size": 1.0,
        "gain": 0.5,
    }));
    p.knob(knob::BRIGHTNESS, &pipe, PortId::ParamMod2, By::Add, 0.5);
    p.knob(knob::BREATH, &pipe, PortId::ParamMod1, By::Add, 0.3);
    p.out_mono(&pipe, 1.0);
    let second = p.add("va_oscillator", "Second", json!({
        "velocity": 0.0, "saw": 0.25, "triangle": 1.0, "detune_cents": 9.0, "drift": 0.6, "gain": 0.13,
    }));
    let air = p.add(
        "envelope",
        "Air",
        json!({"attack": 0.03, "decay": 3.0, "sustain": 0.7, "release": 0.4}),
    );
    p.wire(&air, &second, PortId::GainMod, By::Times, 1.0);
    p.out_mono(&second, 1.0);
    p
}

/// A lead that is half a guitar: a synced wave that falls from its pick, through a
/// distortion of each note's own, so that chords stay clean.
fn charang() -> Patch {
    let mut p = Patch::new("synth_charang");
    let osc = p.add("va_oscillator", "Osc", json!({
        "velocity": 0.0, "saw": 1.0, "pulse": 0.2, "pulse_width": 0.33, "sync": 0.0, "unison": 3, "detune": 7.0,
        "blend": 0.25, "width": 0.6, "drift": 0.3,
    }));
    let drive = p.add(
        "shaper",
        "Drive",
        json!({"shape": "Hard", "drive": 0.05, "bias": 0.24, "tone": 330.0}),
    );
    p.pair(&osc, &drive, 1.0);
    p.out(&drive, 1.0);
    let velocity = p.velocity();
    let pick = p.add(
        "envelope",
        "Pick",
        json!({"attack": 0.0, "decay": 0.9, "sustain": 0.3, "release": 0.3}),
    );
    p.wire(&velocity, &pick, PortId::ParamMod1, By::Times, 1.0);
    p.wire(&pick, &osc, PortId::ParamMod2, By::Add, 0.08);
    p.wire(&pick, &drive, PortId::ParamMod3, By::Add, 0.2);
    p.wire(&velocity, &drive, PortId::ParamMod1, By::Add, 0.35);
    p.wire(&velocity, &drive, PortId::ParamMod3, By::Add, 0.3);
    p.knob(knob::BRIGHTNESS, &drive, PortId::ParamMod3, By::Add, 0.3);
    p.amp(
        "Amp",
        json!({"attack": 0.002, "decay": 3.0, "sustain": 0.4, "release": 0.12}),
    );
    p
}

/// A singer of a synthesizer. The filter before the throat opens like a mouth, so
/// that every note goes from "oo" to "oh", or to "ah" when it is sung hard.
fn vox() -> Patch {
    let mut p = Patch::new("synth_vox");
    let osc = p.add("va_oscillator", "Osc", json!({
        "velocity": 0.0, "saw": 0.7, "pulse": 0.6, "pulse_width": 0.35, "unison": 1, "drift": 0.5,
    }));
    let mouth = p.add(
        "zdf_filter",
        "Mouth",
        json!({"model": "Clean 12 dB", "cutoff": 150.0, "resonance": 0.25,
        "key_track": 0.6}),
    );
    let throat = p.add("formant", "Throat", json!({
        "model": "Vowel", "vowel": 3.4, "voice": 0.5, "breath": 0.2, "resonance": 0.8, "shift": 1.5, "width": 0.7,
    }));
    p.mono(&osc, &mouth, 1.0);
    p.mono(&mouth, &throat, 1.0);
    p.out(&throat, 1.0);
    let velocity = p.velocity();
    let open = p.add(
        "envelope",
        "Open",
        json!({"attack": 0.09, "decay": 1.2, "sustain": 0.7, "release": 0.4}),
    );
    p.wire(&velocity, &open, PortId::ParamMod1, By::Times, 1.0);
    p.wire(&open, &mouth, PortId::CutoffMod, By::Add, 0.32);
    tone_knobs(&mut p, &mouth);
    p.amp(
        "Amp",
        json!({"attack": 0.035, "decay": 0.6, "sustain": 0.85, "release": 0.4}),
    );
    p
}

/// A bell that is struck, or metal that swells, over a soft pad.
fn bell_pad() -> Patch {
    let mut p = Patch::new("synth_bell_pad");
    let velocity = p.velocity();
    let bell = p.add("harmonic", "Bell", json!({
        "mode": "Spectrum", "partials": 20.0, "tilt": 6.5, "comb_depth": 0.6, "comb_spacing": 5.0, "stretch": 0.12,
        "attack": 0.002,
        "decay": 1.6, "sustain": 0.0, "release": 1.6, "damping": 0.9, "velocity": 0.3, "gain": 0.28,
    }));
    p.wire(&velocity, &bell, PortId::ParamMod1, By::Add, -0.25);
    p.knob_down(knob::BRIGHTNESS, &bell, PortId::ParamMod1, By::Add, 0.2);
    p.out(&bell, 1.0);
    let pad = p.add("va_oscillator", "Pad", json!({
        "velocity": 0.0, "saw": 1.0, "pulse": 0.0, "unison": 2, "detune": 12.0, "width": 1.0, "drift": 0.4,
    }));
    let filter = p.add(
        "zdf_filter",
        "Filter",
        json!({"model": "Clean 24 dB", "cutoff": 420.0, "resonance": 0.12,
        "key_track": 0.5}),
    );
    p.pair(&pad, &filter, 1.0);
    p.wire(&velocity, &filter, PortId::CutoffMod, By::Add, 0.12);
    let swell = p.add(
        "envelope",
        "Swell",
        json!({"attack": 0.15, "decay": 2.5, "sustain": 0.42, "release": 1.6}),
    );
    p.wire(&swell, &filter, PortId::GainMod, By::Times, 1.0);
    p.wire(&swell, &filter, PortId::CutoffMod, By::Add, 0.1);
    // Slow enough that nobody waits for it to come round, and the voices of a chord
    // near enough to each other that the chord moves as one.
    let slow = p.add(
        "lfo",
        "Slow",
        json!({"waveform": "Triangle", "frequency": 0.12, "gain": 1.0, "phaseSpread": 0.25}),
    );
    p.wire(&slow, &filter, PortId::CutoffMod, By::Add, 0.1);
    tone_knobs(&mut p, &filter);
    p.out(&filter, 1.0);
    p
}

/// A crowd of singers from one set of tables.
fn choir() -> Patch {
    let mut p = Patch::new("synth_choir");
    let crowd = p.add(
        "spectral_pad",
        "Crowd",
        json!({"sound": "Choir ooh", "velocity": 0.0, "layers": 1, "width": 0.85,
        "motion": 0.5}),
    );
    let filter = p.add(
        "zdf_filter",
        "Filter",
        json!({"model": "Clean 12 dB", "cutoff": 600.0, "resonance": 0.1,
        "key_track": 0.4}),
    );
    p.pair(&crowd, &filter, 1.0);
    p.out(&filter, 1.0);
    // The breath of the crowd, some 35 dB below its voices.
    let air = p.add("noise", "Air", json!({"is_enabled": true, "noiseType": "White", "cutoff": 0.5, "quality": "Clean", "gain": 0.02}));
    p.out_mono(&air, 1.0);
    let velocity = p.velocity();
    p.wire(&velocity, &filter, PortId::CutoffMod, By::Add, 0.25);
    tone_knobs(&mut p, &filter);
    let slow = p.add(
        "lfo",
        "Slow",
        json!({"waveform": "Triangle", "frequency": 0.13, "gain": 1.8, "phaseSpread": 0.25}),
    );
    p.wire(&slow, &filter, PortId::CutoffMod, By::Add, 0.1);
    p.amp(
        "Amp",
        json!({"attack": 0.045, "decay": 0.5, "sustain": 0.9, "release": 1.3}),
    );
    p
}

/// Glass under a bow: partials with a life each, of which every fifth stands out,
/// and then their neighbours, as the comb wanders on.
fn glass() -> Patch {
    let mut p = Patch::new("synth_glass");
    let velocity = p.velocity();
    let glass = p.add("harmonic", "Glass", json!({
        "mode": "Spectrum", "partials": 16.0, "tilt": 14.5, "comb_depth": 0.7, "comb_spacing": 5.0, "comb_phase": 0.0,
        "comb_drift": 0.06,
        "shimmer": 0.7, "shimmer_rate": 0.5, "attack": 0.2, "bloom": -0.8, "decay": 4.0, "sustain": 0.6, "damping": 0.5,
        "release": 1.8, "width": 1.0,
    }));
    p.wire(&velocity, &glass, PortId::ParamMod1, By::Add, -0.3);
    p.knob_down(knob::BRIGHTNESS, &glass, PortId::ParamMod1, By::Add, 0.25);
    p.out(&glass, 1.0);
    p
}

/// The place of "Halo" among the sounds of `spectral_pad`: `set` takes no names.
const HALO: u32 = 9;

struct Sound {
    program: u8,
    patch: &'static str,
    gain: f32,
    polyphony: u8,
    more: Value,
    set: Value,
}

pub fn add(bank: &mut Bank) {
    for patch in [
        analog(),
        pipe(),
        charang(),
        vox(),
        bell_pad(),
        choir(),
        glass(),
    ] {
        bank.patch(patch);
    }
    let sound = |program, patch, gain, polyphony, more, set| Sound {
        program,
        patch,
        gain,
        polyphony,
        more,
        set,
    };
    let lead = json!({"reverb": 0.9, "chorus": 0.7});
    // Their own velocity makes some of the level.
    let breathed = json!({"reverb": 0.9, "chorus": 0.7, "dynamics": 0.8});
    let whistle = json!({
        "reverb": 1.0, "dynamics": 0.8, "vibrato": {"rate": 5.0, "depth": 5, "delay": 0.2},
    });
    let singer = json!({"reverb": 1.1, "vibrato": {"rate": 5.4, "depth": 14, "delay": 0.35}});
    let pad = json!({"reverb": 1.2, "chorus": 0.6});
    let other = |lsb, also: &[u8], name| json!({"bank": [121, lsb], "also": also, "name": name, "reverb": 1.0, "chorus": 0.6});
    let sounds = [
        sound(
            80,
            "synth_analog",
            1.01,
            8,
            lead.clone(),
            json!([
                ["OscA", "saw", 0.0],
                ["OscA", "pulse", 1.0],
                ["OscB", "active", false],
                ["OscA", "blend", 0.22],
                ["OscA", "width", 1.0],
                ["OscA", "detune", 8.0],
                ["Filter", "cutoff", 550.0],
                ["Slow", "gain", 0.06],
            ]),
        ),
        sound(
            81,
            "synth_analog",
            1.02,
            8,
            lead.clone(),
            json!([["OscB", "active", false], ["Filter", "cutoff", 900.0],]),
        ),
        sound(82, "synth_pipe", 0.65, 8, whistle, json!([])),
        sound(
            83,
            "synth_pipe",
            0.68,
            8,
            breathed.clone(),
            json!([
                ["Pipe", "bite", 1.0],
                ["Pipe", "noise", 0.05],
                ["Pipe", "position", 0.2],
                ["Pipe", "attack", 0.01],
                ["Pipe", "release", 0.1],
                ["Second", "active", false],
                ["Air", "active", false],
            ]),
        ),
        sound(84, "synth_charang", 0.65, 8, breathed.clone(), json!([])),
        sound(85, "synth_vox", 0.85, 8, singer, json!([])),
        // The fifth is above the note played, so that the melody is the lower voice.
        sound(
            86,
            "synth_analog",
            0.71,
            8,
            lead.clone(),
            json!([["OscB", "detune_semi", 7], ["Filter", "cutoff", 700.0],]),
        ),
        sound(
            87,
            "synth_analog",
            1.44,
            8,
            json!({"reverb": 0.6}),
            json!([
                ["OscB", "active", false],
                ["OscA", "sub", 0.35],
                ["OscA", "pulse", 0.4],
                ["OscA", "pulse_width", 0.3],
                ["OscA", "blend", 0.2],
                ["OscA", "detune", 7.0],
                ["OscA", "phase_reset", true],
                ["Sweep", "decay", 1.0],
                ["Sweep", "sustain", 0.5],
                ["Amp", "sustain", 0.6],
                ["Amp", "release", 0.05],
            ]),
        ),
        sound(88, "synth_bell_pad", 0.95, 12, pad.clone(), json!([])),
        sound(
            89,
            "synth_analog",
            0.78,
            12,
            pad.clone(),
            json!([
                ["OscB", "active", false],
                ["OscA", "blend", 0.45],
                ["OscA", "width", 1.0],
                ["Amp", "attack", 0.35],
                ["Amp", "release", 0.9],
                ["Filter", "cutoff", 180.0],
                ["Slow", "gain", 0.5],
                ["Sweep", "attack", 0.6],
                ["Sweep", "decay", 5.0],
                ["Sweep", "sustain", 0.45],
                ["Sweep", "release", 1.0],
            ]),
        ),
        sound(
            90,
            "synth_analog",
            0.79,
            12,
            pad.clone(),
            json!([
                ["Amp", "attack", 0.02],
                ["Amp", "release", 0.9],
                ["OscB", "active", false],
                ["OscA", "saw", 0.6],
                ["OscA", "pulse", 0.6],
                ["OscA", "width", 1.0],
                ["OscA", "blend", 0.35],
                ["Slow", "gain", 0.6],
                ["Slow", "frequency", 0.5],
                ["Filter", "cutoff", 330.0],
                ["Sweep", "attack", 0.02],
                ["Sweep", "decay", 0.5],
                ["Sweep", "sustain", 0.6],
            ]),
        ),
        sound(91, "synth_choir", 0.75, 12, pad.clone(), json!([])),
        sound(92, "synth_glass", 0.61, 12, pad.clone(), json!([])),
        // The bell is three octaves and a fifth up here: the shine of the metal, not a note.
        sound(
            93,
            "synth_bell_pad",
            0.66,
            12,
            pad.clone(),
            json!([
                ["Bell", "partials", 5.0],
                ["Bell", "detune_oct", 3],
                ["Bell", "detune_semi", 7],
                ["Bell", "comb_depth", 0.0],
                ["Bell", "stretch", -0.6],
                ["Bell", "attack", 0.7],
                ["Bell", "decay", 6.0],
                ["Bell", "sustain", 0.15],
                ["Bell", "gain", 0.13],
                ["Bell", "tilt", 18.0],
                ["Bell", "shimmer", 0.5],
                ["Bell", "shimmer_rate", 1.5],
                ["Swell", "attack", 0.25],
                ["Swell", "decay", 6.0],
                ["Swell", "sustain", 0.65],
                ["Filter", "cutoff", 450.0],
            ]),
        ),
        sound(
            94,
            "synth_choir",
            0.72,
            12,
            pad.clone(),
            json!([
                ["Crowd", "sound", HALO],
                ["Filter", "cutoff", 300.0],
                ["Slow", "gain", 1.0],
                ["Amp", "attack", 0.15],
                ["Amp", "release", 2.2]
            ]),
        ),
        sound(
            95,
            "synth_analog",
            0.93,
            12,
            pad.clone(),
            json!([
                ["OscB", "active", false],
                ["OscA", "unison", 4],
                ["OscA", "blend", 0.6],
                ["OscA", "width", 1.0],
                ["Amp", "attack", 0.3],
                ["Amp", "release", 1.5],
                ["Filter", "resonance", 0.42],
                ["Filter", "cutoff", 240.0],
                ["Sweep", "attack", 0.03],
                ["Sweep", "decay", 1.6],
                ["Sweep", "sustain", 0.5],
                ["Sweep", "release", 1.5],
                ["Slow", "gain", 0.85],
                ["Slow", "frequency", 0.11],
                ["Slow", "phaseSpread", 0.15],
            ]),
        ),
        // General MIDI 2's variations, and in the banks of GS those it has as well.
        sound(
            80,
            "synth_analog",
            1.06,
            8,
            other(1, &[1], "Lead 1a (square 2)"),
            json!([
                ["OscA", "saw", 0.0],
                ["OscA", "pulse", 1.0],
                ["OscB", "active", false],
                ["OscA", "detune", 14.0],
                ["OscA", "blend", 0.28],
                ["OscA", "width", 1.0],
                ["Filter", "cutoff", 250.0],
            ]),
        ),
        sound(
            80,
            "synth_analog",
            1.00,
            8,
            other(2, &[8], "Lead 1b (sine)"),
            json!([
                ["OscA", "saw", 0.0],
                ["OscA", "triangle", 1.0],
                ["OscA", "unison", 1],
                ["OscB", "active", false],
                ["Filter", "cutoff", 140.0],
                ["Filter", "key_track", 1.0],
                ["Sweep", "sustain", 0.2],
                ["Sweep", "decay", 0.1],
            ]),
        ),
        sound(
            81,
            "synth_analog",
            1.08,
            8,
            other(1, &[1], "Lead 2a (sawtooth 2)"),
            json!([
                ["OscB", "active", false],
                ["OscA", "unison", 5],
                ["OscA", "detune", 22.0],
                ["OscA", "width", 1.0],
                ["Filter", "cutoff", 900.0],
            ]),
        ),
        sound(
            81,
            "synth_analog",
            1.09,
            8,
            other(2, &[2], "Lead 2b (saw + pulse)"),
            json!([
                ["OscB", "active", false],
                ["OscA", "saw", 0.7],
                ["OscA", "pulse", 0.6],
                ["OscA", "pulse_width", 0.3],
                ["Filter", "cutoff", 700.0],
            ]),
        ),
        sound(
            81,
            "synth_analog",
            0.79,
            8,
            other(3, &[], "Lead 2c (double sawtooth)"),
            json!([
                ["OscA", "unison", 1],
                ["OscB", "unison", 1],
                ["OscA", "detune_cents", -5.0],
                ["OscB", "detune_cents", 5.0],
                ["OscB", "saw", 0.7],
                ["Filter", "cutoff", 900.0],
            ]),
        ),
        sound(
            81,
            "synth_analog",
            3.13,
            8,
            other(4, &[], "Lead 2d (sequenced analog)"),
            json!([
                ["OscB", "active", false],
                ["OscA", "pulse", 0.6],
                ["OscA", "unison", 1],
                ["OscA", "phase_reset", true],
                ["Filter", "cutoff", 260.0],
                ["Filter", "resonance", 0.4],
                ["Sweep", "attack", 0.0],
                ["Sweep", "decay", 0.3],
                ["Sweep", "sustain", 0.05],
                ["Amp", "decay", 0.6],
                ["Amp", "sustain", 0.25],
            ]),
        ),
        sound(
            84,
            "synth_charang",
            0.55,
            8,
            other(1, &[], "Lead 5a (wire lead)"),
            json!([
                ["Osc", "sync", 12.0],
                ["Osc", "unison", 1],
                ["Pick", "decay", 1.6],
                ["Pick", "sustain", 0.1],
                ["Drive", "bias", 0.0],
            ]),
        ),
        sound(
            87,
            "synth_analog",
            1.66,
            8,
            other(1, &[], "Lead 8a (soft wurl)"),
            json!([
                ["OscA", "saw", 0.15],
                ["OscA", "triangle", 1.0],
                ["OscA", "sub", 0.25],
                ["OscA", "unison", 1],
                ["OscB", "active", false],
                ["OscA", "phase_reset", true],
                ["Filter", "cutoff", 300.0],
                ["Sweep", "decay", 0.8],
                ["Sweep", "sustain", 0.4],
                ["Amp", "sustain", 0.5],
                ["Amp", "release", 0.1],
            ]),
        ),
        sound(
            89,
            "synth_analog",
            0.76,
            12,
            other(1, &[], "Pad 2a (sine pad)"),
            json!([
                ["OscA", "saw", 0.0],
                ["OscA", "triangle", 1.0],
                ["OscB", "active", false],
                ["OscA", "width", 1.0],
                ["Amp", "attack", 0.35],
                ["Amp", "release", 1.0],
                ["Filter", "cutoff", 170.0],
                ["Filter", "key_track", 1.0],
                ["Slow", "gain", 0.5],
                ["Sweep", "attack", 0.6],
                ["Sweep", "decay", 5.0],
                ["Sweep", "sustain", 0.3],
                ["Sweep", "release", 1.0],
            ]),
        ),
        sound(
            91,
            "synth_choir",
            0.78,
            12,
            other(1, &[], "Pad 4a (itopia)"),
            json!([
                ["Filter", "cutoff", 700.0],
                ["Filter", "resonance", 0.4],
                ["Slow", "gain", 1.5],
                ["Slow", "frequency", 0.35],
                ["Amp", "attack", 0.6],
                ["Amp", "release", 2.0],
            ]),
        ),
    ];
    for s in sounds {
        let mut entry = s.more;
        for (key, value) in [
            ("program", json!(s.program)),
            ("patch", json!(s.patch)),
            ("gain", json!(s.gain)),
            ("polyphony", json!(s.polyphony)),
        ] {
            entry[key] = value;
        }
        if s.set.as_array().is_some_and(|set| !set.is_empty()) {
            entry["set"] = s.set;
        }
        bank.program(entry);
    }
}
