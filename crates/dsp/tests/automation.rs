//! What a lane of a song may move while a note is held: every parameter the
//! catalogue calls automatable, on a square lane that jumps over the whole range
//! eight times a second and on a slow sine, at the speed limit a lane has. The
//! biggest step between two samples stays within twice what the same note has at
//! any steady value of the parameter, and a moving lane costs little.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::{AudioEngine, EditError};
use cubed_dsp::catalog::{self, Automation, Category, NodeSpec, ParamKind, ParamSpec};
use cubed_dsp::live::{node_key, ParamEdit};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::traits::PortId;
use cubed_dsp::AutomationFrame;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};

const NOTE: f32 = 220.0;
/// Blocks from the note's start until the lane sets in, and how long that lasts.
const WARM: usize = 60;
const MOVING: usize = 280;

/// How the voice is played.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Play {
    Held,
    /// Struck again and again: 45 blocks on, 25 off.
    Struck,
    /// Held, the pitch going up and down a fifth every 45 blocks.
    Legato,
    /// Held, softer and an octave and a half higher.
    High,
}

#[derive(Clone)]
struct Scene {
    name: String,
    /// The patch (a document of it is not `Sync`).
    patch: Value,
    /// The node under test.
    id: String,
    play: Play,
}

impl Scene {
    fn with(&self, name: &str, sets: &[(&str, Value)]) -> Scene {
        let mut doc = self.doc();
        for (key, value) in sets {
            doc.set_param(&self.id, key, value)
                .unwrap_or_else(|e| panic!("{name} {key}: {e}"));
        }
        Scene {
            name: format!("{} {name}", self.name).trim().to_string(),
            patch: doc.into_value(),
            ..self.clone()
        }
    }

    fn doc(&self) -> PatchDoc {
        PatchDoc::from_value(self.patch.clone()).unwrap()
    }

    fn played(&self, play: Play) -> Scene {
        let mut scene = self.clone();
        scene.play = play;
        scene.name = format!("{} {play:?}", self.name).trim().to_string();
        scene
    }
}

fn first(doc: &PatchDoc, type_name: &str) -> String {
    let mut nodes = doc.nodes().into_iter();
    nodes.find(|n| n.type_name == type_name).unwrap().id
}

/// A held sine through an amp envelope and nothing else: (patch, oscillator,
/// envelope, mixer).
fn sine() -> (PatchDoc, String, String, String) {
    let mut doc = PatchDoc::new("sine");
    for effect in doc.effects() {
        doc.remove_node(&effect.id).unwrap();
    }
    let (osc, env, mixer) = (
        first(&doc, "oscillator"),
        first(&doc, "envelope"),
        first(&doc, "mixer"),
    );
    doc.set_param(&osc, "waveform", &json!(0)).unwrap();
    doc.set_param(&osc, "gain", &json!(0.5)).unwrap();
    doc.set_param(&env, "sustain", &json!(1.0)).unwrap();
    doc.set_param(&env, "attack", &json!(0.005)).unwrap();
    (doc, osc, env, mixer)
}

fn wire(doc: &mut PatchDoc, from: (&str, PortId), to: (&str, PortId), amount: f32, how: i32) {
    doc.connect(from.0, from.1, to.0, to.1, amount, how, 0)
        .unwrap_or_else(|e| panic!("{:?} -> {:?}: {e}", from.1, to.1));
}

const OUT: PortId = PortId::AudioOutput0;
const VCA: i32 = 0;
const ADD: i32 = 2;

/// `doc` with a sine a fifth up that moves the oscillator `id`'s phase.
fn modulated(mut doc: PatchDoc, id: &str) -> PatchDoc {
    let source = doc.add_node("oscillator").unwrap();
    doc.set_param(&source, "waveform", &json!(0)).unwrap();
    doc.set_param(&source, "detune_semi", &json!(7)).unwrap();
    wire(&mut doc, (&source, OUT), (id, PortId::PhaseMod), 1.0, ADD);
    doc
}

