//! A section of bowed strings: up to sixteen players on one note, violins above, basses
//! below.
//!
//! Each player is a string that sticks to the bow and slips off it once a cycle, which makes
//! a sawtooth at the bridge ([`players`]). What makes a section of them is all that they do
//! not do together: every one is a few cents off, strays, has a vibrato with a rate, a width
//! and a beginning of its own, a bow arm that is quicker or slower and never quite steady,
//! and comes in a little early or late. No two partials of the sum swell at the same time,
//! as with real sections, whose partials are 10 to 14 cents wide at any height.
//!
//! The sheen is the strings' own. Rosin does not let go of a string at exactly the same
//! point of every cycle: the slips come a few thousandths of a cycle early or late, which
//! blurs the high partials and leaves the low ones alone. There is no noise beside it. As
//! the bow catches the string it is rougher, for a moment.
//!
//! Four desks share a body each ([`body`]), so they answer the same note differently, and sit
//! next to each other across the stage. The resonances stand still while notes move past them,
//! and the desks change from one instrument to the next at different keys.
//!
//! The cost is per slip and per desk, not per player: a slip is one band-limited pulse, and
//! a sawtooth is what the pulses add up to, once for all players of a desk (Stilson and Smith,
//! "Alias-free digital synthesis of classic analog waveforms", 1996).

mod body;
mod players;
#[cfg(test)]
mod tests;

