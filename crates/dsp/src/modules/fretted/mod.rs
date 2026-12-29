//! An electric guitar or a bass: a string over frets, two hands and a magnet.
//!
//! The string ([`line`]) swings up and down and sideways, and the two trade: the wood takes more
//! of the one than of the other, so a note falls fast at first and slowly behind it, and its tone
//! turns while it rings. A wide swing pulls the string tight, so a hard note starts sharp and
//! sinks. Under it lie the frets, or the bare wood of a fretless. A swing that is wider than the
//! gap hits them: that is the clatter of a slapped bass, the bite of a hard pick, the "mwah" of a
//! string that all but lies along the board. All these are one contact, at four places ([`frets`]).
//! `clatter` sets the stiffness of that contact. `impact` damps the incoming motion, so a fast
//! stroke can excite the winding even when the spring is too soft to shift the sustained pitch.
//! With `frets` on "each" all twenty are there ([`under`]), as high as on a neck, and a stroke
//! throws the string on them once: `impact` 1 makes that the crack of a popped bass. What such
//! hits put into the string near the end of hearing dies as on a wound string with `top`.
//!
//! The right hand ([`hand`]) pulls the string aside with a fingertip or a plectrum or slaps it
//! with the thumb, and may lay its palm on it by the bridge. A wound string that a slap throws
//! on the frets rasps over them for a moment: most of the crack of a slapped bass is that. The left stops it ([`neck`]): notes
//! high on the neck are played on a shorter string, so the hand and the pickups, which stay where
//! they are, sit nearer to its middle. A note that follows in legato is no new stroke: a finger
//! comes down on the ringing string and cuts it short (a hammer-on), or leaves it with a small
//! pluck (a pull-off); one that glides there slides over the winding.
//!
//! What is heard is what one or two magnetic pickups make of it: the speed of the string where
//! they sit, more of it the nearer the string comes (Horton and Moore, "Modeling the magnetic
//! pickup of an electric guitar", 2009), through the resonance of the coil with its cable.
//! An upright bass has a body of wood instead ([`super::wood`]). A loud amplifier holds the string
//! in motion: it pushes in step with one of its partials, as hard as it takes to keep it ringing
//! (so does an electric bow). The amplifier itself is an effect behind all strings; a note can
//! have one of its own besides ([`drive`]).

mod core;
mod drive;
mod frets;
mod hand;
mod knobs;
mod length;
mod line;
mod neck;
mod pickup;
mod string;
#[cfg(test)]
mod tests;
mod touched;
mod under;

use self::core::Core;
use self::knobs::Knob;
use self::neck::Settings;
use self::string::Now;
#[cfg(test)]
use super::kit::Rng;
use super::kit::{self, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Note, Outputs, PortId};
use crate::Touch;

const POSITION: usize = 1;
const HARDNESS: usize = 2;
const STRIKE: usize = 3;
const ANGLE: usize = 4;
const SCRATCH: usize = 5;
const VEL_HARDNESS: usize = 6;
const VELOCITY: usize = 7;
const DECAY: usize = 8;
const DAMPING: usize = 9;
const TURN: usize = 10;
const STIFFNESS: usize = 11;
const TENSION: usize = 12;
const BOARD: usize = 13;
const ACTION: usize = 14;
const CLATTER: usize = 15;
const MUTE: usize = 16;
const HARMONIC: usize = 17;
const RELEASE: usize = 18;
const PICKUP: usize = 19;
const SECOND: usize = 20;
const BLEND: usize = 21;
const HUMBUCKER: usize = 22;
const NEAR: usize = 23;
const TONE: usize = 24;
const PEAK: usize = 25;
const BODY: usize = 26;
const BODY_SIZE: usize = 27;
const FEED: usize = 28;
const FEED_PARTIAL: usize = 29;
const BLOOM: usize = 30;
const COURSE: usize = 31;
const SPREAD: usize = 32;
const LOW: usize = 33;
const SEMI: usize = 34;
const CENTS: usize = 35;
const GAIN: usize = 36;
const RASP: usize = 37;
const RASP_TIME: usize = 38;
const PROMPT: usize = 39;
const DRIVE: usize = 40;
const TOUCH: usize = 41;
const IMPACT: usize = 42;
const SCRATCH_SPEED: usize = 43;
const FRETS: usize = 44;
const TOP: usize = 45;

pub struct Fretted {
    pitch: Pitch,
    semi: f32,
    cents: f32,
    gate: Gate,
    knobs: [Knob; 10],
    gain: Lane,
    set: Settings,
    changed: bool,
    /// What the hands do to this note, and what that makes of the settings.
    touch: Touch,
    touched: Settings,
    core: Core,
}

/// Whether the gate stays as it is all block long, as it does in most.
fn steady(inputs: &Inputs<'_>, on: bool, frames: usize) -> bool {
    let mut level = 0.0;
    for gate in inputs.get(&PortId::CombinedGate).unwrap_or(&[]) {
        let Some(gates) = gate.buffer.get(..frames).filter(|x| !x.is_empty()) else {
            return false;
        };
        let first = gates[0];
        if !gates.iter().fold(true, |same, x| same & (*x == first)) {
            return false;
        }
        level += first * gate.amount;
    }
    (level > 0.0) == on
}

