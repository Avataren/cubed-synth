//! A drum played with the hands: conga, bongo, djembe, frame drum; with a hard tip a
//! timbale, with a soft one a surdo.
//!
//! - The *skin* swings in the modes of a round membrane, whose pitches fit no scale. The
//!   lowest is the note, the others are heard for as long as it takes to say what was struck
//!   and how. The higher a mode, the sooner it is spent. A mode that has a direction is two,
//!   and as no skin is pulled evenly they beat; which of the two is louder depends on where
//!   the hand comes from, so no stroke rings like the last.
//! - The *hand* lies on the skin for some milliseconds. A mode that swings once in less than
//!   that is not woken, so a palm is dull and a stick is bright; nor is one that stands still
//!   where the hand lands, so the middle is not the edge.
//! - The *slap*: fingers that whip the skin. A burst of air of its own colour, some of which
//!   goes through the skin too.
//! - A hand that stays (`press`) takes the ring away: a closed slap, a muted stroke, a heel.
//! - The *air* in the shell answers with one low note that is its own whatever the skin is
//!   tuned to: the bass under a conga.

use std::sync::OnceLock;

use cubed_simd::f32x4;

use super::kit::{self, exp2, semitones, sin_cycle, Edge, Gate, Lane, Pitch, Rng};
use super::modal::SkinMode;
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const PITCH: usize = 1;
const KEYTRACK: usize = 2;
const HARDNESS: usize = 3;
const POSITION: usize = 4;
const DECAY: usize = 5;
const DAMPING: usize = 6;
const PRESS: usize = 7;
const SLAP: usize = 8;
const SLAP_COLOR: usize = 9;
const SLAP_LENGTH: usize = 10;
const AIR: usize = 11;
const AIR_PITCH: usize = 12;
const BEND: usize = 13;
const UNEVEN: usize = 14;
const VELOCITY: usize = 15;
const VEL_TONE: usize = 16;
const VARIATION: usize = 17;
const WIDTH: usize = 18;
const GAIN: usize = 19;
const PARAMS: usize = 20;

/// The pitch and the controls are looked at this often, counted from the blow.
const TICK: usize = 16;
/// The skin's modes, and the last for the air.
const MODES: usize = 24;
const AIR_MODE: usize = MODES - 1;
const GROUPS: usize = MODES / 4;
/// Points of the table of shapes, from the middle to the edge.
const PLACES: usize = 33;
/// The RMS of a full stroke over its first tenth of a second, and the highest peak it may
/// have for that.
const LOUD: f32 = 0.25;
const PEAK: f32 = 1.0;
/// How long the air in the shell rings, in seconds to -60 dB.
const AIR_RING: f32 = 0.4;
/// The slap's own tail: so much of it, falling this many times slower.
const TAIL: f32 = 0.12;
const TAIL_LENGTH: f32 = 5.0;
/// What a stroke leaves of the ring of the one before, and how fast, in seconds.
const KEEP: f32 = 0.45;
const HUSH: f32 = 0.0012;

/// The modes: lines and circles that stand still, and which of a pair it is.
const SKIN: [(usize, usize, f32); AIR_MODE] = [
    (0, 1, 0.0),
    (1, 1, -1.0),
    (1, 1, 1.0),
    (2, 1, -1.0),
    (2, 1, 1.0),
    (0, 2, 0.0),
    (3, 1, -1.0),
    (3, 1, 1.0),
    (1, 2, -1.0),
    (1, 2, 1.0),
    (4, 1, 0.0),
    (2, 2, 0.0),
    (0, 3, 0.0),
    (5, 1, 0.0),
    (3, 2, 0.0),
    (1, 3, 0.0),
    (4, 2, 0.0),
    (2, 3, 0.0),
    (0, 4, 0.0),
    (3, 3, 0.0),
    (1, 4, 0.0),
    (4, 3, 0.0),
    (2, 4, 0.0),
];
/// The side each is heard on, at full width.
const SIDES: [f32; MODES] = [
    0.0, -0.6, 0.6, 0.5, -0.5, 0.1, -0.8, 0.8, 0.7, -0.7, -0.9, 0.9, -0.2, 0.8, -0.8, 0.6, -0.6,
    0.9, 0.2, -0.9, 0.7, -0.7, 0.8, 0.0,
];

