//! Two bodies that ring together: a bar over a tube, a tongue on a box, a skin on a kettle of
//! air, a plate by a plate. Struck, plucked, bowed, rubbed or blown at.
//!
//! Wires between nodes go one way and a block late; bodies that touch give and take in the
//! same moment. That is what this node is for:
//!
//! - Each *body* rings in its modes ([`bodies`]): what they are at says what kind of thing it
//!   is, how fast they die what it is made of, how they move where it is touched what is heard
//!   of a blow there.
//! - The *joint* hands the speed of one to the other and back ([`bank`]). Barely joined, the
//!   second body answers and dies by itself: the note blooms after the blow, and is over
//!   sooner, since there is one more thing that takes its energy. Joined harder, two that
//!   are in tune trade it to and fro, a beating; harder still, their pitches part, and there
//!   are two notes where there was one. The first body is tuned so that the note stays true
//!   whatever the other pulls it to ([`voice`]).
//! - A *mallet* stays on the body for a while: Hertz's law of contact says how long. A soft or
//!   slow one leaves the highs asleep, a hard or fast one wakes them.
//! - *Rubbing* sticks and slips ([`bank::Rub`]): a bow, a wet finger, a stick around a bowl, a
//!   hinge. It feeds the body for as long as the key is held, slowly at first, and lets it ring
//!   out after.
//!
//! No energy comes from anywhere but the player's hand, so nothing can run away.

mod bank;
mod bodies;
mod hand;
mod loose;
#[cfg(test)]
mod tests;
mod tune;
mod voice;

use self::bodies::{BODIES, JOINED, MATERIALS};
use self::voice::{Set, Voice};
use super::kit::{self, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const BODY: usize = 1;
const MATERIAL: usize = 2;
const DECAY: usize = 3;
const DAMPING: usize = 4;
const STRETCH: usize = 5;
const UNEVEN: usize = 6;
const SWING: usize = 7;
const STRIKE: usize = 8;
const PLACE: usize = 9;
const HARDNESS: usize = 10;
const NOISE: usize = 11;
const RUB_WITH: usize = 12;
const RUB: usize = 13;
const BUZZ: usize = 14;
const JOINED_TO: usize = 15;
const JOINED_MATERIAL: usize = 16;
const JOINED_TUNE: usize = 17;
const JOINED_FOLLOW: usize = 18;
const JOINED_DECAY: usize = 19;
const JOINT: usize = 20;
const JOINT_PLACE: usize = 21;
const BALANCE: usize = 22;
const BRIGHTNESS: usize = 23;
const VEL_LEVEL: usize = 24;
const VEL_HARDNESS: usize = 25;
const VARIATION: usize = 26;
const RELEASE: usize = 27;
const WIDTH: usize = 28;
const DETUNE_OCT: usize = 29;
const DETUNE_SEMI: usize = 30;
const DETUNE_CENTS: usize = 31;
const GAIN: usize = 32;

pub struct Coupled {
    pitch: Pitch,
    gate: Gate,
    lanes: [Lane; 8],
    fed: Vec<f32>,
    tuning: [f32; 3],
    voice: Voice,
}

/// The settings that move while a note sounds, in the order of [`Controls::knobs`].
const MOVING: [usize; 8] = [
    DECAY, PLACE, HARDNESS, RUB, JOINT, BALANCE, BRIGHTNESS, GAIN,
];

/// The controls over a block, a value per frame.
struct Controls<'a> {
    hz: &'a [f32],
    knobs: [&'a [f32]; 8],
    /// The sound coming in, if there is any.
    fed: Option<&'a [f32]>,
}

/// The controls at a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Knobs {
    hz: f32,
    decay: f32,
    place: f32,
    hardness: f32,
    rub: f32,
    joint: f32,
    balance: f32,
    brightness: f32,
}

impl Controls<'_> {
    fn at(&self, i: usize) -> Knobs {
        let [decay, place, hardness, rub, joint, balance, brightness, _] = self.knobs.map(|k| k[i]);
        Knobs {
            hz: self.hz[i],
            decay,
            place,
            hardness,
            rub,
            joint,
            balance,
            brightness,
        }
    }

    fn gain(&self) -> &[f32] {
        self.knobs[7]
    }
}

