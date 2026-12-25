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
mod strings;
#[cfg(test)]
mod tests;

use self::bank::{Chunk, Drives, Edge, Lanes, GRID, TOUCHED, WIDE};
use self::hands::{Hammer, Release, Scrape};
use self::strings::{Make, Strings, Stroke, BODY, CHUNKS, FIRST, SECOND};
use super::kit::{self, connected, exp2, Edge as GateEdge, Gate, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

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

const HAMMER: usize = 1;
const WIND: usize = 2;

/// The lowest note there is room for.
const LOWEST: f32 = 16.0;
/// Seconds a string that moves to another key takes to be silent first, and a ringing one is
/// held by the finger before it is plucked again.
const HUSH: f32 = 0.004;
const CATCH: f32 = 0.002;
/// Frames between two looks while a finger comes down on the string.
const QUICK: usize = 16;
/// How far a string can be stretched, where 1 is a loud note.
const MOST_STRETCHED: f32 = 4.0;
/// Seconds a finger or a damper takes to lie on the string.
const LANDING: f32 = 0.012;

/// The settings that are read at a stroke or as they are.
#[derive(Clone, Copy, Default)]
struct Settings {
    exciter: usize,
    vel_hardness: f32,
    vel_level: f32,
    angle: f32,
    noise: f32,
    decay: f32,
    decay_key: f32,
    release: f32,
    release_noise: f32,
    stiffness: f32,
    strings: usize,
    spread: f32,
    octave_below: f32,
    harmonic: usize,
    tension: f32,
    buzz: f32,
    buzz_at: f32,
    body: usize,
    amount: f32,
    size: f32,
    load: f32,
    knock: f32,
    variation: f32,
}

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
    core: Core,
}

/// The controls over a block, a value per frame.
struct Controls<'a> {
    hz: &'a [f32],
    position: &'a [f32],
    hardness: &'a [f32],
    damping: &'a [f32],
    mute: &'a [f32],
    gap: &'a [f32],
    tremolo: &'a [f32],
    width: &'a [f32],
    gain: &'a [f32],
    input: Option<&'a [f32]>,
}

/// The instrument and the hand that plays it.
struct Core {
    rate: f32,
    rng: Rng,
    /// The noises have a chance of their own: how a block is cut up is not to be heard.
    grain: Rng,
    chunks: Box<[Chunk; CHUNKS]>,
    strings: Box<Strings>,
    edge: Edge,
    release: Release,
    hammer: Hammer,
    click: Scrape,
    /// The pitch the strings were made for, and what they are tuned to: the bend, the
    /// damping, the damper, the palm.
    made_hz: f32,
    tuned: (f32, [f32; 3]),
    damper: f32,
    /// How firmly a finger holds the string before the next stroke.
    held: f32,
    grips: f32,
    velocity: f32,
    loud: f32,
    /// How far the string is stretched, 1 for a loud note.
    stretched: f32,
    /// A stroke that waits: its velocity, the frames, and whether the strings are to be
    /// others.
    waiting: Option<(f32, usize, bool)>,
    /// Frames to the next stroke of a tremolo, and which way the hand goes.
    next: f32,
    up: bool,
    wind: Wind,
    slow: f32,
    until: usize,
}