use self::body::Body;
use self::players::{Lean, Manner, Moment, Players, DESKS, PLAYERS, TAPS};
use super::kit::{self, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const COUNT: usize = 1;
const SIZE: usize = 2;
const BODY: usize = 3;
const BRIGHTNESS: usize = 4;
const VEL_BRIGHTNESS: usize = 5;
const ROSIN: usize = 6;
const BITE: usize = 7;
const SPREAD: usize = 8;
const DRIFT: usize = 9;
const VIBRATO: usize = 10;
const VIBRATO_RATE: usize = 11;
const VIBRATO_DELAY: usize = 12;
const ATTACK: usize = 13;
const VEL_ATTACK: usize = 14;
const RELEASE: usize = 15;
const STAGGER: usize = 16;
const TREMOLO: usize = 17;
const STROKES: usize = 18;
const WIDTH: usize = 19;
const VELOCITY: usize = 20;
const TUNE: usize = 21;
const PARTS: usize = 22;
const GAIN: usize = 23;

/// What the desks play, in octaves from the note.
const OCTAVES: [[f32; DESKS]; 3] = [[0.0; 4], [0.0, -1.0, 0.0, -1.0], [1.0, 0.0, 0.0, -1.0]];

/// So that a gain of 0.5 is about as loud as the other generators.
const LEVEL: f32 = 0.75;

pub struct Section {
    manner: Manner,
    size: f32,
    depth: f32,
    vel_brightness: f32,
    vel_attack: f32,
    velocity: f32,
    width: f32,
    brightness: Lane,
    rosin: Lane,
    vibrato: Lane,
    tremolo: Lane,
    attack: Lane,
    gain: Lane,
    pitch: Pitch,
    gate: Gate,
    sample_rate: f32,
    /// How hard the note is played, and how far it is into its tick.
    struck: f32,
    done: usize,
    players: Players,
    body: Body,
    desks: [Vec<f32>; DESKS],
    sides: [Vec<f32>; 2],
}

impl VoiceModule for Section {
    const SPEC: NodeSpec = NodeSpec::module(
        "section",
        "String section",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::AttackMod, "Attack"),
            modulated(PortId::ParamMod1, "Brightness"),
            modulated(PortId::ParamMod2, "Vibrato"),
            modulated(PortId::ParamMod3, "Tremolo"),
            modulated(PortId::ParamMod4, "Rosin"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::int("players", "Players", 1.0, PLAYERS as f64, 12.0),
            ParamSpec::float("size", "Body size", 0.25, 4.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("body", "Body", 0.0, 1.0, 1.0),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("vel_brightness", "Velocity to brightness", 0.0, 1.0, 0.7),
            ParamSpec::float("rosin", "Rosin", 0.0, 1.0, 0.2).modulated_by(PortId::ParamMod4),
            ParamSpec::float("bite", "Bite", 0.0, 1.0, 0.3),
            ParamSpec::float("spread", "Spread", 0.0, 50.0, 7.0).unit("cents"),
            ParamSpec::float("drift", "Drift", 0.0, 50.0, 4.0).unit("cents"),
            ParamSpec::float("vibrato", "Vibrato", 0.0, 100.0, 12.0)
                .unit("cents")
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("vibrato_rate", "Vibrato rate", 1.0, 12.0, 5.6)
                .unit("Hz")
                .log(),
            ParamSpec::float("vibrato_delay", "Vibrato delay", 0.0, 3.0, 0.15).unit("s"),
            ParamSpec::float("attack", "Attack", 0.005, 5.0, 0.07)
                .unit("s")
                .log()
                .modulated_by(PortId::AttackMod),
            ParamSpec::float("vel_attack", "Velocity to attack", 0.0, 1.0, 0.5),
            ParamSpec::float("release", "Release", 0.02, 10.0, 0.5)
                .unit("s")
                .log(),
            ParamSpec::float("stagger", "Stagger", 0.0, 0.3, 0.015).unit("s"),
            ParamSpec::float("tremolo", "Tremolo", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod3),
            ParamSpec::float("strokes", "Strokes", 1.0, 30.0, 12.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.8),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::int("tune", "Semitones", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::enumeration(
                "parts",
                "Parts",
                &["Unison", "Two octaves", "Three octaves"],
                0,
            ),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let default = |index: usize| Self::SPEC.params[index].default as f32;
        let players = Players::new(ctx.sample_rate, ctx.seed);
        let room = ctx.block_size + TAPS;
        Section {
            manner: Manner {
                players: default(COUNT) as usize,
                parts: [1.0; DESKS],
                spread: default(SPREAD),
                drift: default(DRIFT),
                vibrato_rate: default(VIBRATO_RATE),
                vibrato_delay: default(VIBRATO_DELAY),
                release: default(RELEASE),
                stagger: default(STAGGER),
                stroke_rate: default(STROKES),
                bite: default(BITE),
            },
            size: default(SIZE),
            depth: default(BODY),
            vel_brightness: default(VEL_BRIGHTNESS),
            vel_attack: default(VEL_ATTACK),
            velocity: default(VELOCITY),
            width: default(WIDTH),
            brightness: lane(BRIGHTNESS),
            rosin: lane(ROSIN),
            vibrato: lane(VIBRATO),
            tremolo: lane(TREMOLO),
            attack: lane(ATTACK),
            gain: lane(GAIN),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            sample_rate: ctx.sample_rate,
            struck: 1.0,
            done: players.tick,
            players,
            body: Body::new(ctx.sample_rate),
            desks: std::array::from_fn(|_| vec![0.0; room]),
            sides: std::array::from_fn(|_| vec![0.0; ctx.block_size]),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let manner = &mut self.manner;
        match index {
            // (The number of players and their bodies change with the next note.)
            COUNT => manner.players = value as usize,
            SIZE => self.size = value,
            BODY => self.depth = value,
            BRIGHTNESS => self.brightness.set(value),
            VEL_BRIGHTNESS => self.vel_brightness = value,
            ROSIN => self.rosin.set(value),
            BITE => manner.bite = value,
            SPREAD => manner.spread = value,
            DRIFT => manner.drift = value,
            VIBRATO => self.vibrato.set(value),
            VIBRATO_RATE => manner.vibrato_rate = value,
            VIBRATO_DELAY => manner.vibrato_delay = value,
            ATTACK => self.attack.set(value),
            VEL_ATTACK => self.vel_attack = value,
            RELEASE => manner.release = value,
            STAGGER => manner.stagger = value,
            TREMOLO => self.tremolo.set(value),
            STROKES => manner.stroke_rate = value,
            WIDTH => self.width = value,
            VELOCITY => self.velocity = value,
            TUNE => self.pitch.tune(value),
            PARTS => {
                let octaves = OCTAVES[(value as usize).min(OCTAVES.len() - 1)];
                manner.parts = octaves.map(kit::exp2);
            }
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.sides[0].len());
        let hz = self.pitch.fill(inputs, frames);
        let brightness = self.brightness.fill(inputs, frames);
        let rosin = self.rosin.fill(inputs, frames);
        let vibrato = self.vibrato.fill(inputs, frames);
        let tremolo = self.tremolo.fill(inputs, frames);
        let attack = self.attack.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let tick = self.players.tick;
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        let mut at = 0;
        while at < frames {
            if let Some((i, what)) = edge.filter(|(i, _)| *i == at) {
                match what {
                    Edge::On => {
                        let velocity = kit::velocity(inputs, i);
                        self.struck = velocity;
                        let fresh = self.players.silent();
                        let mut lean = Lean::default();
                        if fresh {
                            self.body.stop();
                            let hz = self.manner.parts.map(|part| hz[i] * part);
                            lean = self.body.seat(hz, self.size, self.depth);
                        }
                        let soft = 1.0 - self.velocity * (1.0 - velocity * velocity);
                        lean.sides = self.body.spread(self.width, LEVEL * soft, fresh);
                        self.players.start(&self.manner, lean, hz[i]);
                    }
                    Edge::Off => self.players.release(&self.manner),
                }
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            if self.done >= tick {
                self.done = 0;
                let quick = kit::exp2(self.vel_attack * 1.5 * (0.75 - self.struck));
                let now = Moment {
                    hz: hz[at],
                    vibrato: vibrato[at],
                    attack: attack[at] * quick,
                    tremolo: tremolo[at],
                    rosin: rosin[at],
                };
                self.players.look(&self.manner, &now, self.sample_rate);
                let open = 3.0 * (brightness[at] - 0.5)
                    + 2.0 * self.vel_brightness * (self.struck - 0.75)
                    + self.manner.bite * self.players.catch;
                self.body.look(open);
            }
            let next = edge.map_or(frames, |(i, _)| i);
            let n = (tick - self.done).min(next - at);
            self.players.slips(&mut self.desks, at, self.done, n);
            let [left, right] = &mut self.sides;
            let desks = std::array::from_fn(|k| &self.desks[k][at..]);
            let (left, right) = (&mut left[at..at + n], &mut right[at..at + n]);
            let ramp = self.players.ramp();
            self.body.play(desks, ramp, self.done, tick, left, right);
            self.done += n;
            at += n;
        }
        for desk in &mut self.desks {
            desk.copy_within(frames..frames + TAPS, 0);
            desk[TAPS..].fill(0.0);
        }
        self.body.flush();
        for (port, side) in [PortId::AudioOutput0, PortId::AudioOutput1]
            .iter()
            .zip(&self.sides)
        {
            if let Some(target) = outputs.get_mut(port) {
                for i in 0..frames {
                    target[i] = side[i] * gain[i];
                }
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.players.stop();
        self.body.stop();
        self.done = self.players.tick;
        for desk in &mut self.desks {
            desk.fill(0.0);
        }
    }
}