/// The node in a patch where it is heard, in every way that matters.
fn scenes(spec: &'static NodeSpec) -> Vec<Scene> {
    let (mut doc, osc, env, mixer) = sine();
    let kind = spec.type_name;
    let plain = |doc: PatchDoc, id: String| Scene {
        name: String::new(),
        patch: doc.into_value(),
        id,
        play: Play::Held,
    };
    let mut out = Vec::new();
    match (kind, spec.category) {
        ("oscillator", _) => {
            let right = PortId::AudioOutput1;
            wire(
                &mut doc,
                (&osc, right),
                (&mixer, PortId::AudioInput1),
                1.0,
                ADD,
            );
            let with_fm = modulated(doc.clone(), &osc);
            out.push(plain(doc, osc.clone()));
            out.push(plain(with_fm, osc).with("fm", &[]));
        }
        ("envelope", _) => out.push(plain(doc, env)),
        ("glide", _) => {
            let id = first(&doc, "glide");
            doc.set_param(&id, "active", &json!(true)).unwrap();
            doc.set_param(&id, "legato", &json!(false)).unwrap();
            out.push(plain(doc, id).played(Play::Legato));
        }
        ("global_velocity", _) => {
            let id = first(&doc, "global_velocity");
            wire(&mut doc, (&id, OUT), (&mixer, PortId::GainMod), 1.0, VCA);
            out.push(plain(doc, id));
        }
        (_, Category::Effect) => {
            let id = doc.add_node(kind).unwrap();
            doc.set_param(&id, "active", &json!(true)).unwrap();
            // Another note on the right, so what is about the sides is heard.
            let other = doc.add_node("oscillator").unwrap();
            doc.set_param(&other, "waveform", &json!(0)).unwrap();
            doc.set_param(&other, "detune_semi", &json!(3)).unwrap();
            wire(
                &mut doc,
                (&other, OUT),
                (&mixer, PortId::AudioInput1),
                1.0,
                ADD,
            );
            out.push(plain(doc, id));
        }
        (_, Category::Generator) => {
            let id = doc.add_node(kind).unwrap();
            if kind == "noise" {
                doc.set_param(&id, "is_enabled", &json!(true)).unwrap();
            }
            wire(
                &mut doc,
                (&id, OUT),
                (&mixer, PortId::AudioInput0),
                1.0,
                ADD,
            );
            if spec.output(PortId::AudioOutput1).is_some() {
                let right = PortId::AudioOutput1;
                wire(
                    &mut doc,
                    (&id, right),
                    (&mixer, PortId::AudioInput1),
                    1.0,
                    ADD,
                );
            }
            doc.disconnect(&osc, OUT, &mixer, PortId::AudioInput0)
                .unwrap();
            // One with a speed is heard while it changes.
            if matches!(kind, "engine" | "rotor") {
                let mut doc = doc.clone();
                let lfo = doc.add_node("lfo").unwrap();
                doc.set_param(&lfo, "frequency", &json!(3.0)).unwrap();
                let speed = spec.inputs.iter().find(|p| p.label == "Speed").unwrap();
                wire(&mut doc, (&lfo, OUT), (&id, speed.port), 0.4, ADD);
                let mut scene = plain(doc, id.clone());
                scene.name = "revved".into();
                out.push(scene);
            }
            // One that is driven by a sound is heard with the sine in it too.
            let driven = spec.input(PortId::AudioInput0).is_some_and(|p| !p.system);
            if driven {
                let mut doc = doc.clone();
                wire(&mut doc, (&osc, OUT), (&id, PortId::AudioInput0), 1.0, ADD);
                let mut scene = plain(doc, id.clone());
                scene.name = "driven".into();
                out.push(scene);
            }
            // One that slurs is heard from one note to the next.
            if kind == "reed" {
                out.push(plain(doc.clone(), id.clone()).played(Play::Legato));
            }
            if kind == "wavetable_oscillator" {
                out.push(plain(modulated(doc.clone(), &id), id.clone()).with("fm", &[]));
            }
            out.insert(0, plain(doc, id));
        }
        (_, Category::Filter) => {
            let id = doc.add_node(kind).unwrap();
            doc.disconnect(&osc, OUT, &mixer, PortId::AudioInput0)
                .unwrap();
            wire(&mut doc, (&osc, OUT), (&id, PortId::AudioInput0), 1.0, ADD);
            if spec.input(PortId::AudioInput1).is_some() {
                let from = if kind == "ring_mod" {
                    let carrier = doc.add_node("oscillator").unwrap();
                    doc.set_param(&carrier, "waveform", &json!(0)).unwrap();
                    doc.set_param(&carrier, "detune_semi", &json!(7)).unwrap();
                    carrier
                } else {
                    osc.clone()
                };
                wire(&mut doc, (&from, OUT), (&id, PortId::AudioInput1), 1.0, ADD);
            }
            wire(
                &mut doc,
                (&id, OUT),
                (&mixer, PortId::AudioInput0),
                1.0,
                ADD,
            );
            if spec.output(PortId::AudioOutput1).is_some() {
                let right = PortId::AudioOutput1;
                wire(
                    &mut doc,
                    (&id, right),
                    (&mixer, PortId::AudioInput1),
                    1.0,
                    ADD,
                );
            }
            out.push(plain(doc, id));
        }
        (_, Category::Modulator) => {
            let id = doc.add_node(kind).unwrap();
            if kind == "combine" {
                let lfo = doc.add_node("lfo").unwrap();
                doc.set_param(&lfo, "frequency", &json!(3.0)).unwrap();
                wire(&mut doc, (&lfo, OUT), (&id, PortId::AudioInput0), 1.0, ADD);
                wire(&mut doc, (&env, OUT), (&id, PortId::AudioInput1), 1.0, ADD);
            }
            for port in spec.outputs {
                let mut level = doc.clone();
                wire(
                    &mut level,
                    (&id, port.port),
                    (&osc, PortId::GainMod),
                    0.5,
                    ADD,
                );
                let mut scene = plain(level, id.clone());
                scene.name = format!("{} on level", port.label);
                out.push(scene);
                let mut pitch = doc.clone();
                wire(
                    &mut pitch,
                    (&id, port.port),
                    (&osc, PortId::DetuneMod),
                    0.5,
                    ADD,
                );
                let mut scene = plain(pitch, id.clone());
                scene.name = format!("{} on pitch", port.label);
                out.push(scene);
            }
        }
        _ => {}
    }
    out
}

