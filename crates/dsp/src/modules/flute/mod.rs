//! Flutes: a jet of air over an edge, and the air in a pipe behind it.
//!
//! Concert flute and piccolo, recorder, pan pipes, shakuhachi, bottles, ocarinas and the pipes
//! of an organ all work alike ([`pipe`]): nothing moves in them but air. Somebody blows
//! ([`player`]), and what a listener knows them by is how the note comes about: a rush of air,
//! the octave or the twelfth for a moment, then the tone under it.
//!
//! The settings, in the order of the instrument:
//!
//! - **Breath**: how hard it is blown; "Velocity to breath" is how much of that the key decides.
//!   Harder is louder and brighter.
//! - **Pipe**: open at the far end (flute, recorder, shakuhachi), or stopped (pan pipes, bottles,
//!   ocarinas): odd partials only.
//! - **Lips to the edge**: how long the jet is. Far is round, near is sharp; nearer still, a low
//!   note that no tongue starts jumps to the octave, or in a stopped pipe to the twelfth.
//! - **Thin jet**: from a tone that is hardly more than a sine to one full of overtones.
//! - **Beside the edge**: the even partials, most of them in the low notes.
//! - **Tone holes**: from what pitch on the pipe lets the sound out rather than back.
//!   **Ringing**: how well it keeps a wave. **Lows**: how much of the lowest gets out.
//! - **Lowest key** of the instrument. **High notes purer**: than low ones, by how high they are
//!   on it; below 0 they are richer.
//! - **Brightness**: of what reaches the ear.
//! - **Air**: the hiss in the tone; **Hiss**: up to what pitch. **Air beside the pipe**: how much
//!   of it is heard at the lips, where nothing has dulled it. **Chiff**: the rush of air before
//!   the tone, and how long it lasts.
//! - **Attack**, **Tongue** (how much of the breath is there at once), **Accent**: how much more is
//!   blown at first, and until when. **Scoop**: from how far below the note comes, or
//!   from above.
//! - **Puff**: air that rings in a bottle's next resonance before the note stands, so many times
//!   the note's pitch, and for how long at middle C (lower notes take longer).
//! - **Unsteady**: a breath that sways. **Vibrato** comes from the belly: loudness, colour and
//!   pitch go together. **Flutter**: the tongue rolls an r. **Release**.
//! - **Colour by breath**: how far the aim beside the edge follows the breath, and with it the even
//!   partials: in soft notes, in a vibrato, and between two notes of a line.

mod pipe;
mod player;
mod puff;
#[cfg(test)]
mod tests;

use self::pipe::{Blow, Build, Pipe};
use self::player::{Asked, Manner, Moment, Player};
use self::puff::{Puff, Shape};
use super::kit::{self, exp2, Edge, Gate, Lane, Pitch};
use super::reed::player::part;
use super::{Context, VoiceModule};
use crate::breath::{Breath, Line};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const BREATH: usize = 1;
const VELOCITY: usize = 2;
const END: usize = 3;
const GAP: usize = 4;
const FOCUS: usize = 5;
const AIM: usize = 6;
const HOLES: usize = 7;
const RING: usize = 8;
const LOWS: usize = 9;
const LOWEST: usize = 10;
const BRIGHTNESS: usize = 11;
const AIR: usize = 12;
const HISS: usize = 13;
const CHIFF: usize = 14;
const CHIFF_TIME: usize = 15;
const ATTACK: usize = 16;
const TONGUE: usize = 17;
const ACCENT: usize = 18;
const SETTLE: usize = 19;
const SCOOP: usize = 20;
const WAVER: usize = 21;
const VIBRATO: usize = 22;
const VIBRATO_RATE: usize = 23;
const VIBRATO_DELAY: usize = 24;
const FLUTTER: usize = 25;
const RELEASE: usize = 26;
const TUNE: usize = 27;
const GAIN: usize = 28;
const KEY_LEVEL: usize = 29;
const PURER: usize = 30;
const BESIDE: usize = 31;
const PUFF: usize = 32;
const PUFF_PITCH: usize = 33;
const PUFF_TIME: usize = 34;
const FOLLOW: usize = 35;

/// The breath of a strong note: where the aim is what it is set to, nearly.
const FULL: f32 = 0.7;
/// So that a gain of 0.5 is about as loud as the other generators.
const LOUDNESS: f32 = -10.5;
/// What is not heard any more.
const SILENT: f32 = 1e-3;
/// Where "Level by key" changes nothing.
const MIDDLE_HZ: f32 = 261.6;
/// No wave may be larger than this, whatever is done to the pipe.
const PEAK: f32 = 2.5;

