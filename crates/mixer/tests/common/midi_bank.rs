//! Banks for the tests of the MIDI synth, of patches whose output says what the
//! synth did: `steady` puts out its gate as a constant, `tone` a pure sine.

#![allow(dead_code)]

use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::PortId;
use cubed_midi::Message;
use cubed_mixer::midi::{LiveSounds, MidiBank, MidiSynth, SynthOptions, BLOCK};
use serde_json::{json, Value};

pub const RATE: f32 = 48_000.0;

/// A patch under construction, with the nodes every new patch has.
pub struct Patch {
    pub doc: PatchDoc,
    pub osc: String,
    pub env: String,
    pub mixer: String,
}

impl Patch {
    pub fn new(name: &str) -> Patch {
        let doc = PatchDoc::new(name);
        let id = |t: &str| {
            doc.nodes()
                .iter()
                .find(|n| n.type_name == t)
                .unwrap()
                .id
                .clone()
        };
        let (osc, env, mixer) = (id("oscillator"), id("envelope"), id("mixer"));
        let mut patch = Patch {
            doc,
            osc,
            env,
            mixer,
        };
        let (osc, env) = (patch.osc.clone(), patch.env.clone());
        patch.doc.rename_node(&osc, "Osc").unwrap();
        patch.doc.rename_node(&env, "Env").unwrap();
        patch.set(&osc, json!({"waveform": 0, "gain": 1.0}));
        // The classic shape is the gate itself; the other never falls so fast that
        // it clicks.
        patch.set(
            &env,
            json!({"attack": 0.0, "decay": 0.0, "sustain": 1.0, "release": 0.0, "shape": 0}),
        );
        patch
    }

    pub fn set(&mut self, id: &str, params: Value) {
        for (key, value) in params.as_object().unwrap() {
            self.doc.set_param(id, key, value).unwrap();
        }
    }

    pub fn connect(&mut self, from: &str, to: &str, port: PortId, amount: f32, kind: i32) {
        self.doc
            .connect(from, PortId::AudioOutput0, to, port, amount, kind, 0)
            .unwrap();
    }

    /// The envelope heard in place of the oscillator.
    pub fn steady(name: &str) -> Value {
        Patch::steady_by(name, None)
    }

    /// `steady`, its level multiplied by one of the macros.
    pub fn steady_by(name: &str, by: Option<usize>) -> Value {
        let mut patch = Patch::new(name);
        if let Some(index) = by {
            let mixer = patch.mixer.clone();
            patch
                .doc
                .set_macro_route(index, &mixer, PortId::GainMod, 1.0, 0, 0)
                .unwrap();
        }
        let env = patch.env.clone();
        patch.hear(&env)
    }

    /// A row of two steps heard in place of the oscillator, while a key is held: a level of 1, then
    /// one of 0, at the song's tempo. `settings` are the row's.
    pub fn steps(name: &str, settings: Value) -> Value {
        let mut patch = Patch::new(name);
        let row = patch.doc.add_node("stages").unwrap();
        patch.set(
            &row,
            json!({"mode": 1, "count": 2, "level1": 1.0, "level2": 0.0}),
        );
        patch.set(&row, settings);
        patch.hear(&row)
    }

    /// The patch with this node in place of the oscillator.
    fn hear(self, node: &str) -> Value {
        let (osc, mixer) = (self.osc.clone(), self.mixer.clone());
        let mut value = self.json();
        // The editor would not connect a control signal to be heard.
        let connections = &mut value["synthState"]["layout"]["canonicalVoice"]["connections"];
        for connection in connections.as_array_mut().unwrap() {
            if connection["fromId"] == json!(osc) && connection["toId"] == json!(mixer) {
                connection["fromId"] = json!(node);
            }
        }
        value
    }

    pub fn json(self) -> Value {
        let mut value = self.doc.into_value();
        let synth = value["synthState"].as_object_mut().unwrap();
        synth.insert("effectChain".into(), json!([]));
        for unused in ["compressors", "saturations", "bitcrushers"] {
            synth.remove(unused);
        }
        value
    }
}

/// The patches of the test banks.
pub fn patches() -> Value {
    json!({
        "steady": Patch::steady("steady"),
        "tone": Patch::new("tone").json(),
    })
}

/// A bank of these programs and drums, with the output stage out of the way: the
/// level is low, and no effect is sent to.
pub fn bank(programs: Value, keys: Value) -> MidiBank {
    let mut programs = programs;
    for entry in programs.as_array_mut().unwrap() {
        for send in ["reverb", "chorus"] {
            if entry.get(send).is_none() {
                entry[send] = json!(0.0);
            }
        }
    }
    let mut keys = keys;
    for entry in keys.as_array_mut().unwrap() {
        entry["reverb"] = json!(0.0);
    }
    let bank = json!({
        "name": "test",
        "level": LEVEL,
        "patches": patches(),
        "programs": programs,
        "kits": [{"program": 0, "name": "kit", "keys": keys}],
    });
    MidiBank::parse(&bank.to_string()).unwrap()
}

/// What the test banks multiply everything by.
pub const LEVEL: f32 = 0.1;

/// What a `steady` note of velocity 127 puts out on the left, measured over
/// [`LEVEL`]: the patch's own pan is at its centre.
pub const FULL: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The peak of a `tone` note of velocity 127, likewise.
pub const TONE: f32 = 0.5;

/// A synth with the first program on each of `channels`, at full volume and
/// panned to the left, so that the left side is what the voices put out times
/// [`LEVEL`].
pub fn synth(bank: &MidiBank, channels: u8, options: &SynthOptions) -> MidiSynth {
    let mut sounds = LiveSounds::new().kit(9, 0, u128::MAX);
    for channel in (0..channels).filter(|c| *c != 9) {
        for program in bank.programs() {
            sounds = sounds.program(channel, program.banks[0], program.program);
        }
    }
    let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, options).unwrap();
    for channel in 0..16 {
        for (controller, value) in [(7, 127), (11, 127), (10, 0)] {
            synth.message(0, cc(channel, controller, value));
        }
    }
    synth
}

pub fn cc(channel: u8, controller: u8, value: u8) -> Message {
    Message::ControlChange {
        channel,
        controller,
        value,
    }
}

/// Renders `frames` with each message at its frame, and gives the left side over
/// [`LEVEL`].
pub fn play(synth: &mut MidiSynth, frames: usize, messages: &[(usize, Message)]) -> Vec<f32> {
    let mut out = Vec::new();
    let mut next = 0;
    while out.len() < frames {
        while let Some((at, message)) = messages.get(next) {
            if *at >= out.len() + BLOCK {
                break;
            }
            synth.message(at.saturating_sub(out.len()), *message);
            next += 1;
        }
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        synth.render(&mut left, &mut right);
        out.extend(left.iter().map(|x| x / LEVEL));
    }
    out
}

/// The largest difference of two neighbouring samples.
pub fn largest_step(sound: &[f32]) -> f32 {
    sound
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

/// The frequency of a sine, by its zero crossings.
pub fn frequency(sound: &[f32], rate: f32) -> f64 {
    let crossings: Vec<f64> = sound
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0)
        .map(|(i, w)| i as f64 + (-w[0] / (w[1] - w[0])) as f64)
        .collect();
    let periods = crossings.len() - 1;
    periods as f64 * rate as f64 / (crossings[periods] - crossings[0])
}

pub fn cents(frequency: f64, note: f64) -> f64 {
    1200.0 * (frequency / 440.0).log2() - 100.0 * (note - 69.0)
}
