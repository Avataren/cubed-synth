//! A piano: strings in twos and threes, a felt hammer, a soundboard. Or a harpsichord:
//! quills and choirs of strings.
//!
//! What one hears of a piano is its partials, each on its own: how loud it starts, how
//! quickly it dies, how it beats. So each is made by itself, of decaying sines
//! ([`bank`]), and [`voicing`] knows what the strike of a key makes of them:
//!
//! - A stiff string's partials are sharp, the more the higher; the strike cannot wake those
//!   that stand still where it lands.
//! - A hammer leaves the string sooner when it comes harder: harder is brighter.
//! - The strings of a note share a bridge. In step they give it all they have and are soon
//!   done; what is out of step rings on. That is the quick first decay, the long second one,
//!   and the slow beating between them, different for every partial.
//! - The soundboard gives some frequencies back better than others, and is itself shaken by
//!   the blow: the knock of wood without which a high note is a bell.
//! - Every point of the board is at another place of the swing, so the two ears hear each
//!   partial out of step with each other: a wide sound, of which mono loses nothing.
//! - A bass string that swings wide pulls at its ends at the sums of its partials' pitches:
//!   the growl of the low octaves.
//!
//! Partials that have died away cost nothing, so a chord under the pedal gets cheaper as it
//! rings.

mod bank;
mod voicing;

use self::bank::{Chunk, Haze, Lanes, Pulse, Sums, BOARD, BUSES, CHUNKS, GRID, HIGH, LOW, WIDE};
use self::voicing::{Blow, Strike};
use super::kit::{self, Edge, Gate, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const EXCITER: usize = 1;
const HARDNESS: usize = 2;
const VEL_HARDNESS: usize = 3;
const VEL_LEVEL: usize = 4;
const POSITION: usize = 5;
const STRINGS: usize = 6;
const SPREAD: usize = 7;
const OCTAVE: usize = 8;
const AFTER: usize = 9;
const DECAY: usize = 10;
const DAMPING: usize = 11;
const STIFFNESS: usize = 12;
const BODY: usize = 13;
const PICKUP: usize = 14;
const KNOCK: usize = 15;
const GROWL: usize = 16;
const RELEASE: usize = 17;
const FREE_ABOVE: usize = 18;
const RELEASE_NOISE: usize = 19;
const VARIATION: usize = 20;
const WIDTH: usize = 21;
const DETUNE_OCT: usize = 22;
const DETUNE_SEMI: usize = 23;
const DETUNE_CENTS: usize = 24;
const GAIN: usize = 25;
const BLOOM: usize = 26;

const QUILL: usize = 1;

/// The velocity whose tone a strike has when nobody says how hard it is: a middling one, at
/// full level.
const UNTOLD: f32 = 0.45;
/// Seconds the damper takes to lie on the strings.
const LANDING: f32 = 0.012;
/// Seconds a string that moves to another key takes to be silent first.
const HUSH: f32 = 0.003;
/// How much noise is in the blow the board gets.
const ROUGH: f32 = 0.4;
/// Where the pull at a string's ends begins to be heard, in Hz.
const GROWL_HZ: f32 = 400.0;

/// The settings that are read at a strike or as they are.
#[derive(Clone, Copy, Default)]
struct Settings {
    exciter: usize,
    vel_hardness: f32,
    vel_level: f32,
    strings: usize,
    spread: f32,
    octave: f32,
    after: f32,
    stiffness: f32,
    body: f32,
    pickup: f32,
    knock: f32,
    growl: f32,
    release: f32,
    free_above: f32,
    release_noise: f32,
    variation: f32,
    bloom: f32,
}

pub struct Piano {
    pitch: Pitch,
    gate: Gate,
    hardness: Lane,
    position: Lane,
    decay: Lane,
    damping: Lane,
    width: Lane,
    gain: Lane,
    tuning: [f32; 3],
    set: Settings,
    core: Core,
}

/// The controls over a block, a value per frame.
struct Controls<'a> {
    hz: &'a [f32],
    hardness: &'a [f32],
    position: &'a [f32],
    decay: &'a [f32],
    damping: &'a [f32],
    width: &'a [f32],
    gain: &'a [f32],
}