/// The settings that move, in the order they are kept.
const MOVED: [usize; 10] = [
    POSITION, HARDNESS, ACTION, MUTE, FEED, BLEND, TONE, PEAK, CLATTER, NEAR,
];

impl VoiceModule for Fretted {
    const SPEC: NodeSpec = NodeSpec::module(
        "fretted",
        "Fretted string",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Pluck position"),
            modulated(PortId::ParamMod2, "Palm mute"),
            modulated(PortId::ParamMod3, "Hardness"),
            modulated(PortId::ParamMod4, "String height"),
            modulated(PortId::FeedbackMod, "Feedback"),
            modulated(PortId::WetDryMix, "Pickup blend"),
            modulated(PortId::CutoffMod, "Tone"),
            modulated(PortId::ResonanceMod, "Tone peak"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("position", "Pluck position", 0.02, 0.5, 0.13)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("hardness", "Hardness", 0.0, 1.0, 0.7).modulated_by(PortId::ParamMod3),
            ParamSpec::float("strike", "Slap", 0.0, 1.0, 0.0),
            ParamSpec::float("angle", "Pluck angle", 0.0, 1.0, 0.6),
            ParamSpec::float("scratch", "Scratch", 0.0, 1.0, 0.05),
            ParamSpec::float("vel_hardness", "Velocity to hardness", 0.0, 1.0, 0.7),
            ParamSpec::float("velocity", "Velocity to level", 0.0, 1.0, 0.75),
            ParamSpec::float("decay", "Decay", 0.1, 60.0, 9.0)
                .unit("s")
                .log(),
            ParamSpec::float("damping", "Damping", 0.0, 1.0, 0.5),
            ParamSpec::float("turn", "Turning", 0.0, 1.0, 0.4),
            ParamSpec::float("stiffness", "Stiffness", 0.0, 1.0, 0.45),
            ParamSpec::float("tension", "Pitch drop", 0.0, 1.0, 0.3),
            ParamSpec::enumeration("board", "Fingerboard", &["Frets", "Bare wood"], 0),
            ParamSpec::float("action", "String height", 0.0, 1.0, 0.7)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("clatter", "Clatter", 0.0, 1.0, 0.6),
            ParamSpec::float("mute", "Palm mute", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod2),
            ParamSpec::int("harmonic", "Harmonic", 1.0, 8.0, 1.0),
            ParamSpec::float("release", "Release", 0.02, 20.0, 0.12)
                .unit("s")
                .log(),
            ParamSpec::float("pickup", "Pickup", 0.02, 0.5, 0.22),
            ParamSpec::float("second", "Second pickup", 0.02, 0.5, 0.07),
            ParamSpec::float("blend", "Pickup blend", 0.0, 1.0, 0.0)
                .modulated_by(PortId::WetDryMix),
            ParamSpec::float("humbucker", "Coil width", 0.0, 1.0, 0.0),
            ParamSpec::float("near", "Pickup closeness", 0.0, 1.0, 0.3),
            ParamSpec::float("tone", "Tone", 200.0, 12_000.0, 4_200.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::CutoffMod),
            ParamSpec::float("peak", "Tone peak", 0.0, 1.0, 0.35)
                .modulated_by(PortId::ResonanceMod),
            ParamSpec::float("body", "Body", 0.0, 1.0, 0.0),
            ParamSpec::float("body_size", "Body size", 0.5, 6.0, 4.0)
                .unit("x")
                .log(),
            ParamSpec::float("feedback", "Feedback", 0.0, 1.0, 0.0)
                .modulated_by(PortId::FeedbackMod),
            ParamSpec::int("feedback_partial", "Feedback partial", 1.0, 8.0, 2.0),
            ParamSpec::float("bloom", "Bloom", 0.03, 10.0, 1.0)
                .unit("s")
                .log(),
            ParamSpec::enumeration(
                "course",
                "Strings",
                &["One", "Two in unison", "Two, an octave apart"],
                0,
            ),
            ParamSpec::float("spread", "String detune", 0.0, 30.0, 6.0).unit("cents"),
            ParamSpec::int("lowest", "Lowest string", 12.0, 72.0, 40.0).unit("key"),
            ParamSpec::int("detune_semi", "Semitones", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0).unit("cents"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::float("rasp", "Fret rasp", 0.0, 1.0, 0.0),
            ParamSpec::float("rasp_time", "Rasp length", 0.003, 0.3, 0.015)
                .unit("s")
                .log(),
            ParamSpec::float("prompt", "Falls at first", 0.0, 1.0, 0.0),
            ParamSpec::float("drive", "Drive of its own", 0.0, 1.0, 0.0),
            ParamSpec::float("touch", "Finger on the node", 0.0, 1.0, 1.0),
            ParamSpec::float("impact", "Fret impact damping", 0.0, 1.0, 0.0),
            ParamSpec::boolean("scratch_speed", "Scratch follows speed", false),
            ParamSpec::enumeration(
                "frets",
                "Frets it hits",
                &["A few", "Each, once a stroke"],
                0,
            ),
            ParamSpec::float("top", "Loss at the top", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let ticks = ctx.sample_rate / line::TICK as f32;
        Fretted {
            pitch: Pitch::new(ctx),
            semi: 0.0,
            cents: 0.0,
            gate: Gate::default(),
            knobs: MOVED.map(|index| Knob::new(&Self::SPEC.params[index], ticks)),
            gain: Lane::of(&Self::SPEC, GAIN, ctx),
            set: Settings::default(),
            changed: true,
            touch: Touch::NONE,
            touched: Settings::default(),
            core: Core::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.changed = true;
        let set = &mut self.set;
        match index {
            STRIKE => set.strike = value,
            ANGLE => set.angle = value,
            SCRATCH => set.scratch = value,
            VEL_HARDNESS => set.vel_hardness = value,
            VELOCITY => set.velocity = value,
            DECAY => set.decay = value,
            DAMPING => set.damping = value,
            TURN => set.turn = value,
            STIFFNESS => set.stiffness = value,
            TENSION => set.tension = value,
            BOARD => set.wood = value > 0.0,
            HARMONIC => set.harmonic = value as usize,
            RELEASE => set.release = value,
            PICKUP => set.pickup = value,
            SECOND => set.second = value,
            HUMBUCKER => set.humbucker = value,
            BODY => set.body = value,
            BODY_SIZE => set.body_size = value,
            FEED_PARTIAL => set.feed_partial = value as usize,
            BLOOM => set.bloom = value,
            COURSE => set.course = value as usize,
            SPREAD => set.spread = value,
            PROMPT => set.prompt = value,
            DRIVE => set.drive = value,
            TOUCH => set.touch = value,
            IMPACT => set.impact = value,
            SCRATCH_SPEED => set.scratch_speed = value > 0.0,
            FRETS => set.each = value > 0.0,
            TOP => set.top = value,
            LOW => set.low = value,
            RASP => set.rasp = value,
            RASP_TIME => set.rasp_time = value,
            SEMI => {
                self.semi = value;
                self.pitch.tune(self.semi + 0.01 * self.cents);
            }
            CENTS => {
                self.cents = value;
                self.pitch.tune(self.semi + 0.01 * self.cents);
            }
            GAIN => self.gain.set(value),
            _ => {
                if let Some(k) = MOVED.iter().position(|m| *m == index) {
                    self.knobs[k].set(value);
                }
            }
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        if self.touch != note.touch {
            self.changed |= !(self.touch.is_none() && note.touch.is_none());
            self.touch = note.touch;
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let (Some(left), Some(right)) = (left, right) else {
            return;
        };
        let frames = frames.min(left.len()).min(right.len());
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        self.pitch.fill(inputs, frames);
        let touch = Some(&self.touch).filter(|t| !t.is_none());
        if let Some(touch) = touch.filter(|_| self.changed) {
            self.touched = touched::settings(&self.set, touch);
        }
        let (pitch, knobs) = (&self.pitch, &mut self.knobs);
        let each = self.set.each;
        let mut now = |i: usize, step: bool| {
            let mut of = |k: usize| {
                if step {
                    knobs[k].step();
                }
                knobs[k].at(inputs, i)
            };
            let now = Now {
                hz: pitch.at(i),
                position: of(0),
                hardness: of(1),
                action: of(2),
                // (Most of what a palm does it does by lying there at all.)
                mute: of(3).powi(2),
                feed: of(4),
                blend: of(5),
                tone: of(6),
                peak: of(7),
                clatter: of(8),
                near: of(9),
            };
            touch.map_or(now, |touch| touched::now(now, touch, each))
        };
        let core = &mut self.core;
        let set = touch.map_or(&self.set, |_| &self.touched);
        core.changed |= std::mem::replace(&mut self.changed, false);
        let (mut done, mut from) = (0, 0);
        let still = steady(inputs, self.gate.is_on(), frames);
        loop {
            let edge = match still {
                true => None,
                false => self.gate.next(inputs, PortId::CombinedGate, from, frames),
            };
            let until = edge.map_or(frames, |(at, _)| at);
            if !core.awake() {
                left[done..until].fill(0.0);
                right[done..until].fill(0.0);
                done = until;
            }
            while done < until {
                if core.left == 0 {
                    core.tick(&now(done, true), set, kit::velocity(inputs, done));
                }
                let n = core.left.min(until - done);
                core.run(&mut left[done..done + n], &mut right[done..done + n]);
                core.left -= n;
                done += n;
            }
            match edge {
                Some((at, Edge::On)) => {
                    core.note_on(&now(at, false), set, kit::velocity(inputs, at))
                }
                Some((_, Edge::Off)) => core.note_off(set),
                None => break,
            }
            from = until + 1;
        }
        core.rest();
        let gain = self.gain.fill(inputs, frames);
        for ((l, r), g) in left.iter_mut().zip(right).zip(gain) {
            *l *= g;
            *r *= g;
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.reset();
        self.knobs.iter_mut().for_each(Knob::snap);
        self.gain.snap();
    }
}
