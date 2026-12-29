//! Reeds: oboes, clarinets, bassoons, saxophones, bagpipes, and the free reeds of accordions
//! and mouth organs.
//!
//! One reed on one tube ([`pipe`]) is all of the first kind. What makes an oboe of it, or a
//! clarinet, is what a maker decides: whether the tube is a cylinder or a cone and how wide it
//! begins, how stiff the reed is and whether there are one or two of them, how far apart the
//! tone holes are. The holes let the quick waves out and turn the slow ones back ([`bore`]),
//! so an instrument keeps its colour while the notes move beneath it: about 1500 Hz for oboe
//! and clarinet, 800 for an alto saxophone, 500 for a bassoon.
//!
//! What makes music of it is the player ([`player`]): breath, lips, tongue, throat, fingers. A
//! soft note swings the reed without shutting it and is round, a loud one slaps it shut. In
//! legato the fingers move under a breath that goes on, and one tube turns into another.
//!
//! A free reed ([`free`]) minds no tube. There may be up to four of them to a key, and a tube
//! may be set behind them.

pub(super) mod bore;
mod free;
pub(super) mod level;
mod pipe;
pub(super) mod player;
#[cfg(test)]
mod tests;

use self::free::{Block, Free, Press, RANKS};
use self::level::Level;
use self::pipe::{Blow, Pipe, Tube};
use self::player::{Asked, Manner, Player};
use super::kit::{self, exp2, Edge, Gate, Lane, Oversample2, Pitch};
use super::{Context, VoiceModule};
use crate::breath::{Breath, Line};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const REED: usize = 1;
const BREATH: usize = 2;
const VELOCITY: usize = 3;
const LIP: usize = 4;
const STRENGTH: usize = 5;
const BORE: usize = 6;
const THROAT: usize = 7;
const CHAMBER: usize = 8;
const HOLES: usize = 9;
const BELL: usize = 10;
const FACING: usize = 11;
const LOWEST: usize = 12;
const REGISTER: usize = 13;
const AIR: usize = 14;
const GROWL: usize = 15;
const GROWL_HZ: usize = 16;
const WAVER: usize = 17;
const TONGUE: usize = 18;
const ATTACK: usize = 19;
const RELEASE: usize = 20;
const SCOOP: usize = 21;
const SLUR: usize = 22;
const KEYS: usize = 23;
const COUNT: usize = 24;
const STOPS: usize = 25;
const BEATING: usize = 26;
const SINK: usize = 27;
const TUBE: usize = 28;
const WIDTH: usize = 29;
const TUNE: usize = 30;
const GAIN: usize = 31;

const DOUBLE: usize = 1;
const FREE: usize = 2;

/// Rates below this are too coarse for a high reed: it is worked out at a multiple.
const LEAST_RATE: f32 = 44_100.0;
const HALVINGS: usize = 3;

pub struct Reed {
    kind: usize,
    tube: Tube,
    block: Block,
    manner: Manner,
    slur: f32,
    keys: f32,
    behind: f32,
    breath: Lane,
    lip: Lane,
    holes: Lane,
    air: Lane,
    growl: Lane,
    attack: Lane,
    gain: Lane,
    pitch: Pitch,
    gate: Gate,
    /// The rate the reed is worked out at, the host's times two so many times.
    rate: f32,
    halvings: usize,
    halve: [[Oversample2; HALVINGS]; 2],
    /// Frames of the tick that are done, of `tick`, at the host's rate.
    tick: usize,
    done: usize,
    sounding: bool,
    fresh: bool,
    hz: f32,
    player: Player,
    /// The line the note is in, if it is in one.
    line: Line,
    pipe: Pipe,
    free: Free,
    level: Level,
    /// The tick being worked out: both sides, and for a tube behind free reeds what goes in
    /// and what comes out.
    work: [Vec<f32>; 4],
}

fn hz_of(key: f32) -> f32 {
    440.0 * exp2((key - 69.0) * (1.0 / 12.0))
}

/// The missing tip of a cone, in seconds of sound, for how wide the tube begins.
fn tip_of(throat: f32) -> f32 {
    0.22e-3 * exp2(3.2 * throat)
}

