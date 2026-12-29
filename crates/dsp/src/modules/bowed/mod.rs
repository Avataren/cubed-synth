//! Bowed strings, by the physics of the bow: one player, a few, or a section of sixteen.
//!
//! Every player has a string and a bow of their own ([`strings`]): a friction that warms and
//! softens as the string slips under the hair. So a note begins as it does on the instrument,
//! with a scrape, a few slips too many and then the tone; it swells because the bow is drawn
//! faster; the bow comes to its end and turns, each player's at another time; and where the bow
//! stops the string rings on by itself.
//!
//! What makes a section is what its players do not do together ([`players`]): each is a few
//! cents off, strays, has a vibrato and an arm of its own, and comes in a little early or late.
//!
//! The players sit at four desks, and each desk has a body of its own ([`body`]), with the
//! resonances of a violin, a viola, a cello or a bass. The walls near them send all of that back
//! a few milliseconds later ([`room`]).

mod arm;
mod body;
mod players;
mod room;
mod strings;

use cubed_simd::f32x4;

use self::body::{Body, Stand};
use self::players::{Manner, Moment, Players, MOST_TICK, PLAYERS};
use super::kit::{self, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::phrase::Phrase;
use crate::traits::{Inputs, Note, Outputs, PortId};

const COUNT: usize = 1;
const KIND: usize = 2;
const SIZE: usize = 3;
const BODY: usize = 4;
const FORCE: usize = 5;
const VEL_FORCE: usize = 6;
const PLACE: usize = 7;
const BRIGHTNESS: usize = 8;
const VEL_BRIGHTNESS: usize = 9;
const HAIR: usize = 10;
const BITE: usize = 11;
const ATTACK: usize = 12;
const VEL_ATTACK: usize = 13;
const RELEASE: usize = 14;
const STROKE: usize = 15;
const TREMOLO: usize = 16;
const STROKES: usize = 17;
const VIBRATO: usize = 18;
const VIBRATO_RATE: usize = 19;
const VIBRATO_DELAY: usize = 20;
const SPREAD: usize = 21;
const DRIFT: usize = 22;
const STAGGER: usize = 23;
const ROOM: usize = 24;
const ROOM_SIZE: usize = 25;
const WIDTH: usize = 26;
const VELOCITY: usize = 27;
const TUNE: usize = 28;
const GAIN: usize = 29;
const ACCENT: usize = 30;
const ALIVE: usize = 31;
const BREATH: usize = 32;

/// So that a gain of 0.5 is about as loud as the other generators.
const LEVEL: f32 = 0.8;

pub struct Bowed {
    manner: Manner,
    stand: Stand,
    vel_force: f32,
    vel_brightness: f32,
    vel_attack: f32,
    velocity: f32,
    accent: f32,
    phrase: Phrase,
    force: Lane,
    place: Lane,
    brightness: Lane,
    hair: Lane,
    vibrato: Lane,
    tremolo: Lane,
    attack: Lane,
    gain: Lane,
    pitch: Pitch,
    gate: Gate,
    sample_rate: f32,
    /// How hard the note is played.
    struck: f32,
    players: Players,
    body: Body,
    /// Seconds since anything moved.
    still: f32,
    /// A tick that is worked out, and how much of it has been heard.
    desks: [f32x4; MOST_TICK],
    ready: [[f32; MOST_TICK]; 2],
    done: usize,
    sides: [Vec<f32>; 2],
}

impl VoiceModule for Bowed {
    const SPEC: NodeSpec = NodeSpec::module(
        "bowed",
        "Bowed strings",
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
            modulated(PortId::ParamMod3, "Bow force"),
            modulated(PortId::ParamMod4, "Hair"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::int("players", "Players", 1.0, PLAYERS as f64, 12.0),
            ParamSpec::enumeration(
                "instrument",
                "Instrument",
                &["By the note", "Violin", "Viola", "Cello", "Bass"],
                0,
            ),
            ParamSpec::float("size", "Body size", 0.25, 4.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("body", "Body", 0.0, 1.0, 1.0),
            ParamSpec::float("force", "Bow force", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod3),
            ParamSpec::float("vel_force", "Velocity to force", 0.0, 1.0, 0.3),
            ParamSpec::float("place", "Bow place", 0.0, 1.0, 0.5),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("vel_brightness", "Velocity to brightness", 0.0, 1.0, 0.7),
            ParamSpec::float("hair", "Hair", 0.0, 1.0, 0.2).modulated_by(PortId::ParamMod4),
            ParamSpec::float("bite", "Bite", 0.0, 1.0, 0.5),
            ParamSpec::float("attack", "Attack", 0.005, 5.0, 0.07)
                .unit("s")
                .log()
                .modulated_by(PortId::AttackMod),
            ParamSpec::float("vel_attack", "Velocity to attack", 0.0, 1.0, 0.5),
            ParamSpec::float("release", "Release", 0.02, 10.0, 0.5)
                .unit("s")
                .log(),
            ParamSpec::float("stroke", "Bow length", 0.2, 30.0, 4.0)
                .unit("s")
                .log(),
            ParamSpec::float("tremolo", "Tremolo", 0.0, 1.0, 0.0),
            ParamSpec::float("strokes", "Strokes", 1.0, 30.0, 12.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("vibrato", "Vibrato", 0.0, 100.0, 12.0)
                .unit("cents")
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("vibrato_rate", "Vibrato rate", 1.0, 12.0, 5.6)
                .unit("Hz")
                .log(),
            ParamSpec::float("vibrato_delay", "Vibrato delay", 0.0, 3.0, 0.15).unit("s"),
            ParamSpec::float("spread", "Spread", 0.0, 50.0, 7.0).unit("cents"),
            ParamSpec::float("drift", "Drift", 0.0, 50.0, 4.0).unit("cents"),
            ParamSpec::float("stagger", "Stagger", 0.0, 0.3, 0.015).unit("s"),
            ParamSpec::float("room", "Room", 0.0, 1.0, 0.5),
            ParamSpec::float("room_size", "Room size", 0.25, 2.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.8),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::int("tune", "Semitones", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::float("accent", "Accent", 0.0, 1.0, 0.0),
            ParamSpec::float("alive", "Living arm", 0.0, 1.0, 0.0),
            ParamSpec::float("breath", "Breath between strokes", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let default = |index: usize| Self::SPEC.params[index].default as f32;
        let players = Players::new(ctx.sample_rate, ctx.seed);
        let tick = players.tick;
        Bowed {
            manner: Manner {
                players: default(COUNT) as usize,
                spread: default(SPREAD),
                drift: default(DRIFT),
                vibrato_rate: default(VIBRATO_RATE),
                vibrato_delay: default(VIBRATO_DELAY),
                release: default(RELEASE),
                stagger: default(STAGGER),
                stroke: default(STROKE),
                strokes: default(STROKES),
                bite: default(BITE),
                alive: default(ALIVE),
                breath: default(BREATH),
            },
            stand: Stand {
                hz: 440.0,
                alone: false,
                kind: default(KIND) as usize,
                size: default(SIZE),
                depth: default(BODY),
                edge: 0.0,
                gain: LEVEL,
                width: default(WIDTH),
                room: default(ROOM),
                room_size: default(ROOM_SIZE),
            },
            vel_force: default(VEL_FORCE),
            vel_brightness: default(VEL_BRIGHTNESS),
            vel_attack: default(VEL_ATTACK),
            velocity: default(VELOCITY),
            accent: default(ACCENT),
            phrase: Phrase::default(),
            force: lane(FORCE),
            place: lane(PLACE),
            brightness: lane(BRIGHTNESS),
            hair: lane(HAIR),
            vibrato: lane(VIBRATO),
            tremolo: lane(TREMOLO),
            attack: lane(ATTACK),
            gain: lane(GAIN),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            sample_rate: ctx.sample_rate,
            struck: 1.0,
            still: f32::MAX,
            desks: [f32x4::splat(0.0); MOST_TICK],
            ready: [[0.0; MOST_TICK]; 2],
            done: tick,
            players,
            body: Body::new(ctx.sample_rate, tick),
            sides: std::array::from_fn(|_| vec![0.0; ctx.block_size]),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let (manner, stand) = (&mut self.manner, &mut self.stand);
        match index {
            // (The number of players, their instruments and their room change with the next
            // note.)
            COUNT => manner.players = value as usize,
            KIND => stand.kind = value as usize,
            SIZE => stand.size = value,
            BODY => stand.depth = value,
            FORCE => self.force.set(value),
            VEL_FORCE => self.vel_force = value,
            PLACE => self.place.set(value),
            BRIGHTNESS => self.brightness.set(value),
            VEL_BRIGHTNESS => self.vel_brightness = value,
            HAIR => self.hair.set(value),
            BITE => manner.bite = value,
            ATTACK => self.attack.set(value),
            VEL_ATTACK => self.vel_attack = value,
            RELEASE => manner.release = value,
            STROKE => manner.stroke = value,
            TREMOLO => self.tremolo.set(value),
            STROKES => manner.strokes = value,
            VIBRATO => self.vibrato.set(value),
            VIBRATO_RATE => manner.vibrato_rate = value,
            VIBRATO_DELAY => manner.vibrato_delay = value,
            SPREAD => manner.spread = value,
            DRIFT => manner.drift = value,
            STAGGER => manner.stagger = value,
            ROOM => stand.room = value,
            ROOM_SIZE => stand.room_size = value,
            WIDTH => stand.width = value,
            VELOCITY => self.velocity = value,
            TUNE => self.pitch.tune(value),
            GAIN => self.gain.set(value),
            ACCENT => self.accent = value,
            ALIVE => manner.alive = value,
            BREATH => manner.breath = value,
            _ => {}
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        self.phrase = note.phrase;
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.sides[0].len());
        self.pitch.fill(inputs, frames);
        for lane in [
            &mut self.force,
            &mut self.place,
            &mut self.brightness,
            &mut self.hair,
            &mut self.vibrato,
            &mut self.tremolo,
            &mut self.attack,
        ] {
            lane.fill(inputs, frames);
        }
        let tick = self.players.tick;
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        let mut at = 0;
        while at < frames {
            if let Some((i, what)) = edge.filter(|(i, _)| *i == at) {
                match what {
                    Edge::On => {
                        self.struck = kit::velocity(inputs, i);
                        if self.still > self.body.room.ring {
                            // Nothing sounds: the note begins here, not with the next tick.
                            self.body.stop();
                            self.done = tick;
                        }
                        if self.players.silent() {
                            let soft = 1.0 - self.velocity * (1.0 - self.struck * self.struck);
                            // (Higher than the shortest string goes no note.)
                            let highest = self.sample_rate / strings::SHORTEST;
                            self.stand.hz = self.pitch.at(i).min(highest);
                            self.stand.alone = self.manner.players == 1;
                            self.stand.gain = LEVEL * soft;
                            self.stand.edge = self.vel_brightness * (self.struck - 0.75);
                            self.body.seat(&self.stand);
                        }
                        let now = self.moment(i);
                        let lean = &self.body.room.first;
                        self.players.start(&self.manner, &now, lean);
                        self.still = 0.0;
                    }
                    Edge::Off => self.players.release(&self.manner),
                }
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            if self.done >= tick {
                self.done = 0;
                self.work(at);
            }
            let next = edge.map_or(frames, |(i, _)| i);
            let n = (tick - self.done).min(next - at);
            for (side, ready) in self.sides.iter_mut().zip(&self.ready) {
                side[at..at + n].copy_from_slice(&ready[self.done..self.done + n]);
            }
            self.done += n;
            at += n;
        }
        let gain = self.gain.fill(inputs, frames);
        for (port, side) in [PortId::AudioOutput0, PortId::AudioOutput1]
            .iter()
            .zip(&self.sides)
        {
            if let Some(target) = outputs.get_mut(port) {
                for ((to, x), gain) in target[..frames].iter_mut().zip(side).zip(gain) {
                    *to = x * gain;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.players.stop();
        self.body.stop();
        self.still = f32::MAX;
        self.done = self.players.tick;
    }
}

impl Bowed {
    fn moment(&self, frame: usize) -> Moment {
        let quick = kit::exp2(self.vel_attack * 1.5 * (0.75 - self.struck));
        let force = self.force.at(frame) + self.vel_force * (self.struck - 0.75);
        let hz = self.pitch.at(frame).max(strings::LOWEST_HZ);
        Moment {
            hz,
            vibrato: self.vibrato.at(frame),
            attack: self.attack.at(frame) * quick,
            tremolo: self.tremolo.at(frame),
            hair: self.hair.at(frame),
            // From where the string begins to whistle to where it begins to creak. High strings
            // are thin and bear less.
            force: 1.2 * kit::exp2(2.0 * force.max(0.0).min(1.0) * (700.0 / hz).min(1.0)),
            place: 0.18 * kit::exp2(-1.4 * self.place.at(frame)),
            // (Who plays softly leans in softly.)
            accent: self.accent * (0.5 + 0.7 * self.struck),
            phrase: self.phrase,
        }
    }

    /// Works out the next tick, whose first frame is this one.
    fn work(&mut self, frame: usize) {
        let tick = self.players.tick;
        let seconds = tick as f32 / self.sample_rate;
        if self.still > self.body.room.ring {
            for side in &mut self.ready {
                side[..tick].fill(0.0);
            }
            return;
        }
        let now = self.moment(frame);
        self.players.look(&self.manner, &now, self.sample_rate);
        let open = 3.0 * (self.brightness.at(frame) - 0.5)
            + 3.0 * self.vel_brightness * (self.struck - 0.75)
            + 0.3 * self.players.accent;
        self.body.look(open);
        let desks = &mut self.desks[..tick];
        desks.fill(f32x4::splat(0.0));
        if self.still == 0.0 {
            self.players.play(desks);
        }
        let [left, right] = &mut self.ready;
        self.body.play(desks, left, right);
        self.body.flush();
        let moves = self.players.flush();
        if self.players.silent() && moves < 2e-5 {
            if self.still == 0.0 {
                self.players.stop();
            }
            self.still += seconds;
        }
    }
}

#[cfg(test)]
mod tests;