/// Settings under which more of a node's parameters are heard than at its defaults.
fn settings(type_name: &str) -> Vec<(&'static str, Vec<(&'static str, Value)>)> {
    let set = |name, pairs: &[(&'static str, f64)]| {
        let value = |v: f64| {
            if v.fract() == 0.0 {
                json!(v as i64)
            } else {
                json!(v)
            }
        };
        (name, pairs.iter().map(|(k, v)| (*k, value(*v))).collect())
    };
    match type_name {
        "filter" => vec![
            set("low", &[("cutoff", 600.0), ("resonance", 0.6)]),
            set("comb", &[("filter_type", 7.0), ("resonance", 0.6)]),
            set(
                "ladder",
                &[("filter_type", 6.0), ("cutoff", 600.0), ("drive", 0.4)],
            ),
        ],
        "zdf_filter" => vec![set("low", &[("cutoff", 600.0), ("resonance", 0.6)])],
        "oscillator" | "wavetable_oscillator" => vec![
            set("unison", &[("unison_voices", 5.0), ("spread", 30.0)]),
            set(
                "fed",
                &[("feedback_amount", 0.4), ("phase_mod_amount", 2.0)],
            ),
        ],
        "sampler" => vec![set("looped", &[("loopMode", 1.0), ("loopStart", 0.2)])],
        "envelope" => vec![
            set(
                "plucked",
                &[("sustain", 0.2), ("attack", 0.03), ("decay", 0.2)],
            ),
            set(
                "staged",
                &[("sustain", 0.2), ("delay", 0.02), ("hold", 0.03)],
            ),
        ],
        "lfo" => vec![
            set("quick", &[("frequency", 5.0)]),
            set(
                "part",
                &[("frequency", 5.0), ("loopMode", 1.0), ("loopStart", 0.3)],
            ),
        ],
        "engine" => vec![
            set("driven", &[("rpm", 0.7), ("load", 0.8), ("crackle", 0.5)]),
            set(
                "idle",
                &[
                    ("rpm", 0.7),
                    ("load", 0.0),
                    ("crackle", 0.8),
                    ("start", 0.5),
                ],
            ),
        ],
        "particles" => vec![set(
            "burst",
            &[("mode", 1.0), ("build", 0.5), ("time", 0.4)],
        )],
        "nature" => (1..6)
            .map(|model| {
                let name = ["", "rain", "thunder", "wind", "sea", "brook"][model];
                set(name, &[("model", model as f64)])
            })
            .collect(),
        "hand_drum" => vec![set(
            "slapped",
            &[("press", 0.7), ("slap", 0.9), ("bend", 4.0), ("air", 0.8)],
        )],
        "shaker" => (1..3)
            .map(|model| {
                let name = ["", "comb", "hands"][model];
                let set_to = [("model", model as f64), ("density", 90.0), ("hold", 0.3)];
                set(name, &set_to)
            })
            .collect(),
        "reed" => vec![
            set("clarinet", &[("reed", 0.0), ("bore", 0.0), ("growl", 0.5)]),
            set("squeezed", &[("reed", 2.0), ("ranks", 3.0)]),
            set("mouth organ", &[("reed", 2.0), ("tube", 0.8), ("air", 0.6)]),
        ],
        "flute" => vec![
            set(
                "stopped",
                &[("pipe", 1.0), ("aim", 0.05), ("chiff", 1.0), ("puff", 1.0)],
            ),
            set(
                "rolled",
                &[
                    ("flutter", 0.6),
                    ("vibrato", 0.6),
                    ("focus", 1.0),
                    ("key_level", 3.0),
                ],
            ),
        ],
        "section" => vec![
            set("tremolo", &[("tremolo", 1.0), ("rosin", 0.8)]),
            set("octaves", &[("parts", 2.0), ("players", 7.0)]),
        ],
        "ensemble" => vec![
            set("tremolo", &[("tremolo", 1.0), ("scrape", 0.8)]),
            set(
                "alone",
                &[("players", 1.0), ("bow", 0.3), ("instrument", 3.0)],
            ),
        ],
        "bowed" => vec![
            set("tremolo", &[("tremolo", 1.0), ("bite", 1.0)]),
            set("alone", &[("players", 1.0), ("instrument", 3.0)]),
        ],
        "brass" => vec![
            set("growled", &[("growl", 0.7), ("flutter", 0.5)]),
            set("muted", &[("mute", 5.0), ("closed", 0.6)]),
            set("four", &[("players", 4.0), ("parts", 2.0)]),
            set("shaken", &[("vibrato", 60.0), ("vibrato_delay", 0.1)]),
            set(
                "pushed",
                &[("accent", 0.8), ("settle", 1.0), ("key_level", -3.0)],
            ),
        ],
        "plucked" => vec![
            set("pairs", &[("strings", 2.0), ("tremolo", 9.0)]),
            set(
                "grazing",
                &[("buzz", 0.6), ("gap", -0.02), ("exciter", 1.0)],
            ),
            set("wind", &[("exciter", 2.0), ("strings", 3.0)]),
            // (What is wound around a string is heard in the low ones.)
            set("low", &[("detune_oct", -1.0)]),
        ],
        "sympathetic" => vec![
            set("buzzing", &[("buzz", 0.8), ("coupling", 0.8)]),
            // (The pedal lifts the dampers: without any it does nothing.)
            set("dampers", &[("damper", 0.7), ("coupling", 0.8)]),
        ],
        "rotor" => vec![set(
            "geared",
            &[("gear", 0.7), ("start", 0.3), ("stop", 0.3)],
        )],
        "va_oscillator" => vec![
            set("pulse", &[("saw", 0.0), ("pulse", 1.0), ("sub", 0.5)]),
            set("unison", &[("unison", 5.0), ("detune", 30.0)]),
        ],
        "spectral_pad" => vec![set("two", &[("morph_to", 5.0), ("morph", 0.5)])],
        "string" => vec![
            set("three", &[("strings", 3.0), ("spread", 8.0), ("buzz", 0.5)]),
            set(
                "ringing",
                &[("decay", 20.0), ("pickup", 0.2), ("release_noise", 0.5)],
            ),
        ],
        "singers" => vec![
            set("alone", &[("singers", 1.0), ("vowel", 4.0)]),
            set(
                "led",
                &[
                    ("singers", 5.0),
                    ("lead", 0.7),
                    ("track", 0.7),
                    ("onset", 1.0),
                    ("shine", 9.0),
                ],
            ),
        ],
        "throat" => vec![
            set(
                "growl",
                &[
                    ("rasp", 0.5),
                    ("growl", 0.7),
                    ("flutter", 0.6),
                    ("second", 0.6),
                    ("close", 0.7),
                    ("nose", 0.4),
                ],
            ),
            set("talk", &[("call", 19.0), ("repeats", 0.0)]),
            set(
                "sung",
                &[
                    ("call", 9.0),
                    ("kind", 1.0),
                    ("repeats", 0.0),
                    ("size", 3.0),
                ],
            ),
        ],
        "piano" => vec![
            set("loose", &[("spread", 12.0), ("release_noise", 0.8)]),
            set("quill", &[("exciter", 1.0), ("octave", 0.7)]),
            set("wired", &[("pickup", 1.0), ("growl", 1.0)]),
        ],
        "coupled" => vec![
            set("bowed", &[("strike", 2.0), ("rub", 0.7), ("joint", 0.6)]),
            set("loose", &[("buzz", 0.8), ("body", 14.0), ("swing", 0.8)]),
            set("round", &[("body", 11.0), ("uneven", 3.0), ("joined", 0.0)]),
        ],
        "fretted" => vec![
            set(
                "low",
                &[
                    ("action", 0.35),
                    ("board", 1.0),
                    ("blend", 0.5),
                    ("near", 0.8),
                ],
            ),
            set(
                "fed",
                &[("feedback", 0.8), ("course", 2.0), ("humbucker", 1.0)],
            ),
            set(
                "on wood",
                &[("body", 1.0), ("strike", 0.6), ("harmonic", 2.0)],
            ),
            set(
                "slapped",
                &[
                    ("rasp", 0.6),
                    ("strike", 1.0),
                    ("angle", 1.0),
                    ("action", 0.0),
                ],
            ),
        ],
        "modal" => vec![set("damped", &[("damper", 1.0), ("beat", 3.0)])],
        "fm6" => vec![
            set(
                "loud",
                &[
                    ("op3_level", 80.0),
                    ("op4_level", 80.0),
                    ("op5_level", 80.0),
                    ("op6_level", 80.0),
                    ("feedback", 3.0),
                    ("width", 0.5),
                ],
            ),
            set(
                "six",
                &[
                    ("algorithm", 32.0),
                    ("op1_level", 70.0),
                    ("op2_level", 70.0),
                    ("op3_level", 70.0),
                    ("op4_level", 70.0),
                    ("op5_level", 70.0),
                    ("op6_level", 70.0),
                    ("width", 0.5),
                ],
            ),
        ],
        "tines" => vec![
            set("reed", &[("model", 1.0), ("swing", 0.6), ("bell", 0.8)]),
            // (How far the deep ones swing.)
            set("deep", &[("detune_oct", -3.0)]),
        ],
        "harmonic" => vec![
            set("pipes", &[("mode", 2.0), ("drawbar_4", 6.0), ("tilt", 4.0)]),
            set("tilted", &[("tilted", 1.0), ("drawbar_4", 6.0)]),
            set(
                "combed",
                &[("mode", 1.0), ("comb_depth", 0.8), ("comb_drift", 1.0)],
            ),
            set(
                "struck",
                &[
                    ("mode", 1.0),
                    ("sustain", 0.2),
                    ("decay", 0.4),
                    ("damping", 0.5),
                    ("bloom", 0.5),
                    ("shimmer", 0.6),
                    ("velocity", 0.6),
                ],
            ),
        ],
        "drum" => vec![
            set(
                "snare",
                &[("wires", 1.0), ("wires_decay", 2.0), ("slap", 1.0)],
            ),
            set("kettle", &[("body", 1.0), ("decay", 5.0), ("slap", 0.0)]),
            set("held", &[("play", 1.0), ("decay", 5.0), ("bend", 20.0)]),
        ],
        "metal" => vec![
            set("hat", &[("kind", 0.0), ("sizzle", 0.8), ("hold", 0.4)]),
            set("held", &[("play", 1.0), ("swell", 0.05)]),
            set("bell", &[("kind", 6.0), ("keytrack", 1.0)]),
        ],
        "percussion" => vec![
            set(
                "metal",
                &[
                    ("metal_level", 0.8),
                    ("metal_sizzle", 0.5),
                    ("tone_level", 0.0),
                    ("metal_decay", 3.0),
                ],
            ),
            set(
                "noise",
                &[
                    ("noise_level", 0.8),
                    ("tone_level", 0.0),
                    ("noise_decay", 2.0),
                    ("noise_tail", 0.5),
                    ("density", 0.5),
                    ("rattle", 0.3),
                ],
            ),
            set(
                "roll",
                &[("strikes", 12.0), ("play", 1.0), ("tone_decay", 0.2)],
            ),
            set(
                "held",
                &[
                    ("play", 2.0),
                    ("tone_decay", 5.0),
                    ("noise_level", 0.4),
                    ("noise_decay", 5.0),
                ],
            ),
        ],
        "stages" => vec![
            set(
                "eight",
                &[
                    ("count", 8.0),
                    ("sustain", 0.0),
                    ("time_scale", 0.2),
                    ("loop", 1.0),
                    ("loop_end", 8.0),
                    ("level4", 0.7),
                    ("level6", 0.5),
                ],
            ),
            set(
                "steps",
                &[
                    ("mode", 1.0),
                    ("count", 8.0),
                    ("rate", 12.0),
                    ("level5", 0.7),
                    ("level7", 0.5),
                ],
            ),
        ],
        "arpeggiator" => vec![
            set("fast", &[("tempo_sync", 0.0), ("rate", 30.0)]),
            set(
                "own",
                &[
                    ("chord", 17.0),
                    ("note2", 5.0),
                    ("note3", 9.0),
                    ("on4", 0.0),
                    ("gate", 1.0),
                ],
            ),
        ],
        "performance" => vec![set(
            "soon",
            &[("delay", 0.05), ("fade", 0.1), ("bias", 0.3)],
        )],
        "combine" => vec![set(
            "curved",
            &[("curve", 1.0), ("rise", 0.05), ("fall", 0.05)],
        )],
        "ring_mod" => vec![],
        "chorus" => vec![set(
            "deep",
            &[("mix", 0.8), ("feedback", 0.7), ("lfoRateHz", 2.0)],
        )],
        "delay" => vec![set("short", &[("delayMs", 30.0), ("wetMix", 0.7)])],
        "limiter" => vec![set("pressed", &[("ceilingDb", -18.0)])],
        "compressor" => vec![set("pressed", &[("thresholdDb", -30.0), ("mix", 1.0)])],
        "saturation" => vec![set("all", &[("mix", 1.0), ("drive", 5.0)])],
        "equalizer" => vec![
            set(
                "raised",
                &[
                    ("low_gain", 9.0),
                    ("mid1_gain", 9.0),
                    ("mid2_gain", 9.0),
                    ("high_gain", 9.0),
                ],
            ),
            set("two more bells", &[("mid3_gain", 9.0), ("mid4_gain", 9.0)]),
            set("cut", &[("low_cut", 250.0), ("high_cut", 3_000.0)]),
        ],
        "amp" => vec![set(
            "clean",
            &[("character", 0.0), ("drive", 0.1), ("bass", 6.0)],
        )],
        "space" => vec![set(
            "wet",
            &[
                ("mix", 0.8),
                ("decay", 5.0),
                ("shimmer", 0.5),
                ("mod_depth", 1.0),
            ],
        )],
        "motion" => vec![
            set(
                "flanger",
                &[("mode", 3.0), ("feedback", 0.7), ("rate", 1.0)],
            ),
            set("phaser", &[("mode", 4.0), ("feedback", 0.7), ("rate", 1.0)]),
        ],
        "tape_delay" => vec![
            set("short", &[("time", 30.0), ("mix", 0.7), ("feedback", 0.7)]),
            set("digital", &[("mode", 1.0), ("time", 30.0), ("mix", 0.7)]),
        ],
        "stereo_width" => vec![set("wide", &[("width", 1.8), ("bassMono", 150.0)])],
        "rotary" => vec![set("fast", &[("speed", 2.0), ("drive", 12.0)])],
        // The nodes of the classic synths, each under its synth.
        // cz101
        "phase_distortion" => vec![
            // Both lines at work, the second far off, and everything in it that a lane reaches.
            set(
                "rung",
                &[
                    ("lines", 3.0),
                    ("ring", 1.0),
                    ("l2_semi", 7.0),
                    ("width", 0.5),
                    ("l1_level_l2", 99.0),
                    ("l2_level_l2", 99.0),
                    ("l2_first", 5.0),
                    ("l2_window", 1.0),
                ],
            ),
        ],
        // juno106
        "dco_voice" => vec![set(
            "lively",
            &[
                ("pulse", 1.0),
                ("pwm", 1.0),
                ("width", 80.0),
                ("sub", 60.0),
                ("filter_env", 40.0),
                ("resonance", 60.0),
            ],
        )],
        "opl" => vec![
            set(
                "two voices",
                &[
                    ("mode", 2.0),
                    ("second_semi", 7.0),
                    ("feedback", 3.0),
                    ("feedback2", 3.0),
                    ("vibrato", 40.0),
                    ("vibrato_delay", 0.0),
                    ("pan", 1.0),
                    ("pan2", 2.0),
                ],
            ),
            set(
                "four operators",
                &[("mode", 1.0), ("connection2", 1.0), ("feedback", 5.0)],
            ),
            set(
                "arpeggio",
                &[
                    ("rows", 3.0),
                    ("loop", 1.0),
                    ("a2_note", 4.0),
                    ("a3_note", 7.0),
                    ("a3_mod", -20.0),
                    ("step_rate", 20.0),
                ],
            ),
            // (The split of the keyboard is heard in envelopes that get faster up the keys.)
            set(
                "keyboard split",
                &[
                    ("note_select", 1.0),
                    ("op1_ksr", 1.0),
                    ("op2_ksr", 1.0),
                    ("op1_decay", 5.0),
                    ("op2_hold", 0.0),
                    ("op2_release", 3.0),
                ],
            ),
        ],
        // prophet5
        "polymod" => vec![
            set(
                "poly mod",
                &[
                    ("sync", 1.0),
                    ("pm_env", 4.0),
                    ("pm_osc", 4.0),
                    ("pm_pitch", 1.0),
                    ("level_b", 0.0),
                ],
            ),
            set("wheel", &[("wheel", 8.0), ("noise", 5.0)]),
            set("hand on the wheel", &[("hand", 0.7)]),
            set("stack", &[("unison", 5.0), ("detune", 15.0)]),
        ],
        "sid" => vec![
            set(
                "filtered",
                &[
                    ("filter", 1.0),
                    ("cutoff", 900.0),
                    ("resonance", 12.0),
                    ("vibrato", 40.0),
                    ("vibrato_delay", 0.0),
                    ("pitch_steps", 0.0),
                    ("osc2", 1.0),
                    ("osc2_steps", 9.0),
                ],
            ),
            set(
                "arpeggio",
                &[
                    ("wave_rows", 3.0),
                    ("wave_loop", 1.0),
                    ("w2_note", 4.0),
                    ("w3_note", 7.0),
                    ("pulse_rows", 2.0),
                    ("pulse_loop", 1.0),
                    ("p1_to", 900.0),
                    ("p1_frames", 20.0),
                    ("p2_frames", 20.0),
                ],
            ),
        ],
        // tb303
        "acid" => vec![
            set(
                "held",
                &[
                    ("volume_decay", 20.0),
                    ("cutoff", 900.0),
                    ("resonance", 0.9),
                ],
            ),
            set(
                "pattern",
                &[
                    ("pattern", 1.0),
                    ("steps", 4.0),
                    ("tempo", 250.0),
                    ("cutoff", 900.0),
                    ("step1", 2.0),
                    ("step2", 3.0),
                    ("step4", 4.0),
                    ("note3", 12.0),
                    ("note4", -12.0),
                    ("slide", 0.2),
                ],
            ),
        ],
        // tr808
        "tr808" => vec![
            set("snare", &[("instrument", 1.0), ("decay", 0.8)]),
            set("stopped hat", &[("instrument", 14.0), ("play", 1.0)]),
        ],
        // tx81z
        "fm4" => vec![
            set(
                "bright",
                &[
                    ("algorithm", 1.0),
                    ("feedback", 6.0),
                    ("reverb", 4.0),
                    ("lfo_pitch", 40.0),
                    ("lfo_level", 60.0),
                    ("op1_tremolo", 1.0),
                    ("op2_level", 80.0),
                    ("op3_level", 75.0),
                    ("op4_level", 80.0),
                ],
            ),
            set(
                "clean",
                &[("algorithm", 8.0), ("clean", 1.0), ("op3_level", 90.0)],
            ),
        ],
        _ => vec![],
    }
}

/// The scenes with every switch and choice of the node turned, one at a time, and
/// with the settings above.
fn variations(spec: &'static NodeSpec) -> Vec<Scene> {
    let mut out = Vec::new();
    for scene in scenes(spec) {
        let mut list = vec![scene.clone()];
        list.extend(
            settings(spec.type_name)
                .iter()
                .map(|(name, sets)| scene.with(name, sets)),
        );
        for scene in list {
            out.push(scene.clone());
            if scene.play == Play::Held {
                out.push(scene.played(Play::Struck));
                out.push(scene.played(Play::High));
                // A slur is what it does when the pitch leaps under a held gate.
                if spec.type_name == "brass" {
                    out.push(scene.played(Play::Legato));
                }
            }
            for param in spec.params {
                if matches!(param.key, "active" | "is_enabled") || param.rebuild {
                    continue;
                }
                let now = scene.doc().get_param(&scene.id, param.key).unwrap();
                let others: Vec<Value> = match param.kind {
                    ParamKind::Bool => vec![json!(!now.as_bool().unwrap())],
                    ParamKind::Enum => (0..param.options.len())
                        .map(|i| json!(i))
                        .filter(|v| v != &now)
                        .collect(),
                    _ => vec![],
                };
                for value in others {
                    out.push(scene.with(&format!("{}={value}", param.key), &[(param.key, value)]));
                }
            }
        }
    }
    out
}

struct Render {
    left: Vec<f32>,
    right: Vec<f32>,
}

/// Plays the scene, `before` each block.
fn render(scene: &Scene, mut before: impl FnMut(&mut AudioEngine, usize)) -> Render {
    let json = scene.patch.to_string();
    let mut engine = cubed_dsp::seed::with_deterministic(7, || {
        let mut engine = AudioEngine::new_empty(RATE, 1, BLOCK);
        engine.init_with_patch_voices(&json, 1).unwrap();
        engine
    });
    let mut frame = AutomationFrame::with_dimensions(1, 4, BLOCK);
    engine.fill_macro_values(&mut frame);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut out = Render {
        left: Vec::with_capacity((WARM + MOVING) * BLOCK),
        right: Vec::with_capacity((WARM + MOVING) * BLOCK),
    };
    for block in 0..WARM + MOVING {
        let (gate, note) = match scene.play {
            Play::Held => (1.0, NOTE),
            Play::Struck => (if block % 70 < 45 { 1.0 } else { 0.0 }, NOTE),
            Play::High => (1.0, NOTE * 3.0),
            Play::Legato => (1.0, if block % 90 < 45 { NOTE } else { NOTE * 1.5 }),
        };
        if let Some(moving) = block.checked_sub(WARM) {
            before(&mut engine, moving);
        }
        let velocity = if scene.play == Play::High { 0.5 } else { 0.9 };
        frame.set_voice_values(0, gate, note, velocity, 1.0);
        give_input(&mut engine, block * BLOCK);
        engine.process_with_frame_instrument(&frame, &mut l, &mut r);
        out.left.extend_from_slice(&l);
        out.right.extend_from_slice(&r);
    }
    out
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn max_step(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

/// The biggest jump at a block's edge, which is where a parameter changes, that the
/// sound does not make by itself elsewhere: how far a sample lies from where the last
/// three were heading, less the farthest any does within the blocks.
fn edge(x: &[f32]) -> f32 {
    let off = |n: usize| (x[n] - 3.0 * x[n - 1] + 3.0 * x[n - 2] - x[n - 3]).abs();
    let (mut at_edges, mut within) = (0.0f32, 0.0f32);
    for n in BLOCK..x.len() {
        match n % BLOCK {
            0 => at_edges = at_edges.max(off(n)),
            1..=3 => {}
            _ => within = within.max(off(n)),
        }
    }
    at_edges - within
}

/// The lane's value at each block, as a lane of a song moves: towards its target,
/// so far a block and no farther.
fn lane(
    type_name: &str,
    spec: &ParamSpec,
    start: f32,
    how: Automation,
    sine: bool,
) -> impl FnMut(usize) -> f32 {
    let spec = *spec;
    let mut at = spec.position(start);
    let speed = catalog::automation_speed(type_name, &spec);
    move |block| {
        let seconds = block as f32 * BLOCK as f32 / RATE;
        let target = if sine {
            0.5 - 0.5 * (std::f32::consts::TAU * 2.0 * seconds).cos()
        } else if (seconds * 16.0) as usize & 1 == 0 {
            1.0
        } else {
            0.0
        };
        if how == Automation::Step {
            let last = match spec.kind {
                ParamKind::Enum => (spec.options.len() - 1) as f32,
                ParamKind::Bool => 1.0,
                _ => return (spec.min + target as f64 * (spec.max - spec.min)).round() as f32,
            };
            return (target * last).round();
        }
        at += (target - at).clamp(-speed, speed);
        spec.value_at(at)
    }
}

struct Outcome {
    scene: String,
    /// The biggest step against the biggest of the steady notes, for the square and
    /// the sine.
    square: f32,
    sine: f32,
    /// The jump at the edges of blocks, in dB under the peak.
    edge_db: f32,
    peak: f32,
    /// The peak while it moves against the loudest steady note's.
    louder: f32,
}

/// What the parameter does in this scene, or `None` if it is not heard there.
fn measure(
    type_name: &str,
    scene: &Scene,
    param: &ParamSpec,
    index: u16,
    how: Automation,
) -> Option<Outcome> {
    let values: Vec<f32> = match (how, param.kind) {
        (Automation::Smooth, _) => (0..=8).map(|i| param.value_at(i as f32 / 8.0)).collect(),
        (_, ParamKind::Enum) => (0..param.options.len()).map(|i| i as f32).collect(),
        (_, ParamKind::Bool) => vec![0.0, 1.0],
        _ => vec![param.min as f32, param.default as f32, param.max as f32],
    };
    let steady: Vec<Render> = values
        .iter()
        .map(|v| {
            let set = match param.kind {
                ParamKind::Bool => json!(*v != 0.0),
                ParamKind::Float => json!(*v),
                _ => json!(*v as i64),
            };
            render(&scene.with("", &[(param.key, set)]), |_, _| {})
        })
        .collect();
    let level = steady
        .iter()
        .map(|s| peak(&s.left).max(peak(&s.right)))
        .fold(0.0, f32::max);
    let differs = |x: &Render, y: &Render| {
        max_abs_diff(&x.left, &y.left).max(max_abs_diff(&x.right, &y.right)) > 3e-4 * level
    };
    if level < 1e-5 || !steady[1..].iter().any(|s| differs(s, &steady[0])) {
        return None;
    }
    let node = node_key(&scene.id).unwrap();
    let start = steady_start(scene, param);
    let own = |x: &Render| (max_step(&x.left), max_step(&x.right));
    let (step_l, step_r) = steady
        .iter()
        .map(own)
        .fold((0.0f32, 0.0f32), |a, b| (a.0.max(b.0), a.1.max(b.1)));
    let moved = |sine: bool| {
        let mut lane = lane(type_name, param, start, how, sine);
        render(scene, |engine, block| {
            engine.automate_param(node, index, lane(block)).unwrap();
        })
    };
    let (square, sine) = (moved(false), moved(true));
    let ratio = |x: &Render| {
        let (l, r) = own(x);
        (l / step_l.max(1e-4)).max(r / step_r.max(1e-4))
    };
    let edges = |x: &Render| edge(&x.left).max(edge(&x.right));
    let steady_edge = steady.iter().map(edges).fold(0.0, f32::max);
    let edges = edges(&square).max(edges(&sine)) - steady_edge;
    Some(Outcome {
        scene: scene.name.clone(),
        square: ratio(&square),
        sine: ratio(&sine),
        edge_db: 20.0 * (edges.max(1e-7) / level).log10(),
        peak: level,
        louder: [&square, &sine]
            .map(|x| peak(&x.left).max(peak(&x.right)))
            .into_iter()
            .fold(0.0, f32::max)
            / level,
    })
}

fn steady_start(scene: &Scene, param: &ParamSpec) -> f32 {
    match scene.doc().get_param(&scene.id, param.key).unwrap() {
        Value::Bool(b) => b as u8 as f32,
        value => value.as_f64().unwrap() as f32,
    }
}

/// Every parameter that can be automated: (node type, index, parameter, how).
fn targets() -> Vec<(&'static NodeSpec, u16, &'static ParamSpec, Automation)> {
    let mut out = Vec::new();
    for spec in catalog::all_specs() {
        for (index, param) in spec.params.iter().enumerate() {
            if let Some(how) = catalog::automation(spec.type_name, param) {
                out.push((spec, index as u16, param, how));
            }
        }
    }
    out
}

/// Runs `work` for each item on a few threads and gives the results in order.
fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::env::var("CUBED_TEST_THREADS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(6);
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(i) else {
                            return mine;
                        };
                        mine.push((i, work(item)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// How far a parameter's biggest step may go over that of the steady notes. More than
/// twice only where the way from one value to the next is a sound of its own, as smooth
/// as any other: none of these jumps where a block begins, which is where the lane moves.
fn tolerance(type_name: &str, key: &str) -> f32 {
    match (type_name, key) {
        // A comb is a delay line: it bends the pitch of what is in it, as a tape does.
        ("zdf_filter", "cutoff") => 30.0,
        ("tape_delay", "time") => 5.0,
        // The trigger of a sample and hold: it takes another sample.
        ("combine", "b_amount") => 60.0,
        // A square LFO's flank, wherever the wave is just then.
        ("lfo", "frequency") => 3.0,
        // Bodies that ring on with what they were given before.
        ("string", "buzz" | "decay") | ("modal", "brightness") => 3.0,
        ("percussion", "attack") => 2.2,
        // A tine that swings as wide as a low one does and is tuned up: it barks higher.
        ("tines", "detune_semi") => 3.0,
        // A chip whose level goes with the pitch: both turn in the same step.
        ("opl", "detune_semi") => 4.0,
        _ => 2.0,
    }
}

/// Moves every parameter that can be automated, in the first `most` scenes where it is
/// heard, and says which click. Prints a line for each if `loud`.
fn check(only: &str, most: usize, loud: bool) {
    let wanted = |spec: &NodeSpec| only.is_empty() || only.split(',').any(|t| t == spec.type_name);
    let targets: Vec<_> = targets().into_iter().filter(|t| wanted(t.0)).collect();
    let scenes: std::collections::BTreeMap<_, _> = catalog::all_specs()
        .filter(|spec| wanted(spec))
        .map(|spec| (spec.type_name, variations(spec)))
        .collect();
    // One job is one scene of a parameter if all are asked for, else a parameter.
    let mut jobs = Vec::new();
    for (i, target) in targets.iter().enumerate() {
        let count = scenes[target.0.type_name].len();
        if most == usize::MAX {
            jobs.extend((0..count).map(|scene| (i, scene..scene + 1)));
        } else {
            jobs.push((i, 0..count));
        }
    }
    let found = in_parallel(&jobs, |(i, range)| {
        let (spec, index, param, how) = targets[*i];
        scenes[spec.type_name][range.clone()]
            .iter()
            .filter_map(|scene| measure(spec.type_name, scene, param, index, how))
            .take(most)
            .collect::<Vec<_>>()
    });
    let mut heard = vec![false; targets.len()];
    let mut clicks = Vec::new();
    for ((i, _), outcomes) in jobs.iter().zip(found) {
        let (spec, _, param, how) = targets[*i];
        let name = format!("{}.{} {}", spec.type_name, param.key, how.name());
        for o in outcomes {
            heard[*i] = true;
            let line = format!(
                "{name} | {} | {:.2} | {:.2} | {:.0} | {:.3} | {:.2}",
                o.scene, o.square, o.sine, o.edge_db, o.peak, o.louder
            );
            if loud {
                println!("{line}");
            }
            if o.square.max(o.sine) > tolerance(spec.type_name, param.key) {
                clicks.push(line);
            }
        }
    }
    let silent: Vec<_> = targets
        .iter()
        .zip(heard)
        .filter(|(_, heard)| !heard)
        .map(|((spec, _, param, _), _)| format!("{}.{}", spec.type_name, param.key))
        .collect();
    assert!(
        silent.is_empty(),
        "heard in no scene, so nothing is known of them: {silent:?}"
    );
    assert!(
        clicks.is_empty(),
        "parameter | scene | biggest step on a square lane and on a sine, against the \
         steady notes' | jump where a block begins, dB | peak | louder:\n{}",
        clicks.join("\n")
    );
}

#[test]
fn a_lane_moves_every_automatable_parameter_without_a_click() {
    check("", 2, false);
}

/// A frequency that moves while a sample and hold is on its way to the next value: the way
/// goes on from where it is.
#[test]
fn a_sample_and_hold_does_not_jump_where_its_frequency_moves() {
    let spec = catalog::node_spec("lfo").unwrap();
    let index = spec.param_index("frequency").unwrap();
    let held = [("waveform", json!(5)), ("frequency", json!(5.0))];
    let scene = scenes(spec)[0].with("sample and hold", &held);
    let (frequency, how) = (&spec.params[index], Automation::Smooth);
    let o = measure("lfo", &scene, frequency, index as u16, how).unwrap();
    assert!(
        o.square < 1.5 && o.sine < 1.5 && o.edge_db < -100.0,
        "{} and {} of the steady steps, {} dB at a block's edge",
        o.square,
        o.sine,
        o.edge_db
    );
}

/// The whole survey: every parameter in every scene where it is heard, a minute and a
/// half on twelve cores. `CUBED_SURVEY` may name node types, with commas.
#[test]
#[ignore = "the survey behind `catalog::automation`; run it by hand"]
fn survey() {
    let only = std::env::var("CUBED_SURVEY").unwrap_or_default();
    check(&only, usize::MAX, true);
}

thread_local! {
    static COUNTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ALLOCATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts the allocations of a thread that switched counting on.
struct Counting;

fn count_one() {
    if COUNTING.with(std::cell::Cell::get) {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_one();
        System.alloc(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_one();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn a_moving_lane_allocates_and_frees_nothing() {
    let targets = targets();
    let counts = in_parallel(&targets, |(spec, index, param, how)| {
        let scene = &scenes(spec)[0];
        let start = steady_start(scene, param);
        let node = node_key(&scene.id).unwrap();
        let mut lane = lane(spec.type_name, param, start, *how, false);
        ALLOCATIONS.with(|n| n.set(0));
        let mut counted = 0;
        render(scene, |engine, block| {
            // From this block on to the last.
            COUNTING.with(|c| c.set(true));
            engine.automate_param(node, *index, lane(block)).unwrap();
            if block + 1 == MOVING {
                COUNTING.with(|c| c.set(false));
                counted = ALLOCATIONS.with(std::cell::Cell::get);
            }
        });
        counted
    });
    let guilty: Vec<_> = targets
        .iter()
        .zip(counts)
        .filter(|(_, count)| *count > 0)
        .map(|((spec, _, param, _), count)| format!("{}.{}: {count}", spec.type_name, param.key))
        .collect();
    assert!(guilty.is_empty(), "{guilty:?}");
}

#[test]
fn automate_param_takes_over_and_refuses_what_it_must() {
    let scene = &scenes(catalog::node_spec("filter").unwrap())[0];
    let node = node_key(&scene.id).unwrap();
    let index = |key| catalog::param_index("filter", key).unwrap() as u16;
    let mut engine = AudioEngine::new_empty(RATE, 1, BLOCK);
    engine
        .init_with_patch_voices(&scene.patch.to_string(), 1)
        .unwrap();
    // A glide and an edit that waits for the dip, both overtaken.
    for (key, near, far, lane) in [
        ("resonance", 0.1, 0.1, 0.5),
        ("cutoff", 500.0, 500.0, 900.0),
    ] {
        let before = engine.param_value(node, index(key)).unwrap();
        assert_ne!(before, near);
        engine
            .edit_param(ParamEdit::new(node, index(key), far))
            .unwrap();
        assert!(engine.edits_in_flight(), "{key}");
        engine.automate_param(node, index(key), lane).unwrap();
        assert!(!engine.edits_in_flight(), "{key}");
        assert_eq!(engine.param_value(node, index(key)), Some(lane));
    }
    // Held to the range, and never no number.
    engine.automate_param(node, index("cutoff"), 1e9).unwrap();
    assert_eq!(engine.param_value(node, index("cutoff")), Some(20_000.0));
    engine
        .automate_param(node, index("cutoff"), f32::NAN)
        .unwrap();
    assert_eq!(engine.param_value(node, index("cutoff")), Some(20_000.0));
    assert_eq!(
        engine.automate_param(node, 99, 0.0),
        Err(EditError::UnknownParam)
    );
    assert_eq!(
        engine.automate_param(node ^ 1, 0, 0.0),
        Err(EditError::UnknownNode)
    );
    let pad = &scenes(catalog::node_spec("spectral_pad").unwrap())[0];
    let bandwidth = catalog::param_index("spectral_pad", "bandwidth").unwrap() as u16;
    engine
        .init_with_patch_voices(&pad.patch.to_string(), 1)
        .unwrap();
    assert_eq!(
        engine.automate_param(node_key(&pad.id).unwrap(), bandwidth, 2.0),
        Err(EditError::NeedsRebuild)
    );
}

#[test]
fn the_catalogue_says_what_can_be_automated() {
    let how = |type_name, key| {
        let spec = catalog::node_spec(type_name).unwrap();
        catalog::automation(type_name, spec.param(key).unwrap())
    };
    use Automation::{Smooth, Step};
    for (type_name, key, expected) in [
        ("filter", "cutoff", Some(Smooth)),
        ("zdf_filter", "cutoff", Some(Smooth)),
        ("lfo", "gain", Some(Smooth)),
        ("space", "mix", Some(Smooth)),
        ("oscillator", "detune_semi", Some(Step)),
        ("rotary", "speed", Some(Step)),
        ("chorus", "active", Some(Step)),
        // A dip of the output, something to build, a click.
        ("oscillator", "waveform", None),
        ("spectral_pad", "bandwidth", None),
        ("sampler", "loopStart", None),
    ] {
        assert_eq!(how(type_name, key), expected, "{type_name}.{key}");
    }
    // The patch's own parameters are no node's.
    assert_eq!(catalog::automation("", &catalog::INSTRUMENT_GAIN), None);
}

/// What a moving lane costs, in nanoseconds a block of an engine with eight sounding
/// voices: the block with the lane less the same block without.
fn cost(
    type_name: &str,
    scene: &Scene,
    param: &ParamSpec,
    index: u16,
    how: Automation,
) -> (f64, f64) {
    let json = scene.patch.to_string();
    let node = node_key(&scene.id).unwrap();
    let start = steady_start(scene, param);
    let run = |moving: bool| {
        let mut engine = cubed_dsp::seed::with_deterministic(7, || {
            let mut engine = AudioEngine::new_empty(RATE, 8, BLOCK);
            engine.init_with_patch_voices(&json, 8).unwrap();
            engine
        });
        let mut frame = AutomationFrame::with_dimensions(8, 4, BLOCK);
        engine.fill_macro_values(&mut frame);
        for voice in 0..8 {
            frame.set_voice_values(voice, 1.0, NOTE * (1.0 + voice as f32 * 0.2), 0.9, 1.0);
        }
        let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        let mut lane = lane(type_name, param, start, how, true);
        let mut times = Vec::with_capacity(400);
        for block in 0..400 {
            let value = lane(block);
            give_input(&mut engine, block * BLOCK);
            let begun = std::time::Instant::now();
            if moving {
                engine.automate_param(node, index, value).unwrap();
            }
            engine.process_with_frame_instrument(&frame, &mut l, &mut r);
            if block >= 40 {
                times.push(begun.elapsed().as_nanos() as f64);
            }
        }
        times.sort_by(f64::total_cmp);
        // Without what else the machine did.
        let calm = &times[..times.len() * 3 / 4];
        calm.iter().sum::<f64>() / calm.len() as f64
    };
    let best = |moving| (0..3).map(|_| run(moving)).fold(f64::INFINITY, f64::min);
    let still = best(false);
    (best(true) - still, still)
}

#[test]
#[ignore = "the survey behind `catalog::automation`; run it by hand"]
fn survey_of_the_cost() {
    let jobs = targets();
    let costs = in_parallel(&jobs, |(spec, index, param, how)| {
        let scene = &scenes(spec)[0];
        cost(spec.type_name, scene, param, *index, *how)
    });
    let mut rows: Vec<_> = jobs.iter().zip(costs).collect();
    rows.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    for ((spec, _, param, how), (extra, still)) in rows {
        println!(
            "{:9.0} ns of {:8.0} | {}.{} {}",
            extra,
            still,
            spec.type_name,
            param.key,
            how.name()
        );
    }
}
