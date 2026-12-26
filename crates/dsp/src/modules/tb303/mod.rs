//! An acid bass: the whole voice of a Roland TB-303, and its way to play patterns.
//!
//! One oscillator, a saw or a square ([`wave`]), goes through a ladder of diodes ([`ladder`]) to an
//! amplifier. An envelope with nothing but a decay opens the filter, another closes the amplifier, and
//! accents push both ([`circuit`]). The filter does not follow the key. Three things make it what it
//! is, and none can be had from an oscillator, a filter and two envelopes side by side:
//!
//! - *Slides*: a note that begins while the one before is held does not start the envelopes again;
//!   its pitch goes over in the same time whatever the interval (`slide`).
//! - *Accents*: a note struck at `accent_from` or harder, 110 of 127 if nothing is said. Velocity
//!   does nothing else here.
//! - *Patterns*: with `pattern` on, a held key plays up to sixteen steps, each a note, a rest or a
//!   tie, with accents and slides of its own ([`pattern`]); the key transposes it. The tempo is the
//!   node's own, or with `tempo_sync` the song's, whatever that does: then the pattern begins with the
//!   key, or it stands on the song's beat, as if it had been started with the song.
//!
//! Whoever plays it turns the filter while it runs. `cutoff_hand` and `resonance_hand` are for that:
//! with one in the middle its knob stands where it is set, and from there it goes to the ends that the
//! instrument's own knob has, wherever that is. A controller wired to them reaches all of the
//! instrument and nothing beyond it.
//!
//! The sound is the same left and right. Two more outputs tell other nodes of the gate and of the
//! accents, those of the pattern too.
//!
//! The figures come from Roland's service notes of 1982, Robin Whittle's manual of his Devil Fish
//! changes to the instrument, Tim Stinchcombe's analysis of the filter, and the measurements that
//! Robin Schmidt published with his Open303 (facts, not code).

mod circuit;
#[cfg(test)]
mod in_time_tests;
mod ladder;
mod pattern;
#[cfg(test)]
mod tests;
mod voice;
mod wave;

use self::pattern::STEPS;
use self::voice::{Core, Heard, Played};
use super::kit::{Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, control_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Note, Outputs, PortId};

const WAVE: usize = 1;
const CUTOFF: usize = 2;
const RESONANCE: usize = 3;
const ENV_MOD: usize = 4;
const DECAY: usize = 5;
const ACCENT: usize = 6;
const ACCENT_FROM: usize = 7;
const ACCENT_DECAY: usize = 8;
const SWEEP: usize = 9;
const SLIDE: usize = 10;
const DRIVE: usize = 11;
const TRACKING: usize = 12;
const ATTACK: usize = 13;
const VOLUME_DECAY: usize = 14;
const RELEASE: usize = 15;
const VELOCITY: usize = 16;
const DETUNE_OCT: usize = 17;
const DETUNE_SEMI: usize = 18;
const DETUNE_CENTS: usize = 19;
const GAIN: usize = 20;
const PATTERN: usize = 21;
const TEMPO: usize = 22;
const PATTERN_STEPS: usize = 23;
const DIVISION: usize = 24;
const SWING: usize = 25;
const NOTE: usize = 26;
const STEP: usize = NOTE + STEPS;
const CUTOFF_HAND: usize = STEP + STEPS;
const RESONANCE_HAND: usize = CUTOFF_HAND + 1;
const TEMPO_SYNC: usize = RESONANCE_HAND + 1;
const PARAMS: usize = TEMPO_SYNC + 1;

/// `tempo_sync`: on the song's beat.
const ON_BEAT: f32 = 2.0;

/// The parameters with a control input, in the order of [`Heard::lane`].
const LANES: [usize; 11] = [
    WAVE,
    CUTOFF,
    RESONANCE,
    ENV_MOD,
    DECAY,
    ACCENT,
    DRIVE,
    TEMPO,
    GAIN,
    CUTOFF_HAND,
    RESONANCE_HAND,
];
const fn note(key: &'static str, label: &'static str) -> ParamSpec {
    ParamSpec::int(key, label, -24.0, 24.0, 0.0).unit("st")
}