impl VoiceModule for Coupled {
    const SPEC: NodeSpec = NodeSpec::module(
        "coupled",
        "Two bodies",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            audio_in(PortId::AudioInput0, "Strike with"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Hardness"),
            modulated(PortId::ParamMod2, "Rubbing"),
            modulated(PortId::ParamMod3, "Joint"),
            modulated(PortId::ParamMod4, "Brightness"),
            modulated(PortId::EnvelopeMod, "Decay"),
            modulated(PortId::WetDryMix, "Balance"),
            modulated(PortId::WavetableIndex, "Place"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("body", "Body", BODIES, 0),
            ParamSpec::enumeration("material", "Material", MATERIALS, 0),
            ParamSpec::float("decay", "Decay", 0.05, 10.0, 1.0)
                .unit("x")
                .log()
                .modulated_by(PortId::EnvelopeMod),
            ParamSpec::float("damping", "Damping of highs", 0.0, 1.0, 0.5),
            ParamSpec::float("stretch", "Stretch partials", -1.0, 1.0, 0.0),
            ParamSpec::float("uneven", "Beating", 0.0, 12.0, 0.0).unit("Hz"),
            ParamSpec::float("swing", "Stiffens as it swings", 0.0, 1.0, 0.0),
            ParamSpec::enumeration(
                "strike",
                "Struck by",
                &["Mallet", "Finger that plucks", "Nothing"],
                0,
            ),
            ParamSpec::float("place", "Where it is touched", 0.0, 1.0, 0.5)
                .modulated_by(PortId::WavetableIndex),
            ParamSpec::float("hardness", "Hardness", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod1),
            ParamSpec::float("noise", "Noise of the hand", 0.0, 1.0, 0.2),
            ParamSpec::enumeration(
                "rub_with",
                "Rubbed with",
                &["Bow", "Wet finger", "Stick", "Hinge", "Breath"],
                0,
            ),
            ParamSpec::float("rub", "Rubbing", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod2),
            ParamSpec::float("buzz", "Loose part", 0.0, 1.0, 0.0),
            ParamSpec::enumeration("joined", "Joined to", JOINED, 9),
            ParamSpec::enumeration("joined_material", "Its material", MATERIALS, 0),
            ParamSpec::float("joined_tune", "Its pitch", -48.0, 48.0, 0.0).unit("st"),
            ParamSpec::float("joined_follow", "Its pitch follows the key", 0.0, 1.0, 1.0),
            ParamSpec::float("joined_decay", "Its decay", 0.05, 10.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("joint", "Joint", 0.0, 1.0, 0.4).modulated_by(PortId::ParamMod3),
            ParamSpec::float("joint_place", "Where it is joined", 0.0, 1.0, 0.5),
            ParamSpec::float("balance", "Body or joined", 0.0, 1.0, 0.5)
                .modulated_by(PortId::WetDryMix),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("vel_level", "Velocity to level", 0.0, 1.0, 0.75),
            ParamSpec::float("vel_hardness", "Velocity to hardness", 0.0, 1.0, 0.5),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.3),
            ParamSpec::float("release", "Damped on release", 0.02, 30.0, 30.0)
                .unit("s")
                .log(),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.5),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0).unit("cents"),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Coupled {
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            lanes: MOVING.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            fed: vec![0.0; ctx.block_size],
            tuning: [0.0; 3],
            voice: Voice::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if let Some(lane) = MOVING.iter().position(|m| *m == index) {
            self.lanes[lane].set(value);
            return;
        }
        let which = value as usize;
        let mut set: Set = self.voice.set;
        match index {
            BODY => set.body = which.min(BODIES.len() - 1),
            MATERIAL => set.material = which.min(MATERIALS.len() - 1),
            DAMPING => set.damping = value,
            STRETCH => set.stretch = value,
            UNEVEN => set.uneven = value,
            SWING => set.swing = value,
            STRIKE => set.strike = which,
            NOISE => set.noise = value,
            RUB_WITH => set.rub_with = which,
            BUZZ => set.buzz = value,
            JOINED_TO => set.joined = which.min(JOINED.len() - 1).checked_sub(1),
            JOINED_MATERIAL => set.joined_material = which.min(MATERIALS.len() - 1),
            JOINED_TUNE => set.joined_tune = value,
            JOINED_FOLLOW => set.joined_follow = value,
            JOINED_DECAY => set.joined_decay = value,
            JOINT_PLACE => set.joint_place = value,
            VEL_LEVEL => set.vel_level = value,
            VEL_HARDNESS => set.vel_hardness = value,
            VARIATION => set.variation = value,
            RELEASE => set.release = value,
            WIDTH => set.width = value,
            DETUNE_OCT => self.tuning[0] = 12.0 * value,
            DETUNE_SEMI => self.tuning[1] = value,
            DETUNE_CENTS => self.tuning[2] = 0.01 * value,
            _ => {}
        }
        if matches!(index, DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS) {
            self.pitch.tune(self.tuning.iter().sum());
        } else {
            self.voice.change(set);
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let fed = kit::connected(inputs, PortId::AudioInput0);
        if fed {
            let input = &mut self.fed[..frames];
            kit::mix_input(inputs, PortId::AudioInput0, input);
            input.iter_mut().for_each(|x| *x = kit::sound(*x));
        }
        let mut lanes = self.lanes.iter_mut();
        let controls = Controls {
            hz: self.pitch.fill(inputs, frames),
            knobs: std::array::from_fn(|_| match lanes.next() {
                Some(lane) => lane.fill(inputs, frames),
                None => &[],
            }),
            fed: fed.then_some(&self.fed[..frames]),
        };
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let Some(left) = left else { return };
        let mut outs = [
            &mut left[..frames],
            right.map_or(&mut [][..], |r| &mut r[..frames]),
        ];
        let voice = &mut self.voice;
        voice.held = self.gate.is_on();
        let mut from = 0;
        while let Some((at, edge)) = self.gate.next(inputs, PortId::CombinedGate, from, frames) {
            voice.run(from, at, &controls, &mut outs);
            voice.held = edge == Edge::On;
            if voice.held {
                voice.strike(&controls.at(at), kit::velocity(inputs, at));
            }
            // The frame of the edge is the first of what follows.
            voice.look_now();
            voice.run(at, at + 1, &controls, &mut outs);
            from = at + 1;
        }
        voice.run(from, frames, &controls, &mut outs);
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.lanes.iter_mut().for_each(Lane::snap);
        self.voice.reset();
    }

    fn keeps_sounding(&self) -> bool {
        // A blow whose gate closed in the same block has yet to be heard.
        self.voice.is_struck()
    }
}
