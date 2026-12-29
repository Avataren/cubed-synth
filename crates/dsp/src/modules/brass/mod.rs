//! Brass: lips that buzz on a mouthpiece, a tube, and a bell.
//!
//! A brass player makes the sound with the lips; the instrument decides which notes hold,
//! what comes back to the lips and what gets out. [`players`] is what the players do,
//! [`tube`] the lips, the cup, the tube and the wave in it, [`bell`] what is in front of it.
//! Everything a player does goes in as he does it, and the sound follows: more pressure opens
//! the lips wider and squares the wave in the cup, which is louder and brighter; a long narrow
//! tube steepens it on its way until it blazes.
//!
//! The settings, in the order of the instrument:
//!
//! - **Pressure**: how hard it is blown; "Velocity" is how much of it the key decides.
//! - **Tube length**: of the open instrument, in metres: a trumpet 1.5, a trombone or a tenor
//!   horn 2.9, a horn in F 3.9, a tuba 5.9, an alphorn 3.4. The note decides how much the valves
//!   or the slide add. On a long tube a note is a higher partial: it waits longer for its first
//!   echo and grows in steps.
//! - **Bore**: 0 is a wide cone (flugelhorn, tuba), 1 a long narrow pipe (trumpet, trombone),
//!   in which loud notes turn brassy.
//! - **Bell size**: 1 is a trumpet's; lets lows out as it grows, and the mouthpiece grows with it.
//! - **Cup**: shallow and bright to deep and dark.
//! - **Lips**: loose, and never quite shut, to pressed together, which keeps them shut for a part
//!   of each cycle: thinner and more nasal.
//! - **Brightness**: slack or tight air and a bell that points away or at the ear.
//! - **Breath**: air in the tone, more of it in soft notes.
//! - **Attack**: how long the breath takes to its full strength. **Tongue**: from a note that is
//!   breathed to one that the tongue lets go of with a burst.
//! - **Search**: how far off the lips may be before the tube has told them where the note is.
//! - **Slur**: how long the lips take to another note while the key before it is held, through
//!   the partials between them.
//! - **Release**, **Vibrato** with its rate and delay.
//! - **Flutter**: the tongue rolls an r. **Growl**: the player hums into the instrument, "Voice"
//!   semitones from the note.
//! - **Mute** and how far it is **Closed**: see [`bell`]. "Mouth" is the player's own, which a
//!   didgeridoo lets out.
//! - **Accent**: how much harder a note is blown at first, bell up, and how long it takes to
//!   settle: the push with which a section comes in together, brighter than what follows.
//! - **Level by key**: how much louder each octave is than the one below. One tube grows
//!   louder as it goes up; a section, whose low notes have larger instruments, does not.
//! - **Players** on this note, one to four, and their **Spread**: how unlike they are in pitch,
//!   lips and haste. **Parts**: every second player has a larger instrument, or plays an octave
//!   down on it. **Width**: how far they sit apart; for one, how much the bell leans.

mod bell;
mod players;
#[cfg(test)]
mod tests;
mod tube;

