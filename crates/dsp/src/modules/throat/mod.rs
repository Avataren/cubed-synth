//! A throat: a person's, a beast's or a bird's, and what it does with it.
//!
//! Air is pressed through folds that swing ([`folds`]), into a tube of any length with a
//! tongue, a jaw, lips and a nose ([`tube`], [`body`], [`reader`]), as a call has it
//! ([`calls`], [`caller`], [`talk`]). So size, voice and gesture are three things here, and
//! any of them goes with any other: a wolf's howl out of a mouse, a bird's song out of a
//! dragon.
//!
//! `push` is how hard it blows: more is louder and brighter, and with `rasp` rougher. The
//! note is the pitch the call is built on; the velocity is part of the push.

mod body;
mod caller;
mod calls;
mod folds;
mod reader;
mod talk;
mod tube;

#[cfg(test)]
mod tests;

use self::body::{Mouth, SOUND};
use self::caller::{Caller, Manner};
use self::calls::*;
use self::folds::{Air, Folds, VALVES};
use self::reader::Reader;
use self::tube::{Shape, Tube, PIECES};
use super::kit::{self, exp2, semitones, DcBlocker, Edge, Gate, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const KIND: usize = 1;
const CALL: usize = 2;
const SIZE: usize = 3;
const TRACK: usize = 4;
const PUSH_: usize = 5;
const CLOSE: usize = 6;
const REGISTER: usize = 7;
const RASP_: usize = 8;
const GROWL: usize = 9;
const FLUTTER: usize = 10;
const FLUTTER_RATE: usize = 11;
const BREATH: usize = 12;
const MOUTH_: usize = 13;
const TONGUE_: usize = 14;
const ARCH_: usize = 15;
const LIPS_: usize = 16;
const NOSE_: usize = 17;
const RING: usize = 18;
const WALLS: usize = 19;
const SECOND: usize = 20;
const INTERVAL: usize = 21;
const REACH: usize = 22;
const PACE: usize = 23;
const REPEATS: usize = 24;
const CHANCE: usize = 25;
const MOOD: usize = 26;
const WHOLE: usize = 27;
const CLICKS: usize = 28;
const TUNE: usize = 29;
const GAIN: usize = 30;

/// Frames from one look at the call and the knobs to the next, and those in which nothing
/// but the pitch moves.
const TICK: usize = 32;
const HOP: usize = 8;
/// The tube's clock is kept at this many steps a second or more, by taking more steps
/// through a piece; twice as much is the most, but for throats too small for it.
const CLOCK: f32 = 32_000.0;
/// A throat shorter than this (cm) has eight pieces.
const TINY: f32 = 5.0;
/// So that a voice is about as loud as the other generators at a gain of 0.5.
const LEVEL: f32 = 16.0;
/// Where a voice that screams begins to be held back, and the most it comes to beyond it.
const LOUD: f32 = 1.2;

/// The settings that are read once a tick.
#[derive(Clone, Copy)]
struct Settings {
    bird: bool,
    track: f32,
    close: f32,
    growl: f32,
    flutter: f32,
    flutter_rate: f32,
    arch: f32,
    lips: f32,
    nose: f32,
    ring: f32,
    walls: f32,
    second: f32,
    interval: f32,
    clicks: f32,
}

pub struct Throat {
    rate: f32,
    settings: Settings,
    manner: Manner,
    pitch: Pitch,
    size: Lane,
    push: Lane,
    register: Lane,
    rasp: Lane,
    breath: Lane,
    mouth: Lane,
    tongue: Lane,
    mood: Lane,
    gain: Lane,
    gate: Gate,

    caller: Caller,
    folds: Folds,
    tube: Tube,
    rng: Rng,
    velocity: f32,
    sounding: bool,
    /// Frames for which it has been silent.
    quiet: usize,
    /// Frames to the next look.
    until: usize,
    /// Where the last look left things and where they go until the next.
    from: Moment,
    to: Moment,
    jump: bool,
    /// The tube's steps a frame as the last few frames had it, and how far into the next step
    /// it is.
    clock: f32,
    phase: f32,
    level: f32,
    /// Push, rest, lag and breath of the folds and what is let through of a sound from
    /// outside, as the last frame had them.
    wind: [f32; 5],
    reader: Reader,
    /// Takes out what is far below the tube's own tones: the wind itself.
    still: DcBlocker,
    /// Size, push, rasp, breath, mouth and tongue as they are: flesh follows the knobs.
    slow: [f32; 6],
    /// How far the way is shut, to smack when it opens.
    shut: f32,
    smack: f32,
    hiss: f32,
    input: Vec<f32>,
    /// A sound from outside goes up the tube.
    plays: bool,
    heard: f32,
    out: Vec<f32>,
}

/// All that moves, at a tick.
#[derive(Clone, Copy)]
struct Moment {
    air: Air,
    shape: Shape,
    /// The pitch against the note's, for each valve.
    ratio: [f32; VALVES],
    /// How much of the sound that comes in is let through.
    talk: f32,
    level: f32,
    /// The tube's steps a frame.
    clock: f32,
}

impl Moment {
    const REST: Moment = Moment {
        air: Air::STILL,
        shape: Shape::CLOSED,
        ratio: [1.0; VALVES],
        talk: 0.0,
        level: 1.0,
        clock: 1.0,
    };

    fn wind(&self) -> [f32; 5] {
        let air = &self.air;
        [air.push, air.rest, air.lag, air.breath, self.talk]
    }
}

impl VoiceModule for Throat {
    const SPEC: NodeSpec = NodeSpec::module(
        "throat",
        "Throat",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            audio_in(PortId::AudioInput0, "A sound in place of the folds"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::ParamMod1, "Mouth"),
            modulated(PortId::ParamMod2, "Tongue"),
            modulated(PortId::ParamMod3, "Rasp"),
            modulated(PortId::ParamMod4, "Push"),
            modulated(PortId::CutoffMod, "Size"),
            modulated(PortId::ResonanceMod, "Breath"),
            modulated(PortId::EnvelopeMod, "Falsetto"),
            modulated(PortId::ModIndex, "Mood"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[audio_out(PortId::AudioOutput0, "Out")],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("kind", "Kind", &["Folds", "Syrinx"], 0),
            ParamSpec::enumeration("call", "Call", NAMES, 0),
            ParamSpec::float("size", "Size of the throat", 1.5, 1_000.0, 17.0)
                .unit("cm")
                .log()
                .modulated_by(PortId::CutoffMod),
            ParamSpec::float("track", "Smaller for higher notes", 0.0, 1.0, 0.0),
            ParamSpec::float("push", "Push", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod4),
            ParamSpec::float("close", "Folds (apart to pressed)", 0.0, 1.0, 0.5),
            ParamSpec::float("falsetto", "Chest to falsetto", 0.0, 1.0, 0.0)
                .modulated_by(PortId::EnvelopeMod),
            ParamSpec::float("rasp", "Rasp (steady to breaking up)", 0.0, 1.0, 0.0)
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("growl", "Growl an octave below", 0.0, 1.0, 0.0),
            ParamSpec::float("flutter", "Flutter (purr, rolled r, snore)", 0.0, 1.0, 0.0),
            ParamSpec::float("flutter_rate", "Flutter rate", 3.0, 80.0, 25.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("breath", "Breath", 0.0, 1.0, 0.2).modulated_by(PortId::ResonanceMod),
            ParamSpec::float("mouth", "Mouth (shut to wide)", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("tongue", "Tongue (back to front)", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("arch", "Tongue raised", 0.0, 1.0, 0.3),
            ParamSpec::float("lips", "Lips (pursed to spread)", 0.0, 1.0, 0.6),
            ParamSpec::float("nose", "Through the nose", 0.0, 1.0, 0.0),
            ParamSpec::float("ring", "Narrow above the folds", 0.0, 1.0, 0.3),
            ParamSpec::float("walls", "Walls (soft to hard)", 0.0, 1.0, 0.5),
            ParamSpec::float("second", "Second voice", 0.0, 1.0, 0.0),
            ParamSpec::float("interval", "Its interval", -24.0, 24.0, 7.0).unit("st"),
            ParamSpec::float("reach", "How far the call goes", 0.0, 2.0, 1.0).unit("x"),
            ParamSpec::float("pace", "Pace", 0.25, 4.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::int("repeats", "Calls (0 while held)", 0.0, 16.0, 1.0),
            ParamSpec::float("chance", "No two alike", 0.0, 1.0, 0.3),
            ParamSpec::float("mood", "Mood (sad to glad)", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ModIndex),
            ParamSpec::boolean("whole", "Always the whole call", false),
            ParamSpec::float("clicks", "Smacks and clicks", 0.0, 1.0, 0.3),
            ParamSpec::float("tune", "Tune", -48.0, 48.0, 0.0).unit("st"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let mut rng = Rng::new(ctx.seed);
        let mut own = || Rng::new((rng.next_u32() as u64) << 32 | rng.next_u32() as u64);
        Throat {
            rate: ctx.sample_rate,
            settings: Settings {
                bird: false,
                track: 0.0,
                close: 0.5,
                growl: 0.0,
                flutter: 0.0,
                flutter_rate: 25.0,
                arch: 0.3,
                lips: 0.6,
                nose: 0.0,
                ring: 0.3,
                walls: 0.5,
                second: 0.0,
                interval: 7.0,
                clicks: 0.3,
            },
            manner: Manner {
                call: 0,
                reach: 1.0,
                pace: 1.0,
                repeats: 1,
                chance: 0.3,
                mood: 0.5,
                whole: false,
            },
            pitch: Pitch::new(ctx),
            size: lane(SIZE),
            push: lane(PUSH_),
            register: lane(REGISTER),
            rasp: lane(RASP_),
            breath: lane(BREATH),
            mouth: lane(MOUTH_),
            tongue: lane(TONGUE_),
            mood: lane(MOOD),
            gain: lane(GAIN),
            gate: Gate::default(),
            caller: Caller::new(own()),
            folds: Folds::new(own()),
            tube: Tube::new(),
            rng: own(),
            velocity: 1.0,
            sounding: false,
            quiet: 0,
            until: 0,
            from: Moment::REST,
            to: Moment::REST,
            jump: true,
            clock: 1.0,
            phase: 0.0,
            level: 1.0,
            wind: [0.0; 5],
            reader: Reader::new(ctx.sample_rate),
            still: DcBlocker::new(14.0, ctx.sample_rate),
            slow: [0.0; 6],
            shut: 0.0,
            smack: 0.0,
            hiss: 0.0,
            input: vec![0.0; ctx.block_size],
            plays: false,
            heard: 0.0,
            out: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let (settings, manner) = (&mut self.settings, &mut self.manner);
        match index {
            KIND => settings.bird = value >= 0.5,
            // (Another call begins with the next note.)
            CALL => manner.call = (value as usize).min(NAMES.len() - 1),
            SIZE => self.size.set(value),
            TRACK => settings.track = value,
            PUSH_ => self.push.set(value),
            CLOSE => settings.close = value,
            REGISTER => self.register.set(value),
            RASP_ => self.rasp.set(value),
            GROWL => settings.growl = value,
            FLUTTER => settings.flutter = value,
            FLUTTER_RATE => settings.flutter_rate = value,
            BREATH => self.breath.set(value),
            MOUTH_ => self.mouth.set(value),
            TONGUE_ => self.tongue.set(value),
            ARCH_ => settings.arch = value,
            LIPS_ => settings.lips = value,
            NOSE_ => settings.nose = value,
            RING => settings.ring = value,
            WALLS => settings.walls = value,
            SECOND => settings.second = value,
            INTERVAL => settings.interval = value,
            REACH => manner.reach = value,
            PACE => manner.pace = value,
            REPEATS => manner.repeats = value as usize,
            CHANCE => manner.chance = value,
            MOOD => self.mood.set(value),
            WHOLE => manner.whole = value >= 0.5,
            CLICKS => settings.clicks = value,
            TUNE => self.pitch.tune(value),
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        self.out[..frames].fill(0.0);
        self.pitch.fill(inputs, frames);
        for lane in [
            &mut self.size,
            &mut self.push,
            &mut self.register,
            &mut self.rasp,
            &mut self.breath,
            &mut self.mouth,
            &mut self.tongue,
            &mut self.mood,
            &mut self.gain,
        ] {
            lane.fill(inputs, frames);
        }
        self.plays = kit::connected(inputs, PortId::AudioInput0);
        if self.plays {
            kit::mix_input(inputs, PortId::AudioInput0, &mut self.input[..frames]);
        }
        let mut at = 0;
        while at < frames {
            let edge = self.gate.next(inputs, PortId::CombinedGate, at, frames);
            let (to, next) = edge.map_or((frames, frames), |(i, _)| (i, i + 1));
            self.play(at, to);
            match edge {
                Some((i, Edge::On)) => {
                    self.velocity = kit::velocity(inputs, i);
                    self.manner.mood = self.mood.at(i);
                    self.begin(i);
                }
                Some((_, Edge::Off)) => self.caller.release(&self.manner),
                None => {}
            }
            // The edge's own frame, so that the search goes on after it.
            self.play(to, next);
            at = next;
        }
        self.tube.flush();
        self.reader.flush();
        if let Some(out) = outputs.get_mut(&PortId::AudioOutput0) {
            for ((out, x), i) in out[..frames].iter_mut().zip(&self.out).zip(0..) {
                *out = held(x * LEVEL) * self.gain.at(i);
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.caller.stop();
        self.hush();
        for lane in [
            &mut self.size,
            &mut self.push,
            &mut self.register,
            &mut self.rasp,
            &mut self.breath,
            &mut self.mouth,
            &mut self.tongue,
            &mut self.mood,
            &mut self.gain,
        ] {
            lane.snap();
        }
    }

    fn keeps_sounding(&self) -> bool {
        self.sounding && !self.caller.is_silent()
    }
}

impl Throat {
    /// All that moved is still.
    fn hush(&mut self) {
        self.sounding = false;
        self.jump = true;
        self.until = 0;
        self.folds.still();
        self.tube.silence();
        self.reader.silence();
        self.still.reset();
        self.smack = 0.0;
        self.quiet = 0;
    }

    /// The throat's length at a frame, in cm.
    fn length(&self, at: usize) -> f32 {
        let up = (self.pitch.at(at).max(1.0) * (1.0 / 261.63)).log2() * self.settings.track;
        (self.size.at(at) * exp2(-up)).max(1.5).min(1_000.0)
    }

    fn begin(&mut self, at: usize) {
        if !self.sounding {
            self.hush();
            self.sounding = true;
            let tiny = self.length(at) < TINY;
            self.tube.rebuild(if tiny { PIECES / 2 } else { PIECES });
            self.tube.deepen(1);
            let low = 14.0 + 500.0 / self.length(at);
            self.still = DcBlocker::new(low, self.rate);
        }
        self.quiet = 0;
        self.until = 0;
        self.caller.press(&self.manner);
        self.folds
            .wake(0.25 + 0.75 * self.velocity * self.settings.close);
    }

    /// Frames `at` to `to` of the block.
    fn play(&mut self, mut at: usize, to: usize) {
        while at < to && self.sounding {
            if self.until == 0 {
                self.look(at);
                self.until = TICK;
                if !self.sounding {
                    return;
                }
            }
            let done = TICK - self.until;
            let n = (HOP - done % HOP).min(to - at);
            let part = ((done / HOP + 1) * HOP) as f32 / TICK as f32;
            let now = Moment {
                air: self.from.air.toward(&self.to.air, part),
                shape: self.from.shape.toward(&self.to.shape, part),
                ratio: std::array::from_fn(|k| {
                    self.from.ratio[k] + (self.to.ratio[k] - self.from.ratio[k]) * part
                }),
                talk: self.from.talk + (self.to.talk - self.from.talk) * part,
                level: self.from.level + (self.to.level - self.from.level) * part,
                clock: self.from.clock + (self.to.clock - self.from.clock) * part,
            };
            if self.tube.pieces() == PIECES {
                self.hop::<4>(&now, at, n);
            } else {
                self.hop::<2>(&now, at, n);
            }
            self.until -= n;
            at += n;
        }
    }

    /// A few frames with everything but the pitch standing still.
    #[inline(never)]
    fn hop<const LANES: usize>(&mut self, now: &Moment, at: usize, n: usize) {
        let plays = self.plays;
        let nose = now.shape.has_nose() || self.tube.nose_rings();
        let hissing = now.shape.hissing;
        let hisses = hissing > 0.0 || self.smack > 1e-4;
        let mut clock = self.clock;
        // (A tube that grows is one whose clock slows down: evenly, or it is heard.)
        let climb = (now.clock - clock) * (1.0 / HOP as f32);
        let swell = (now.level - self.level) * (1.0 / HOP as f32);
        let per_step = 1.0 / (now.clock * self.rate);
        let fades = 1.0 - (300.0 * per_step).min(0.9);
        // What rushes through a narrow place is the higher the faster it goes.
        let rush = ((5_000.0 + 8_000.0 * now.air.push.min(3.0)) * per_step).min(0.9);
        // (Wind that changed in steps would whistle at the rate of the steps.)
        let mut air = now.air;
        let mut wind = self.wind;
        let goal = now.wind();
        let gust: [f32; 5] = std::array::from_fn(|k| (goal[k] - wind[k]) * (1.0 / HOP as f32));
        for i in at..at + n {
            for (wind, gust) in wind.iter_mut().zip(gust) {
                *wind += gust;
            }
            let talk;
            [air.push, air.rest, air.lag, air.breath, talk] = wind;
            let hz = self.pitch.at(i) * per_step;
            let steps = now.ratio.map(|r| (hz * r).min(0.24));
            let heard = if plays { self.input[i] * talk } else { 0.0 };
            let rise = (heard - self.heard) / clock.max(1.0);
            clock += climb;
            self.phase += clock;
            while self.phase >= 1.0 {
                self.phase -= 1.0;
                let noise = self.rng.bipolar();
                if plays {
                    self.heard += rise;
                }
                let back = self.tube.back;
                let sent = self.folds.step(&air, steps, back, noise, self.heard);
                let mut hiss = 0.0;
                if hisses {
                    self.hiss += rush * (self.rng.bipolar() - self.hiss);
                    hiss = self.hiss * (hissing + self.smack) + 0.5 * self.smack;
                    self.smack *= fades;
                }
                let x = self
                    .tube
                    .step::<LANES>(&now.shape, nose, hisses, sent, hiss);
                self.reader.take(x);
            }
            if plays {
                self.heard = heard;
            }
            let y = self.reader.read(self.phase);
            self.level += swell;
            self.out[i] = self.still.next(y * self.level);
        }
        self.clock = clock;
        self.wind = wind;
    }

    /// Where everything will be a tick from now.
    fn look(&mut self, at: usize) {
        let seconds = TICK as f32 / self.rate;
        self.manner.mood = self.mood.at(at);
        let pose = self.caller.look(seconds, &self.manner);
        if self.caller.is_silent() {
            // The tube rings out.
            self.quiet += TICK;
            let loud = self.tube.loudest().max(self.reader.latest());
            if self.quiet as f32 > 0.05 * self.rate && loud < 1e-4
                || self.quiet as f32 > 3.0 * self.rate
            {
                self.hush();
                return;
            }
        }
        let set = self.settings;
        let size = self.length(at);
        // Heavier flesh in a longer throat.
        let lag = (seconds * 200.0 * (17.0 / size).sqrt()).min(1.0);
        let knobs = [
            size,
            self.push.at(at),
            self.rasp.at(at),
            self.breath.at(at),
            self.mouth.at(at),
            self.tongue.at(at),
        ];
        for (slow, knob) in self.slow.iter_mut().zip(knobs) {
            *slow += (knob - *slow) * if self.jump { 1.0 } else { lag };
        }
        let size = self.slow[0];
        // The clock goes with the size, and the steps through a piece keep it quick enough.
        let pieces = self.tube.pieces();
        let once = SOUND * pieces as f32 / size;
        let mut deep = self.tube.steps() / pieces;
        // (While it sounds only if it must: that is heard, if hardly.)
        let (least, most) = if self.jump { (1.0, 2.0) } else { (0.45, 3.2) };
        while once * (deep as f32) < least * CLOCK && deep < 64 {
            deep *= 2;
        }
        while deep > 1 && once * deep as f32 > most * CLOCK {
            deep /= 2;
        }
        if deep != self.tube.steps() / pieces {
            let much = (deep * pieces) as f32 / self.tube.steps() as f32;
            self.tube.deepen(deep);
            if !self.jump {
                self.reader.skip();
            }
            self.to.clock *= much;
            self.clock *= much;
        }
        let clock = once * deep as f32;
        let steps = pieces * deep;

        let air = self.air(&pose, at, clock, size);
        let mouth = Mouth {
            jaw: unit(self.slow[4] + pose[MOUTH]),
            tongue: unit(self.slow[5] + pose[TONGUE]),
            arch: unit(set.arch + pose[ARCH]),
            lips: unit(set.lips + pose[LIPS]),
            nose: unit(set.nose + pose[NOSE]),
            ring: set.ring,
            walls: set.walls,
            shut: unit(pose[SHUT]),
            place: pose[PLACE],
        };
        let fine = (clock * size * (1.0 / 550_000.0)).sqrt();
        let wind = 0.07 * air.push * (0.3 + air.rest.max(0.0)) * fine;
        let shape = mouth.shape(pieces, steps, wind);
        // The way springs open: a smack.
        if self.shut > 0.6 && mouth.shut < 0.6 {
            self.smack = set.clicks * 0.06 * air.push.max(0.3).min(2.0);
        }
        self.shut = mouth.shut;

        let pitch = pose[PITCH];
        // Two sides of a syrinx are led by themselves, often against each other.
        let other = if set.bird { -0.6 * pitch } else { pitch };
        let next = Moment {
            air,
            shape,
            ratio: [semitones(pitch), semitones(other + set.interval)],
            talk: pose[PUSH].min(1.2),
            level: self.level(at, size),
            clock: (clock / self.rate).min(64.0),
        };
        self.reader.follow(next.clock);
        self.from = if self.jump { next } else { self.to };
        self.to = next;
        if self.jump {
            self.clock = next.clock;
            self.level = next.level;
            self.wind = next.wind();
        }
        self.jump = false;
    }

    /// A short throat, a high note and hard walls throw more into the air: most of that is
    /// taken back, by the note and not by what the call does with it. (A sound from outside
    /// has its own way over the keys.)
    fn level(&self, at: usize, size: f32) -> f32 {
        let note = if self.plays {
            262.0
        } else {
            self.pitch.at(at).max(1.0)
        };
        let high = note * size * (1.0 / 8_500.0);
        exp2(-0.6 * high.log2().max(-5.0).min(5.0) + 1.3 * (0.5 - self.settings.walls))
    }

    /// What lungs and folds do in a pose.
    fn air(&self, pose: &Pose, at: usize, clock: f32, size: f32) -> Air {
        let set = &self.settings;
        // As much noise in a formant's width at every clock and size.
        let fine = (clock * size * (1.0 / 550_000.0)).sqrt();
        let hard = 0.45 + 0.55 * self.velocity;
        let blow = 2.0 * self.slow[1] * hard * pose[PUSH].max(0.0);
        let push = (blow * blow).min(9.0);
        // (Who blows hard comes back to the chest.)
        let light = (1.25 - 0.25 * push).max(0.6);
        let thin = unit((self.register.at(at) + pose[THIN]) * light);
        let close = unit(set.close + pose[PRESS]);
        // Apart they are out of the wind's reach; pressed they shut for most of a turn. Who
        // pushes harder shuts them longer.
        let apart = ((0.5 - close) * 2.0).max(0.0);
        let tight = ((close - 0.5) * 2.0).max(0.0);
        let mut rest =
            0.42 - 0.5 * tight - 0.1 * (push - 1.0).max(-1.0).min(2.0) + 1.5 * apart * apart;
        // The harder it blows, the more the lower edge leads and the quicker they shut.
        let mut lag = 0.1 + 0.025 * push.min(2.5) + 0.02 * tight;
        if set.bird {
            // A membrane has one edge, and does not touch until it is blown hard.
            rest += 0.3;
            lag *= 0.4;
        }
        rest += thin * (1.15 - 0.2 * push.min(2.5) - rest).max(0.0);
        lag *= 1.0 - 0.95 * thin;
        // (Two edges apart are open together for less.)
        let both = 0.73 / kit::sin_cycle(0.25 + lag);
        let swing = both * push.sqrt().sqrt() * (1.0 - 0.45 * thin) * (1.0 - apart * apart);
        let rasp = unit(self.slow[2] * (0.4 + 0.6 * push.min(1.5)) + pose[RASP]);
        let breath = self.slow[3] + 0.3 * apart;
        // What is blown hard or pressed shuts with a snap.
        let snap = if self.plays {
            0.3 + 1.2 * self.velocity
        } else {
            push.min(2.5)
        };
        Air {
            push,
            rest,
            lag,
            swing: [swing, swing * set.second],
            rasp,
            growl: set.growl,
            flutter: set.flutter,
            loose: set.flutter_rate / clock,
            breath: 1.2 * breath * breath * fine,
            soft: (220_000.0 / (size * clock)).min(1.0),
            keen: ((150_000.0 + 220_000.0 * snap) * (1.0 + 3.0 * tight * tight) / (size * clock))
                .min(1.0),
        }
    }
}

#[inline(always)]
fn unit(x: f32) -> f32 {
    x.max(0.0).min(1.0)
}

/// As it is, up to where it is too much.
#[inline(always)]
fn held(x: f32) -> f32 {
    let over = x.abs() - LOUD;
    if over <= 0.0 {
        return x;
    }
    (LOUD + LOUD * kit::tanh(over / LOUD)).copysign(x)
}