impl VoiceModule for Reed {
    const SPEC: NodeSpec = NodeSpec::module(
        "reed",
        "Reed",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::AttackMod, "Attack"),
            modulated(PortId::CutoffMod, "Tone holes"),
            modulated(PortId::ParamMod1, "Breath"),
            modulated(PortId::ParamMod2, "Lip"),
            modulated(PortId::ParamMod3, "Air"),
            modulated(PortId::ParamMod4, "Growl"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("reed", "Reed", &["Single", "Double", "Free"], DOUBLE),
            ParamSpec::float("breath", "Breath", 0.0, 1.0, 0.7).modulated_by(PortId::ParamMod1),
            ParamSpec::float("velocity", "Velocity to breath", 0.0, 1.0, 0.8),
            ParamSpec::float("lip", "Lip", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod2),
            ParamSpec::float("strength", "Reed strength", 0.0, 1.0, 0.3),
            ParamSpec::float("bore", "Cylinder to cone", 0.0, 1.0, 1.0),
            ParamSpec::float("throat", "Bore at the reed", 0.0, 1.0, 0.15),
            ParamSpec::float("chamber", "Mouthpiece chamber", 0.0, 1.0, 0.6),
            ParamSpec::float("holes", "Tone holes", 200.0, 8000.0, 1350.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::CutoffMod),
            ParamSpec::float("bell", "Bell", 0.0, 1.0, 0.7),
            ParamSpec::float("facing", "In front of the bell", 0.0, 1.0, 0.3),
            ParamSpec::int("lowest", "Lowest key", 12.0, 96.0, 58.0),
            ParamSpec::int("register", "Register key", 24.0, 108.0, 74.0),
            ParamSpec::float("air", "Air", 0.0, 1.0, 0.08).modulated_by(PortId::ParamMod3),
            ParamSpec::float("growl", "Growl", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("growl_hz", "Growl pitch", 15.0, 300.0, 70.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("waver", "Unsteady", 0.0, 1.0, 0.25),
            ParamSpec::float("tongue", "Tongue", 0.0, 1.0, 0.5),
            ParamSpec::float("attack", "Attack", 0.002, 3.0, 0.04)
                .unit("s")
                .log()
                .modulated_by(PortId::AttackMod),
            ParamSpec::float("release", "Release", 0.01, 5.0, 0.12)
                .unit("s")
                .log(),
            ParamSpec::float("scoop", "Scoop", 0.0, 300.0, 0.0).unit("cents"),
            ParamSpec::float("slur", "Slur", 0.002, 0.3, 0.02)
                .unit("s")
                .log(),
            ParamSpec::float("keys", "Key noise", 0.0, 1.0, 0.15),
            ParamSpec::int("ranks", "Free reeds", 1.0, RANKS as f64, 2.0),
            ParamSpec::enumeration(
                "stops",
                "Free reeds' octaves",
                &[
                    "Unison",
                    "Unison and octave",
                    "Unison and octave below",
                    "Octave below and above",
                    "Twelfth and octave",
                ],
                0,
            ),
            ParamSpec::float("beating", "Free reeds' beating", 0.0, 50.0, 8.0).unit("cents"),
            ParamSpec::float("sink", "Sinks under pressure", 0.0, 1.0, 0.3),
            ParamSpec::float("tube", "Tube behind free reeds", 0.0, 1.0, 0.0),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.5),
            ParamSpec::int("tune", "Semitones", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let default = |index: usize| Self::SPEC.params[index].default as f32;
        let (mut rate, mut halvings) = (ctx.sample_rate, 0);
        while rate < LEAST_RATE && halvings < HALVINGS {
            rate *= 2.0;
            halvings += 1;
        }
        let pipe = Pipe::new(rate, ctx.seed);
        // A whole number of frames for the host.
        let tick = (pipe.tick >> halvings).max(2);
        Reed {
            kind: default(REED) as usize,
            tube: Tube {
                double: true,
                bore: default(BORE),
                tip: tip_of(default(THROAT)),
                chamber: default(CHAMBER),
                strength: default(STRENGTH),
                bell: default(BELL),
                facing: default(FACING),
                lowest: hz_of(default(LOWEST)),
                register: hz_of(default(REGISTER)),
            },
            block: Block {
                ranks: default(COUNT) as usize,
                stops: default(STOPS) as usize,
                beating: default(BEATING),
                sink: default(SINK),
                strength: default(STRENGTH),
                width: default(WIDTH),
            },
            manner: Manner {
                velocity: default(VELOCITY),
                attack: default(ATTACK),
                release: default(RELEASE),
                tongue: default(TONGUE),
                scoop: default(SCOOP),
                waver: default(WAVER),
                hum: default(GROWL_HZ),
            },
            slur: default(SLUR),
            keys: default(KEYS),
            behind: default(TUBE),
            breath: lane(BREATH),
            lip: lane(LIP),
            holes: lane(HOLES),
            air: lane(AIR),
            growl: lane(GROWL),
            attack: lane(ATTACK),
            gain: lane(GAIN),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            rate,
            halvings,
            halve: Default::default(),
            tick,
            done: tick,
            sounding: false,
            fresh: false,
            hz: 440.0,
            player: Player::new(ctx.seed ^ 0x91a7),
            line: Line::default(),
            free: Free::new(rate, tick << halvings, ctx.seed),
            level: Level::new(),
            work: std::array::from_fn(|_| vec![0.0; tick << halvings]),
            pipe,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            REED => {
                let kind = value as usize;
                // The other kind starts with the next note: this one has nothing of its wave.
                if (kind == FREE) != (self.kind == FREE) {
                    self.sounding = false;
                }
                self.kind = kind;
                self.tube.double = kind == DOUBLE;
            }
            BREATH => self.breath.set(value),
            VELOCITY => self.manner.velocity = value,
            LIP => self.lip.set(value),
            STRENGTH => (self.tube.strength, self.block.strength) = (value, value),
            BORE => self.tube.bore = value,
            THROAT => self.tube.tip = tip_of(value),
            CHAMBER => self.tube.chamber = value,
            HOLES => self.holes.set(value),
            BELL => self.tube.bell = value,
            FACING => self.tube.facing = value,
            LOWEST => self.tube.lowest = hz_of(value),
            REGISTER => self.tube.register = hz_of(value),
            AIR => self.air.set(value),
            GROWL => self.growl.set(value),
            GROWL_HZ => self.manner.hum = value,
            WAVER => self.manner.waver = value,
            TONGUE => self.manner.tongue = value,
            ATTACK => self.attack.set(value),
            RELEASE => self.manner.release = value,
            SCOOP => self.manner.scoop = value,
            SLUR => self.slur = value,
            KEYS => self.keys = value,
            COUNT => self.block.ranks = (value as usize).max(1),
            STOPS => self.block.stops = value as usize,
            BEATING => self.block.beating = value,
            SINK => self.block.sink = value,
            TUBE => self.behind = value,
            WIDTH => self.block.width = value,
            TUNE => self.pitch.tune(value),
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        self.pitch.fill(inputs, frames);
        self.breath.fill(inputs, frames);
        self.lip.fill(inputs, frames);
        self.holes.fill(inputs, frames);
        self.air.fill(inputs, frames);
        self.growl.fill(inputs, frames);
        self.attack.fill(inputs, frames);
        self.gain.fill(inputs, frames);
        if self.line.joins() {
            self.player.join(kit::velocity(inputs, 0));
        }
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        let mut at = 0;
        while at < frames {
            if let Some((i, what)) = edge.filter(|(i, _)| *i == at) {
                match what {
                    Edge::On => self.start(kit::velocity(inputs, i), i),
                    Edge::Off => {
                        self.player.stop();
                        self.pipe.knock(0.4 * self.keys);
                    }
                }
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            if self.done >= self.tick {
                self.done = 0;
                self.next_tick(at, frames);
            }
            let next = edge.map_or(frames, |(i, _)| i);
            let n = (self.tick - self.done).min(next - at);
            for (port, side) in [PortId::AudioOutput0, PortId::AudioOutput1]
                .iter()
                .zip(&self.work)
            {
                if let Some(target) = outputs.get_mut(port) {
                    let from = &side[self.done..self.done + n];
                    let to = target[at..at + n].iter_mut().zip(from);
                    if let Some(gain) = self.gain.constant() {
                        to.for_each(|(y, x)| *y = x * gain);
                    } else {
                        for (i, (y, x)) in to.enumerate() {
                            *y = x * self.gain.at(at + i);
                        }
                    }
                }
            }
            self.done += n;
            at += n;
        }
        self.pipe.flush();
        self.free.flush();
    }

    fn breathe(&mut self, breath: &Breath) {
        self.line.breath = *breath;
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.player.reset();
        self.sounding = false;
        self.done = self.tick;
        for side in &mut self.work {
            side.fill(0.0);
        }
    }

    fn keeps_sounding(&self) -> bool {
        self.sounding
    }
}

impl Reed {
    fn start(&mut self, velocity: f32, frame: usize) {
        let fresh = !self.sounding;
        self.fresh = fresh;
        self.sounding = true;
        self.player.start(velocity, !fresh);
        self.level.start(fresh);
        if fresh {
            self.done = self.tick;
        }
        if self.kind == FREE {
            self.free.choose(self.pitch.at(frame), &self.block, fresh);
        }
        self.pipe.knock(self.keys * (0.4 + 0.6 * velocity));
    }

    /// Works out the next tick, from what is asked for at `frame` of a block of `frames`.
    fn next_tick(&mut self, frame: usize, frames: usize) {
        for side in &mut self.work {
            side.fill(0.0);
        }
        if !self.sounding {
            return;
        }
        let dt = self.tick as f32 / self.pitch_rate();
        self.manner.attack = self.attack.at(frame);
        let asked = Asked {
            hz: self.pitch.at(frame),
            breath: self.breath.at(frame),
            lip: self.lip.at(frame),
            air: self.air.at(frame),
            growl: self.growl.at(frame),
            down: self.line.breath.at(frame, frames),
        };
        let now = self.player.look(&self.manner, &asked, dt);
        if self.player.done() {
            self.sounding = false;
            return;
        }
        let fresh = std::mem::take(&mut self.fresh);
        if fresh {
            self.pipe.clear();
            self.free.clear();
        } else if (asked.hz / self.hz - 1.0).abs() > 0.035 {
            self.level.leap();
            self.pipe.knock(0.5 * self.keys);
            if self.kind == FREE {
                self.free.choose(asked.hz, &self.block, false);
            }
        }
        self.hz = asked.hz;
        let holes = self.holes.at(frame);
        let is_free = self.kind == FREE;
        let tube = if is_free { self.behind } else { 1.0 };
        let mut gives = 0.0;
        let [left, right, alone, through] = &mut self.work;
        if is_free {
            let press = Press {
                hz: now.hz,
                breath: now.breath,
                lip: now.lip,
                holes,
                air: 0.35 * now.air,
                on: now.env > 1e-3,
                accent: now.accent,
            };
            self.free.look(&self.block, &press, fresh);
            self.free.play(left, right);
            gives = self.free.gives;
        }
        if tube > 0.0 {
            let blow = Blow {
                hz: now.hz,
                breath: now.breath,
                open: now.open,
                lip: now.lip,
                holes,
                air: now.air * (1.0 + 2.0 * now.accent),
                driven: is_free,
                steady: now.steady,
            };
            self.pipe.look(&self.tube, &blow, fresh, self.slur);
            if is_free {
                for ((a, l), r) in alone.iter_mut().zip(left.iter()).zip(right.iter()) {
                    *a = 0.5 * (l + r);
                }
                self.pipe.play(through, Some(alone));
                for ((l, r), t) in left.iter_mut().zip(right.iter_mut()).zip(through.iter()) {
                    *l += tube * (t - *l);
                    *r += tube * (t - *r);
                }
            } else {
                self.pipe.play(left, None);
                gives = self.pipe.gives;
            }
        }
        // A tongue that is still getting going says nothing of how loud it will be.
        let grown = !is_free || self.free.grown > 0.95;
        let trust = if now.gate && now.env > 0.85 && grown {
            1.0
        } else {
            0.0
        };
        let n = left.len();
        let gives = if now.gate { Some(gives) } else { None };
        self.level.look(now.breath, gives, now.hz, trust, dt, n);
        if is_free {
            self.level.play_both(left, right, self.rate, now.hz);
        } else {
            self.level.play(left, self.rate, now.hz);
            right.copy_from_slice(left);
        }
        // Down to the host's rate.
        for (side, halve) in self.work.iter_mut().zip(&mut self.halve) {
            let mut n = n;
            for halve in halve.iter_mut().take(self.halvings) {
                n /= 2;
                for i in 0..n {
                    side[i] = halve.down([side[2 * i], side[2 * i + 1]]);
                }
            }
        }
    }

    fn pitch_rate(&self) -> f32 {
        self.rate / (1 << self.halvings) as f32
    }
}