/// What the skin is, worked out once.
struct Table {
    ratio: [f32; AIR_MODE],
    /// How well a mode is heard, and how it moves where the hand lands.
    heard: [f32; AIR_MODE],
    shape: [[f32; PLACES]; AIR_MODE],
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let first = SkinMode::new(0, 1).zero;
        let skin = SKIN.map(|(m, n, _)| SkinMode::new(m, n));
        Table {
            ratio: std::array::from_fn(|k| (skin[k].zero / first) as f32),
            // The round modes push the air as one; the others pump it from side to side.
            heard: SKIN.map(|(m, n, _)| match m {
                0 => 1.0 / n as f32,
                1 => 0.32 / (n as f32).sqrt(),
                m => 0.45 / (m as f32 * (n as f32).sqrt()),
            }),
            shape: skin.map(|skin| {
                std::array::from_fn(|i| skin.at(i as f64 / (PLACES - 1) as f64) as f32)
            }),
        }
    })
}

pub struct HandDrum {
    pitch: Lane,
    hardness: Lane,
    decay: Lane,
    press: Lane,
    gain: Lane,
    note: Pitch,
    gate: Gate,
    core: Core,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl VoiceModule for HandDrum {
    const SPEC: NodeSpec = NodeSpec::module(
        "hand_drum",
        "Hand Drum",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::ParamMod1, "Skin pitch"),
            modulated(PortId::ParamMod2, "Hardness"),
            modulated(PortId::ParamMod3, "Decay"),
            modulated(PortId::ParamMod4, "Hand on the skin"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("pitch", "Skin pitch", 20.0, 2_000.0, 200.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("keytrack", "Key tracking", 0.0, 1.0, 0.0),
            ParamSpec::float("hardness", "Hardness", 0.0, 1.0, 0.45)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("position", "Position", 0.0, 1.0, 0.6),
            ParamSpec::float("decay", "Decay", 0.02, 6.0, 0.7)
                .unit("s")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("damping", "Damping", 0.0, 1.0, 0.5),
            ParamSpec::float("press", "Hand on the skin", 0.0, 1.0, 0.0)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("slap", "Slap", 0.0, 1.0, 0.3),
            ParamSpec::float("slap_color", "Slap colour", 200.0, 12_000.0, 2_200.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("slap_length", "Slap length", 1.0, 300.0, 25.0)
                .unit("ms")
                .log(),
            ParamSpec::float("air", "Air", 0.0, 1.0, 0.2),
            ParamSpec::float("air_pitch", "Air pitch", 25.0, 600.0, 85.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("bend", "Bend", 0.0, 24.0, 0.4).unit("st"),
            ParamSpec::float("uneven", "Uneven skin", 0.0, 1.0, 0.3),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::float("vel_tone", "Velocity to tone", 0.0, 1.0, 0.5),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.3),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.2),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        HandDrum {
            pitch: lane(PITCH),
            hardness: lane(HARDNESS),
            decay: lane(DECAY),
            press: lane(PRESS),
            gain: lane(GAIN),
            note: Pitch::new(ctx),
            gate: Gate::default(),
            core: Core::new(ctx),
            left: vec![0.0; ctx.block_size],
            right: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            PITCH => self.pitch.set(value),
            HARDNESS => self.hardness.set(value),
            DECAY => self.decay.set(value),
            PRESS => self.press.set(value),
            GAIN => self.gain.set(value),
            _ => self.core.set[index] = value,
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.left.len());
        let core = &mut self.core;
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        while let (false, Some((i, Edge::Off))) = (core.playing, edge) {
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        if !core.playing && edge.is_none() {
            super::silence(outputs, frames);
            return;
        }
        if !core.playing {
            // What was set while it was silent is there at once.
            for lane in [
                &mut self.pitch,
                &mut self.hardness,
                &mut self.decay,
                &mut self.press,
                &mut self.gain,
            ] {
                lane.snap();
            }
        }
        let note = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) if !source.buffer.is_empty() => source.buffer,
            _ => &[220.0],
        };
        let knobs = Knobs {
            pitch: self.pitch.fill(inputs, frames),
            hardness: self.hardness.fill(inputs, frames),
            decay: self.decay.fill(inputs, frames),
            press: self.press.fill(inputs, frames),
            hz: self.note.fill(inputs, frames),
            note,
        };
        let gain = self.gain.fill(inputs, frames);
        let (left, right) = (&mut self.left[..frames], &mut self.right[..frames]);
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&knobs, left, right, at, to);
            at = to;
            let Some((i, what)) = edge else { break };
            if what == Edge::On {
                core.hit(&knobs, i, kit::velocity(inputs, i));
            }
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        core.flush();
        for (port, side) in [
            (PortId::AudioOutput0, &left),
            (PortId::AudioOutput1, &right),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                for ((out, x), gain) in out.iter_mut().zip(side.iter()).zip(gain) {
                    *out = kit::ceiling(*x, 2.0) * gain;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.stop();
    }

    fn keeps_sounding(&self) -> bool {
        self.core.playing
    }
}

/// The block's control signals.
struct Knobs<'a> {
    pitch: &'a [f32],
    hardness: &'a [f32],
    decay: &'a [f32],
    press: &'a [f32],
    hz: &'a [f32],
    note: &'a [f32],
}

type Group = [f32x4; GROUPS];
const NONE: Group = [f32x4::from_array([0.0; 4]); GROUPS];

fn groups(x: [f32; MODES]) -> Group {
    std::array::from_fn(|g| f32x4::from_array(std::array::from_fn(|k| x[4 * g + k])))
}

/// The sum of the lanes.
#[inline(always)]
fn four(x: f32x4) -> f32 {
    (x[0] + x[2]) + (x[1] + x[3])
}

/// A decay of 60 dB in `seconds`, per second.
#[inline(always)]
fn loss(seconds: f32) -> f32 {
    6.907_755 / seconds
}

/// `e^-x`.
#[inline(always)]
fn neg_exp(x: f32) -> f32 {
    exp2(x * -std::f32::consts::LOG2_E)
}

/// `tan(pi f)` for `f` in 0..0.45.
#[inline(always)]
fn warp(f: f32) -> f32 {
    sin_cycle(0.5 * f) / sin_cycle(0.5 * f + 0.25)
}

struct Core {
    rate: f32,
    set: [f32; PARAMS],
    /// What tells one stroke from the next.
    luck: Rng,
    playing: bool,
    tick: usize,
    age: usize,
    /// The modes: points that turn on a shrinking circle.
    re: Group,
    im: Group,
    a: Group,
    b: Group,
    take: Group,
    side: Group,
    /// What the rotation was worked out for: pitch, decay, press.
    tuned: [f32; 3],
    /// This stroke's own tuning and split.
    tune: f32,
    split: f32,
    /// How far the blow has stretched the skin, in semitones, and what a tick leaves of it.
    bent: f32,
    unbend: f32,
    /// The hand: frames it lies on the skin, its force, and what of the slap goes through it.
    contact: f32,
    contact_step: f32,
    through: f32,
    /// The old ring under the hand.
    hush: f32,
    hush_left: usize,
    /// The slap: its envelope and its filter (trapezoidal, two poles).
    crack: [f32; 2],
    crack_keep: [f32; 2],
    crack_rise: f32,
    crack_aim: f32,
    /// The pressure of the first touch, all at once.
    snap: f32,
    /// How much of the slap goes through the skin and is coloured by it.
    seep: f32,
    noise: u32,
    warped: f32,
    s1: f32,
    s2: f32,
}

impl Core {
    fn new(ctx: &Context) -> Core {
        table();
        let mut rng = Rng::new(ctx.seed);
        let noise = rng.next_u32() | 1;
        Core {
            rate: ctx.sample_rate,
            set: [0.0; PARAMS],
            luck: rng,
            playing: false,
            tick: 0,
            age: 0,
            re: NONE,
            im: NONE,
            a: NONE,
            b: NONE,
            take: NONE,
            side: NONE,
            tuned: [0.0; 3],
            tune: 1.0,
            split: 0.0,
            bent: 0.0,
            unbend: 0.0,
            contact: 1.0,
            contact_step: 0.0,
            through: 0.0,
            hush: 1.0,
            hush_left: 0,
            crack: [0.0; 2],
            crack_keep: [0.0; 2],
            crack_rise: 0.0,
            crack_aim: 0.0,
            snap: 0.0,
            seep: 0.0,
            noise,
            warped: 0.1,
            s1: 0.0,
            s2: 0.0,
        }
    }