/// The strings and all that moves them.
struct Core {
    sample_rate: f32,
    rng: Rng,
    chunks: Box<[Chunk; CHUNKS]>,
    sums: Box<Sums>,
    /// What the left ear gets of the strings and the right one lacks. In mono it is gone.
    apart: Box<Sums>,
    /// The hammer, and what the board gets of the blow (or of a damper that lands).
    hammer: Pulse,
    thud: Pulse,
    haze: Haze,
    driving: bool,
    /// The pitch the strings were struck at, and what they are tuned to now: the bend from
    /// it, how far the damper lies on.
    struck_hz: f32,
    tuned: (f32, f32),
    damped: f32,
    /// How loud the strike was, by its velocity.
    loud: f32,
    push_hz: f32,
    knock_hz: f32,
    /// The partials' way out of the board: how much of them is heard, what is left to go
    /// after a frame.
    risen: [f32; 2],
    rise: [f32; 2],
    /// A strike that waits for the strings to be still: the velocity, if it is known, the
    /// frames.
    waiting: Option<(Option<f32>, usize)>,
    /// What the pull at the ends is worth, and its filters.
    growl: f32,
    growl_cut: f32,
    drift: f32,
    /// The key's place on the stage.
    lean: f32,
    mirrored: bool,
    until: usize,
}

