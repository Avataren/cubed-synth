//! Plucked and hammered strings on a body: guitars, lutes, banjos, a sitar, zithers, harps.
//!
//! The node is the whole instrument by its modes, each a decaying sine of its own ([`bank`]):
//!
//! - **The string** ([`strings`]) swings two ways, into the top and along it, or it is a
//!   course of up to four. Each partial has the pitch that stiffness gives it, and loses what
//!   air, the material and the bridge take.
//! - **The body** ([`bodies`]) is what the bridge stands on. What it takes from a partial is
//!   what one hears of it; it also rings by itself for a moment when a string is let go: the
//!   knock before the note.
//! - **The hand** ([`hands`]): flesh, nail, plectrum or a small hammer, which lasts for as
//!   long as it touches; or the wind, which plays the partials it can reach.
//! - **The edge** ([`bank::Edge`]): a bridge that is curved so that the string grazes it, or
//!   a neck or a fret that a wide swing reaches: it moves the swing up into high partials and
//!   back. That is the voice of a sitar, a tanpura and a shamisen.
//!
//! Everything is set once a note, exactly, and then costs a few additions a partial; what has
//! died away costs nothing.

mod bank;
mod bodies;
mod hands;
mod player;
mod strings;
#[cfg(test)]
mod tests;
mod touched;