    fn stop(&mut self) {
        self.playing = false;
        self.re = NONE;
        self.im = NONE;
        self.contact = 1.0;
        self.crack = [0.0; 2];
        self.crack_aim = 0.0;
        self.snap = 0.0;
        self.s1 = 0.0;
        self.s2 = 0.0;
        self.hush_left = 0;
        self.tuned = [0.0; 3];
    }

    fn flush(&mut self) {
        for half in self.re.iter_mut().chain(&mut self.im) {
            kit::flush(half.as_mut_array());
        }
        kit::flush(std::slice::from_mut(&mut self.s1));
        kit::flush(std::slice::from_mut(&mut self.s2));
        kit::flush(&mut self.crack);
    }

    /// The skin's pitch at frame `i`, without the bend.
    fn pitch(&self, knobs: &Knobs<'_>, i: usize) -> f32 {
        let note = knobs.note[i.min(knobs.note.len() - 1)];
        let note = note.max(1.0).min(20_000.0);
        let key = exp2(self.set[KEYTRACK] * (note / 220.0).log2());
        knobs.pitch[i] * (knobs.hz[i] / note).max(0.01).min(100.0) * key
    }

    /// How fast each mode falls, per second.
    fn losses(&self, decay: f32, press: f32) -> [f32; MODES] {
        let steep = 2.5 * self.set[DAMPING];
        // A hand that rests on it, from a finger's edge to a palm that means it.
        let held = if press > 0.0 {
            loss(0.022 * exp2(7.0 * (1.0 - press)))
        } else {
            0.0
        };
        let table = table();
        std::array::from_fn(|k| match table.ratio.get(k) {
            Some(ratio) => loss(decay) * exp2(steep * ratio.log2()) + held,
            None => loss(AIR_RING) + 0.3 * held,
        })
    }