const fn step(key: &'static str, label: &'static str) -> ParamSpec {
    ParamSpec::enumeration(
        key,
        label,
        &["Rest", "Note", "Accent", "Slide", "Accent and slide", "Tie"],
        1,
    )
}

pub struct Acid {
    lanes: [Lane; LANES.len()],
    pitch: Pitch,
    gate: Gate,
    core: Core,
    sound: Vec<f32>,
    gates: Vec<f32>,
    accents: Vec<f32>,
}

impl VoiceModule for Acid {
    const SPEC: NodeSpec = NodeSpec::module(
        "acid",
        "Acid bass",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::CutoffMod, "Cutoff"),
            modulated(PortId::ResonanceMod, "Resonance"),
            modulated(PortId::EnvelopeMod, "Envelope depth"),
            modulated(PortId::ParamMod1, "Decay"),
            modulated(PortId::ParamMod2, "Accent"),
            modulated(PortId::ParamMod3, "Wave"),
            modulated(PortId::ParamMod4, "Drive"),
            modulated(PortId::ModIndex, "Cutoff by hand"),
            modulated(PortId::WetDryMix, "Resonance by hand"),
            modulated(PortId::PhaseMod, "Tempo"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
            control_out(PortId::AudioOutput2, "Gate"),
            control_out(PortId::AudioOutput3, "Accent"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("wave", "Saw to square", 0.0, 1.0, 0.0)
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("cutoff", "Cutoff", 40.0, 10_000.0, 400.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::CutoffMod),
            ParamSpec::float("resonance", "Resonance", 0.0, 2.0, 0.6)
                .modulated_by(PortId::ResonanceMod),
            ParamSpec::float("env_mod", "Envelope depth", 0.0, 1.0, 0.5)
                .modulated_by(PortId::EnvelopeMod),
            ParamSpec::float("decay", "Decay", 0.03, 5.0, 0.4)
                .unit("s")
                .log()
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("accent", "Accent", 0.0, 1.0, 0.6).modulated_by(PortId::ParamMod2),
            ParamSpec::float("accent_from", "Accent from velocity", 0.0, 1.0, 0.865),
            ParamSpec::float("accent_decay", "Accent decay", 0.03, 5.0, 0.2)
                .unit("s")
                .log(),
            ParamSpec::float("sweep", "Accent sweep time", 0.1, 10.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("slide", "Slide time", 0.0, 0.5, 0.06).unit("s"),
            ParamSpec::float("drive", "Drive", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("tracking", "Key tracking", 0.0, 1.0, 0.0),
            ParamSpec::float("attack", "Attack", 0.0003, 0.3, 0.003)
                .unit("s")
                .log(),
            ParamSpec::float("volume_decay", "Volume decay", 0.1, 30.0, 3.5)
                .unit("s")
                .log(),
            ParamSpec::float("release", "Release", 0.002, 2.0, 0.016)
                .unit("s")
                .log(),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 0.0),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0).unit("ct"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::boolean("pattern", "Play the pattern", false),
            ParamSpec::float("tempo", "Tempo", 40.0, 300.0, 125.0)
                .unit("bpm")
                .log()
                .modulated_by(PortId::PhaseMod),
            ParamSpec::int("steps", "Steps", 1.0, 16.0, 16.0),
            ParamSpec::enumeration("division", "A step is", &["A sixteenth", "A triplet"], 0),
            ParamSpec::float("swing", "Swing", 0.0, 0.6, 0.0),
            note("note1", "Note 1"),
            note("note2", "Note 2"),
            note("note3", "Note 3"),
            note("note4", "Note 4"),
            note("note5", "Note 5"),
            note("note6", "Note 6"),
            note("note7", "Note 7"),
            note("note8", "Note 8"),
            note("note9", "Note 9"),
            note("note10", "Note 10"),
            note("note11", "Note 11"),
            note("note12", "Note 12"),
            note("note13", "Note 13"),
            note("note14", "Note 14"),
            note("note15", "Note 15"),
            note("note16", "Note 16"),
            step("step1", "Step 1"),
            step("step2", "Step 2"),
            step("step3", "Step 3"),
            step("step4", "Step 4"),
            step("step5", "Step 5"),
            step("step6", "Step 6"),
            step("step7", "Step 7"),
            step("step8", "Step 8"),
            step("step9", "Step 9"),
            step("step10", "Step 10"),
            step("step11", "Step 11"),
            step("step12", "Step 12"),
            step("step13", "Step 13"),
            step("step14", "Step 14"),
            step("step15", "Step 15"),
            step("step16", "Step 16"),
            ParamSpec::float("cutoff_hand", "Cutoff by hand", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ModIndex),
            ParamSpec::float("resonance_hand", "Resonance by hand", 0.0, 1.0, 0.5)
                .modulated_by(PortId::WetDryMix),
            ParamSpec::enumeration(
                "tempo_sync",
                "Tempo from",
                &[
                    "Its own",
                    "The song, from the key on",
                    "The song, on its beat",
                ],
                0,
            )
            .fresh(1.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Acid {
            lanes: LANES.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            core: Core::new(ctx),
            sound: vec![0.0; ctx.block_size],
            gates: vec![0.0; ctx.block_size],
            accents: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.core.set[index] = value;
        if let Some(lane) = LANES.iter().position(|l| *l == index) {
            self.lanes[lane].set(value);
        }
        let set = &self.core.set;
        match index {
            DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS => {
                let semitones =
                    12.0 * set[DETUNE_OCT] + set[DETUNE_SEMI] + 0.01 * set[DETUNE_CENTS];
                self.pitch.tune(semitones);
            }
            CUTOFF => self.core.set_reach(),
            PATTERN_STEPS => self.core.pattern.steps = value as usize,
            SWING => self.core.pattern.swing = f64::from(value),
            NOTE.. => {
                let at = index - NOTE;
                if at < STEPS {
                    self.core.pattern.notes[at] = value;
                } else if let Some(kind) = self.core.pattern.kinds.get_mut(at - STEPS) {
                    *kind = value as u8;
                }
            }
            _ => {}
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        self.core.beat = note.beat;
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.sound.len());
        let core = &mut self.core;
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        if !core.sounding {
            // Nobody hears a key come up, but it may go down again in this block.
            while let Some((i, Edge::Off)) = edge {
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            if edge.is_none() {
                core.rest(frames);
                super::silence(outputs, frames);
                return;
            }
            // What was set while it was silent is there at once.
            self.lanes.iter_mut().for_each(Lane::snap);
        }
        let hz = self.pitch.fill(inputs, frames);
        let note = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) if !source.buffer.is_empty() => source.buffer,
            _ => &[440.0],
        };
        let heard = Heard {
            lane: self.lanes.each_mut().map(|lane| lane.fill(inputs, frames)),
            hz,
            note,
            inputs,
        };
        let mut played = Played {
            sound: &mut self.sound[..frames],
            gate: &mut self.gates[..frames],
            accent: &mut self.accents[..frames],
        };
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&heard, &mut played, at, to);
            at = to;
            let Some((i, what)) = edge else { break };
            core.key(&heard, i, what == Edge::On);
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        core.flush();
        for port in [PortId::AudioOutput0, PortId::AudioOutput1] {
            if let Some(out) = outputs.get_mut(&port) {
                for ((out, x), gain) in out.iter_mut().zip(&self.sound).zip(heard.lane[8]) {
                    *out = x * gain;
                }
            }
        }
        for (port, told) in [
            (PortId::AudioOutput2, &self.gates),
            (PortId::AudioOutput3, &self.accents),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                for (out, x) in out.iter_mut().zip(told) {
                    *out = *x;
                }
            }
        }
    }

    fn rest(&mut self, samples: usize) {
        self.core.rest(samples);
    }

    fn keeps_sounding(&self) -> bool {
        self.core.sounding
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.silence();
    }
}