use self::player::{Controls, Core, Settings};
use super::kit::{self, connected, Edge as GateEdge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::touch::Reached;
use crate::traits::{Inputs, Note, Outputs, PortId};
use crate::Touch;

const EXCITER: usize = 1;
const POSITION: usize = 2;
const HARDNESS: usize = 3;
const VEL_HARDNESS: usize = 4;
const VEL_LEVEL: usize = 5;
const ANGLE: usize = 6;
const NOISE: usize = 7;
const DECAY: usize = 8;
const DECAY_KEY: usize = 9;
const DAMPING: usize = 10;
const MUTE: usize = 11;
const RELEASE: usize = 12;
const RELEASE_NOISE: usize = 13;
const STIFFNESS: usize = 14;
const STRINGS: usize = 15;
const SPREAD: usize = 16;
const OCTAVE_BELOW: usize = 17;
const HARMONIC: usize = 18;
const TENSION: usize = 19;
const BUZZ: usize = 20;
const GAP: usize = 21;
const BUZZ_AT: usize = 22;
const BODY_TYPE: usize = 23;
const BODY_AMOUNT: usize = 24;
const BODY_SIZE: usize = 25;
const LOAD: usize = 26;
const KNOCK: usize = 27;
const TREMOLO: usize = 28;
const VARIATION: usize = 29;
const WIDTH: usize = 30;
const GAIN: usize = 31;
const OCTAVE: usize = 32;
const SEMITONES: usize = 33;
const CENTS: usize = 34;
const PROMPT: usize = 35;
const LOW_CUT: usize = 36;
const WOUND: usize = 37;
const QUICK: usize = 38;

pub struct Plucked {
    pitch: Pitch,
    gate: Gate,
    position: Lane,
    hardness: Lane,
    damping: Lane,
    mute: Lane,
    gap: Lane,
    tremolo: Lane,
    width: Lane,
    gain: Lane,
    tuning: [f32; 3],
    input: Vec<f32>,
    set: Settings,
    /// What the hands do to this note, what that makes of the settings, and whether that is to
    /// be worked out again.
    touch: Touch,
    touched: Settings,
    changed: bool,
    core: Core,
}

impl VoiceModule for Plucked {
    const SPEC: NodeSpec = NodeSpec::module(
        "plucked",
        "Plucked strings",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            audio_in(PortId::AudioInput0, "In"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Position"),
            modulated(PortId::ParamMod2, "Damping"),
            modulated(PortId::ParamMod3, "Hardness"),
            modulated(PortId::ParamMod4, "Mute"),
            modulated(PortId::AttackMod, "Tremolo"),
            modulated(PortId::ResonanceMod, "Bridge gap"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("exciter", "Played by", &["Hand", "Hammer", "Wind"], 0),
            ParamSpec::float("position", "Position", 0.02, 0.5, 0.18)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("hardness", "Flesh to pick", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("vel_hardness", "Velocity to hardness", 0.0, 1.0, 0.5),
            ParamSpec::float("vel_level", "Velocity to level", 0.0, 1.0, 0.75),
            ParamSpec::float("angle", "Into the top", 0.0, 1.0, 0.6),
            ParamSpec::float("noise", "Finger noise", 0.0, 1.0, 0.2),
            ParamSpec::float("decay", "Decay", 0.1, 60.0, 8.0)
                .unit("s")
                .log(),
            ParamSpec::float("decay_key", "Decay by key", 0.0, 1.0, 0.4),
            ParamSpec::float("damping", "Damping of highs", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("mute", "Palm", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("release", "Release", 0.02, 30.0, 0.15)
                .unit("s")
                .log(),
            ParamSpec::float("release_noise", "Release noise", 0.0, 1.0, 0.1),
            ParamSpec::float("stiffness", "Stiffness", 0.0, 1.0, 0.35),
            ParamSpec::int("strings", "Strings", 1.0, 4.0, 1.0),
            ParamSpec::float("spread", "String detune", 0.0, 50.0, 4.0).unit("cents"),
            ParamSpec::float("octave_below", "Octave strings below", 16.0, 20_000.0, 16.0)
                .unit("Hz")
                .log(),
            ParamSpec::int("harmonic", "Harmonic", 1.0, 8.0, 1.0),
            ParamSpec::float("tension", "Pitch drop", 0.0, 1.0, 0.1),
            ParamSpec::float("buzz", "Buzz", 0.0, 1.0, 0.0),
            ParamSpec::float("gap", "Bridge gap", -1.0, 1.0, -0.1)
                .modulated_by(PortId::ResonanceMod),
            ParamSpec::float("buzz_at", "Buzz place", 0.004, 0.5, 0.016).log(),
            ParamSpec::enumeration("body_type", "Body type", &bodies::KINDS, 1),
            ParamSpec::float("body", "Body", 0.0, 1.0, 1.0),
            ParamSpec::float("body_size", "Body size", 0.25, 4.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("load", "Bridge gives way", 0.0, 1.0, 0.5),
            ParamSpec::float("knock", "Knock", 0.0, 2.0, 1.0),
            ParamSpec::float("tremolo", "Tremolo", 0.0, 24.0, 0.0)
                .unit("Hz")
                .modulated_by(PortId::AttackMod),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.4),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.3),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0).unit("oct"),
            ParamSpec::int("detune_semi", "Semitone", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine", -100.0, 100.0, 0.0).unit("cents"),
            ParamSpec::float("prompt", "Falls at first", 0.0, 1.0, 0.0),
            ParamSpec::float("low_cut", "Weak below", 0.0, 1000.0, 0.0).unit("Hz"),
            ParamSpec::float("wound", "Low strings duller", 0.0, 1.0, 0.0),
            ParamSpec::float("quick", "Highs fall at first", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Plucked {
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            position: lane(POSITION),
            hardness: lane(HARDNESS),
            damping: lane(DAMPING),
            mute: lane(MUTE),
            gap: lane(GAP),
            tremolo: lane(TREMOLO),
            width: lane(WIDTH),
            gain: lane(GAIN),
            tuning: [0.0; 3],
            input: vec![0.0; ctx.block_size],
            set: Settings {
                part: 1.0,
                force: 1.0,
                ..Settings::default()
            },
            touch: Touch::NONE,
            touched: Settings::default(),
            changed: false,
            core: Core::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.changed = true;
        let set = &mut self.set;
        match index {
            EXCITER => set.exciter = value as usize,
            POSITION => self.position.set(value),
            HARDNESS => self.hardness.set(value),
            VEL_HARDNESS => set.vel_hardness = value,
            VEL_LEVEL => set.vel_level = value,
            ANGLE => set.angle = value,
            NOISE => set.noise = value,
            DECAY => set.decay = value,
            DECAY_KEY => set.decay_key = value,
            DAMPING => self.damping.set(value),
            MUTE => self.mute.set(value),
            RELEASE => set.release = value,
            RELEASE_NOISE => set.release_noise = value,
            STIFFNESS => set.stiffness = value,
            STRINGS => set.strings = (value as usize).max(1),
            SPREAD => set.spread = value,
            OCTAVE_BELOW => set.octave_below = value,
            HARMONIC => set.harmonic = (value as usize).max(1),
            TENSION => set.tension = value,
            BUZZ => set.buzz = value,
            GAP => self.gap.set(value),
            BUZZ_AT => set.buzz_at = value,
            BODY_TYPE => set.body = value as usize,
            BODY_AMOUNT => set.amount = value,
            BODY_SIZE => set.size = value,
            LOAD => set.load = value,
            KNOCK => set.knock = value,
            TREMOLO => self.tremolo.set(value),
            VARIATION => set.variation = value,
            WIDTH => self.width.set(value),
            GAIN => self.gain.set(value),
            OCTAVE => self.tuning[0] = value * 12.0,
            SEMITONES => self.tuning[1] = value,
            CENTS => self.tuning[2] = value * 0.01,
            PROMPT => set.prompt = value,
            LOW_CUT => set.low_cut = value,
            WOUND => set.wound = value,
            QUICK => set.quick = value,
            _ => {}
        }
        if (OCTAVE..=CENTS).contains(&index) {
            self.pitch.tune(self.tuning.iter().sum());
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        if self.touch != note.touch {
            self.touch = note.touch;
            self.changed = true;
            self.core.lands = note.touch.reached == Reached::Hammered;
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let driven = connected(inputs, PortId::AudioInput0);
        if driven {
            kit::mix_input(inputs, PortId::AudioInput0, &mut self.input[..frames]);
            for x in &mut self.input[..frames] {
                // `max` first: a NaN goes too.
                *x = x.max(-4.0).min(4.0);
            }
        }
        // (Silence from a cable is no cable: strings may go to sleep under it.)
        let heard = driven && self.input[..frames].iter().any(|x| x.abs() > 1e-7);
        let controls = Controls {
            hz: self.pitch.fill(inputs, frames),
            position: self.position.fill(inputs, frames),
            hardness: self.hardness.fill(inputs, frames),
            damping: self.damping.fill(inputs, frames),
            mute: self.mute.fill(inputs, frames),
            gap: self.gap.fill(inputs, frames),
            tremolo: self.tremolo.fill(inputs, frames),
            width: self.width.fill(inputs, frames),
            gain: self.gain.fill(inputs, frames),
            input: heard.then_some(&self.input[..frames]),
        };
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let (Some(left), Some(right)) = (left, right) else {
            return;
        };
        let mut outs = [&mut left[..frames], &mut right[..frames]];
        let mut set = &self.set;
        if !self.touch.is_none() {
            if std::mem::take(&mut self.changed) {
                self.touched = touched::settings(&self.set, &self.touch);
            }
            set = &self.touched;
        }
        let core = &mut self.core;
        let mut on = self.gate.is_on();
        let mut from = 0;
        loop {
            let edge = self.gate.next(inputs, PortId::CombinedGate, from, frames);
            let to = edge.map_or(frames, |(at, _)| at);
            core.run(from, to, on, set, &controls, &mut outs);
            let Some((at, edge)) = edge else { break };
            on = edge == GateEdge::On;
            if on {
                core.key_down(at, kit::velocity(inputs, at), set, &controls);
            } else {
                core.key_up(set);
            }
            core.until = 0;
            core.run(at, at + 1, on, set, &controls, &mut outs);
            from = at + 1;
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.reset();
        for lane in [
            &mut self.position,
            &mut self.hardness,
            &mut self.damping,
            &mut self.mute,
            &mut self.gap,
            &mut self.tremolo,
            &mut self.width,
            &mut self.gain,
        ] {
            lane.snap();
        }
    }

    fn keeps_sounding(&self) -> bool {
        // To the very end of the strings, which is far below where a voice is let go.
        self.core.waiting.is_some() || self.core.rings()
    }
}