    fn hz(&self, pitch: f32) -> [f32; MODES] {
        let table = table();
        let bend = semitones(self.bent);
        std::array::from_fn(|k| match table.ratio.get(k) {
            Some(ratio) => pitch * ratio * bend * (1.0 + self.split * SKIN[k].2),
            None => self.set[AIR_PITCH],
        })
    }

    /// The modes at this pitch and these losses.
    fn tuned(&mut self, pitch: f32, decay: f32, press: f32) {
        let (hz, losses) = (self.hz(pitch * self.tune), self.losses(decay, press));
        let (mut a, mut b) = ([0.0; MODES], [0.0; MODES]);
        for k in 0..MODES {
            let turn = (hz[k] / self.rate).min(0.47);
            let left = neg_exp(losses[k] / self.rate);
            a[k] = left * sin_cycle(turn + 0.25);
            b[k] = left * sin_cycle(turn);
        }
        self.a = groups(a);
        self.b = groups(b);
    }

    /// The hand comes down.
    fn hit(&mut self, knobs: &Knobs<'_>, i: usize, velocity: f32) {
        let set = self.set;
        let rate = self.rate;
        let ringing = self.playing;
        self.playing = true;
        self.tick = 0;
        self.age = 0;
        self.tuned = [0.0; 3];
        let some = set[VARIATION];
        let mut luck = self.luck.clone();
        let mut chance = |size: f32| some * size * luck.bipolar();
        let hard = set[VEL_TONE] * (velocity - 1.0);
        // Half the velocity is 10 dB less.
        let force = exp2(1.7 * set[VELOCITY] * velocity.max(1e-3).log2());
        let force = force * kit::db_gain(chance(1.0));
        self.tune = exp2(chance(0.012));
        self.split = 0.014 * set[UNEVEN] * (1.0 + chance(0.6));
        let hardness = (knobs.hardness[i] + 0.45 * hard + chance(0.1))
            .max(0.0)
            .min(1.0);
        let place = (set[POSITION] + chance(0.07)).max(0.0).min(1.0);
        let (decay, press) = (knobs.decay[i], knobs.press[i]);
        self.bent = set[BEND] * velocity * velocity * (1.0 + chance(0.4));
        self.unbend = neg_exp(TICK as f32 / rate * (12.0 + 2.0 * loss(decay)));

        // No hand lies on so long that it stops the note itself.
        let pitch = self.pitch(knobs, i);
        let seconds = 0.007 * exp2(-5.0 * hardness);
        let seconds = seconds.min(0.75 / pitch.max(1.0)).max(2.0 / rate);
        self.contact = 0.0;
        self.contact_step = 1.0 / (seconds * rate);

        // What each mode gets of it.
        let table = table();
        let (hz, losses) = (self.hz(pitch * self.tune), self.losses(decay, press));
        let at = place * (PLACES - 1) as f32;
        let cell = (at as usize).min(PLACES - 2);
        let part = at - cell as f32;
        let from = 0.125 + chance(0.2);
        let mut take: [f32; MODES] = std::array::from_fn(|k| {
            let (level, pair) = match table.shape.get(k) {
                Some(shape) => (
                    table.heard[k] * (shape[cell] + part * (shape[cell + 1] - shape[cell])),
                    SKIN[k].2,
                ),
                // The more the skin moves as one, the more air.
                None => {
                    let shape = table.shape[0];
                    let as_one = shape[cell] + part * (shape[cell + 1] - shape[cell]);
                    (1.4 * set[AIR] * as_one, 0.0)
                }
            };
            let share = if pair < 0.0 {
                sin_cycle(from + 0.25)
            } else if pair > 0.0 {
                sin_cycle(from)
            } else {
                1.0
            };
            level * share * kit::db_gain(chance(2.0))
        });
        // How loud that is over the first tenth of a second, and how high it may peak.
        let (mut power, mut peak) = (0.0f32, 0.0f32);
        for k in 0..MODES {
            // What is above the rate's reach is not folded back, it is not there.
            if hz[k] > 0.45 * rate {
                take[k] = 0.0;
            }
            let x = hz[k] * seconds;
            let gap = 1.0 - x * x;
            // The spectrum of the push, which has one smooth hump.
            let reach = if gap.abs() < 0.02 {
                0.5
            } else {
                sin_cycle(0.5 * x) / (std::f32::consts::PI * x.max(1e-4) * gap)
            };
            let woken = take[k] * reach.abs();
            let falls = 2.0 * losses[k] * 0.1;
            power += 0.5 * woken * woken * (1.0 - neg_exp(falls)) / falls;
            peak += woken;
        }
        let norm = (LOUD / power.max(1e-9).sqrt()).min(PEAK / (0.7 * peak).max(1e-6));
        self.take = groups(take.map(|t| t * norm * force));
        self.side = groups(SIDES.map(|s| s * set[WIDTH]));
        // (Over the length of the push it adds up to one.)
        self.through = 2.0 * self.contact_step;

        // The slap. Fingers that come down softly do not crack.
        let color = set[SLAP_COLOR] * exp2(1.6 * hard + chance(0.35));
        self.warped = warp((color / rate).min(0.42));
        let length = set[SLAP_LENGTH] * 0.001 * exp2(0.8 * hard + chance(0.3));
        self.crack_keep = [1.0, TAIL_LENGTH].map(|slow| neg_exp(loss(length * slow) / rate));
        self.crack_rise = 1.0 - neg_exp(1.0 / (0.25 * seconds * rate).max(0.5));
        // As loud as the skin at 1, for its length.
        let full = (1.0 - neg_exp(2.0 * loss(length) * 0.1)) / (2.0 * loss(length) * 0.1);
        let wide = (0.5 * rate / (1.6 * color).max(100.0)).sqrt().max(1.0);
        let level = (LOUD * wide / full.sqrt()).min(1.6 * wide);
        let slap = set[SLAP] * exp2(2.2 * hard + chance(0.2));
        let aim = slap * slap * level * force * 1.6;
        // A little of it is one pulse, always the same: noise alone would come out louder one
        // time and softer the next, as short as it is.
        self.crack_aim = 0.85 * aim;
        // (A long or a low one would push the skin for longer than a hand can.)
        self.seep = 0.08 * (color / 1_200.0).min(1.0) * (0.04 / length).min(1.0).sqrt();
        self.snap = 0.2 * aim * (length * rate / 13.8).max(1.0).min(30.0).sqrt();

        self.luck = luck;

        if ringing {
            self.hush_left = ((HUSH * rate) as usize).max(1);
            self.hush = exp2(KEEP.log2() / self.hush_left as f32);
        }
    }