use self::bell::{Bell, Front, MUTES};
use self::players::{Manner, Moment, Players, Seconds, LONGEST_HZ};
use self::tube::PLAYERS;
use super::kit::{self, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::breath::{Breath, Line};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

/// Where "Level by key" changes nothing.
const MIDDLE_HZ: f32 = 261.6;

const PRESSURE: usize = 1;
const VEL_PRESSURE: usize = 2;
const TUBE: usize = 3;
const BORE: usize = 4;
const BELL: usize = 5;
const CUP: usize = 6;
const LIPS: usize = 7;
const BRIGHTNESS: usize = 8;
const BREATH: usize = 9;
const ATTACK: usize = 10;
const TONGUE: usize = 11;
const SEARCH: usize = 12;
const SLUR: usize = 13;
const RELEASE: usize = 14;
const VIBRATO: usize = 15;
const VIBRATO_RATE: usize = 16;
const VIBRATO_DELAY: usize = 17;
const FLUTTER: usize = 18;
const GROWL: usize = 19;
const VOICE: usize = 20;
const MUTE: usize = 21;
const CLOSED: usize = 22;
const COUNT: usize = 23;
const SPREAD: usize = 24;
const PARTS: usize = 25;
const WIDTH: usize = 26;
const TUNE: usize = 27;
const GAIN: usize = 28;
const ACCENT: usize = 29;
const SETTLE: usize = 30;
const KEY_LEVEL: usize = 31;

/// What every second player has, by the others': how large his instrument is, and what he
/// plays by the note.
const SECONDS: [Seconds; 3] = [
    Seconds {
        size: 1.0,
        pitch: 1.0,
    },
    Seconds {
        size: 1.6,
        pitch: 1.0,
    },
    Seconds {
        size: 2.0,
        pitch: 0.5,
    },
];

/// Half the speed of sound: a tube this many metres long has its lowest note at 1 Hz.
const HALF_SOUND: f32 = 171.5;
/// How far the bell comes up with an accent.
const EDGE: f32 = 1.0;
/// So that a gain of 0.5 is about as loud as the other generators.
const LEVEL: f32 = 2.4;
/// The power of the pressure that the level follows, about: a slit that opens wider, and more air
/// through it.
const LOUDER: f32 = 2.0;

/// What is left of a pressure that is `down` dB under the note.
fn gives_way(down: f32) -> f32 {
    if down > 0.0 {
        kit::db_gain(-down * (1.0 / LOUDER))
    } else {
        1.0
    }
}

pub struct Brass {
    manner: Manner,
    vel_pressure: f32,
    /// How much louder an octave is than the one below, in dB, and what that makes of this note.
    key_level: f32,
    by_key: f32,
    mute: usize,
    pressure: Lane,
    brightness: Lane,
    breath: Lane,
    vibrato: Lane,
    flutter: Lane,
    growl: Lane,
    closed: Lane,
    gain: Lane,
    pitch: Pitch,
    gate: Gate,
    /// How hard the note is played, and how far it is into its tick.
    struck: f32,
    /// The line it is in, if it is in one.
    line: Line,
    done: usize,
    players: Players,
    bell: Bell,
}

impl VoiceModule for Brass {
    const SPEC: NodeSpec = NodeSpec::module(
        "brass",
        "Brass",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Pressure"),
            modulated(PortId::ParamMod2, "Brightness"),
            modulated(PortId::ParamMod3, "Breath"),
            modulated(PortId::ParamMod4, "Mute closed"),
            modulated(PortId::ModIndex, "Vibrato"),
            modulated(PortId::EnvelopeMod, "Flutter"),
            modulated(PortId::FeedbackMod, "Growl"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("pressure", "Pressure", 0.0, 1.0, 0.6).modulated_by(PortId::ParamMod1),
            ParamSpec::float("vel_pressure", "Velocity to pressure", 0.0, 1.0, 0.7),
            ParamSpec::float("tube", "Tube length", 0.3, 18.0, 1.48)
                .unit("m")
                .log(),
            ParamSpec::float("bore", "Bore", 0.0, 1.0, 0.6),
            ParamSpec::float("bell", "Bell size", 0.25, 16.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("cup", "Cup", 0.0, 1.0, 0.5),
            ParamSpec::float("lips", "Lips", 0.0, 1.0, 0.5),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("breath", "Breath", 0.0, 1.0, 0.25).modulated_by(PortId::ParamMod3),
            ParamSpec::float("attack", "Attack", 0.003, 3.0, 0.05)
                .unit("s")
                .log(),
            ParamSpec::float("tongue", "Tongue", 0.0, 1.0, 0.6),
            ParamSpec::float("search", "Search for the pitch", 0.0, 1.0, 0.4),
            ParamSpec::float("slur", "Slur", 0.0, 1.0, 0.06).unit("s"),
            ParamSpec::float("release", "Release", 0.01, 3.0, 0.12)
                .unit("s")
                .log(),
            ParamSpec::float("vibrato", "Vibrato", 0.0, 100.0, 0.0)
                .unit("cents")
                .modulated_by(PortId::ModIndex),
            ParamSpec::float("vibrato_rate", "Vibrato rate", 1.0, 12.0, 5.3)
                .unit("Hz")
                .log(),
            ParamSpec::float("vibrato_delay", "Vibrato delay", 0.0, 3.0, 0.4).unit("s"),
            ParamSpec::float("flutter", "Flutter", 0.0, 1.0, 0.0).modulated_by(PortId::EnvelopeMod),
            ParamSpec::float("growl", "Growl", 0.0, 1.0, 0.0).modulated_by(PortId::FeedbackMod),
            ParamSpec::float("voice", "Growl voice", -36.0, 36.0, -5.0).unit("st"),
            ParamSpec::enumeration("mute", "Mute", &MUTES, 0),
            ParamSpec::float("closed", "Mute closed", 0.0, 1.0, 1.0)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::int("players", "Players", 1.0, PLAYERS as f64, 1.0),
            ParamSpec::float("spread", "Spread", 0.0, 1.0, 0.5),
            ParamSpec::enumeration("parts", "Parts", &["Unison", "Two sizes", "Octaves"], 0),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.5),
            ParamSpec::float("tune", "Tune", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::float("accent", "Accent", 0.0, 1.0, 0.0),
            ParamSpec::float("settle", "Accent time", 0.01, 2.0, 0.15)
                .unit("s")
                .log(),
            ParamSpec::float("key_level", "Level by key", -6.0, 6.0, 0.0).unit("dB/oct"),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let default = |index: usize| Self::SPEC.params[index].default as f32;
        let players = Players::new(ctx.sample_rate, ctx.seed);
        Brass {
            manner: Manner {
                players: default(COUNT) as usize,
                seconds: SECONDS[0],
                tube_hz: HALF_SOUND / default(TUBE),
                bore: default(BORE),
                bell: default(BELL),
                cup: default(CUP),
                lips: default(LIPS),
                attack: default(ATTACK),
                tongue: default(TONGUE),
                search: default(SEARCH),
                slur: default(SLUR),
                release: default(RELEASE),
                vibrato_rate: default(VIBRATO_RATE),
                vibrato_delay: default(VIBRATO_DELAY),
                voice: kit::semitones(default(VOICE)),
                spread: default(SPREAD),
                width: default(WIDTH),
                accent: default(ACCENT),
                settle: default(SETTLE),
            },
            vel_pressure: default(VEL_PRESSURE),
            key_level: default(KEY_LEVEL),
            by_key: 1.0,
            mute: 0,
            pressure: lane(PRESSURE),
            brightness: lane(BRIGHTNESS),
            breath: lane(BREATH),
            vibrato: lane(VIBRATO),
            flutter: lane(FLUTTER),
            growl: lane(GROWL),
            closed: lane(CLOSED),
            gain: lane(GAIN),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            struck: 1.0,
            line: Line::default(),
            done: players.tick,
            players,
            bell: Bell::new(ctx.sample_rate),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let m = &mut self.manner;
        match index {
            PRESSURE => self.pressure.set(value),
            VEL_PRESSURE => self.vel_pressure = value,
            TUBE => m.tube_hz = (HALF_SOUND / value.max(0.1)).max(LONGEST_HZ),
            BORE => m.bore = value,
            BELL => m.bell = value,
            CUP => m.cup = value,
            LIPS => m.lips = value,
            BRIGHTNESS => self.brightness.set(value),
            BREATH => self.breath.set(value),
            ATTACK => m.attack = value,
            TONGUE => m.tongue = value,
            SEARCH => m.search = value,
            SLUR => m.slur = value,
            RELEASE => m.release = value,
            VIBRATO => self.vibrato.set(value),
            VIBRATO_RATE => m.vibrato_rate = value,
            VIBRATO_DELAY => m.vibrato_delay = value,
            FLUTTER => self.flutter.set(value),
            GROWL => self.growl.set(value),
            VOICE => m.voice = kit::semitones(value),
            MUTE => self.mute = (value as usize).min(MUTES.len() - 1),
            CLOSED => self.closed.set(value),
            // (Who plays is settled as the note begins.)
            COUNT => m.players = value as usize,
            SPREAD => m.spread = value,
            PARTS => m.seconds = SECONDS[(value as usize).min(SECONDS.len() - 1)],
            WIDTH => m.width = value,
            TUNE => self.pitch.tune(value),
            GAIN => self.gain.set(value),
            ACCENT => m.accent = value,
            SETTLE => m.settle = value,
            KEY_LEVEL => self.key_level = value,
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let (Some(left), Some(right)) = (left, right) else {
            return;
        };
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let hz = self.pitch.fill(inputs, frames);
        let pressure = self.pressure.fill(inputs, frames);
        let brightness = self.brightness.fill(inputs, frames);
        let breath = self.breath.fill(inputs, frames);
        let vibrato = self.vibrato.fill(inputs, frames);
        let flutter = self.flutter.fill(inputs, frames);
        let growl = self.growl.fill(inputs, frames);
        let closed = self.closed.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        let fresh = !self.players.sounding;
        if self.line.joins() {
            self.struck = kit::velocity(inputs, 0);
            self.players.join(self.struck);
        }
        let mut at = 0;
        while at < frames {
            if let Some((i, what)) = edge.filter(|(i, _)| *i == at) {
                match what {
                    Edge::On => {
                        self.struck = kit::velocity(inputs, i);
                        if !self.players.sounding {
                            self.bell.silence();
                        }
                        self.players.start(&self.manner, self.struck);
                    }
                    Edge::Off => self.players.release(),
                }
                self.done = self.players.tick;
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            let next = edge.map_or(frames, |(i, _)| i);
            if !self.players.sounding {
                left[at..next].fill(0.0);
                right[at..next].fill(0.0);
                at = next;
                continue;
            }
            if self.done >= self.players.tick {
                self.done = 0;
                let soft = 1.0 - self.vel_pressure * (1.0 - self.struck);
                let soft = soft * gives_way(self.line.breath.at(at, frames));
                let edge = EDGE * self.manner.push(self.players.age());
                let brightness = brightness[at] + edge;
                self.players.look(
                    &self.manner,
                    &Moment {
                        hz: hz[at],
                        pressure: pressure[at] * soft,
                        brightness,
                        breath: breath[at],
                        vibrato: vibrato[at],
                        flutter: flutter[at],
                        growl: growl[at],
                    },
                );
                self.bell.look(Front {
                    mute: self.mute,
                    closed: closed[at],
                    bell: self.manner.bell,
                    brightness,
                    width: self.manner.width,
                    hz: hz[at],
                });
            }
            let n = (self.players.tick - self.done).min(next - at);
            let (l, r) = (&mut left[at..at + n], &mut right[at..at + n]);
            self.players.play(self.done, l, r);
            self.bell.play(l, r);
            self.done += n;
            at += n;
        }
        self.players.flush();
        self.bell.flush();
        for i in 0..frames {
            left[i] *= LEVEL * gain[i];
            right[i] *= LEVEL * gain[i];
        }
        if self.key_level != 0.0 || self.by_key != 1.0 {
            let last = hz[frames - 1].max(LONGEST_HZ);
            let to = kit::db_gain(self.key_level * (last * (1.0 / MIDDLE_HZ)).log2());
            // (A note that begins has its own at once.)
            let from = if fresh { to } else { self.by_key };
            let step = (to - from) / frames as f32;
            for i in 0..frames {
                let k = from + step * (i + 1) as f32;
                left[i] *= k;
                right[i] *= k;
            }
            self.by_key = to;
        }
    }

    fn breathe(&mut self, breath: &Breath) {
        self.line.breath = *breath;
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.players.stop();
        self.bell.silence();
        self.done = self.players.tick;
    }
}