impl VoiceModule for Piano {
    const SPEC: NodeSpec = NodeSpec::module(
        "piano",
        "Piano",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Hardness"),
            modulated(PortId::ParamMod2, "Position"),
            modulated(PortId::ParamMod3, "Decay"),
            modulated(PortId::ParamMod4, "Damping"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("exciter", "Struck by", &["Hammer", "Quill"], 0),
            ParamSpec::float("hardness", "Hardness", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod1),
            ParamSpec::float("vel_hardness", "Velocity to hardness", 0.0, 1.0, 0.5),
            ParamSpec::float("vel_level", "Velocity to level", 0.0, 1.0, 0.75),
            ParamSpec::float("position", "Strike position", 0.02, 0.5, 0.12)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::int("strings", "Strings", 1.0, 3.0, 3.0),
            ParamSpec::float("spread", "String detune", 0.0, 50.0, 0.5).unit("cents"),
            ParamSpec::float("octave", "Octave strings", 0.0, 1.0, 0.0),
            ParamSpec::float("after", "Aftersound", 0.0, 1.0, 0.5),
            ParamSpec::float("decay", "Decay", 0.05, 5.0, 1.0)
                .unit("x")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("damping", "Damping of highs", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("stiffness", "Stiffness", 0.0, 4.0, 1.0),
            ParamSpec::float("body", "Soundboard", 0.0, 2.0, 1.0),
            ParamSpec::float("pickup", "Pickup", 0.0, 1.0, 0.0),
            ParamSpec::float("knock", "Knock", 0.0, 1.0, 0.5),
            ParamSpec::float("growl", "Growl", 0.0, 1.0, 0.5),
            ParamSpec::float("release", "Release", 0.02, 20.0, 0.3)
                .unit("s")
                .log(),
            ParamSpec::float("free_above", "No dampers above", 200.0, 20_000.0, 1_350.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("release_noise", "Release noise", 0.0, 1.0, 0.3),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.5),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.5),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0).unit("cents"),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::float("bloom", "Soundboard rise", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Piano {
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            hardness: lane(HARDNESS),
            position: lane(POSITION),
            decay: lane(DECAY),
            damping: lane(DAMPING),
            width: lane(WIDTH),
            gain: lane(GAIN),
            tuning: [0.0; 3],
            set: Settings::default(),
            core: Core::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let set = &mut self.set;
        match index {
            EXCITER => set.exciter = value as usize,
            HARDNESS => self.hardness.set(value),
            VEL_HARDNESS => set.vel_hardness = value,
            VEL_LEVEL => set.vel_level = value,
            POSITION => self.position.set(value),
            STRINGS => set.strings = value as usize,
            SPREAD => set.spread = value,
            OCTAVE => set.octave = value,
            AFTER => set.after = value,
            DECAY => self.decay.set(value),
            DAMPING => self.damping.set(value),
            STIFFNESS => set.stiffness = value,
            BODY => set.body = value,
            PICKUP => set.pickup = value,
            KNOCK => set.knock = value,
            GROWL => set.growl = value,
            RELEASE => set.release = value,
            FREE_ABOVE => set.free_above = value,
            RELEASE_NOISE => set.release_noise = value,
            VARIATION => set.variation = value,
            BLOOM => set.bloom = value,
            WIDTH => self.width.set(value),
            DETUNE_OCT => self.tuning[0] = 12.0 * value,
            DETUNE_SEMI => self.tuning[1] = value,
            DETUNE_CENTS => self.tuning[2] = 0.01 * value,
            GAIN => self.gain.set(value),
            _ => {}
        }
        if matches!(index, DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS) {
            self.pitch.tune(self.tuning.iter().sum());
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let controls = Controls {
            hz: self.pitch.fill(inputs, frames),
            hardness: self.hardness.fill(inputs, frames),
            position: self.position.fill(inputs, frames),
            decay: self.decay.fill(inputs, frames),
            damping: self.damping.fill(inputs, frames),
            width: self.width.fill(inputs, frames),
            gain: self.gain.fill(inputs, frames),
        };
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let Some(left) = left else { return };
        let mut outs = [
            &mut left[..frames],
            right.map_or(&mut [][..], |r| &mut r[..frames]),
        ];
        let (core, set) = (&mut self.core, &self.set);
        let mut on = self.gate.is_on();
        let mut from = 0;
        loop {
            let edge = self.gate.next(inputs, PortId::CombinedGate, from, frames);
            let to = edge.map_or(frames, |(at, _)| at);
            core.run(from, to, on, set, &controls, &mut outs);
            let Some((at, edge)) = edge else { break };
            on = edge == Edge::On;
            if on {
                core.key_down(at, kit::told_velocity(inputs, at), set, &controls);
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
    }

    fn keeps_sounding(&self) -> bool {
        // To the very end of the strings, which is far below where a voice is let go.
        self.core.waiting.is_some() || self.core.rings()
    }
}

impl Core {
    fn new(ctx: &Context) -> Core {
        Core {
            sample_rate: ctx.sample_rate,
            rng: Rng::new(ctx.seed),
            chunks: Box::new([Chunk::EMPTY; CHUNKS]),
            sums: Box::new([[Lanes::splat(0.0); GRID]; BUSES]),
            apart: Box::new([[Lanes::splat(0.0); GRID]; BUSES]),
            hammer: Pulse::default(),
            thud: Pulse::default(),
            haze: Haze::new(ctx.seed ^ 0x4a2e),
            driving: false,
            struck_hz: 0.0,
            tuned: (0.0, 0.0),
            damped: 0.0,
            loud: 1.0,
            push_hz: 5000.0,
            knock_hz: 700.0,
            risen: [0.0; 2],
            rise: [0.0; 2],
            waiting: None,
            growl: 0.0,
            growl_cut: kit::one_pole(GROWL_HZ, ctx.sample_rate),
            drift: 0.0,
            lean: 0.0,
            mirrored: false,
            until: 0,
        }
    }

    fn reset(&mut self) {
        self.hush();
        self.waiting = None;
        self.until = 0;
    }

    /// Silence, at once.
    fn hush(&mut self) {
        self.chunks.iter_mut().for_each(Chunk::silence);
        self.hammer = Pulse::default();
        self.thud = Pulse::default();
        self.haze.silence();
        self.driving = false;
        self.struck_hz = 0.0;
        self.tuned = (0.0, 0.0);
        self.damped = 0.0;
        self.risen = [0.0; 2];
        self.drift = 0.0;
    }

    fn rings(&self) -> bool {
        self.chunks.iter().any(|c| c.live)
    }

    fn key_down(&mut self, at: usize, told: Option<f32>, set: &Settings, controls: &Controls<'_>) {
        let moved = (controls.hz[at] / self.struck_hz.max(1.0) - 1.0).abs() > 0.003;
        if self.rings() && moved {
            // These strings are to be another key's: they are stopped first.
            for chunk in self.chunks.iter_mut() {
                chunk.felt = [7.0 / HUSH; WIDE];
            }
            self.damped = 1.0;
            self.waiting = Some((told, (HUSH * self.sample_rate) as usize));
        } else {
            self.strike(at, told, set, controls);
        }
    }

    fn strike(&mut self, at: usize, told: Option<f32>, set: &Settings, controls: &Controls<'_>) {
        let velocity = told.unwrap_or(UNTOLD);
        let hz = controls.hz[at];
        let strike = Strike {
            hz,
            velocity,
            quill: set.exciter == QUILL,
            hardness: controls.hardness[at],
            vel_hardness: set.vel_hardness,
            position: controls.position[at],
            strings: set.strings,
            spread: set.spread,
            octave: set.octave,
            after: set.after,
            decay: controls.decay[at],
            damping: controls.damping[at],
            stiffness: set.stiffness,
            body: set.body,
            pickup: set.pickup,
            knock: set.knock,
            release: set.release,
            free: hz > set.free_above,
            variation: set.variation,
        };
        if !self.rings() {
            self.risen = [0.0; 2];
        }
        let blow: Blow =
            voicing::strike(&mut self.chunks, &strike, &mut self.rng, self.sample_rate);
        self.loud = told.unwrap_or(1.0).powf(2.0 * set.vel_level);
        self.push_hz = blow.push_hz;
        self.knock_hz = blow.knock_hz;
        self.hammer
            .start(blow.push_hz, self.loud, 0.0, self.sample_rate);
        self.thud
            .start(blow.knock_hz, self.loud, ROUGH, self.sample_rate);
        let [size, up_to, seconds] = blow.haze;
        self.haze
            .start(size * self.loud, up_to, seconds, self.sample_rate);
        self.driving = true;
        // The low modes build over several string cycles. A hard blow seats the
        // hammer sooner. Keep the prompt upper modes and the wood knock separate.
        let mut rise = blow.rise;
        if !strike.quill && set.bloom > 0.0 {
            let build = set.bloom * (1.25 - 0.5 * velocity) * (4.0 / hz).clamp(0.005, 0.027);
            rise[0] += build;
            rise[1] += 0.14 * build;
        }
        self.rise = rise.map(|s| 1.0 - kit::time_coef(s, self.sample_rate));
        // As loud as the swing squared, which is what pulls: only wide swings growl.
        self.growl = set.growl * velocity * velocity * voicing::growl(hz);
        self.lean = voicing::lean(hz);
        self.mirrored = voicing::mirrored(hz);
        self.struck_hz = hz;
        self.damped = 0.0;
        self.tuned = (0.0, 0.0);
    }

    fn key_up(&mut self, set: &Settings) {
        if set.release_noise > 0.0 && self.rings() && self.struck_hz <= set.free_above {
            let size = set.release_noise * self.loud.sqrt();
            let rate = self.sample_rate;
            self.thud.start(0.5 * self.knock_hz, 0.4 * size, 1.0, rate);
            if set.exciter == QUILL {
                // The jack falls back and its quill brushes the string.
                self.hammer.start(self.push_hz, 0.05 * size, 0.0, rate);
            }
            self.driving = true;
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
            if let Some((told, 0)) = self.waiting {
                self.waiting = None;
                self.hush();
                self.strike(at, told, set, controls);
                self.until = 0;
            }
            if self.until == 0 {
                self.look(at, on, controls);
                self.until = GRID;
            }
            let mut n = self.until.min(to - at);
            if let Some((_, frames)) = &mut self.waiting {
                n = n.min(*frames);
                *frames -= n;
            }
            self.sound(at, n, controls, outs);
            self.until -= n;
            at += n;
        }
    }

    /// Follows the pitch and the damper, and lets go of what has died away.
    fn look(&mut self, at: usize, on: bool, controls: &Controls<'_>) {
        self.haze.settle();
        if self.driving {
            self.hammer.settle();
            self.thud.settle();
            self.driving = self.hammer.lasts() || self.thud.lasts();
        } else {
            for chunk in self.chunks.iter_mut().filter(|c| c.live) {
                chunk.settle();
            }
        }
        if !self.rings() {
            return;
        }
        if self.waiting.is_none() {
            let step = GRID as f32 / (LANDING * self.sample_rate);
            let way = if on { -4.0 * step } else { step };
            self.damped = (self.damped + way).max(0.0).min(1.0);
        }
        let bend = controls.hz[at] / self.struck_hz.max(1.0);
        let bend = bend.max(0.01).min(100.0);
        let tuned = (bend, self.damped);
        if self.tuned != tuned {
            self.tuned = tuned;
            let per_frame = 1.0 / self.sample_rate;
            for chunk in self.chunks.iter_mut().filter(|c| c.live) {
                let bend = if chunk.bus == BOARD { 1.0 } else { bend };
                chunk.tune(bend, self.damped, per_frame);
            }
        }
    }

    /// Renders `n` frames, over which nothing changes but the push.
    fn sound(&mut self, at: usize, n: usize, controls: &Controls<'_>, outs: &mut [&mut [f32]; 2]) {
        let [left, right] = outs;
        let left = &mut left[at..at + n];
        if !self.rings() {
            left.fill(0.0);
            if let Some(right) = right.get_mut(at..at + n) {
                right.fill(0.0);
            }
            return;
        }
        for bus in self.sums.iter_mut().chain(self.apart.iter_mut()) {
            bus[..n].fill(Lanes::splat(0.0));
        }
        let (mut push, mut shake) = ([0.0; GRID], [0.0; GRID]);
        if self.driving {
            self.hammer.fill(&mut push[..n], &mut self.rng);
            self.thud.fill(&mut shake[..n], &mut self.rng);
        }
        for chunk in self.chunks.iter_mut().filter(|c| c.live) {
            let drive = if chunk.bus == BOARD { &shake } else { &push };
            let drive = self.driving.then_some(&drive[..n]);
            let bus = chunk.bus;
            chunk.run(drive, &mut self.sums[bus][..n], &mut self.apart[bus][..n]);
        }
        self.haze.add(&mut self.sums[BOARD][..n]);
        // Where the lanes stand.
        let width = controls.width[at];
        let lean = self.lean * width;
        let stand = |spread: f32| -> [Lanes; 2] {
            let to = |side: f32| {
                Lanes::from_array([-1.0, 0.7, -0.45, 1.0].map(|x: f32| {
                    let place = (lean + spread * width * x).max(-1.0).min(1.0);
                    1.0 + side * place
                }))
            };
            [to(-1.0), to(1.0)]
        };
        let near = stand(if self.mirrored { -0.1 } else { 0.1 });
        let wide = stand(0.8);
        let mut sides = [[0.0f32; GRID]; 2];
        let [mut low, mut high] = self.risen;
        let [to_low, to_high] = self.rise;
        for i in 0..n {
            low = 1.0 - (1.0 - low) * to_low;
            high = 1.0 - (1.0 - high) * to_high;
            let (a, b, c) = (self.sums[LOW][i], self.sums[HIGH][i], self.sums[BOARD][i]);
            let (a, b) = (a * Lanes::splat(low), b * Lanes::splat(high) + c);
            let apart = self.apart[LOW][i] * Lanes::splat(low * width)
                + self.apart[HIGH][i] * Lanes::splat(high * width);
            for (s, side) in sides.iter_mut().enumerate() {
                let ear = a * near[s] + b * wide[s];
                let sum = if s == 0 { ear + apart } else { ear - apart }.to_array();
                side[i] = (sum[0] + sum[2]) + (sum[1] + sum[3]);
            }
        }
        self.risen = [low, high];
        if self.growl > 0.0 {
            // The pull is the square of the swing. What is slow of it moves no board.
            for i in 0..n {
                let mid = 0.5 * (sides[0][i] + sides[1][i]);
                let pull = mid * mid;
                self.drift += self.growl_cut * (pull - self.drift);
                let pull = (pull - self.drift) * self.growl;
                sides[0][i] += pull;
                sides[1][i] += pull;
            }
            if self.drift.abs() < 1e-12 {
                self.drift = 0.0;
            }
        }
        let gain = &controls.gain[at..at + n];
        for i in 0..n {
            left[i] = sides[0][i] * gain[i];
        }
        if let Some(right) = right.get_mut(at..at + n) {
            for i in 0..n {
                right[i] = sides[1][i] * gain[i];
            }
        }
    }
}

#[cfg(test)]
mod tests;