    fn control(&mut self, knobs: &Knobs<'_>, i: usize) {
        let now = [self.pitch(knobs, i), knobs.decay[i], knobs.press[i]];
        let moves = self.bent.abs() > 0.005;
        if moves || now != self.tuned {
            if !moves {
                self.bent = 0.0;
                self.tuned = now;
            }
            self.tuned(now[0], now[1], now[2]);
            self.bent *= self.unbend;
        }
        if self.contact >= 1.0 && self.crack[0] + self.crack[1] < 1e-6 && self.crack_aim == 0.0 {
            let mut most = 0.0f32;
            for (re, im) in self.re.iter().zip(&self.im) {
                for k in 0..4 {
                    most = most.max(re[k].abs()).max(im[k].abs());
                }
            }
            if most < 3e-6 {
                self.stop();
            }
        }
    }

    fn run(
        &mut self,
        knobs: &Knobs<'_>,
        left: &mut [f32],
        right: &mut [f32],
        at: usize,
        to: usize,
    ) {
        let mut i = at;
        while i < to {
            if !self.playing {
                left[i..to].fill(0.0);
                right[i..to].fill(0.0);
                return;
            }
            if self.tick == 0 {
                self.control(knobs, i);
            }
            let n = (TICK - self.tick).min(to - i);
            self.tick = (self.tick + n) % TICK;
            self.age = self.age.saturating_add(n);
            self.frames(&mut left[i..i + n], &mut right[i..i + n]);
            i += n;
        }
    }