pub struct Flute {
    build: Build,
    manner: Manner,
    breath: Lane,
    gap: Lane,
    focus: Lane,
    aim: Lane,
    holes: Lane,
    brightness: Lane,
    air: Lane,
    vibrato: Lane,
    flutter: Lane,
    gain: Lane,
    /// How much louder an octave is than the one below, in dB.
    key_level: f32,
    pitch: Pitch,
    gate: Gate,
    tick: usize,
    done: usize,
    sounding: bool,
    fresh: bool,
    /// Seconds for which nothing has been heard with the breath gone.
    quiet: f32,
    player: Player,
    pipe: Pipe,
    puff: Puff,
    puffs: Shape,
    /// How far the jet comes in to the edge as the breath goes down.
    follow: f32,
    /// The line the note is in, if it is in one.
    line: Line,
    /// The gain that makes every setting as loud as the breath asks, and its way there.
    level: f32,
    step: f32,
    /// How far a new note has come up, 0 to 1.
    rise: f32,
    work: Vec<f32>,
}

fn hz_of(key: f32) -> f32 {
    440.0 * exp2((key - 69.0) * (1.0 / 12.0))
}

impl VoiceModule for Flute {
    const SPEC: NodeSpec = NodeSpec::module(
        "flute",
        "Flute",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Breath"),
            modulated(PortId::ParamMod2, "Brightness"),
            modulated(PortId::ParamMod3, "Air"),
            modulated(PortId::ParamMod4, "Lips to the edge"),
            modulated(PortId::CutoffMod, "Tone holes"),
            modulated(PortId::ResonanceMod, "Thin jet"),
            modulated(PortId::FeedbackMod, "Beside the edge"),
            modulated(PortId::ModIndex, "Vibrato"),
            modulated(PortId::EnvelopeMod, "Flutter"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("breath", "Breath", 0.0, 1.0, 0.7).modulated_by(PortId::ParamMod1),
            ParamSpec::float("velocity", "Velocity to breath", 0.0, 1.0, 0.7),
            ParamSpec::enumeration("pipe", "Pipe", &["Open", "Stopped"], 0),
            ParamSpec::float("gap", "Lips to the edge", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("focus", "Thin jet", 0.0, 1.0, 0.6).modulated_by(PortId::ResonanceMod),
            ParamSpec::float("aim", "Beside the edge", 0.0, 1.0, 0.4)
                .modulated_by(PortId::FeedbackMod),
            ParamSpec::float("holes", "Tone holes", 200.0, 12_000.0, 2500.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::CutoffMod),
            ParamSpec::float("ring", "Ringing", 0.0, 1.0, 0.6),
            ParamSpec::float("lows", "Lows", 0.0, 1.0, 0.15),
            ParamSpec::int("lowest", "Lowest key", 12.0, 96.0, 60.0),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("air", "Air", 0.0, 1.0, 0.25).modulated_by(PortId::ParamMod3),
            ParamSpec::float("hiss", "Hiss", 300.0, 16_000.0, 4000.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("chiff", "Chiff", 0.0, 1.0, 0.5),
            ParamSpec::float("chiff_time", "Chiff time", 0.004, 1.0, 0.04)
                .unit("s")
                .log(),
            ParamSpec::float("attack", "Attack", 0.003, 3.0, 0.05)
                .unit("s")
                .log(),
            ParamSpec::float("tongue", "Tongue", 0.0, 1.0, 0.5),
            ParamSpec::float("accent", "Accent", 0.0, 1.0, 0.2),
            ParamSpec::float("settle", "Accent time", 0.01, 2.0, 0.08)
                .unit("s")
                .log(),
            ParamSpec::float("scoop", "Scoop", -300.0, 300.0, 0.0).unit("cents"),
            ParamSpec::float("waver", "Unsteady", 0.0, 1.0, 0.3),
            ParamSpec::float("vibrato", "Vibrato", 0.0, 1.0, 0.0).modulated_by(PortId::ModIndex),
            ParamSpec::float("vibrato_rate", "Vibrato rate", 1.0, 12.0, 5.2)
                .unit("Hz")
                .log(),
            ParamSpec::float("vibrato_delay", "Vibrato delay", 0.0, 3.0, 0.3).unit("s"),
            ParamSpec::float("flutter", "Flutter", 0.0, 1.0, 0.0).modulated_by(PortId::EnvelopeMod),
            ParamSpec::float("release", "Release", 0.01, 5.0, 0.15)
                .unit("s")
                .log(),
            ParamSpec::int("tune", "Semitones", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::float("key_level", "Level by key", -6.0, 6.0, 0.0).unit("dB/oct"),
            ParamSpec::float("purer", "High notes purer", -1.0, 1.0, 0.6),
            ParamSpec::float("beside", "Air beside the pipe", 0.0, 1.0, 0.0),
            ParamSpec::float("puff", "Puff", 0.0, 1.0, 0.0),
            ParamSpec::float("puff_pitch", "Puff, times the note", 1.0, 12.0, 3.5).log(),
            ParamSpec::float("puff_time", "Puff length", 0.01, 1.0, 0.18)
                .unit("s")
                .log(),
            ParamSpec::float("follow", "Colour by breath", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let default = |index: usize| Self::SPEC.params[index].default as f32;
        let pipe = Pipe::new(ctx.sample_rate, ctx.seed);
        Flute {
            build: Build {
                end: default(END) as usize,
                ring: default(RING),
                lows: default(LOWS),
                lowest: hz_of(default(LOWEST)),
                purer: default(PURER),
                beside: default(BESIDE),
                hiss: default(HISS),
            },
            manner: Manner {
                velocity: default(VELOCITY),
                attack: default(ATTACK),
                tongue: default(TONGUE),
                accent: default(ACCENT),
                settle: default(SETTLE),
                chiff: default(CHIFF),
                chiff_time: default(CHIFF_TIME),
                scoop: default(SCOOP),
                waver: default(WAVER),
                vibrato_rate: default(VIBRATO_RATE),
                vibrato_delay: default(VIBRATO_DELAY),
                release: default(RELEASE),
            },
            breath: lane(BREATH),
            gap: lane(GAP),
            focus: lane(FOCUS),
            aim: lane(AIM),
            holes: lane(HOLES),
            brightness: lane(BRIGHTNESS),
            air: lane(AIR),
            vibrato: lane(VIBRATO),
            flutter: lane(FLUTTER),
            gain: lane(GAIN),
            key_level: default(KEY_LEVEL),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            tick: pipe.tick,
            done: pipe.tick,
            sounding: false,
            fresh: false,
            quiet: 0.0,
            player: Player::new(ctx.seed ^ 0x3f17),
            puff: Puff::new(ctx.seed ^ 0x9bd1),
            puffs: Shape {
                level: default(PUFF),
                pitch: default(PUFF_PITCH),
                length: default(PUFF_TIME),
            },
            follow: default(FOLLOW),
            line: Line::default(),
            level: 0.0,
            step: 0.0,
            rise: 0.0,
            work: vec![0.0; pipe.tick],
            pipe,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let (b, m) = (&mut self.build, &mut self.manner);
        match index {
            BREATH => self.breath.set(value),
            VELOCITY => m.velocity = value,
            END => b.end = value as usize,
            GAP => self.gap.set(value),
            FOCUS => self.focus.set(value),
            AIM => self.aim.set(value),
            HOLES => self.holes.set(value),
            RING => b.ring = value,
            LOWS => b.lows = value,
            LOWEST => b.lowest = hz_of(value),
            BRIGHTNESS => self.brightness.set(value),
            AIR => self.air.set(value),
            HISS => b.hiss = value,
            CHIFF => m.chiff = value,
            CHIFF_TIME => m.chiff_time = value,
            ATTACK => m.attack = value,
            TONGUE => m.tongue = value,
            ACCENT => m.accent = value,
            SETTLE => m.settle = value,
            SCOOP => m.scoop = value,
            WAVER => m.waver = value,
            VIBRATO => self.vibrato.set(value),
            VIBRATO_RATE => m.vibrato_rate = value,
            VIBRATO_DELAY => m.vibrato_delay = value,
            FLUTTER => self.flutter.set(value),
            RELEASE => m.release = value,
            TUNE => self.pitch.tune(value),
            GAIN => self.gain.set(value),
            KEY_LEVEL => self.key_level = value,
            PURER => b.purer = value,
            BESIDE => b.beside = value,
            PUFF => self.puffs.level = value,
            PUFF_PITCH => self.puffs.pitch = value,
            PUFF_TIME => self.puffs.length = value,
            FOLLOW => self.follow = value,
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        self.pitch.fill(inputs, frames);
        for lane in [
            &mut self.breath,
            &mut self.gap,
            &mut self.focus,
            &mut self.aim,
            &mut self.holes,
            &mut self.brightness,
            &mut self.air,
            &mut self.vibrato,
            &mut self.flutter,
            &mut self.gain,
        ] {
            lane.fill(inputs, frames);
        }
        if self.line.joins() {
            self.player.join(kit::velocity(inputs, 0));
        }
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        let mut at = 0;
        while at < frames {
            if let Some((i, what)) = edge.filter(|(i, _)| *i == at) {
                match what {
                    Edge::On => {
                        self.player.start(kit::velocity(inputs, i), self.sounding);
                        self.puff.start();
                        if !self.sounding {
                            (self.sounding, self.fresh, self.done) = (true, true, self.tick);
                        }
                    }
                    Edge::Off => self.player.stop(),
                }
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            if self.done >= self.tick {
                self.done = 0;
                self.next_tick(at, frames);
            }
            let next = edge.map_or(frames, |(i, _)| i);
            let n = (self.tick - self.done).min(next - at);
            let from = &self.work[self.done..self.done + n];
            for port in [PortId::AudioOutput0, PortId::AudioOutput1] {
                if let Some(target) = outputs.get_mut(&port) {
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
    }

    fn breathe(&mut self, breath: &Breath) {
        self.line.breath = *breath;
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.player.reset();
        self.puff.reset();
        self.sounding = false;
        self.done = self.tick;
        self.work.fill(0.0);
    }

    fn keeps_sounding(&self) -> bool {
        self.sounding
    }
}

impl Flute {
    /// How far beside the edge the lips aim, by how hard is blown at the moment: a soft note is
    /// all but a sine, a strong one full, and a vibrato moves the overtones more than the
    /// fundamental (Fletcher, "Acoustical correlates of flute performance technique", 1975).
    fn leans(&self, now: &Moment) -> f32 {
        if self.follow == 0.0 {
            return 1.0;
        }
        let blown = now.force * now.breath * (1.0 / FULL);
        let lean = ((blown - 0.4) * (1.0 / 0.45)).max(0.2).min(1.2);
        1.0 + self.follow * (lean - 1.0)
    }

    /// Works out the next tick, from what is asked for at `frame` of a block of `frames`.
    fn next_tick(&mut self, frame: usize, frames: usize) {
        self.work.fill(0.0);
        if !self.sounding {
            return;
        }
        let dt = self.tick as f32 / self.pipe.rate();
        let asked = Asked {
            hz: self.pitch.at(frame),
            breath: self.breath.at(frame),
            air: self.air.at(frame),
            vibrato: self.vibrato.at(frame),
            flutter: self.flutter.at(frame),
            down: self.line.breath.at(frame, frames),
        };
        let now = self.player.look(&self.manner, &asked, dt);
        let fresh = std::mem::take(&mut self.fresh);
        if fresh {
            self.pipe.clear();
        }
        let blow = Blow {
            hz: now.hz,
            force: now.force,
            breath: now.breath,
            gap: self.gap.at(frame),
            focus: self.focus.at(frame),
            aim: self.aim.at(frame) * self.leans(&now),
            air: now.air,
            holes: self.holes.at(frame),
            brightness: self.brightness.at(frame),
            tongue: now.tongue,
            stops: now.stops,
        };
        self.pipe.look(&self.build, &blow, fresh);
        self.pipe.play(&mut self.work);
        let loud = now.force * now.force.sqrt().sqrt();
        let by_key = self.key_level * (now.hz.max(8.0) * (1.0 / MIDDLE_HZ)).log2();
        if fresh {
            (self.level, self.rise) = (0.0, 0.0);
        }
        // A note comes up within its first cycle rather than from one frame to the next.
        self.rise += (1.0 - self.rise) * part(dt, 0.0008 + 0.4 / now.hz.max(20.0));
        let gives = (LOUDNESS + by_key - self.pipe.gives).min(60.0);
        let mut to = loud * self.rise * kit::db_gain(gives);
        if self.player.done() {
            // The air in the pipe swings on without the breath: in a long one for longer than
            // anybody waits.
            to = self.level * (1.0 - part(dt, 0.05));
        }
        self.step = (to - self.level) / self.tick as f32;
        let mut peak = 0.0f32;
        for x in &mut self.work {
            self.level += self.step;
            *x = (*x * self.level).max(-PEAK).min(PEAK);
            peak = peak.max(x.abs());
        }
        if self.puffs.level > 0.0 {
            let loud = loud * kit::db_gain(LOUDNESS + by_key);
            let rate = self.pipe.rate();
            self.puff
                .add(&mut self.work, &self.puffs, now.hz, loud, now.stops, rate);
        }
        // (A low wave is near nothing for a part of each cycle.)
        let gone = self.player.done() && peak < SILENT;
        self.quiet = if gone { self.quiet + dt } else { 0.0 };
        self.sounding = self.quiet * now.hz < 0.6;
    }
}