/// The wind: how strong it is and which partials it reaches, wandering.
#[derive(Clone, Copy, Default)]
struct Wind {
    blows: f32,
    gust: f32,
    reach: f32,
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
            set: Settings::default(),
            core: Core::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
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
            _ => {}
        }
        if (OCTAVE..=CENTS).contains(&index) {
            self.pitch.tune(self.tuning.iter().sum());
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
        let (core, set) = (&mut self.core, &self.set);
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

impl Core {
    fn new(ctx: &Context) -> Core {
        Core {
            rate: ctx.sample_rate,
            rng: Rng::new(ctx.seed),
            grain: Rng::new(ctx.seed ^ 0x6772_6169),
            chunks: Box::new([Chunk::EMPTY; CHUNKS]),
            strings: Box::new(Strings::new()),
            edge: Edge::default(),
            release: Release::default(),
            hammer: Hammer::new(ctx.sample_rate),
            click: Scrape::default(),
            made_hz: 0.0,
            tuned: (0.0, [0.0; 3]),
            damper: 0.0,
            held: 0.0,
            grips: 0.0,
            velocity: 0.0,
            loud: 0.0,
            stretched: 0.0,
            waiting: None,
            next: 0.0,
            up: false,
            wind: Wind::default(),
            slow: 0.0,
            until: 0,
        }
    }

    fn reset(&mut self) {
        self.hush();
        self.waiting = None;
        self.next = 0.0;
        self.until = 0;
    }

    /// Silence, at once.
    fn hush(&mut self) {
        self.chunks.iter_mut().for_each(Chunk::silence);
        self.release.stop();
        self.hammer.stop();
        self.click.stop();
        self.damper = 0.0;
        self.held = 0.0;
        self.stretched = 0.0;
        self.slow = 0.0;
        self.wind.blows = 0.0;
        self.made_hz = 0.0;
    }

    fn rings(&self) -> bool {
        self.wind.blows > 1e-3 || self.chunks.iter().any(|c| c.live)
    }

    fn make(&self, hz: f32, set: &Settings) -> Make {
        Make {
            hz: hz.max(LOWEST).min(0.4 * self.rate),
            decay: set.decay,
            decay_key: set.decay_key,
            damping: 0.0,
            stiffness: set.stiffness,
            strings: set.strings,
            spread: set.spread,
            octave_below: set.octave_below,
            harmonic: set.harmonic,
            release: set.release,
            body: set.body,
            size: set.size,
            amount: set.amount,
            load: set.load,
            knock: set.knock,
            edge_at: set.buzz_at,
            edge: set.buzz > 0.0,
            variation: set.variation,
            rate: self.rate,
        }
    }

    fn key_down(&mut self, at: usize, velocity: f32, set: &Settings, controls: &Controls<'_>) {
        self.next = 0.0;
        self.up = false;
        self.velocity = velocity;
        if !self.rings() {
            self.stroke(at, velocity, set, controls);
            return;
        }
        let moved = (controls.hz[at] / self.made_hz.max(1.0) - 1.0).abs() > 0.003;
        let other = moved || !self.strings.like(&self.make(self.made_hz, set));
        if other {
            // These strings are to be another key's: they are stopped first.
            self.waiting = Some((velocity, (HUSH * self.rate) as usize, true));
            self.grip(7.0 / HUSH / 45.0, HUSH);
        } else {
            self.catch(velocity, set);
        }
    }

    /// The hand is on the string again: a finger or a plectrum stops it for a moment, a hammer
    /// just falls.
    fn catch(&mut self, velocity: f32, set: &Settings) {
        let frames = if set.exciter == HAMMER || set.exciter == WIND {
            0
        } else {
            self.grip(6.0, CATCH);
            (CATCH * self.rate) as usize
        };
        self.waiting = Some((velocity, frames, false));
    }

    /// A finger comes down for `seconds`, on average as firm as a palm times `firm`.
    fn grip(&mut self, firm: f32, seconds: f32) {
        let looks = (seconds * self.rate / QUICK as f32).max(1.0).ceil();
        self.grips = 2.0 * firm / (looks + 1.0);
        self.held = 0.0;
        self.until = 0;
    }

    fn stroke(&mut self, at: usize, velocity: f32, set: &Settings, controls: &Controls<'_>) {
        let make = self.make(controls.hz[at], set);
        if !self.rings() || self.made_hz == 0.0 {
            let damping = controls.damping[at];
            let make = Make { damping, ..make };
            self.strings
                .string_up(&mut self.chunks, &make, &mut self.rng);
            self.made_hz = make.hz;
            self.tuned = (0.0, [-1.0; 3]);
            self.stretched = 0.0;
        }
        self.damper = 0.0;
        self.held = 0.0;
        let v = velocity.max(0.01);
        let vary = set.variation;
        self.loud = v.powf(2.0 * set.vel_level) * exp2(0.12 * vary * self.rng.bipolar());
        if set.exciter == WIND {
            self.wind.blows = self.wind.blows.max(2e-3);
            self.until = 0;
            return;
        }
        let harder = 3.0 * set.vel_hardness * (v / 0.7).log2();
        let hardness = controls.hardness[at] + 0.1 * harder + 0.08 * vary * self.rng.bipolar();
        // The hand goes back lighter and with the edge of the plectrum.
        let hardness = hardness + if self.up { 0.05 } else { 0.0 };
        let stroke = Stroke {
            hammer: set.exciter == HAMMER,
            position: (controls.position[at] * (1.0 + 0.1 * vary * self.rng.bipolar())).min(0.5),
            hardness: hardness.max(0.0).min(1.0),
            angle: (set.angle + 0.1 * vary * self.rng.bipolar())
                .max(0.0)
                .min(1.0),
        };
        let hz = self.made_hz;
        self.release = Release::of(hz, stroke.hardness, harder, self.rate);
        if stroke.hammer {
            self.hammer
                .swing(hz, stroke.position, stroke.hardness, harder);
        }
        let make = self.make(hz, set);
        self.strings.stroke(
            &mut self.chunks,
            &make,
            &stroke,
            &self.release,
            &self.hammer,
            strings::damping(controls.damping[at]).0,
        );
        if stroke.hammer {
            self.hammer.start(self.loud);
        } else {
            // A thick wound string under the skin of a finger goes by fits and starts.
            let wound = (180.0 / hz).min(1.0) * (1.0 - 0.5 * stroke.hardness);
            // A plectrum is through a course in a millisecond.
            let apart = 0.0008 * exp2(-0.3 * harder) * (1.0 + 0.4 * self.rng.bipolar());
            self.release
                .start(self.loud, set.noise * wound, apart, self.up);
        }
        let click = 0.35 * set.noise * self.loud * self.strings.level;
        let seconds = 0.007 - 0.004 * stroke.hardness;
        let hz = 1_400.0 * exp2(2.4 * stroke.hardness + 0.5 * harder);
        self.click.start(self.rate, click, seconds, hz);
        self.chunks.iter_mut().for_each(Chunk::wake);
        self.until = 0;
    }

    fn key_up(&mut self, set: &Settings) {
        self.next = 0.0;
        if set.release_noise > 0.0 && self.rings() && set.exciter != WIND {
            let level = 0.12 * set.release_noise * self.loud.sqrt() * self.strings.level;
            self.click.start(self.rate, level, 0.005, 3_500.0);
        }
    }

    /// Renders the frames `from..to`, in which the gate does nothing.
    fn run(
        &mut self,
        from: usize,
        to: usize,
        on: bool,
        set: &Settings,
        controls: &Controls<'_>,
        outs: &mut [&mut [f32]; 2],
    ) {
        let mut at = from;
        while at < to {
            if let Some((velocity, 0, other)) = self.waiting {
                self.waiting = None;
                if other {
                    self.hush();
                }
                self.stroke(at, velocity, set, controls);
            }
            if self.until == 0 {
                self.look(at, on, set, controls);
                self.until = if self.waiting.is_some() { QUICK } else { GRID };
            }
            let mut n = self.until.min(to - at);
            if let Some((_, frames, _)) = &mut self.waiting {
                n = n.min(*frames).max(1);
                *frames = frames.saturating_sub(n);
            }
            self.sound(at, n, set, controls, outs);
            self.until -= n;
            at += n;
        }
    }

    fn driving(&self) -> bool {
        self.release.lasts() || self.hammer.lasts() || self.click.lasts()
    }

    /// Follows the pitch and the hands, and lets go of what has died away.
    fn look(&mut self, at: usize, on: bool, set: &Settings, controls: &Controls<'_>) {
        let listens = controls.input.is_some();
        if set.exciter != WIND {
            self.wind.blows = 0.0;
        }
        if listens && self.made_hz == 0.0 {
            // A sound wakes strings that nobody has struck.
            let make = self.make(controls.hz[at], set);
            self.strings
                .string_up(&mut self.chunks, &make, &mut self.rng);
            self.made_hz = make.hz;
            self.tuned = (0.0, [-1.0; 3]);
        }
        let driving = self.driving();
        let mut stretched = 0.0;
        let mut grazes = 0;
        for (c, chunk) in self.chunks.iter_mut().enumerate() {
            if listens {
                chunk.live = true;
            }
            if chunk.live {
                let was = *chunk;
                stretched += chunk.settle();
                if !chunk.live && (driving || listens || c < grazes) {
                    *chunk = was;
                }
            }
            if c == 0 && chunk.live && self.edge.hard > 0.0 {
                // What the edge pushes goes into all the partials it reaches: none may sleep.
                grazes = self.strings.touched;
            }
        }
        if !stretched.is_finite() {
            self.hush();
        }
        if stretched > MOST_STRETCHED {
            // No string gives further, whoever pulls at it.
            let by = (MOST_STRETCHED / stretched).sqrt();
            self.chunks[..BODY].iter_mut().for_each(|c| c.scale(by));
        }
        self.stretched = stretched.min(MOST_STRETCHED);
        if !self.rings() {
            self.made_hz = 0.0;
            return;
        }
        let tick = GRID as f32 / self.rate;
        if self.waiting.is_none() {
            let way = if on { -4.0 } else { 1.0 };
            self.damper = (self.damper + way * tick / LANDING).max(0.0).min(1.0);
            self.held = 0.0;
        } else {
            self.held += self.grips;
        }
        // The hand that goes on and on.
        let rate = controls.tremolo[at];
        if on && rate > 0.3 && set.exciter != WIND && self.waiting.is_none() {
            if self.next <= 0.0 {
                self.next += 1.0 / rate;
            }
            self.next -= tick;
            if self.next <= 0.0 {
                self.next += (1.0 + 0.12 * set.variation * self.rng.bipolar()) / rate;
                self.up = !self.up;
                let less = if self.up { 0.8 } else { 0.9 };
                let uneven = 1.0 + 0.2 * set.variation * self.rng.bipolar();
                self.catch((self.velocity * less * uneven).max(0.01).min(1.0), set);
            }
        }
        if set.exciter == WIND {
            self.blow(on, set, controls.hardness[at], tick);
        } else if controls.input.is_some() {
            for (c, chunk) in self.chunks[..BODY].iter_mut().enumerate() {
                let n = if c < FIRST { c } else { (c - FIRST) % TOUCHED };
                chunk.take_in(8.0 / (1.0 + n as f32) / self.rate);
            }
        }
        // The edge, for as long as the string swings wide enough to feel it.
        let gap = controls.gap[at];
        self.edge.hard = if self.stretched > 1e-6 || driving {
            set.buzz
        } else {
            0.0
        };
        if self.edge.hard > 0.0 && self.chunks[0].live {
            for chunk in &mut self.chunks[..self.strings.touched] {
                if !chunk.live {
                    chunk.live = true;
                    self.tuned.0 = 0.0;
                }
            }
        }
        self.edge.gives = 0.97;
        self.edge.gap = 0.5 * self.strings.level * gap;
        let bend = controls.hz[at].max(LOWEST) / self.made_hz.max(LOWEST);
        let bend = bend.max(0.01).min(100.0) * (1.0 + 0.09 * set.tension * self.stretched.min(0.6));
        let palm = controls.mute[at];
        let hold = [
            strings::damping(controls.damping[at]).0,
            self.damper,
            palm * palm + self.held,
        ];
        let moved = (bend / self.tuned.0.max(1e-3) - 1.0).abs() > 8e-6 || self.tuned.1 != hold;
        if moved {
            if set.buzz > 0.0 && self.tuned.0 > 0.0 {
                // Who pulls a string up puts work into it, which its edge would turn into a
                // wider swing: it swings less far instead.
                let by = (self.tuned.0 / bend).min(1.0).sqrt();
                self.chunks[..BODY].iter_mut().for_each(|c| c.scale(by));
            }
            self.tuned = (bend, hold);
            let per_frame = 1.0 / self.rate;
            for (c, chunk) in self.chunks.iter_mut().enumerate().filter(|(_, c)| c.live) {
                if c < BODY {
                    chunk.tune(bend, hold, per_frame);
                } else {
                    chunk.tune(1.0, [0.0; 3], per_frame);
                }
            }
        }
    }

    /// Wind sheds whirls behind a string as often as it is fast, and they rock the partial
    /// that is near that pitch. A stronger gust reaches a higher one (Strouhal; Lord Rayleigh,
    /// "Aeolian tones", 1915).
    fn blow(&mut self, on: bool, set: &Settings, speed: f32, tick: f32) {
        let wind = &mut self.wind;
        let goal = if on { 1.0 } else { 0.0 };
        wind.blows += (goal - wind.blows) * kit::time_coef(if on { 0.7 } else { 0.4 }, 1.0 / tick);
        let step = tick.sqrt() * (0.3 + 1.4 * set.variation);
        wind.gust += -0.6 * tick * wind.gust + 0.5 * step * self.rng.bipolar();
        wind.reach += -0.35 * tick * wind.reach + 0.6 * step * self.rng.bipolar();
        let swell = exp2(wind.gust.max(-2.0).min(1.2)) * wind.blows * self.loud;
        // (Counted in octaves above the string's own pitch: high strings are played on their
        // lowest partials, low ones on higher ones.)
        let low = 0.6 * (self.made_hz.max(LOWEST) / 300.0).log2();
        let reach = 4.4 * speed - low + 0.8 * wind.reach.max(-1.5).min(1.5);
        let reach = reach.max(0.0);
        let rough = 0.8 * set.noise;
        for (c, chunk) in self.chunks[..BODY].iter_mut().enumerate() {
            let first = WIDE * if c < FIRST { c } else { (c - FIRST) % SECOND };
            let goal = std::array::from_fn(|i| {
                let off = (((first + i + 1) as f32).log2() - reach) / 0.45;
                let sounds = if chunk.high[i] > 0.0 { 0.32 } else { 0.0 };
                sounds * exp2(-1.5 * off * off) * swell
            });
            if chunk.waft(&goal, tick, rough, &mut self.rng) {
                // (It slept while the others were tuned.)
                self.tuned.0 = 0.0;
            }
        }
    }

    /// Renders `n` frames, over which nothing changes but the push.
    fn sound(
        &mut self,
        at: usize,
        n: usize,
        set: &Settings,
        controls: &Controls<'_>,
        outs: &mut [&mut [f32]; 2],
    ) {
        let [left, right] = outs;
        let (left, right) = (&mut left[at..at + n], &mut right[at..at + n]);
        if !self.rings() {
            left.fill(0.0);
            right.fill(0.0);
            return;
        }
        let zero = Lanes::splat(0.0);
        let (mut string, mut body) = ([zero; GRID], [zero; GRID]);
        let (mut one, mut two, mut shake) = ([0.0; GRID], [0.0; GRID], [0.0; GRID]);
        let driving = self.driving();
        if driving {
            let mut hands = [&mut one[..n], &mut two[..n]];
            self.release.fill(&mut hands, &mut self.rng);
            self.hammer.fill(&mut hands);
            self.click.fill(&mut shake[..n], &mut self.grain);
        }
        let drives = Drives {
            hands: [&one[..n], &two[..n]],
            shake: &shake[..n],
        };
        let drives = driving.then_some(&drives);
        let mut air = [0.0f32; GRID];
        let mut blown = false;
        if let Some(input) = controls.input {
            blown = true;
            // The louder the strings are, the less they take: a sound at their own pitch would
            // pile up without end.
            let share = exp2(-8.0 * self.stretched.min(8.0));
            for (a, x) in air.iter_mut().zip(&input[at..at + n]) {
                *a += share * x;
            }
        }
        let air = blown.then_some(&air[..n]);
        let touched = if self.edge.hard > 0.0 && self.chunks[0].live {
            self.strings.touched
        } else {
            0
        };
        if touched > 0 {
            let chunks = &mut self.chunks[..touched];
            self.edge.run(chunks, drives, air, &mut string[..n]);
        }
        for (c, chunk) in self.chunks.iter_mut().enumerate().skip(touched) {
            if !chunk.live {
                continue;
            }
            if c < BODY {
                chunk.run(drives, air, &mut string[..n]);
            } else {
                chunk.run(drives, None, &mut body[..n]);
            }
        }
        // Where the lanes stand: the partials close together, the body's modes all round.
        let width = controls.width[at];
        let stand = |spread: f32| -> [Lanes; 2] {
            [-1.0f32, 1.0].map(|side| {
                Lanes::from_array(
                    [-0.8, 0.7, -0.6, 0.9].map(|x: f32| 1.0 + side * spread * width * x),
                )
            })
        };
        let (near, wide) = (stand(if set.strings > 1 { 0.6 } else { 0.35 }), stand(1.0));
        let gain = &controls.gain[at..at + n];
        for i in 0..n {
            let direct = 0.25 * shake[i];
            let side = |s: usize| {
                let sum = (string[i] * near[s] + body[i] * wide[s]).to_array();
                (sum[0] + sum[2]) + (sum[1] + sum[3]) + direct
            };
            left[i] = side(0) * gain[i];
            right[i] = side(1) * gain[i];
        }
    }
}