    fn frames(&mut self, left: &mut [f32], right: &mut [f32]) {
        let width = self.set[WIDTH];
        let g = self.warped;
        // A band about an octave and a half wide.
        let damping = 1.1;
        let d = 1.0 / (1.0 + g * (g + damping));
        for (left, right) in left.iter_mut().zip(right) {
            let mut push = 0.0;
            if self.contact < 1.0 {
                push = self.through * (0.5 - 0.5 * sin_cycle(self.contact + 0.25));
                self.contact += self.contact_step;
            }
            let mut crack = 0.0;
            if self.crack[0] + self.crack[1] > 1e-7 || self.crack_aim > 0.0 {
                self.noise ^= self.noise << 13;
                self.noise ^= self.noise >> 17;
                self.noise ^= self.noise << 5;
                let white = self.noise as i32 as f32 * (1.0 / 2_147_483_648.0);
                if self.crack_aim > 0.0 {
                    self.crack[0] += self.crack_rise * (self.crack_aim - self.crack[0]);
                    self.crack[1] = self.crack[1].max(TAIL * self.crack[0]);
                    if self.crack[0] > 0.8 * self.crack_aim {
                        self.crack_aim = 0.0;
                    }
                } else {
                    self.crack[0] *= self.crack_keep[0];
                    self.crack[1] *= self.crack_keep[1];
                }
                let x = white * (self.crack[0] + self.crack[1]) + self.snap;
                self.snap = 0.0;
                let band = d * (g * (x - self.s2) + self.s1);
                let low = self.s2 + g * band;
                self.s1 = 2.0 * band - self.s1;
                self.s2 = 2.0 * low - self.s2;
                crack = band * damping;
            } else if self.s1 != 0.0 {
                self.s1 = 0.0;
                self.s2 = 0.0;
            }
            if self.hush_left > 0 {
                self.hush_left -= 1;
                let hush = f32x4::splat(self.hush);
                for state in self.re.iter_mut().chain(&mut self.im) {
                    *state *= hush;
                }
            }
            let force = f32x4::splat(push + self.seep * crack);
            let (mut mid, mut side) = (f32x4::splat(0.0), f32x4::splat(0.0));
            for g in 0..GROUPS {
                let re = self.re[g] + force * self.take[g];
                let im = self.im[g];
                self.re[g] = re * self.a[g] - im * self.b[g];
                self.im[g] = re * self.b[g] + im * self.a[g];
                mid += self.im[g];
                side += self.im[g] * self.side[g];
            }
            let mid = four(mid) + crack;
            let side = four(side) + 0.25 * width * crack;
            *left = mid + side;
            *right = mid - side;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::blow_rig::{center, energy, over, part, peak, Rig};
    use super::HandDrum;

    const RATE: f32 = 48_000.0;

    fn drum(settings: &[(&str, f32)]) -> Rig<HandDrum> {
        Rig::new(RATE, settings)
    }

    #[test]
    fn it_rings_at_its_pitch_and_at_the_ratios_of_a_skin() {
        for rate in [44_100.0, RATE] {
            let bare = [
                ("variation", 0.0),
                ("uneven", 0.0),
                ("bend", 0.0),
                ("slap", 0.0),
            ];
            let mut rig = Rig::<HandDrum>::new(rate, &bare);
            rig.set("air", 0.0);
            let x = rig.blow(1.0, 0.3);
            let x = &x[(0.02 * rate) as usize..];
            // (Between them there is nothing; a string would have its octave.)
            for (mode, gap) in [(200.0, 255.0), (318.7, 255.0), (427.1, 372.0)] {
                let (mode, gap) = (part(x, mode, rate), part(x, gap, rate));
                assert!(over(mode, gap) > 15.0, "{} dB", over(mode, gap));
            }
        }
    }

    #[test]
    fn a_soft_stroke_is_quieter_and_duller() {
        let mut rig = drum(&[("slap", 0.6), ("variation", 0.0)]);
        let strokes = [0.2, 0.5, 1.0].map(|velocity| rig.blow(velocity, 0.8));
        for pair in strokes.windows(2) {
            let first = |x: &[f32]| center(&x[..1_440], RATE);
            assert!(over(energy(&pair[1]), energy(&pair[0])) > 6.0);
            assert!(first(&pair[1]) > 1.1 * first(&pair[0]));
        }
    }

    #[test]
    fn strokes_are_alike_and_never_the_same() {
        let mut rig = drum(&[("slap", 0.6)]);
        let strokes: Vec<_> = (0..12).map(|_| rig.blow(0.8, 0.8)).collect();
        for pair in strokes.windows(2) {
            assert!(pair[0] != pair[1]);
        }
        let loud = strokes.iter().map(|x| over(energy(x), 1.0));
        let (most, least) = loud.fold((-99.0f32, 99.0f32), |(a, b), x| (a.max(x), b.min(x)));
        assert!(most - least < 4.0, "{} dB", most - least);
    }

    #[test]
    fn a_hand_that_stays_takes_the_ring_away() {
        let mut left = 99.0;
        for press in [0.0, 0.5, 1.0] {
            let x = drum(&[("press", press)]).blow(1.0, 0.5);
            let ring = over(energy(&x[4_800..]), energy(&x));
            assert!(ring < left - 3.0, "{ring} dB with {press}");
            left = ring;
        }
        assert!(left < -30.0, "{left} dB");
    }

    #[test]
    fn a_slap_is_a_crack_in_front_of_the_same_note() {
        let [open, slap] = [0.0, 1.0].map(|slap| {
            let set = [("slap", slap), ("slap_color", 2_500.0), ("variation", 0.0)];
            drum(&set).blow(1.0, 0.5)
        });
        assert!(center(&slap[..960], RATE) > 2.0 * center(&open[..960], RATE));
        let note = |x: &[f32]| part(&x[9_600..], 200.0, RATE);
        assert!(over(note(&slap), note(&open)).abs() < 3.0);
    }

    #[test]
    fn it_comes_to_an_end_and_never_jumps() {
        let mut rig = drum(&[("decay", 0.3)]);
        // (Long before it would have died away to nothing by itself.)
        rig.blow(1.0, 0.8);
        let rest = rig.rest(0.1);
        assert!(rest.len() > 4_000 && peak(&rest) == 0.0 && rig.is_done());
        // A stroke into the ring of the last one: no step larger than the first had.
        let mut rig = drum(&[("slap", 0.0), ("hardness", 0.2), ("decay", 3.0)]);
        let step = |x: &[f32]| x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        let first = step(&rig.blow(1.0, 0.1));
        for _ in 0..6 {
            assert!(step(&rig.blow(1.0, 0.05)) < 2.0 * first);
        }
    }
}
