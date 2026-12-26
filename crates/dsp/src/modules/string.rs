//! A string: plucked, struck by a felt hammer, or driven by a sound.
//!
//! A digital waveguide. A wave runs along the string and back in a delay line as
//! long as one period; what the string loses in a round trip is a low-pass (highs
//! die first), its stiffness is a chain of all-passes (high partials travel
//! faster, so they are sharp: a piano's stretch), and the bridge takes a little
//! of what all strings do together (so strings that agree die fast and the
//! difference between them rings on: the two stages of a piano's decay).
//!
//! One to four strings are the lanes of one vector. A single string has a second
//! lane for its sideways motion, which the bridge hardly takes: a guitar's
//! second, slower decay.
//!
//! Several strings can have a player each, who do not quite pluck together
//! ("Not together"): the pizzicato of a string section. Under them is a guitar's body
//! or one of wood that is a violin's ([`super::wood`]) and grows as the notes get lower
//! ("Body by key").
//!
//! What excites the string is worked out when the note starts, together with the
//! level it will have, so that a note is as loud at C1 as at C7 and with a soft
//! finger as with a pick.

use cubed_simd::fast::Bounded;
use std::f32::consts::{PI, TAU};

use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::kit::{
    self, connected, exp2, sin_cycle, time_coef, DcBlocker, DelayLine, Edge, Gate, Lane, Pitch, Rng,
};
use super::wood::{ear, Wood};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const EXCITER: usize = 1;
const POSITION: usize = 2;
const HARDNESS: usize = 3;
const VEL_HARDNESS: usize = 4;
const VEL_LEVEL: usize = 5;
const NOISE: usize = 6;
const KNOCK: usize = 7;
const DECAY: usize = 8;
const DECAY_KEY: usize = 9;
const DAMPING: usize = 10;
const MUTE: usize = 11;
const RELEASE: usize = 12;
const FREE_ABOVE: usize = 13;
const RELEASE_NOISE: usize = 14;
const STIFFNESS: usize = 15;
const STRINGS: usize = 16;
const SPREAD: usize = 17;
const COUPLING: usize = 18;
const HARMONIC: usize = 19;
const TENSION: usize = 20;
const BUZZ: usize = 21;
const CLEARANCE: usize = 22;
const PICKUP: usize = 23;
const BODY: usize = 24;
const BODY_SIZE: usize = 25;
const WIDTH: usize = 26;
const GAIN: usize = 27;
const OCTAVE: usize = 28;
const SEMITONES: usize = 29;
const CENTS: usize = 30;
const SCATTER: usize = 31;
const BODY_TYPE: usize = 32;
const BODY_KEY: usize = 33;

/// One number per string.
type V = [f32; 4];

/// Frames between two looks at the controls; coefficients move in straight
/// lines in between.
const TICK: usize = 16;
/// The most all-passes of the stiffness chain.
const STAGES: usize = 16;
/// The lowest note the delay line has room for (C0), in Hz.
const LOWEST: f32 = 16.0;
/// Where the damping of the highs is measured.
const HIGHS: f32 = 5_000.0;
/// Partials that count for a note's level.
const PARTIALS: usize = 24;
/// The level of a note, in the loop.
const LEVEL: f32 = 0.29;
/// How long the last note is faded out for under a new one.
const TAIL_SECONDS: f32 = 0.005;
/// Below this (-130 dB) the string is at rest.
const SILENT: f32 = 3e-7;

/// How the loop moves in a tick: not at all; its coefficients glide; its length
/// changes too, by parts of a frame.
const STILL: u8 = 0;
const GLIDE: u8 = 1;
const SLIDE: u8 = 2;

#[inline(always)]
fn each(f: impl Fn(usize) -> f32) -> V {
    [f(0), f(1), f(2), f(3)]
}

#[inline(always)]
fn total(a: f32x4) -> f32 {
    (a[0] + a[1]) + (a[2] + a[3])
}

pub struct Strings {
    pitch: Pitch,
    gate: Gate,
    position: Lane,
    hardness: Lane,
    damping: Lane,
    mute: Lane,
    gain: Lane,
    tuning: [f32; 3],
    input: Vec<f32>,
    set: Settings,
    core: Core,
}

/// The settings that are plain numbers.
#[derive(Clone, Copy, Debug, Default)]
struct Settings {
    exciter: usize,
    vel_hardness: f32,
    vel_level: f32,
    noise: f32,
    knock: f32,
    decay: f32,
    decay_key: f32,
    release: f32,
    free_above: f32,
    release_noise: f32,
    stiffness: f32,
    strings: usize,
    spread: f32,
    coupling: f32,
    harmonic: usize,
    tension: f32,
    buzz: f32,
    clearance: f32,
    pickup: f32,
    body: f32,
    body_size: f32,
    width: f32,
    scatter: f32,
    body_type: usize,
    body_key: f32,
}

/// What the moving controls say at one frame.
#[derive(Clone, Copy)]
struct Now {
    hz: f32,
    position: f32,
    hardness: f32,
    damping: f32,
    mute: f32,
}

const PLUCK: usize = 0;
const STRIKE: usize = 1;

impl VoiceModule for Strings {
    const SPEC: NodeSpec = NodeSpec::module(
        "string",
        "String",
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
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("exciter", "Exciter", &["Pluck", "Strike", "Input"], 0),
            ParamSpec::float("position", "Position", 0.02, 0.5, 0.18)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("hardness", "Hardness", 0.0, 1.0, 0.6).modulated_by(PortId::ParamMod3),
            ParamSpec::float("vel_hardness", "Velocity to hardness", 0.0, 1.0, 0.5),
            ParamSpec::float("vel_level", "Velocity to level", 0.0, 1.0, 0.75),
            ParamSpec::float("noise", "Noise", 0.0, 1.0, 0.1),
            ParamSpec::float("knock", "Knock", 0.0, 1.0, 0.15),
            ParamSpec::float("decay", "Decay", 0.1, 60.0, 7.0)
                .unit("s")
                .log(),
            ParamSpec::float("decay_key", "Decay by key", 0.0, 1.0, 0.5),
            ParamSpec::float("damping", "Damping", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod2),
            ParamSpec::float("mute", "Mute", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("release", "Release", 0.02, 20.0, 0.15)
                .unit("s")
                .log(),
            ParamSpec::float("free_above", "No dampers above", 200.0, 20_000.0, 20_000.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("release_noise", "Release noise", 0.0, 1.0, 0.0),
            ParamSpec::float("stiffness", "Stiffness", 0.0, 1.0, 0.35),
            ParamSpec::int("strings", "Strings", 1.0, 4.0, 1.0),
            ParamSpec::float("spread", "String detune", 0.0, 30.0, 1.0).unit("cents"),
            ParamSpec::float("coupling", "Bridge coupling", 0.0, 1.0, 0.3),
            ParamSpec::int("harmonic", "Harmonic", 1.0, 8.0, 1.0),
            ParamSpec::float("tension", "Pitch drop", 0.0, 1.0, 0.05),
            ParamSpec::float("buzz", "Buzz", 0.0, 1.0, 0.0),
            ParamSpec::float("clearance", "Buzz clearance", 0.0, 1.0, 0.0),
            ParamSpec::float("pickup", "Pickup", 0.0, 0.5, 0.0),
            ParamSpec::float("body", "Body", 0.0, 1.0, 0.35),
            ParamSpec::float("body_size", "Body size", 0.3, 3.0, 1.0).log(),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.4),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0).unit("oct"),
            ParamSpec::int("detune_semi", "Semitone", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine", -100.0, 100.0, 0.0).unit("cents"),
            ParamSpec::float("scatter", "Not together", 0.0, 60.0, 0.0).unit("ms"),
            ParamSpec::enumeration("body_type", "Body type", &["Guitar", "Violin"], 0),
            ParamSpec::float("body_key", "Body by key", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Strings {
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            position: Lane::of(&Self::SPEC, POSITION, ctx),
            hardness: Lane::of(&Self::SPEC, HARDNESS, ctx),
            damping: Lane::of(&Self::SPEC, DAMPING, ctx),
            mute: Lane::of(&Self::SPEC, MUTE, ctx),
            gain: Lane::of(&Self::SPEC, GAIN, ctx),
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
            NOISE => set.noise = value,
            KNOCK => set.knock = value,
            DECAY => set.decay = value,
            DECAY_KEY => set.decay_key = value,
            DAMPING => self.damping.set(value),
            MUTE => self.mute.set(value),
            RELEASE => set.release = value,
            FREE_ABOVE => set.free_above = value,
            RELEASE_NOISE => set.release_noise = value,
            STIFFNESS => set.stiffness = value,
            STRINGS => set.strings = value as usize,
            SPREAD => set.spread = value,
            COUPLING => set.coupling = value,
            HARMONIC => set.harmonic = value as usize,
            TENSION => set.tension = value,
            BUZZ => set.buzz = value,
            CLEARANCE => set.clearance = value,
            PICKUP => set.pickup = value,
            BODY => set.body = value,
            BODY_SIZE => set.body_size = value,
            WIDTH => set.width = value,
            GAIN => self.gain.set(value),
            OCTAVE => self.tuning[0] = value * 12.0,
            SEMITONES => self.tuning[1] = value,
            CENTS => self.tuning[2] = value * 0.01,
            SCATTER => set.scatter = value * 0.001,
            BODY_TYPE => set.body_type = value as usize,
            BODY_KEY => set.body_key = value,
            _ => {}
        }
        if (OCTAVE..=CENTS).contains(&index) {
            self.pitch.tune(self.tuning.iter().sum());
        }
        self.core.changed = true;
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let (Some(left), Some(right)) = (left, right) else {
            return;
        };
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let hz = self.pitch.fill(inputs, frames);
        let position = self.position.fill(inputs, frames);
        let hardness = self.hardness.fill(inputs, frames);
        let damping = self.damping.fill(inputs, frames);
        let mute = self.mute.fill(inputs, frames);
        let driven = connected(inputs, PortId::AudioInput0);
        let input = &mut self.input[..frames];
        if driven {
            kit::mix_input(inputs, PortId::AudioInput0, input);
            for x in input.iter_mut() {
                // `max` first: a NaN goes too.
                *x = x.at_least(-4.0).at_most(4.0);
            }
        }
        let now = |i: usize| Now {
            hz: hz[i],
            position: position[i],
            hardness: hardness[i],
            damping: damping[i],
            mute: mute[i],
        };
        let (core, set) = (&mut self.core, &self.set);
        let (mut done, mut from) = (0, 0);
        loop {
            let edge = self.gate.next(inputs, PortId::CombinedGate, from, frames);
            let until = edge.map_or(frames, |(at, _)| at);
            while done < until {
                if core.tick_left == 0 {
                    core.tick(&now(done), set);
                }
                let n = core.tick_left.min(until - done);
                let part = done..done + n;
                let driving = driven.then(|| &input[part.clone()]);
                core.run(driving, &mut left[part.clone()], &mut right[part]);
                core.tick_left -= n;
                done += n;
            }
            match edge {
                Some((at, Edge::On)) => {
                    core.note_on(&now(at), set, kit::velocity(inputs, at));
                    from = at + 1;
                }
                Some((at, Edge::Off)) => {
                    core.note_off(set);
                    from = at + 1;
                }
                None => break,
            }
        }
        core.rest();
        let gain = self.gain.fill(inputs, frames);
        for ((l, r), g) in left.iter_mut().zip(right).zip(gain) {
            *l *= g;
            *r *= g;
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
            &mut self.gain,
        ] {
            lane.snap();
        }
    }
}

// ---------------------------------------------------------------------------
// The string

struct Core {
    rate: f32,
    rng: Rng,
    /// The wave of the last period and more, a row a frame, newest at `at - 1`.
    wave: Vec<f32x4>,
    at: usize,
    /// Rows written since the line was last all zeros.
    written: usize,

    // The loop's coefficients, and how far they move a frame in this tick.
    delay: V,
    delay_step: V,
    whole: [usize; 4],
    fine: V,
    fine_step: V,
    /// What the all-passes delay, in frames, and for how many ticks the pitch has
    /// been at rest.
    rest: V,
    calm: u32,
    gain: f32,
    gain_step: f32,
    pole: f32,
    pole_step: f32,
    couple: f32,
    couple_step: f32,
    bend: f32,
    bend_step: f32,
    motion: u8,

    // The loop's state.
    fine_x: f32x4,
    fine_y: f32x4,
    /// What the stages of the chain gave now, one and two frames ago; row 0 is
    /// the damping filter's output.
    chain: [[f32x4; STAGES + 1]; 3],
    stages: usize,

    /// How much of each string the bridge hears.
    bridge: V,
    /// How much of the excitation each string gets.
    share: V,
    /// How far each string is to the left.
    side: V,
    /// How wide the strings are apart in stereo.
    width: f32,
    width_step: f32,
    /// Each string's period to the note's, now and wanted.
    ratio: V,
    ratio_goal: V,
    strings: usize,

    // What the coefficients were worked out from.
    changed: bool,
    /// The string is at rest: its coefficients need not glide.
    fresh: bool,
    period: f32,
    /// How many times the DC delay of one stage is a frame, now and wanted.
    stage_delay: f32,
    stage_goal: f32,
    designed_at: f32,
    /// The delay of the filters in the loop, and the period and pole it is for.
    filters: f32,
    filters_at: (f32, f32, f32),
    losses_at: (f32, f32, f32, f32),
    /// The losses now, and whether they are what the settings want.
    losses: Losses,
    lossy: bool,
    looked_at: (f32, f32, f32, f32),
    /// Nothing but the loop itself moves: no damper, pickup, finger or body
    /// setting on its way.
    settled: bool,
    drive: f32,
    /// What the input does slower than the string swings, which is left out, and
    /// how fast that is followed.
    slow: f32,
    slow_coef: f32,
    /// How much of the input is let in.
    let_in: f32,

    /// How firmly the damper is on the string, now and wanted.
    damper: f32,
    damper_goal: f32,
    landing: f32,
    /// How much of a change of pitch a tick follows.
    follow: f32,
    energy: f32,
    tension: f32,
    exciter: Exciter,
    /// The players of the other strings, if each string has its own.
    others: [Exciter; 3],
    scattered: bool,
    touch: Touch,
    contact: Contact,
    pickup: Pickup,
    body: Body,
    wood: Wooden,
    dc: DcBlocker,
    /// The end of the last note, faded out while this one starts.
    tail: Vec<[f32; 2]>,
    tail_at: usize,
    tail_end: usize,
    tick_left: usize,
    quiet: usize,
    asleep: bool,
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let rate = ctx.sample_rate;
        let rows = ((rate / LOWEST) as usize + 64).next_power_of_two();
        Core {
            rate,
            rng: Rng::new(ctx.seed),
            wave: vec![f32x4::splat(0.0); rows],
            at: 0,
            written: 0,
            delay: [100.0; 4],
            delay_step: [0.0; 4],
            whole: [100; 4],
            fine: [0.0; 4],
            fine_step: [0.0; 4],
            rest: [1.0; 4],
            calm: 0,
            gain: 0.0,
            gain_step: 0.0,
            pole: 0.0,
            pole_step: 0.0,
            couple: 0.0,
            couple_step: 0.0,
            bend: 0.0,
            bend_step: 0.0,
            motion: STILL,
            fine_x: f32x4::splat(0.0),
            fine_y: f32x4::splat(0.0),
            chain: [[f32x4::splat(0.0); STAGES + 1]; 3],
            stages: 0,
            bridge: [1.0, 0.0, 0.0, 0.0],
            share: [1.0, 0.0, 0.0, 0.0],
            side: [0.0; 4],
            width: 0.0,
            width_step: 0.0,
            ratio: [1.0; 4],
            ratio_goal: [1.0; 4],
            strings: 1,
            changed: true,
            fresh: true,
            period: rate / 220.0,
            stage_delay: 1.0,
            stage_goal: 1.0,
            designed_at: 0.0,
            filters: 0.0,
            filters_at: (0.0, 0.0, 0.0),
            losses_at: (0.0, 0.0, 0.0, 0.0),
            losses: Losses {
                low: 1.0,
                high: 1.0,
            },
            lossy: false,
            looked_at: (0.0, 0.0, 0.0, 0.0),
            settled: false,
            drive: 0.0,
            slow: 0.0,
            slow_coef: 0.0,
            let_in: 1.0,
            damper: 1.0,
            damper_goal: 1.0,
            landing: time_coef(0.006, rate / TICK as f32),
            follow: time_coef(0.0025, rate / TICK as f32),
            energy: 0.0,
            tension: 0.0,
            exciter: Exciter::new(rate),
            others: std::array::from_fn(|_| Exciter::new(rate)),
            scattered: false,
            touch: Touch::default(),
            contact: Contact::default(),
            pickup: Pickup::new(rate),
            body: Body::new(rate, ctx.seed ^ KNOCK_SEED),
            wood: Wooden::new(rate),
            dc: DcBlocker::new(8.0, rate),
            tail: vec![[0.0; 2]; (rate * TAIL_SECONDS) as usize],
            tail_at: 0,
            tail_end: 0,
            tick_left: 0,
            quiet: 0,
            asleep: true,
        }
    }

    fn reset(&mut self) {
        self.still_string();
        self.body.reset();
        self.wood.reset();
        self.pickup.reset();
        self.exciter.stop();
        self.others.iter_mut().for_each(Exciter::stop);
        self.dc.reset();
        (self.tail_at, self.tail_end) = (0, 0);
        (self.damper, self.damper_goal) = (1.0, 1.0);
        (self.slow, self.let_in) = (0.0, 1.0);
        self.fresh = true;
        self.tick_left = 0;
        self.changed = true;
        self.asleep = true;
    }

    /// Takes all motion out of the string.
    fn still_string(&mut self) {
        let rows = self.wave.len();
        let old = self.written.min(rows);
        // The rows before `at`, which may go round the end.
        let first = old.min(self.at);
        let still = f32x4::splat(0.0);
        self.wave[self.at - first..self.at].fill(still);
        self.wave[rows - (old - first)..].fill(still);
        self.written = 0;
        self.fine_x = still;
        self.fine_y = still;
        self.chain = [[still; STAGES + 1]; 3];
        self.contact.height = still;
        self.energy = 0.0;
        self.quiet = 0;
    }

    fn note_on(&mut self, now: &Now, set: &Settings, velocity: f32) {
        self.fade_out_last_note();
        self.still_string();
        self.pickup.reset();
        self.asleep = false;
        (self.damper, self.damper_goal) = (0.0, 0.0);

        self.string_up(set);
        let hz = now.hz.at_least(LOWEST).at_most(0.2 * self.rate);
        self.period = self.rate / hz;
        self.stages = self.stages_for(hz, set.stiffness);
        self.stage_goal = self.design_stiffness(hz, set.stiffness);
        self.stage_delay = self.stage_goal;
        self.designed_at = hz;
        self.changed = true;
        self.pickup.snap(set, self.period);
        self.contact.snap(set, hz);
        self.body.snap(set);
        self.fresh = true;
        self.tick(now, set);

        let losses = Losses::at(now, hz, set, 0.0);
        let note = Note {
            hz,
            velocity,
            rate: self.rate,
            losses,
            coupled: self.couple * hz,
            together: self.together(hz),
        };
        let heard = self.wood.fit(set, hz);
        self.others.iter_mut().for_each(Exciter::stop);
        self.scattered = set.scatter > 0.0 && self.strings > 1 && set.exciter <= STRIKE;
        if self.scattered {
            self.players(now, set, note, &heard);
        } else {
            self.exciter.start(now, set, note, &heard, &mut self.rng);
        }
        self.wood.level_out(self.exciter.heard);
        self.energy = self.exciter.expected.powi(2);
        self.touch.start(set.harmonic, self.period, self.rate);
        self.body.knock(set.knock * velocity, now.hardness);
    }

    /// Each string has a player of its own: none plucks quite when, where and how the
    /// others do.
    fn players(&mut self, now: &Now, set: &Settings, note: Note, heard: &[f32; PARTIALS]) {
        let wait: V = std::array::from_fn(|_| self.rng.unit());
        let first = wait[..self.strings].iter().fold(1.0f32, |a, b| a.min(*b));
        let all = std::iter::once(&mut self.exciter).chain(&mut self.others);
        for (player, wait) in all.zip(wait).take(self.strings) {
            let own = Now {
                position: (now.position * (1.0 + 0.15 * self.rng.bipolar())).at_most(0.5),
                hardness: (now.hardness + 0.05 * self.rng.bipolar())
                    .at_least(0.0)
                    .at_most(1.0),
                ..*now
            };
            player.start(&own, set, note, heard, &mut self.rng);
            // Whole periods later, or nearly: fundamentals that met as they happen to
            // would make one note half as loud as the next.
            let late = (wait - first) * set.scatter * self.rate / self.period;
            let off = 0.05 * self.rng.bipolar();
            player.wait(((late + 0.5).floor() + off).at_least(0.0) * self.period);
        }
    }

    /// The next `n` frames of what sets the strings off: what is heard of it at once,
    /// and what each string gets.
    fn pluck(&mut self, n: usize, force: &mut [f32; TICK], pull: &mut [f32x4; TICK]) {
        if !self.scattered {
            if self.exciter.running() {
                self.exciter.fill(&mut force[..n], &mut self.rng);
            }
            let share = f32x4::from_array(self.share);
            for (pull, force) in pull.iter_mut().zip(force) {
                *pull = share * f32x4::splat(*force);
            }
            return;
        }
        let all = std::iter::once(&mut self.exciter).chain(&mut self.others);
        for (k, player) in all.enumerate().filter(|(_, p)| p.running()) {
            let mut own = [0.0f32; TICK];
            player.fill(&mut own[..n], &mut self.rng);
            let (share, bridge) = (self.share[k], self.bridge[k]);
            for i in 0..n {
                pull[i][k] = share * own[i];
                force[i] += share * bridge * own[i];
            }
        }
    }

    fn plucking(&self) -> bool {
        self.exciter.running() || self.others.iter().any(Exciter::running)
    }

    fn note_off(&mut self, set: &Settings) {
        let hz = self.rate / self.period;
        self.damper_goal = if hz > set.free_above { 0.0 } else { 1.0 };
        self.settled = false;
        if set.release_noise > 0.0 && !self.asleep {
            self.exciter.scrape(set.release_noise);
            self.body.knock(0.35 * set.release_noise, 0.6);
        }
    }

    /// Runs the string that sounds a little further, into a buffer that fades it
    /// out under the new note: as a finger or a damper would stop it.
    fn fade_out_last_note(&mut self) {
        let ran_out = self.tail_at >= self.tail_end;
        if self.asleep && ran_out {
            return;
        }
        let len = self.tail.len();
        let left = self.tail_end - self.tail_at.min(self.tail_end);
        let mut tail = std::mem::take(&mut self.tail);
        // What is left of an even older tail goes on in this one.
        tail.copy_within(self.tail_end - left..self.tail_end, 0);
        tail[left..].fill([0.0; 2]);
        self.tail_end = 0;
        if !self.asleep {
            // As it is now, whatever it was about to do.
            self.hold();
            let mut done = 0;
            while done < len {
                let n = TICK.min(len - done);
                let (mut mid, mut side) = ([0.0; TICK], [0.0; TICK]);
                let mut force = [0.0; TICK];
                let mut pull = [f32x4::splat(0.0); TICK];
                self.pluck(n, &mut force, &mut pull);
                self.string(n, &force, &pull, &mut mid, &mut side);
                side = side.map(|s| s * self.width);
                for i in 0..n {
                    let part = (done + i) as f32 / len as f32;
                    let c = sin_cycle(0.25 + 0.25 * part);
                    let fade = c * c;
                    let [m, s] = &mut tail[done + i];
                    // (Notes a few frames apart would add up without end.)
                    *m = (*m + mid[i] * fade).at_least(-4.0).at_most(4.0);
                    *s = (*s + side[i] * fade).at_least(-4.0).at_most(4.0);
                }
                done += n;
            }
        }
        self.tail = tail;
        (self.tail_at, self.tail_end) = (0, len);
    }

    /// Stops all glides where they are.
    fn hold(&mut self) {
        self.delay_step = [0.0; 4];
        self.fine_step = [0.0; 4];
        self.gain_step = 0.0;
        self.pole_step = 0.0;
        self.couple_step = 0.0;
        self.bend_step = 0.0;
        self.width_step = 0.0;
        self.pickup.delay_step = 0.0;
        self.pickup.amount_step = 0.0;
    }

    /// Which lanes are strings and what they hear of each other.
    fn string_up(&mut self, set: &Settings) {
        self.strings = set.strings.max(1).min(4);
        // Hammers and fingers never hit two strings quite alike.
        const UNEVEN: V = [1.0, 0.94, 1.05, 0.97];
        let lanes = self.strings;
        if lanes == 1 {
            // Up and down, which the bridge takes, and sideways, which it nearly
            // does not. The pluck is at an angle to both.
            self.bridge = [0.976, 0.217, 0.0, 0.0];
            self.share = [0.87, 0.5, 0.0, 0.0];
        } else {
            let part = 1.0 / (lanes as f32).sqrt();
            self.bridge = each(|k| if k < lanes { part } else { 0.0 });
            self.share = each(|k| self.bridge[k] * UNEVEN[k]);
        }
        let heard = (0..4).map(|k| self.share[k] * self.bridge[k]).sum::<f32>();
        self.share = self.share.map(|s| s / heard);
    }

    /// The tuning of the lanes against each other, in cents.
    fn tune_strings(&mut self, set: &Settings, fresh: bool) {
        // Not evenly apart, so that the beats do not fall into step.
        let cents: V = match self.strings {
            1 => [0.0, 0.7, 0.0, 0.0],
            2 => [-0.5, 0.5, 0.0, 0.0],
            3 => [-0.93, 0.13, 0.8, 0.0],
            _ => [-0.9, 0.33, 0.95, -0.38],
        };
        let spread = if self.strings == 1 { 1.0 } else { set.spread };
        self.ratio_goal = cents.map(|c| exp2(-c * spread / 1200.0));
        if fresh {
            self.ratio = self.ratio_goal;
        }
        let pan: V = match self.strings {
            1 => [0.0, 0.9, 0.0, 0.0],
            2 => [0.6, -0.6, 0.0, 0.0],
            3 => [0.6, 0.0, -0.6, 0.0],
            _ => [0.6, -0.25, -0.6, 0.25],
        };
        self.side = each(|k| self.bridge[k] * pan[k]);
    }

    /// The mean power of the strings' sum over a tenth of a second as they drift
    /// apart, of what it is while they agree.
    fn together(&self, hz: f32) -> f32 {
        const LOOKS: usize = 8;
        let mut power = 0.0;
        for look in 0..LOOKS {
            let cycles = 0.1 * hz * (look as f32 + 0.5) / LOOKS as f32;
            let (mut re, mut im) = (0.0, 0.0);
            for k in 0..4 {
                let part = self.share[k] * self.bridge[k];
                let phase = cycles * (1.0 / self.ratio[k] - 1.0);
                re += part * sin_cycle(phase + 0.25);
                im += part * sin_cycle(phase);
            }
            power += re * re + im * im;
        }
        power / LOOKS as f32
    }

    /// How many all-passes the stiffness gets: as many as leave half the period
    /// to the delay line.
    fn stages_for(&self, hz: f32, stiffness: f32) -> usize {
        if stiffness <= 0.0 {
            return 0;
        }
        // Eight do for a guitar's faint stretch, a piano's needs more.
        let most = if stiffness > 0.5 { 16 } else { 8 };
        let fit = match self.rate / hz {
            p if p > 100.0 => 16,
            p if p > 50.0 => 8,
            p if p > 26.0 => 4,
            p if p > 14.0 => 2,
            _ => 0,
        };
        fit.min(most)
    }

    /// Finds the all-passes that stretch the partials as a stiff string does:
    /// `f(n) = n f1 sqrt((1 + B n^2) / (1 + B))`. All stages are alike; exact at
    /// one high partial, they are close below it. Returns the DC delay of a stage.
    fn design_stiffness(&self, hz: f32, stiffness: f32) -> f32 {
        if self.stages == 0 || stiffness <= 0.0 {
            return 1.0;
        }
        let b = inharmonicity(hz, stiffness);
        let stretched = |n: f32| n * hz * ((1.0 + b * n * n) / (1.0 + b)).sqrt();
        let mut n = (3_000.0 / hz).at_least(6.0).at_most(28.0).floor();
        while n > 2.0 && stretched(n) > 0.25 * self.rate {
            n -= 1.0;
        }
        let period = self.rate / hz;
        // How much sooner that partial must be round than the first.
        let sooner = period - n * self.rate / stretched(n);
        let stages = self.stages as f32;
        let (w1, wn) = (TAU * hz / self.rate, TAU * stretched(n) / self.rate);
        let (t1, tn) = ((0.5 * w1).tan(), (0.5 * wn).tan());
        let gives = |m: f32| stages * 2.0 * ((m * t1).atan() / w1 - (m * tn).atan() / wn);
        // The most that fits: the delay line keeps a few frames.
        let most = ((period - 8.0) / stages - 1.0).at_least(1.0).at_most(200.0);
        let (mut low, mut high) = (1.0, most);
        for _ in 0..18 {
            let mid = 0.5 * (low + high);
            if gives(mid) < sooner {
                low = mid;
            } else {
                high = mid;
            }
        }
        0.5 * (low + high)
    }

    /// Looks at the controls and works out where the loop goes in the next
    /// [`TICK`] frames.
    fn tick(&mut self, now: &Now, set: &Settings) {
        self.tick_left = TICK;
        if self.asleep {
            return;
        }
        let frames = TICK as f32;
        let hz = now.hz.at_least(LOWEST).at_most(0.2 * self.rate);

        // The string is shortened or stretched at most this fast, a frame a
        // frame: a jump becomes a very quick slide, as under a finger.
        const FASTEST: f32 = 0.4;
        let goal = self.rate / hz;
        let fresh = std::mem::replace(&mut self.fresh, false);
        let glide = (goal - self.period) * self.follow;
        if fresh || (goal - self.period).abs() < 1e-4 * goal.at_most(100.0) {
            self.period = goal;
        } else {
            self.period += glide.at_least(-FASTEST * frames).at_most(FASTEST * frames);
        }
        let hz = self.rate / self.period;

        let changed = std::mem::replace(&mut self.changed, false);
        // A held note whose controls rest: everything is where it should be.
        let looked_at = (goal, now.damping, now.mute, self.tension * self.energy);
        let was = std::mem::replace(&mut self.looked_at, looked_at);
        let resting = self.motion == STILL
            && self.settled
            && was.0 == looked_at.0
            && was.1 == looked_at.1
            && was.2 == looked_at.2
            // (A hundredth of a cent.)
            && (was.3 - looked_at.3).abs() < 1.5e-5;
        if resting && !changed && !fresh {
            self.looked_at.3 = was.3;
            return;
        }
        if changed {
            self.tune_strings(set, fresh);
        }
        if self.ratio != self.ratio_goal {
            for (ratio, goal) in self.ratio.iter_mut().zip(self.ratio_goal) {
                let to_go = goal - *ratio;
                *ratio += if to_go.abs() < 1e-6 {
                    to_go
                } else {
                    self.landing * to_go
                };
            }
        }
        self.tension += if fresh || (set.tension - self.tension).abs() < 1e-4 {
            set.tension - self.tension
        } else {
            self.landing * (set.tension - self.tension)
        };
        self.width_step = glide_to(&mut self.width, set.width, fresh);
        self.pickup.tick(set, self.period);
        self.body.tick(set);
        self.touch.tick();
        self.damper += self.landing * (self.damper_goal - self.damper);
        if (self.damper - self.damper_goal).abs() < 1e-3 {
            self.damper = self.damper_goal;
        }

        // Losses. A new setting comes in over some milliseconds: the wave would
        // step where it changed.
        let key = (hz, now.damping, now.mute, self.damper);
        let close = |a: f32, b: f32| (a - b).abs() <= 1e-3 * b.abs();
        let was = self.losses_at;
        let same =
            close(was.0, key.0) && was.1 == key.1 && was.2 == key.2 && (was.3 - key.3).abs() < 1e-3;
        let (mut gain, mut pole, mut couple) = (self.gain, self.pole, self.couple);
        if changed || fresh || !same || !self.lossy {
            self.losses_at = key;
            let goal = Losses::at(now, hz, set, self.damper);
            let tight = 0.012 * set.coupling * (220.0 / hz).at_least(0.1).at_most(4.0).sqrt();
            let part = if fresh { 1.0 } else { self.landing };
            let losses = &mut self.losses;
            losses.low += part * (goal.low - losses.low);
            losses.high += part * (goal.high - losses.high);
            couple += part * (tight - couple);
            self.lossy = close(losses.low, goal.low)
                && close(losses.high, goal.high)
                && (couple - tight).abs() < 1e-6;
            if self.lossy {
                (self.losses, couple) = (goal, tight);
            }
            (gain, pole) = self.losses.filter(hz, self.rate);
            self.drive = self.losses.drive(hz);
            self.slow_coef = kit::one_pole(0.25 * hz, self.rate);
        }

        // Stiffness follows a long slide, slowly.
        if self.stages > 0 && (hz > 1.12 * self.designed_at || hz < 0.89 * self.designed_at) {
            self.designed_at = hz;
            self.stage_goal = self.design_stiffness(hz, set.stiffness);
        }
        let toward = self.stage_goal - self.stage_delay;
        if toward != 0.0 {
            let most = 0.05 * self.stage_delay;
            self.stage_delay += toward.at_least(-most).at_most(most);
        }

        // The pitch: what is left of the period after the filters is the delay.
        self.delays(pole, fresh);

        let bend = (1.0 - self.stage_delay) / (1.0 + self.stage_delay);
        self.gain_step = ramp(&mut self.gain, gain, fresh);
        self.pole_step = ramp(&mut self.pole, pole, fresh);
        self.couple_step = ramp(&mut self.couple, couple, fresh);
        self.bend_step = ramp(&mut self.bend, bend, fresh);
        let whole = self.delay_step == [0.0; 4] && self.delay.iter().all(|d| *d == d.trunc());
        let still = self.gain_step == 0.0
            && self.pole_step == 0.0
            && self.couple_step == 0.0
            && self.bend_step == 0.0
            && self.fine_step == [0.0; 4];
        self.whole = self.delay.map(|d| d as usize);
        self.settled = self.damper == self.damper_goal
            && self.lossy
            && self.ratio == self.ratio_goal
            && self.tension == set.tension
            && self.stage_delay == self.stage_goal
            && self.period == goal
            && !self.contact.on
            && self.touch.amount == 0.0
            && self.width == set.width
            && self.pickup.rests()
            && self.body.rests(set);
        self.motion = match (whole, still) {
            (true, true) => STILL,
            (true, false) => GLIDE,
            _ => SLIDE,
        };
        self.contact
            .tick(set, self.period, hz, self.bridge, &self.wave, self.at);
    }

    fn delays(&mut self, pole: f32, fresh: bool) {
        // A string pulled far is tighter, so it starts sharp.
        let tight = 1.0 - self.tension * 0.35 * self.energy.at_most(0.4);
        // Lying on a bridge a part of the time makes it a little shorter; this
        // makes up for it.
        let period = self.period * tight * self.contact.lengthens();
        let at = self.filters_at;
        let fits = (at.0 / period - 1.0).abs() < 0.004
            && at.1 == pole
            && at.2 == self.stage_delay
            && self.filters > 0.0;
        if !fits {
            self.filters_at = (period, pole, self.stage_delay);
            self.filters = self.filter_delay(period, pole);
        }
        let mut delay = self.ratio.map(|r| period * r - self.filters);
        while self.stages > 0 && delay.iter().any(|d| *d < 4.0) {
            self.drop_stages();
            self.filters_at = (period, pole, self.stage_delay);
            self.filters = self.filter_delay(period, pole);
            delay = self.ratio.map(|r| period * r - self.filters);
        }
        let w = TAU / period;
        // The line is read at a whole number of frames, without loss, and an
        // all-pass does the rest (0.5 to 1.7 frames). While the pitch moves the
        // reading point moves and the all-pass stands still. When it has come to
        // rest, or drifts, the reading point goes over to a whole number again.
        let moved = (delay[0] - self.delay[0] - self.rest[0]).abs();
        self.calm = if moved > 0.004 { 0 } else { self.calm + 1 };
        let calm = self.calm > 40;
        for k in 0..4 {
            let all = delay[k].at_least(2.5).at_most((self.wave.len() - 4) as f32);
            let from = self.delay[k];
            let (least, most) = ((all - 1.7).at_least(2.0), (all - 0.5).at_least(2.0));
            let goal = (all - 0.6).floor().at_least(2.0);
            let inside = from >= least && from <= most;
            let to = if fresh {
                goal
            } else if inside && calm && from == from.trunc() {
                from
            } else if calm {
                // (A step so small that nobody hears it.)
                const STEP: f32 = 0.06;
                if (goal - from).abs() <= STEP {
                    goal
                } else {
                    from + (goal - from).at_least(-STEP).at_most(STEP)
                }
            } else {
                all - self.rest[k]
            };
            let to = to.at_least(least).at_most(most);
            self.rest[k] = all - to;
            let fine = all_pass_for(all - to, w);
            self.delay_step[k] = ramp(&mut self.delay[k], to, fresh);
            self.fine_step[k] = ramp(&mut self.fine[k], fine, fresh);
        }
    }

    /// The delay of the damping filter and the stiffness chain at the
    /// fundamental, in frames.
    fn filter_delay(&self, period: f32, pole: f32) -> f32 {
        let w = TAU / period;
        let damping = (pole * w.sin()).atan2(1.0 - pole * w.cos()) / w;
        let stage = 2.0 * (self.stage_delay * (0.5 * w).tan()).atan() / w;
        damping + self.stages as f32 * (1.0 + stage)
    }

    /// Halves the stiffness chain when the string has become too short for it.
    /// The wave in the half that stays is where it was; the delay line grows by
    /// the half that goes.
    fn drop_stages(&mut self) {
        let gone = self.stages - self.stages / 2;
        for row in &mut self.chain {
            row.copy_within(gone.., 0);
        }
        self.stages -= gone;
        self.fine_x = self.chain[0][0];
        self.fine_y = self.chain[0][0];
        for d in &mut self.delay {
            *d += gone as f32 * (1.0 + self.stage_delay);
        }
        if self.stages == 0 {
            (self.stage_delay, self.stage_goal) = (1.0, 1.0);
        }
    }

    /// `out.len()` frames, at most what is left of the tick.
    fn run(&mut self, input: Option<&[f32]>, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(TICK);
        let (mut mid, mut side) = ([0.0f32; TICK], [0.0f32; TICK]);
        if self.asleep {
            let awake = input.is_some_and(|x| x.iter().any(|x| x.abs() > SILENT));
            let body = self.body.sounds() || self.wood.sounds();
            if !awake && !body && self.tail_at >= self.tail_end {
                self.dc.reset();
                left.fill(0.0);
                right.fill(0.0);
                return;
            }
            if awake {
                self.asleep = false;
                self.fresh = true;
                self.quiet = 0;
                // From the next tick on, with coefficients.
                self.tick_left = n;
                self.slow = input.map_or(0.0, |x| x[n - 1]);
            }
        } else {
            let mut force = [0.0f32; TICK];
            let mut pull = [f32x4::splat(0.0); TICK];
            self.pluck(n, &mut force, &mut pull);
            if let Some(input) = input {
                // A sound at the string's own pitch would pile up without end in
                // one that rings for long: the louder it is, the less is let in.
                let full = self.energy * (0.33 / (LEVEL * LEVEL));
                let full = full * full;
                let step = (1.0 / (1.0 + full * full) - self.let_in) / n as f32;
                let share = f32x4::from_array(self.share);
                for ((f, pull), x) in force.iter_mut().zip(&mut pull).zip(input) {
                    // The loop loses next to nothing at 0 Hz, where a string has
                    // no mode: a constant would pile up too.
                    self.slow += self.slow_coef * (x - self.slow);
                    self.let_in += step;
                    let push = (x - self.slow) * self.drive * self.let_in;
                    *f += push;
                    *pull = if self.scattered {
                        *pull + share * f32x4::splat(push)
                    } else {
                        share * f32x4::splat(*f)
                    };
                }
            }
            self.string(n, &force, &pull, &mut mid, &mut side);

            let (mut peak, mut power) = (0.0f32, 0.0f32);
            // (Strings that beat may cancel in the middle and still sound.)
            for (x, y) in mid[..n].iter().zip(&side) {
                peak = (x.abs() + y.abs()).at_least(peak);
                power += x * x;
            }
            for side in &mut side[..n] {
                self.width += self.width_step;
                *side *= self.width;
            }
            let power = power / n as f32;
            let slow = n as f32 / (0.03 * self.rate);
            self.energy += slow * (power - self.energy);
            self.quiet = if peak > SILENT || self.plucking() {
                0
            } else {
                self.quiet + n
            };
            if self.quiet as f32 > 2.0 * self.period {
                self.still_string();
                self.pickup.reset();
                self.asleep = true;
            }
        }
        let rest = &self.tail[self.tail_at.min(self.tail_end)..self.tail_end];
        for ((mid, side), [m, s]) in mid[..n].iter_mut().zip(&mut side).zip(rest) {
            *mid += m;
            *side += s;
        }
        self.tail_at = (self.tail_at + n).min(self.tail_end);
        for x in &mut mid[..n] {
            *x = self.dc.next(*x);
        }
        if self.wood.on {
            self.wood
                .run(&mut self.body, &mid[..n], &side[..n], left, right);
        } else {
            self.body.run(&mid[..n], &side[..n], left, right);
        }
    }

    /// `n` frames of the string and the pickup over it: what the bridge hears of
    /// all strings, and the difference between the sides.
    fn string(
        &mut self,
        n: usize,
        force: &[f32; TICK],
        pull: &[f32x4; TICK],
        mid: &mut [f32; TICK],
        side: &mut [f32; TICK],
    ) {
        let touched = self.touch.amount > 0.0 || self.contact.on;
        match (self.motion, touched) {
            (STILL, false) => self.travel::<STILL, false>(n, force, pull, mid, side),
            (GLIDE, false) => self.travel::<GLIDE, false>(n, force, pull, mid, side),
            (_, false) => self.travel::<SLIDE, false>(n, force, pull, mid, side),
            (STILL, true) => self.travel::<STILL, true>(n, force, pull, mid, side),
            (GLIDE, true) => self.travel::<GLIDE, true>(n, force, pull, mid, side),
            (_, true) => self.travel::<SLIDE, true>(n, force, pull, mid, side),
        }
        self.pickup.run(&mut mid[..n], &mut side[..n]);
    }

    /// The loop. `MOTION`: [`STILL`], [`GLIDE`] or [`SLIDE`]. `TOUCHED`: something
    /// touches the string on its way.
    #[inline(never)]
    fn travel<const MOTION: u8, const TOUCHED: bool>(
        &mut self,
        n: usize,
        force: &[f32; TICK],
        pull: &[f32x4; TICK],
        mid: &mut [f32; TICK],
        side: &mut [f32; TICK],
    ) {
        let wave = &mut self.wave[..];
        if wave.is_empty() {
            return;
        }
        let mask = wave.len() - 1;
        let stages = self.stages.min(STAGES);
        let [c0, c1, c2] = &mut self.chain;
        let (mut new, mut last, mut before) = (c0, c1, c2);
        let load = f32x4::from_array;
        let (mut delay, delay_step) = (load(self.delay), load(self.delay_step));
        let (mut fine, fine_step) = (load(self.fine), load(self.fine_step));
        let (mut gain, gain_step) = (f32x4::splat(self.gain), f32x4::splat(self.gain_step));
        let (mut pole, pole_step) = (f32x4::splat(self.pole), f32x4::splat(self.pole_step));
        let (mut couple, couple_step) = (self.couple, self.couple_step);
        let (mut bend, bend_step) = (f32x4::splat(self.bend), f32x4::splat(self.bend_step));
        let (mut fine_x, mut fine_y) = (self.fine_x, self.fine_y);
        let mut low = last[0];
        let (bridge, sides) = (load(self.bridge), load(self.side));
        let whole = self.whole;
        let mut at = self.at;
        for i in 0..n.min(TICK) {
            if MOTION != STILL {
                fine += fine_step;
                gain += gain_step;
                pole += pole_step;
                couple += couple_step;
                bend += bend_step;
            }
            // One round trip ago.
            let read = if MOTION == SLIDE {
                delay += delay_step;
                let d = delay.to_array();
                let i = [d[0] as usize, d[1] as usize, d[2] as usize, d[3] as usize];
                let f = delay - load([i[0] as f32, i[1] as f32, i[2] as f32, i[3] as f32]);
                let from = at.wrapping_add(1);
                let (ym, y0) = (rows(wave, from, i), rows(wave, from.wrapping_sub(1), i));
                let (y1, y2) = (
                    rows(wave, from.wrapping_sub(2), i),
                    rows(wave, from.wrapping_sub(3), i),
                );
                // Lagrange through four frames.
                let (up, down, far) = (f + 1.0, f - 1.0, f - 2.0);
                f * down * (up * y2 - far * ym) * (1.0 / 6.0)
                    + up * far * (down * y0 - f * y1) * 0.5
            } else {
                rows(wave, at, whole)
            };
            // The part of a frame the line cannot do.
            let tuned = (fine * read + fine_x) - fine * fine_y;
            fine_x = read;
            fine_y = tuned;
            // Losses.
            low = gain * tuned + pole * low;
            new[0] = low;
            // Stiffness. Each stage reads what the one before it gave a frame ago,
            // so they all run at once; that frame is part of the delay.
            for j in 0..stages {
                new[j + 1] = bend * (last[j] - last[j + 1]) + before[j];
            }
            let here = new[stages];
            (new, last, before) = (before, new, last);

            let heard = total(bridge * here);
            let mut go = here - bridge * (couple * heard) + pull[i];
            if TOUCHED {
                go = self.contact.press(go, wave, at, mask);
                go = self.touch.press(go, wave, at, mask);
            }
            wave[at & mask] = go;
            at = at.wrapping_add(1) & mask;
            // Heard as it sets out, so a stroke sounds at once and not a round trip
            // later.
            mid[i] = heard + force[i];
            side[i] = total(sides * go);
        }
        self.at = at;
        self.written = self.written.saturating_add(n);
        (self.fine_x, self.fine_y) = (fine_x, fine_y);
        // The rows in the order the next call takes them.
        self.chain.rotate_right(n % 3);
        if MOTION != STILL {
            self.fine = fine.to_array();
            (self.gain, self.pole) = (gain[0], pole[0]);
            (self.couple, self.bend) = (couple, bend[0]);
        }
        if MOTION == SLIDE {
            self.delay = delay.to_array();
        }
    }

    /// Once a block: nothing that is no number, and no denormals, stay.
    fn rest(&mut self) {
        let sane = self.energy.is_finite() && self.energy < 1e6;
        if !sane {
            self.reset();
        }
        self.body.flush();
    }
}

/// What each string's wave was `back` frames before `at`. (Strings that agree
/// are read at the same place: one row.)
#[inline(always)]
fn rows(wave: &[f32x4], at: usize, back: [usize; 4]) -> f32x4 {
    let mask = wave.len() - 1;
    let row = |k: usize| at.wrapping_sub(back[k]) & mask;
    if back[0] == back[1] && back[0] == back[2] && back[0] == back[3] {
        return wave[row(0)];
    }
    f32x4::from_array([
        wave[row(0)][0],
        wave[row(1)][1],
        wave[row(2)][2],
        wave[row(3)][3],
    ])
}

/// The step a frame that takes `value` to `goal` in a tick; it jumps there when
/// that is all but the same, or when nothing sounds.
fn ramp(value: &mut f32, goal: f32, jump: bool) -> f32 {
    if jump || (goal - *value).abs() <= 1e-6 * goal.abs() {
        *value = goal;
        0.0
    } else {
        (goal - *value) / TICK as f32
    }
}

/// The step a frame of an output level that follows its setting over some ticks.
fn glide_to(value: &mut f32, goal: f32, jump: bool) -> f32 {
    if jump || (goal - *value).abs() < 1e-4 {
        *value = goal;
        0.0
    } else {
        (goal - *value) * (0.04 / TICK as f32)
    }
}

/// The inharmonicity `B` of the string at `hz`: a piano's shape over the keys,
/// more of it in the treble, where strings are short, and in the lowest bass,
/// where they are thick.
fn inharmonicity(hz: f32, stiffness: f32) -> f32 {
    let shape = (hz / 220.0).powf(1.4) + 0.4 * (55.0 / hz).powf(1.2);
    let at_a3 = 10f32.powf(-5.5 + 3.0 * stiffness);
    (at_a3 * shape).at_most(0.03)
}

/// The coefficient of an all-pass with a phase delay of `frames` at `w` radians
/// a frame.
fn all_pass_for(frames: f32, w: f32) -> f32 {
    let tan = |x: f32| x * (15.0 - x * x) / (15.0 - 6.0 * x * x);
    let m = tan(0.5 * frames * w) / tan(0.5 * w);
    (1.0 - m) / (1.0 + m)
}

/// How fast the string fades: one over the time to -60 dB, at the fundamental
/// and at [`HIGHS`].
#[derive(Clone, Copy, Debug)]
struct Losses {
    low: f32,
    high: f32,
}

impl Losses {
    fn at(now: &Now, hz: f32, set: &Settings, damper: f32) -> Losses {
        let low = (hz / 220.0).powf(set.decay_key) / set.decay;
        let high = low * exp2(6.0 * now.damping);
        // The palm on the bridge: the highs go in a few hundredths of a second,
        // the fundamental in a few tenths.
        let palm = now.mute * now.mute;
        let (palm_low, palm_high) = (palm * 6.5, palm * 45.0 + 12.0 * now.mute);
        // A damper takes longer to stop a thick string.
        let felt = damper / (set.release * (220.0 / hz).at_least(0.2).at_most(5.0).powf(0.4));
        Losses {
            low: low + palm_low + felt,
            high: high + palm_high + 3.0 * felt,
        }
    }

    /// The gain and the pole of `y = gain x + pole y`, which loses that much in a
    /// round trip.
    fn filter(&self, hz: f32, rate: f32) -> (f32, f32) {
        // 1 - g^2 for the loss `g` of a round trip at a decay rate.
        let lost = |per_second: f32| -(-13.815_511 * per_second / hz).exp_m1();
        let top = HIGHS.max(2.0 * hz).min(0.45 * rate);
        // 1 - cos w, without cancellation.
        let bend = |f: f32| 2.0 * (PI * f / rate).sin().powi(2);
        let (u1, uh) = (bend(hz), bend(top));
        let lost_low = lost(self.low).at_least(1e-6);
        // R: how much weaker (as a power) the top comes back than the
        // fundamental; k = (1 - p)^2 / 2p.
        let more = lost(self.high - self.low).at_least(1e-6);
        let k = ((1.0 - more) * uh - u1) / more;
        // Beyond this the pole alone would take more than the fundamental may
        // lose, and the loop would have to amplify.
        let least = u1 * (1.0 - lost_low) / lost_low;
        let k = k.max(least).at_least(1e-6);
        let open = 2.0 * k / ((k * k + 2.0 * k).sqrt() + k); // 1 - p
        let pole = 1.0 - open;
        let through = (open * open + 2.0 * pole * u1).sqrt(); // open / |H(w1)|
        let gain = ((1.0 - lost_low).sqrt() * through).min(open * 0.999_999);
        (gain, pole)
    }

    /// What an outside sound is scaled by, so that noise comes out of the string
    /// about as loud as it went in.
    fn drive(&self, hz: f32) -> f32 {
        let lost = -(-13.815_511 * (0.6 * self.low + 0.05 * self.high) / hz).exp_m1();
        lost.sqrt()
    }

    /// Nepers a second at `f`.
    fn rate_at(&self, f: f32, hz: f32) -> f32 {
        let span = (HIGHS * HIGHS - hz * hz).max(hz * hz);
        let up = ((f * f - hz * hz) / span).at_least(0.0);
        6.907_755 * (self.low + (self.high - self.low) * up)
    }
}

// ---------------------------------------------------------------------------
// What sets the string off

/// A note as the exciter needs it.
#[derive(Clone, Copy)]
struct Note {
    hz: f32,
    velocity: f32,
    rate: f32,
    losses: Losses,
    /// How much of the wave the bridge takes a second.
    coupled: f32,
    /// How much of the strings' power their beating leaves over the first tenth
    /// of a second.
    together: f32,
}

/// The steps the hammer's touch is worked out in.
const TOUCH_STEPS: usize = 144;

struct Exciter {
    rate: f32,
    kind: usize,
    /// Frames since the note started, and when the last of it is over.
    clock: f32,
    end: f32,
    level: f32,
    /// The level the string is about to have (RMS), and what the body makes of its
    /// power.
    expected: f32,
    heard: f32,
    /// In frames: the period, the way to the near end of the string and back,
    /// and how long the finger or the pick takes to let go.
    period: f32,
    near: f32,
    width: f32,
    position: f32,
    /// The harmonic played, and how much of the others the finger on it stops at
    /// once.
    harmonic: usize,
    pure: f32,
    /// What the hammer's force adds up to, a step at a time.
    pushed: [f32; TOUCH_STEPS + 1],
    steps_per_frame: f32,
    noise: Noise,
}

/// A burst of filtered noise: the pick's scrape, the finger's skin.
#[derive(Clone, Copy, Default)]
struct Noise {
    level: f32,
    clock: f32,
    length: f32,
    /// Two one-poles: what is above the one and below the other is heard.
    coef: f32,
    floor: f32,
    y: [f32; 2],
}

impl Exciter {
    fn new(rate: f32) -> Exciter {
        Exciter {
            rate,
            kind: PLUCK,
            clock: 0.0,
            end: 0.0,
            level: 0.0,
            expected: 0.0,
            heard: 1.0,
            period: 100.0,
            near: 10.0,
            width: 10.0,
            position: 0.1,
            harmonic: 1,
            pure: 0.0,
            pushed: [0.0; TOUCH_STEPS + 1],
            steps_per_frame: 1.0,
            noise: Noise::default(),
        }
    }

    fn running(&self) -> bool {
        self.clock < self.end || self.noise.clock < self.noise.length
    }

    fn stop(&mut self) {
        self.end = 0.0;
        self.noise.length = 0.0;
    }

    /// Not yet: `frames` later.
    fn wait(&mut self, frames: f32) {
        self.clock -= frames;
        self.noise.clock -= frames;
    }

    /// `heard`: what the ear gets of each partial's power through the body.
    fn start(
        &mut self,
        now: &Now,
        set: &Settings,
        note: Note,
        heard: &[f32; PARTIALS],
        rng: &mut Rng,
    ) {
        self.stop();
        self.expected = 0.0;
        self.kind = set.exciter;
        if set.exciter > STRIKE {
            return;
        }
        // No two strokes are the same.
        let position = now.position * (1.0 + 0.03 * rng.bipolar());
        self.position = position;
        self.period = note.rate / note.hz;
        self.near = position * self.period;
        self.clock = 0.0;
        self.harmonic = set.harmonic.max(1);
        self.pure = if self.harmonic > 1 { 0.7 } else { 0.0 };
        let v = note.velocity.at_least(0.01);
        let harder = 3.0 * set.vel_hardness * v.log2(); // in octaves of speed
        let mut spectrum = [0.0f32; PARTIALS];
        let (longest, crest);
        if set.exciter == PLUCK {
            // A fingertip lets go over milliseconds, a nail in a few tenths of
            // one, a pick at once; quicker when it pulls harder, and slower on
            // the thicker strings.
            let seconds = 0.002_6
                * (0.03f32).powf(now.hardness)
                * exp2(-0.45 * harder)
                * (220.0 / note.hz).powf(0.45);
            let seconds = seconds.at_least(7e-5).min(0.45 / note.hz);
            self.width = seconds * note.rate;
            for (i, a) in spectrum.iter_mut().enumerate() {
                let n = (i + 1) as f32;
                let x = n * note.hz * seconds;
                let below = 1.0 - 4.0 * x * x;
                let edge = if below.abs() < 1e-3 {
                    0.25 * PI
                } else {
                    (PI * x).cos() / below
                };
                *a = 2.0 / (PI * n) * (PI * n * position).sin() * edge;
            }
            longest = self.period + self.width;
            // A finger wider than the way to the end and back rounds the peak off.
            crest = (1.0 - position) * sin_cycle(0.25 * (self.near / self.width).at_most(1.0));
        } else {
            let hammer = Hammer::at(note.hz, now.hardness, harder);
            let step = hammer.strike(note.hz, position, &mut self.pushed);
            self.steps_per_frame = 1.0 / (step * note.rate);
            pulse_spectrum(&self.pushed, step * note.hz, &mut spectrum);
            for (i, a) in spectrum.iter_mut().enumerate() {
                *a *= 2.0 * note.hz * (PI * (i + 1) as f32 * position).sin();
            }
            longest = self.near + TOUCH_STEPS as f32 / self.steps_per_frame;
            // The force less its reflection, which is on its heels in the treble:
            // less than a step behind it.
            let behind = position / (note.hz * step);
            let (whole, part) = (behind as usize, behind.fract());
            let force = |i: usize| self.pushed[i + 1] - self.pushed[i];
            let back = |i: usize, steps: usize| i.checked_sub(steps).map_or(0.0, force);
            let most = (0..TOUCH_STEPS)
                .map(|i| force(i) - (1.0 - part) * back(i, whole) - part * back(i, whole + 1))
                .fold(0.0f32, |m, f| m.max(f.abs()));
            // One that stays on for some swings bends the string all that while.
            let pressed = position * (0..TOUCH_STEPS).map(force).fold(0.0, f32::max);
            crest = most.max(pressed) / step;
        }
        let round = (self.harmonic - 1) as f32 / self.harmonic as f32;
        self.end = longest + round * self.period + 1.0;

        // How loud the string will be, from its partials and how fast they fade.
        let (mut power, mut through) = (0.0, 0.0);
        for (i, a) in spectrum.iter().enumerate() {
            let n = i + 1;
            let f = n as f32 * note.hz;
            if f > 0.45 * note.rate && i > 0 {
                continue;
            }
            let mut a = *a;
            // What the stroke leaves of the partials the finger stops, until it
            // has: a few round trips.
            let mut stopped = 0.0;
            if n % self.harmonic != 0 {
                a *= 1.0 - self.pure;
                let node = (PI * n as f32 / self.harmonic as f32).sin();
                stopped = 1.2 * node * node * note.hz;
            }
            if set.pickup > 0.0 {
                let near = (set.pickup / PICKUP_FADE).at_most(1.0);
                let heard = 2.0 * (PI * n as f32 * set.pickup).sin();
                a *= 1.0 + near * (heard.abs() - 1.0);
            }
            // The mean over a tenth of a second.
            let fades = 0.2 * (note.losses.rate_at(f, note.hz) + note.coupled + stopped);
            let part = 0.5 * a * a * note.together * (1.0 - (-fades).exp()) / fades;
            power += part;
            through += part * heard[i];
        }
        self.heard = through / power.at_least(1e-9);
        let level = LEVEL / power.sqrt().at_least(1e-3);
        // A stroke that is over at once cannot be as loud as one that rings
        // without a peak to match.
        let peak = level * crest * (1.0 - self.pure * round);
        // A stroke that hardly wakes the string stays a quiet one.
        let level = level * (1.0 / peak).at_most(1.0).powf(0.8).min(1.5 / peak);
        let loud = v.powf(2.0 * set.vel_level) * exp2(0.05 * rng.bipolar());
        self.level = loud * level;
        self.expected = LEVEL * loud;
        self.noise.start(
            self.rate,
            0.5 * set.noise * loud,
            0.006,
            1_500.0 * exp2(3.0 * now.hardness + 0.7 * harder),
        );
    }

    /// The small sound of something let go: a quill passing the string on its way
    /// down, a finger leaving it.
    fn scrape(&mut self, amount: f32) {
        self.noise.start(self.rate, 0.35 * amount, 0.004, 5_000.0);
    }

    fn fill(&mut self, out: &mut [f32], rng: &mut Rng) {
        if self.clock < self.end {
            let copies = self.harmonic;
            let apart = self.period / copies as f32;
            let each = self.pure / copies as f32;
            let first = self.level * (1.0 - self.pure + each);
            for (i, out) in out.iter_mut().enumerate() {
                let t = self.clock + i as f32;
                let mut x = first * self.shape(t);
                // The same stroke at equal steps of the period leaves only the
                // partials with that number in them.
                for j in 1..copies {
                    x += self.level * each * self.shape(t - j as f32 * apart);
                }
                *out += x;
            }
            self.clock += out.len() as f32;
        }
        self.noise.add(out, rng);
    }

    /// The wave the stroke sends out, `t` frames after it began.
    #[inline(always)]
    fn shape(&self, t: f32) -> f32 {
        if self.kind == PLUCK {
            // The corner of a string pulled aside runs both ways: two steps in a
            // period, with no DC.
            let step = |t: f32| {
                let s = sin_cycle(0.25 * (t / self.width).at_least(0.0).at_most(1.0));
                s * s
            };
            let first = step(t);
            (first - step(t - self.near)) - self.position * (first - step(t - self.period))
        } else {
            // The hammer's force, and its reflection from the near end.
            self.force(t) - self.force(t - self.near)
        }
    }

    /// The hammer's force from frame `t` on: its mean over a frame, or over a step
    /// of the table if that is longer (which draws lines between the steps).
    #[inline(always)]
    fn force(&self, t: f32) -> f32 {
        let pushed = |s: f32| {
            let s = s.at_least(0.0).min(TOUCH_STEPS as f32);
            let i = (s as usize).min(TOUCH_STEPS - 1);
            let (a, b) = (self.pushed[i], self.pushed[i + 1]);
            a + (s - i as f32) * (b - a)
        };
        let from = t * self.steps_per_frame;
        let span = self.steps_per_frame.at_least(1.0);
        (pushed(from + span) - pushed(from)) * self.rate * self.steps_per_frame / span
    }
}

impl Noise {
    fn start(&mut self, rate: f32, level: f32, seconds: f32, hz: f32) {
        if level <= 0.0 {
            return;
        }
        let hz = hz.min(0.3 * rate);
        self.coef = kit::one_pole(hz, rate);
        self.floor = kit::one_pole(150.0, rate);
        // The same power below `hz` at any sample rate.
        self.level = level * (rate / 48_000.0).sqrt() * (0.12 / self.coef).sqrt();
        self.clock = 0.0;
        self.length = seconds * rate;
        self.y = [0.0; 2];
    }

    fn add(&mut self, out: &mut [f32], rng: &mut Rng) {
        if self.clock >= self.length {
            return;
        }
        for out in out.iter_mut() {
            let t = (self.clock / self.length).at_least(0.0).at_most(1.0);
            // Up fast, down slowly.
            let shape = 6.75 * t * (1.0 - t) * (1.0 - t);
            self.y[0] += self.coef * (rng.bipolar() - self.y[0]);
            self.y[1] += self.floor * (self.y[0] - self.y[1]);
            *out += self.level * shape * (self.y[0] - self.y[1]);
            self.clock += 1.0;
        }
    }
}

/// A felt hammer: a mass that flies into a spring which stiffens as it is
/// pressed. Struck harder it is stiffer, so it leaves sooner and the tone is
/// brighter; that is what playing harder sounds like on a piano.
///
/// The unit of force is one that moves the string at 1 m/s (force over twice the
/// string's impedance).
struct Hammer {
    /// How long the string alone would take to stop the hammer, in seconds.
    mass: f32,
    /// Force is `(stiffness * felt)^2.5`, the felt's squeeze in metres.
    stiffness: f32,
    speed: f32,
}

impl Hammer {
    /// `harder`: how much faster than usual it flies, in octaves.
    fn at(hz: f32, hardness: f32, harder: f32) -> Hammer {
        // From measured grand hammers (Chaigne and Askenfelt 1994): the felt gets
        // some 200 times stiffer from the bass to the top. Against its string the
        // mass stays the same up to the middle and then falls, so that the hammer
        // is off the string before a high note's first swing is over.
        let octaves = (hz / 261.6).log2().at_least(-4.0).at_most(4.0);
        Hammer {
            mass: 0.000_68 * exp2(-0.45 * (octaves - 0.5).at_least(0.0)),
            stiffness: 4_100.0 * exp2(0.95 * octaves + 5.0 * (hardness - 0.5)),
            speed: 4.5 * exp2(harder),
        }
    }

    /// Lets the hammer hit the string at `position` and adds up its force in
    /// `pushed`, over the speed. Returns the length of a step in seconds.
    fn strike(&self, hz: f32, position: f32, pushed: &mut [f32; TOUCH_STEPS + 1]) -> f32 {
        let period = 1.0 / hz;
        // How long it stays, roughly: half a swing of the mass on the felt, and
        // the string's own push back after the wave returns.
        let squeeze = (self.speed * self.mass * self.stiffness).at_least(1e-3);
        let swing = self.mass * 6.0 * squeeze.powf(-0.72) + 2.2 * self.mass;
        // On a high string a very soft one would lie for so many swings that its
        // table could not tell what is left of the note.
        let longest = (2.2 * swing).at_most(0.02).min(20.0 * period);
        let dt = longest / TOUCH_STEPS as f32;
        let (near, far) = (position * period / dt, (1.0 - position) * period / dt);
        // The waves that leave the hammer to both ends come back upside down.
        let mut right = [0.0f32; TOUCH_STEPS];
        let mut left = [0.0f32; TOUCH_STEPS];
        let back = |sent: &[f32], i: usize, delay: f32| {
            let t = i as f32 - delay.at_least(1.0);
            if t < 0.0 {
                return 0.0;
            }
            let j = t as usize;
            let next = sent[(j + 1).min(i.max(1) - 1)];
            -(sent[j] + (t - j as f32) * (next - sent[j]))
        };
        let (mut speed, mut felt, mut force) = (self.speed, 0.0f32, 0.0f32);
        let scale = dt / self.speed;
        let mut total = 0.0;
        pushed[0] = 0.0;
        for i in 0..TOUCH_STEPS {
            let from_left = back(&left, i, near);
            let from_right = 0.98 * back(&right, i, far);
            // The felt's squeeze if it did not push, then the push that agrees
            // with it (Newton's method: the felt is far too stiff for a plain
            // step).
            let free = felt + dt * (speed - from_left - from_right);
            for _ in 0..3 {
                let x = (free - dt * force).at_least(0.0) * self.stiffness;
                let root = x.sqrt();
                let gives = x * x * root;
                let slope = 2.5 * self.stiffness * x * root;
                force = ((force + dt * slope * force + gives - force) / (1.0 + dt * slope))
                    .at_least(0.0);
            }
            felt = free - dt * force;
            speed -= dt / self.mass * force;
            right[i] = from_left + force;
            left[i] = from_right + force;
            // Let the last steps end softly: a hammer that is still there has
            // stopped pushing by then.
            let end = ((TOUCH_STEPS - i) as f32 / (TOUCH_STEPS / 8) as f32).at_most(1.0);
            total += force * end * scale;
            pushed[i + 1] = total;
        }
        dt
    }
}

/// The partials a pulse a period makes: `pushed` is its running sum, a step
/// `step` of a period.
fn pulse_spectrum(pushed: &[f32; TOUCH_STEPS + 1], step: f32, out: &mut [f32; PARTIALS]) {
    let mut turn = [[0.0f32; PARTIALS]; 2];
    let mut at = [[0.0f32; PARTIALS]; 2];
    let mut total = [[0.0f32; PARTIALS]; 2];
    // Two steps at a time is fine enough for these partials.
    for n in 0..PARTIALS {
        let angle = 2.0 * step * (n + 1) as f32;
        turn[0][n] = sin_cycle(angle + 0.25);
        turn[1][n] = sin_cycle(angle);
        at[0][n] = 1.0;
    }
    for pair in 0..TOUCH_STEPS / 2 {
        let push = pushed[2 * pair + 2] - pushed[2 * pair];
        for n in 0..PARTIALS {
            let (re, im) = (at[0][n], at[1][n]);
            total[0][n] += push * re;
            total[1][n] += push * im;
            at[0][n] = re * turn[0][n] - im * turn[1][n];
            at[1][n] = re * turn[1][n] + im * turn[0][n];
        }
    }
    for n in 0..PARTIALS {
        let (re, im) = (total[0][n], total[1][n]);
        // (Steps are too long to tell anything beyond.)
        let known = 2.0 * step * (n + 1) as f32 <= 0.3;
        out[n] = if known {
            2.0 * (re * re + im * im).sqrt()
        } else {
            0.0
        };
    }
}

// ---------------------------------------------------------------------------
// What touches the string on its way

/// A finger resting on the string at a node of the harmonic played: it takes the
/// partials that move there, and only the others ring.
#[derive(Default)]
struct Touch {
    amount: f32,
    left: usize,
    /// The four frames around the node, and how much each has of it.
    offset: usize,
    weights: V,
}

impl Touch {
    fn start(&mut self, harmonic: usize, period: f32, rate: f32) {
        self.amount = 0.0;
        if harmonic < 2 {
            return;
        }
        let node = (period / harmonic as f32).at_least(2.0);
        let f = node.fract();
        let (up, down, far) = (f + 1.0, f - 1.0, f - 2.0);
        self.offset = node as usize - 1;
        self.weights = [
            -f * down * far / 6.0,
            up * down * far / 2.0,
            -f * up * far / 2.0,
            f * up * down / 6.0,
        ];
        // A few round trips do it.
        self.left = (0.01 * rate).max(20.0 * period) as usize;
        self.amount = 0.6;
    }

    fn tick(&mut self) {
        self.left = self.left.saturating_sub(TICK);
        if self.left == 0 {
            // The finger leaves.
            self.amount = if self.amount > 1e-3 {
                self.amount * 0.96
            } else {
                0.0
            };
        }
    }

    /// `go` is the wave that passes the touch on its way to the bridge; the one
    /// that comes back from there passes `offset` frames later. The finger
    /// brakes their sum, the string's motion, and what it does goes both ways.
    #[inline(always)]
    fn press(&self, go: f32x4, wave: &mut [f32x4], at: usize, mask: usize) -> f32x4 {
        if self.amount <= 0.0 {
            return go;
        }
        let rows: [usize; 4] = std::array::from_fn(|k| at.wrapping_sub(self.offset + k) & mask);
        let mut back = f32x4::splat(0.0);
        for (row, weight) in rows.iter().zip(self.weights) {
            back += wave[*row] * weight;
        }
        let brake = (go - back) * (0.5 * self.amount);
        for (row, weight) in rows.iter().zip(self.weights) {
            wave[*row] += brake * weight;
        }
        go - brake
    }
}

/// Something hard close to the string that it hits as it swings: the flat bridge
/// of a sitar (no clearance: it buzzes to the end), or the frets under a slapped
/// bass string (only wide swings reach them).
#[derive(Default)]
struct Contact {
    on: bool,
    amount: f32,
    /// How far it is off, in swings of a loud note, up to [`ROOM`].
    clearance: f32,
    /// How hard it is for each string, 0 to 1: 1 stops the string dead.
    hard: V,
    /// How far each string is from it at rest, as `height` counts.
    clear: V,
    /// Frames from the obstacle to the bridge and back.
    offset: usize,
    /// The strings' height at the obstacle: the sum of the waves between it and
    /// the bridge.
    height: f32x4,
}

/// The clearance that only the hardest strokes on the string cross.
const ROOM: f32 = 0.45;

impl Contact {
    fn snap(&mut self, set: &Settings, hz: f32) {
        self.amount = Self::wanted(set, hz);
        self.clearance = ROOM * set.clearance;
        self.on = false;
    }

    /// How hard it is at a pitch. The corners it makes in the wave would alias on
    /// the highest notes, which have few harmonics to give it anyway.
    fn wanted(set: &Settings, hz: f32) -> f32 {
        set.buzz * (900.0 / hz).at_most(1.0).powi(3)
    }

    fn lengthens(&self) -> f32 {
        1.0 + 0.003 * self.amount.at_most(0.5) * 2.0 * (1.0 - 4.0 * self.clearance).at_least(0.0)
    }

    /// The part of the string between the obstacle and the bridge.
    fn part(&self) -> f32 {
        0.03 + 0.17 * self.clearance
    }

    fn tick(&mut self, set: &Settings, period: f32, hz: f32, bridge: V, wave: &[f32x4], at: usize) {
        self.amount += 0.07 * (Self::wanted(set, hz) - self.amount);
        self.clearance += 0.07 * (ROOM * set.clearance - self.clearance);
        let on = self.amount > 1e-3;
        if on {
            let mask = wave.len() - 1;
            let offset = (self.part() * period).round().at_least(1.0) as usize;
            if !self.on {
                (self.offset, self.height) = (0, f32x4::splat(0.0));
            }
            for row in self.offset..offset {
                self.height += wave[at.wrapping_sub(row + 1) & mask];
            }
            for row in offset..self.offset {
                self.height -= wave[at.wrapping_sub(row + 1) & mask];
            }
            self.offset = offset;
            // The swing of a loud note there.
            let swing = LEVEL * (PI * self.part()).sin() * period / PI;
            // Sideways motion slides along it.
            self.hard = each(|k| if bridge[k] > 0.4 { self.amount } else { 0.0 });
            self.clear = each(|k| 2.0 * self.clearance * swing * bridge[k]);
        }
        self.on = on;
    }

    /// As [`Touch::press`], but it only pushes, and only while the string is
    /// below it.
    #[inline(always)]
    fn press(&mut self, go: f32x4, wave: &mut [f32x4], at: usize, mask: usize) -> f32x4 {
        if !self.on {
            return go;
        }
        let row = &mut wave[at.wrapping_sub(self.offset) & mask];
        let free = self.height + go - *row;
        let below = -free - f32x4::from_array(self.clear);
        let push = f32x4::from_array(self.hard) * below.simd_max(f32x4::splat(0.0));
        self.height = free + push;
        *row -= push;
        go + push
    }
}

// ---------------------------------------------------------------------------
// What the string's sound goes through

/// From nothing to here the pickup fades in.
const PICKUP_FADE: f32 = 0.02;

/// A pickup hears the string where it sits, not at the bridge: the wave as it
/// comes and, upside down, as it goes. Partials with a node there are missing.
struct Pickup {
    rate: f32,
    line: DelayLine,
    /// Frames in the line since it was empty.
    filled: usize,
    amount: f32,
    amount_step: f32,
    place: f32,
    goal: [f32; 2],
    period: f32,
    delay: f32,
    delay_step: f32,
}

impl Pickup {
    fn new(rate: f32) -> Pickup {
        Pickup {
            rate,
            line: DelayLine::new((0.5 * rate / LOWEST) as usize + 8),
            filled: 0,
            amount: 0.0,
            amount_step: 0.0,
            place: 0.1,
            goal: [0.0, 0.1],
            period: 100.0,
            delay: 10.0,
            delay_step: 0.0,
        }
    }

    fn reset(&mut self) {
        self.line.clear();
        self.filled = 0;
    }

    fn aim(&mut self, set: &Settings) {
        self.goal[0] = (set.pickup / PICKUP_FADE).at_most(1.0);
        if set.pickup > 0.0 {
            self.goal[1] = set.pickup.at_least(0.5 * PICKUP_FADE);
        }
    }

    fn snap(&mut self, set: &Settings, period: f32) {
        self.aim(set);
        [self.amount, self.place] = self.goal;
        self.amount_step = 0.0;
        self.period = period;
        self.delay = (self.place * period).at_least(1.0);
        self.delay_step = 0.0;
    }

    fn tick(&mut self, set: &Settings, period: f32) {
        self.aim(set);
        // One that comes in does so where it will be, once there is a past to
        // hear.
        let absent = self.amount == 0.0;
        let glide = time_coef(0.01, self.rate / TICK as f32);
        self.place += (self.goal[1] - self.place) * if absent { 1.0 } else { glide };
        let delay = (self.place * period).at_least(1.0);
        self.delay_step = ramp(&mut self.delay, delay, absent);
        let ready = !absent || self.filled as f32 > delay + 4.0;
        let goal = if ready { self.goal[0] } else { 0.0 };
        self.amount_step = glide_to(&mut self.amount, goal, false);
    }

    fn rests(&self) -> bool {
        self.amount == self.goal[0]
            && self.delay_step == 0.0
            && (self.place - self.goal[1]).abs() < 1e-5
    }

    fn run(&mut self, mid: &mut [f32], side: &mut [f32]) {
        if self.amount == 0.0 && self.goal[0] == 0.0 {
            self.filled = 0;
            return;
        }
        self.filled = self.filled.saturating_add(mid.len());
        for (mid, side) in mid.iter_mut().zip(side) {
            self.delay += self.delay_step;
            self.amount += self.amount_step;
            self.line.write(*mid);
            *mid -= self.amount * self.line.cubic(self.delay);
            // One pickup, one signal.
            *side *= 1.0 - self.amount;
        }
    }
}

/// The lowest resonances of a body: the air in it and the top, which give a
/// plucked note its weight and ring on for a moment, and which a knock on the
/// wood sets off by itself.
struct Body {
    rate: f32,
    size: f32,
    level: f32,
    level_step: f32,
    turn: V,
    decay: V,
    take: V,
    kick: V,
    /// How far to the left each mode is.
    pan: V,
    y: [f32x4; 2],
    x: [f32; 2],
    knock: Knock,
}

/// The body of a violin or one of its larger kin in place of the guitar's.
struct Wooden {
    on: bool,
    wood: Wood,
    /// What makes up for what it does to the level of a note.
    makeup: f32,
    /// The difference between the sides, which goes past it, without its highs.
    side: f32,
    top: f32,
}

impl Wooden {
    fn new(rate: f32) -> Wooden {
        Wooden {
            on: false,
            wood: Wood::new(rate),
            makeup: 1.0,
            side: 0.0,
            top: kit::one_pole(3_000.0, rate),
        }
    }

    fn reset(&mut self) {
        self.wood.clear();
        self.side = 0.0;
    }

    /// Takes the size for a note. Gives what the ear gets of its partials' power.
    fn fit(&mut self, set: &Settings, hz: f32) -> [f32; PARTIALS] {
        self.on = set.body_type > 0;
        if !self.on {
            return [1.0; PARTIALS];
        }
        // Low notes are for the larger ones: a cello's body is two and a half times a
        // violin's, a double bass's four times.
        let larger = (440.0 / hz).at_least(0.85).powf(0.7 * set.body_key);
        self.wood.settle(set.body_size * larger);
        std::array::from_fn(|i| {
            let hz = hz * (i + 1) as f32;
            let through = if i < 8 {
                self.wood.power(hz)
            } else {
                self.wood.power_about(hz)
            };
            through * ear(hz)
        })
    }

    fn level_out(&mut self, heard: f32) {
        self.makeup = (1.0 / heard.at_least(1e-4))
            .sqrt()
            .at_least(0.2)
            .at_most(5.0);
    }

    fn sounds(&mut self) -> bool {
        self.on && self.wood.sounds()
    }

    fn run(&mut self, body: &mut Body, mid: &[f32], side: &[f32], l: &mut [f32], r: &mut [f32]) {
        let n = mid
            .len()
            .min(side.len())
            .min(l.len())
            .min(r.len())
            .min(TICK);
        let mut push = [0.0f32; TICK];
        body.knock.fill(&mut push[..n]);
        for i in 0..n {
            body.level += body.level_step;
            let level = body.level;
            let bare = (1.0 - level) * (1.0 - level);
            let x = level * self.makeup;
            self.side += self.top * (x * side[i] - self.side);
            let apart = bare * side[i] + 0.7 * self.side;
            l[i] = bare * mid[i] + apart;
            r[i] = bare * mid[i] - apart;
            push[i] = x * (mid[i] + KNOCK_IN * push[i]);
        }
        self.wood.run(&push[..n], &mut l[..n], &mut r[..n]);
    }
}

/// How much of a knock goes into the wood.
const KNOCK_IN: f32 = 6.0;

/// The knock's noise is not the pluck's.
const KNOCK_SEED: u64 = 0x6b_6e6f_636b;

/// A thump: a soft push, a little rough.
struct Knock {
    clock: f32,
    length: f32,
    level: f32,
    rng: Rng,
}

/// A guitar's: the air, the top's first three modes.
const MODES: V = [101.0, 198.0, 285.0, 412.0];
const MODE_Q: V = [16.0, 20.0, 18.0, 16.0];
const MODE_LEVEL: V = [0.8, 0.9, 0.55, 0.5];
const MODE_PAN: V = [0.0, -0.25, 0.4, -0.5];

impl Body {
    fn new(rate: f32, seed: u64) -> Body {
        let mut body = Body {
            rate,
            size: 0.0,
            level: 0.0,
            level_step: 0.0,
            turn: [0.0; 4],
            decay: [0.0; 4],
            take: [0.0; 4],
            kick: [0.0; 4],
            pan: [0.0; 4],
            y: [f32x4::splat(0.0); 2],
            x: [0.0; 2],
            knock: Knock {
                clock: 0.0,
                length: 0.0,
                level: 0.0,
                rng: Rng::new(seed),
            },
        };
        body.shape(1.0);
        body
    }

    fn reset(&mut self) {
        self.y = [f32x4::splat(0.0); 2];
        self.x = [0.0; 2];
        self.knock.length = 0.0;
    }

    fn shape(&mut self, size: f32) {
        let was = std::mem::replace(&mut self.size, size);
        for k in 0..4 {
            let w = TAU * MODES[k] / size / self.rate;
            let r = (-0.5 * w / MODE_Q[k]).exp();
            if was > 0.0 {
                // A mode that rings goes on from where it is in its swing, as
                // loud as it was: the same last two values would be another swing
                // at another pitch, and a size that keeps moving would pump it up.
                let old = TAU * MODES[k] / was / self.rate;
                let [y1, y2] = self.y.map(|y| y[k]);
                let ahead = (y1 * old.cos() - self.decay[k].sqrt() * y2) / old.sin();
                self.y[1].as_mut_array()[k] = (y1 * w.cos() - ahead * w.sin()) / r;
            }
            self.turn[k] = 2.0 * r * w.cos();
            self.decay[k] = r * r;
            self.take[k] = 0.5 * (1.0 - r * r) * MODE_LEVEL[k];
            self.kick[k] = w.sin() * MODE_LEVEL[k];
        }
    }

    fn snap(&mut self, set: &Settings) {
        if !self.sounds() {
            self.level = set.body;
            self.level_step = 0.0;
            self.shape(set.body_size);
        }
    }

    fn tick(&mut self, set: &Settings) {
        self.level_step = glide_to(&mut self.level, set.body, false);
        if (set.body_size / self.size - 1.0).abs() > 1e-4 {
            self.shape(self.size * (set.body_size / self.size).powf(0.08));
        }
        self.pan = MODE_PAN.map(|p| p * set.width);
    }

    fn rests(&self, set: &Settings) -> bool {
        self.level_step == 0.0 && (set.body_size / self.size - 1.0).abs() <= 1e-4
    }

    fn knock(&mut self, level: f32, hardness: f32) {
        if level > 0.0 {
            self.knock.clock = 0.0;
            // A knuckle, or a stick.
            self.knock.length = (0.006 * (0.25f32).powf(hardness) * self.rate).at_least(4.0);
            self.knock.level = 0.5 * level;
        }
    }

    fn sounds(&self) -> bool {
        self.knock.clock < self.knock.length
            || self
                .y
                .iter()
                .any(|y| y.as_array().iter().any(|y| y.abs() > 1e-6))
    }

    /// Adds the body's sound to the string's and makes two sides of it.
    fn run(&mut self, mid: &[f32], side: &[f32], left: &mut [f32], right: &mut [f32]) {
        let n = mid.len().min(side.len()).min(left.len()).min(right.len());
        let (mid, side) = (&mid[..n], &side[..n]);
        let (left, right) = (&mut left[..n], &mut right[..n]);
        if self.level == 0.0 && self.level_step == 0.0 && !self.sounds() {
            for i in 0..n {
                left[i] = mid[i] + side[i];
                right[i] = mid[i] - side[i];
            }
            return;
        }
        let [mut y1, mut y2] = self.y;
        let [mut x1, mut x2] = self.x;
        let (mut level, step) = (self.level, self.level_step);
        let load = f32x4::from_array;
        let (turn, decay) = (load(self.turn), load(self.decay));
        let (take, kick) = (load(self.take), load(self.kick));
        let pan = load(self.pan);
        let mut push = [0.0f32; TICK];
        let knocked = self.knock.fill(&mut push[..n.min(TICK)]);
        for i in 0..n {
            level += step;
            let x = mid[i] * level;
            let mut into = take * (x - x2);
            if knocked {
                into += kick * push[i % TICK];
            }
            let y = (into - decay * y2) + turn * y1;
            (x2, x1) = (x1, x);
            (y2, y1) = (y1, y);
            let (middle, wide) = (mid[i] + total(y), side[i] + total(y * pan));
            left[i] = middle + wide;
            right[i] = middle - wide;
        }
        self.y = [y1, y2];
        self.x = [x1, x2];
        self.level = level;
    }

    fn flush(&mut self) {
        for y in &mut self.y {
            kit::flush(y.as_mut_array());
        }
        kit::flush(&mut self.x);
    }
}

impl Knock {
    /// Writes the next frames of the push; false when there are none.
    fn fill(&mut self, out: &mut [f32]) -> bool {
        if self.clock >= self.length {
            return false;
        }
        // The whole push adds up to the level, however long it takes.
        let level = 2.0 * self.level / self.length;
        for out in out {
            let s = sin_cycle(0.5 * (self.clock / self.length).at_most(1.0));
            *out = level * s * s * (1.0 + 0.6 * self.rng.bipolar());
            self.clock += 1.0;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use std::f64::consts::TAU as TAU64;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;

    /// The string alone: nothing that is not the wave on it.
    const BARE: &[(&str, f32)] = &[
        ("noise", 0.0),
        ("knock", 0.0),
        ("body", 0.0),
        ("tension", 0.0),
    ];
    /// A grand piano's three strings under a hammer.
    const GRAND: &[(&str, f32)] = &[
        ("exciter", 1.0),
        ("position", 0.12),
        ("hardness", 0.6),
        ("stiffness", 0.63),
        ("strings", 3.0),
        ("spread", 0.5),
        ("coupling", 0.25),
        ("decay", 16.0),
        ("decay_key", 0.6),
        ("damping", 0.48),
        ("release", 0.2),
        ("free_above", 1_400.0),
        ("knock", 0.35),
        ("body", 0.3),
        ("body_size", 1.7),
        ("tension", 0.0),
        ("noise", 0.0),
    ];

    /// Four players plucking the strings of violins, or of double basses.
    const PLAYERS: &[(&str, f32)] = &[
        ("position", 0.3),
        ("decay", 1.15),
        ("strings", 4.0),
        ("spread", 7.0),
        ("scatter", 18.0),
        ("body", 1.0),
        ("body_type", 1.0),
        ("body_key", 1.0),
    ];

    fn hz(midi: f32) -> f32 {
        440.0 * ((midi - 69.0) / 12.0).exp2()
    }

    fn source(buffer: &[f32]) -> [ModulationSource<'_>; 1] {
        [ModulationSource {
            buffer,
            amount: 1.0,
            mod_type: ModulationType::Additive,
            transformation: ModulationTransformation::None,
        }]
    }

    struct Rig {
        node: Strings,
        rate: f32,
        hz: f32,
        gate: f32,
        velocity: f32,
    }

    impl Rig {
        fn at(rate: f32, settings: &[&[(&str, f32)]]) -> Rig {
            let mut rig = Rig {
                node: Strings::new(&Context {
                    sample_rate: rate,
                    block_size: BLOCK,
                    seed: 7,
                }),
                rate,
                hz: 220.0,
                gate: 0.0,
                velocity: 1.0,
            };
            for (i, p) in Strings::SPEC.params.iter().enumerate() {
                rig.node.set_param(i, p.default as f32);
            }
            rig.set("gain", 1.0);
            for (key, value) in settings.iter().flat_map(|s| s.iter()) {
                rig.set(key, *value);
            }
            rig.node.reset();
            rig
        }

        fn new(settings: &[&[(&str, f32)]]) -> Rig {
            Rig::at(RATE, settings)
        }

        fn set(&mut self, key: &str, value: f32) {
            let index = Strings::SPEC.param_index(key).expect(key);
            self.node.set_param(index, value);
        }

        /// Plays on for `seconds` as the pitch moves by `bend` (seconds since the
        /// start of this stretch to semitones), with `input` into the string.
        fn play(
            &mut self,
            seconds: f32,
            bend: impl Fn(f32) -> f32,
            input: Option<&[f32]>,
        ) -> [Vec<f32>; 2] {
            let frames = (seconds * self.rate) as usize / BLOCK * BLOCK;
            let mut out = [vec![0.0; frames], vec![0.0; frames]];
            for at in (0..frames).step_by(BLOCK) {
                let pitch: Vec<f32> = (at..at + BLOCK)
                    .map(|i| self.hz * (bend(i as f32 / self.rate) / 12.0).exp2())
                    .collect();
                let (gate, velocity) = ([self.gate; BLOCK], [self.velocity; BLOCK]);
                let (pitch, gate) = (source(&pitch), source(&gate));
                let velocity = source(&velocity);
                let mut inputs = Inputs::new();
                inputs.insert(PortId::GlobalFrequency, &pitch);
                inputs.insert(PortId::CombinedGate, &gate);
                inputs.insert(PortId::GlobalVelocity, &velocity);
                let sound = input.map(|x| source(&x[at..at + BLOCK]));
                if let Some(sound) = &sound {
                    inputs.insert(PortId::AudioInput0, sound);
                }
                let [left, right] = &mut out;
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut left[at..at + BLOCK]);
                outputs.insert(PortId::AudioOutput1, &mut right[at..at + BLOCK]);
                self.node.render(&inputs, &mut outputs, BLOCK);
            }
            out
        }

        /// Starts a note (the gate falls for a block first if it was up).
        fn strike(&mut self, midi: f32, velocity: f32, seconds: f32) -> Vec<f32> {
            if self.gate > 0.0 {
                self.gate = 0.0;
                self.play(BLOCK as f32 / self.rate * 1.01, |_| 0.0, None);
            }
            (self.hz, self.velocity, self.gate) = (hz(midi), velocity, 1.0);
            let [left, _] = self.play(seconds, |_| 0.0, None);
            left
        }

        fn hold(&mut self, seconds: f32) -> Vec<f32> {
            let [left, _] = self.play(seconds, |_| 0.0, None);
            left
        }

        fn release(&mut self, seconds: f32) -> Vec<f32> {
            self.gate = 0.0;
            self.hold(seconds)
        }
    }

    /// The sine nearest to `near` hertz in `x`: its frequency and amplitude.
    fn partial(x: &[f32], rate: f32, near: f64) -> (f64, f64) {
        let n = x.len() as f64;
        let level = |f: f64| {
            let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
            // The sine and the window by turning vectors.
            let (s, c) = (TAU64 * f / rate as f64).sin_cos();
            let (ws, wc) = (TAU64 / n).sin_cos();
            let (mut a, mut b, mut wa, mut wb) = (1.0, 0.0, 1.0, 0.0);
            for v in x {
                let w = 0.42 - 0.5 * wa + 0.08 * (2.0 * wa * wa - 1.0);
                let v = w * *v as f64;
                re += v * a;
                im += v * b;
                sum += w;
                (a, b) = (a * c - b * s, a * s + b * c);
                (wa, wb) = (wa * wc - wb * ws, wa * ws + wb * wc);
            }
            2.0 * (re * re + im * im).sqrt() / sum
        };
        // The window's peak is a parabola in decibels.
        let mut at = near;
        let mut step = 0.6 * rate as f64 / n;
        for _ in 0..4 {
            let [a, b, c] = [at - step, at, at + step].map(|f| level(f).max(1e-30).ln());
            let curve = a - 2.0 * b + c;
            let move_by = if curve < 0.0 {
                0.5 * (a - c) / curve
            } else {
                0.0
            };
            at += step * move_by.clamp(-1.0, 1.0);
            step *= 0.6;
        }
        (at, level(at))
    }

    fn cents(a: f64, b: f64) -> f64 {
        1_200.0 * (a / b).log2()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-15).log10()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    /// The loudest tenth of a second.
    fn loudness(x: &[f32], rate: f32) -> f64 {
        let n = (0.1 * rate) as usize;
        (0..x.len().saturating_sub(n))
            .step_by(n / 10)
            .map(|i| rms(&x[i..i + n]))
            .fold(0.0, f64::max)
    }

    fn at(x: &[f32], rate: f32, from: f32, seconds: f32) -> &[f32] {
        let from = (from * rate) as usize;
        &x[from..from + (seconds * rate) as usize]
    }

    /// The time to -60 dB of the partial near `f`, from its levels at two times.
    fn t60(x: &[f32], rate: f32, f: f64, times: [f32; 2], window: f32) -> f64 {
        let [a, b] = times.map(|t| db(partial(at(x, rate, t, window), rate, f).1));
        60.0 * (times[1] - times[0]) as f64 / (a - b)
    }

    /// The largest jump in the slope's slope: what makes a click a click, next to
    /// the slow curves of a dark note.
    fn roughest(x: &[f32]) -> f32 {
        x.windows(4)
            .map(|w| (w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    /// The power above the seventh partial against all of it, in dB.
    fn brightness(x: &[f32], rate: f32, f0: f64) -> f64 {
        let (mut high, mut all) = (0.0, 0.0);
        for n in 1..40 {
            let f = n as f64 * f0;
            if f < 12_000.0 {
                let power = partial(x, rate, f).1.powi(2);
                all += power;
                high += if n > 7 { power } else { 0.0 };
            }
        }
        10.0 * (high / all).log10()
    }

    #[test]
    fn every_key_is_in_tune() {
        for stiffness in [0.0, 0.35, 0.65] {
            for midi in [21.0, 28.0, 36.0, 45.0, 57.0, 69.0, 81.0, 93.0, 105.0] {
                let mut rig = Rig::new(&[BARE, &[("stiffness", stiffness), ("decay", 20.0)]]);
                let x = rig.strike(midi, 1.0, 1.4);
                let want = hz(midi) as f64;
                let (f, _) = partial(at(&x, RATE, 0.1, 1.2), RATE, want);
                let off = cents(f, want);
                assert!(off.abs() < 0.6, "{midi} stiffness {stiffness}: {off} cents");
            }
        }
        // The tuning settings.
        let mut rig = Rig::new(&[
            BARE,
            &[
                ("detune_oct", 1.0),
                ("detune_semi", -5.0),
                ("detune_cents", 30.0),
            ],
        ]);
        let x = rig.strike(57.0, 1.0, 1.2);
        let want = hz(64.3) as f64;
        let off = cents(partial(at(&x, RATE, 0.1, 1.0), RATE, want).0, want);
        assert!(off.abs() < 0.6, "tuned: {off} cents");
    }

    /// `f_n = n f_1 sqrt((1 + B n^2) / (1 + B))`.
    #[test]
    fn a_stiff_string_has_stretched_partials() {
        for (midi, stiffness, close) in [
            (45.0, 0.63, 4.0),
            (57.0, 0.63, 3.0),
            (69.0, 0.5, 4.0),
            (57.0, 0.35, 2.0),
            (57.0, 0.0, 0.5),
        ] {
            let mut rig = Rig::new(&[
                BARE,
                &[
                    ("stiffness", stiffness),
                    ("decay", 20.0),
                    ("damping", 0.2),
                    ("position", 0.09),
                ],
            ]);
            let x = rig.strike(midi, 1.0, 1.0);
            let b = if stiffness > 0.0 {
                inharmonicity(hz(midi), stiffness) as f64
            } else {
                0.0
            };
            let stretch = |n: f64| n * ((1.0 + b * n * n) / (1.0 + b)).sqrt();
            for n in [2.0, 3.0, 5.0, 8.0, 10.0] {
                let want = hz(midi) as f64 * stretch(n);
                let (f, _) = partial(at(&x, RATE, 0.05, 0.8), RATE, want);
                let off = cents(f, want);
                assert!(
                    off.abs() < close,
                    "{midi} stiffness {stiffness} partial {n}: {off} cents, B {b}"
                );
            }
        }
    }

    #[test]
    fn it_fades_as_fast_as_the_settings_say() {
        for (midi, decay, key, damping) in [
            (57.0, 4.0, 0.0, 0.5),
            (57.0, 8.0, 0.0, 0.3),
            (45.0, 6.0, 1.0, 0.5),
            (69.0, 6.0, 0.5, 0.4),
        ] {
            let mut rig = Rig::new(&[
                BARE,
                &[
                    ("decay", decay),
                    ("decay_key", key),
                    ("damping", damping),
                    ("coupling", 0.0),
                    ("stiffness", 0.0),
                    ("position", 0.09),
                    // Two that agree do not beat.
                    ("strings", 2.0),
                    ("spread", 0.0),
                ],
            ]);
            let x = rig.strike(midi, 1.0, 1.6);
            let f0 = hz(midi) as f64;
            let low = decay as f64 * (220.0 / f0).powf(key as f64);
            let got = t60(&x, RATE, f0, [0.1, 1.2], 0.3);
            assert!(
                (got / low - 1.0).abs() < 0.05,
                "{midi} decay {decay}: {got} s, wanted {low}"
            );
            let top = f0 * (HIGHS as f64 / f0).round();
            let high = low * (-6.0 * damping as f64).exp2();
            let got = t60(&x, RATE, top, [0.05, 0.05 + 0.4 * high as f32], 0.1);
            assert!(
                (got / high - 1.0).abs() < 0.15,
                "{midi} damping {damping} at 5 kHz: {got} s, wanted {high}"
            );
        }
    }

    /// Strings that swing together push the bridge together and fade fast; what
    /// is left of them, against each other, rings on.
    #[test]
    fn a_piano_fades_in_two_stages() {
        for midi in [57.0, 64.0, 72.0] {
            let mut rig = Rig::new(&[GRAND, &[("knock", 0.0), ("body", 0.0)]]);
            let x = rig.strike(midi, 0.8, 6.0);
            let level = |t: f32| db(rms(at(&x, RATE, t, 0.25)));
            let early = (level(0.05) - level(0.65)) / 0.6;
            let late = (level(3.0) - level(5.5)) / 2.5;
            assert!(
                early > 1.6 * late && late > 1.0,
                "{midi}: {early} then {late} dB/s"
            );
            // Without a bridge between them there is one stage.
            let mut rig = Rig::new(&[
                GRAND,
                BARE,
                &[("coupling", 0.0), ("spread", 0.0), ("damping", 0.0)],
            ]);
            let x = rig.strike(midi, 0.8, 6.0);
            let level = |t: f32| db(rms(at(&x, RATE, t, 0.25)));
            let early = (level(0.05) - level(0.65)) / 0.6;
            let late = (level(3.0) - level(5.5)) / 2.5;
            assert!(
                (early / late - 1.0).abs() < 0.1,
                "{midi} uncoupled: {early} then {late} dB/s"
            );
        }
    }

    /// A string plucked at a quarter of its length has no fourth partial.
    #[test]
    fn where_it_is_plucked_is_missing() {
        for exciter in [0.0, 1.0] {
            let mut rig = Rig::new(&[
                BARE,
                &[
                    ("exciter", exciter),
                    ("position", 0.25),
                    ("hardness", 0.9),
                    ("stiffness", 0.0),
                    ("vel_hardness", 0.0),
                ],
            ]);
            let x = rig.strike(45.0, 1.0, 0.6);
            let level = |n: f64| db(partial(at(&x, RATE, 0.03, 0.5), RATE, n * 110.0).1);
            let around = 0.5 * (level(3.0) + level(5.0));
            assert!(
                level(4.0) < around - 14.0,
                "exciter {exciter}: {} against {around} dB",
                level(4.0)
            );
        }
    }

    /// Grand hammers push for some 2 to 4 ms in the bass, 1 ms in the middle and
    /// a few tenths of one at the top, and shorter when they strike harder.
    #[test]
    fn a_hammer_stays_as_long_as_felt_does() {
        // How long the push would last if it were all as strong as its peak.
        let push = |midi: f32, harder: f32| {
            let mut pushed = [0.0; TOUCH_STEPS + 1];
            let f = hz(midi);
            let step = Hammer::at(f, 0.5, harder).strike(f, 0.12, &mut pushed);
            let most = pushed.windows(2).map(|w| w[1] - w[0]).fold(0.0, f32::max);
            1e3 * step * pushed[TOUCH_STEPS] / most
        };
        for (midi, least, most, shorter) in [
            (21.0, 1.2, 2.5, 1.8),
            (36.0, 1.0, 2.2, 1.4),
            (60.0, 0.7, 1.5, 1.2),
            (96.0, 0.15, 0.5, 1.1),
        ] {
            let (hard, soft) = (push(midi, 0.0), push(midi, -3.0));
            assert!(hard > least && hard < most, "{midi}: {hard} ms");
            assert!(soft > shorter * hard, "{midi}: soft {soft}, hard {hard} ms");
        }
    }

    #[test]
    fn harder_is_louder_and_brighter() {
        for settings in [&[][..], GRAND] {
            for midi in [40.0, 60.0, 76.0] {
                let [soft, hard] = [0.25, 1.0].map(|v| {
                    let x = Rig::new(&[settings]).strike(midi, v, 0.4);
                    let x = at(&x, RATE, 0.01, 0.2).to_vec();
                    (rms(&x), brightness(&x, RATE, hz(midi) as f64))
                });
                let louder = db(hard.0) - db(soft.0);
                assert!((14.0..24.0).contains(&louder), "{midi}: {louder} dB");
                assert!(
                    hard.1 > soft.1 + 6.0,
                    "{midi}: {} and {} dB",
                    soft.1,
                    hard.1
                );
            }
        }
    }

    /// A finger on the node lets only the multiples of the harmonic ring.
    #[test]
    fn a_harmonic_is_pure() {
        for harmonic in [2.0, 3.0, 5.0] {
            let mut rig = Rig::new(&[BARE, &[("harmonic", harmonic), ("position", 0.09)]]);
            let x = rig.strike(45.0, 1.0, 1.4);
            let x = at(&x, RATE, 0.3, 1.0);
            let want = 110.0 * harmonic as f64;
            let (f, level) = partial(x, RATE, want);
            assert!(cents(f, want).abs() < 6.0, "{harmonic}: {f} Hz");
            assert!(level > 0.05, "{harmonic}: {level}");
            for n in 1..9 {
                if n % harmonic as usize != 0 {
                    let (_, other) = partial(x, RATE, 110.0 * n as f64);
                    let below = db(level) - db(other);
                    assert!(below > 50.0, "{harmonic}, partial {n}: {below} dB below");
                }
            }
        }
    }

    #[test]
    fn dampers_stop_the_middle_and_leave_the_top() {
        // How long after the key goes up until the note is 40 dB down.
        let falls = |settings: &[(&str, f32)], midi: f32| {
            let mut rig = Rig::new(&[settings]);
            let before = rig.strike(midi, 0.8, 0.5);
            let before = rms(at(&before, RATE, 0.4, 0.08));
            let after = rig.release(3.0);
            let step = (0.01 * RATE) as usize;
            after
                .chunks(step)
                .position(|x| db(rms(x)) < db(before) - 40.0)
                .map_or(3.0, |i| 0.01 * i as f32)
        };
        for midi in [36.0, 48.0, 60.0, 72.0] {
            let t = falls(GRAND, midi);
            assert!((0.05..0.3).contains(&t), "piano {midi}: {t} s");
        }
        assert!(falls(GRAND, 96.0) > 0.6, "the top has no dampers");
        for midi in [40.0, 52.0, 64.0] {
            let t = falls(&[], midi);
            assert!((0.03..0.2).contains(&t), "guitar {midi}: {t} s");
        }
    }

    #[test]
    fn the_palm_mutes() {
        let mut last = f64::MAX;
        for mute in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let x = Rig::new(&[BARE, &[("mute", mute)]]).strike(45.0, 1.0, 0.6);
            let left = db(rms(at(&x, RATE, 0.25, 0.1))) - db(loudness(&x, RATE));
            assert!(left < last - 2.0, "mute {mute}: {left} dB, before {last}");
            last = left;
        }
        assert!(last < -45.0, "{last}");
    }

    /// The flat bridge of a sitar keeps feeding the highs; frets with room above
    /// them rattle only while the string swings wide.
    #[test]
    fn it_buzzes() {
        let highs = |settings: &[(&str, f32)], t: f32| {
            let x = Rig::new(&[BARE, &[("position", 0.2), ("decay", 8.0)], settings])
                .strike(50.0, 1.0, 2.4);
            let f0 = hz(50.0) as f64;
            let x = at(&x, RATE, t, 0.2);
            let power = |from: usize, to: usize| {
                (from..to)
                    .map(|n| partial(x, RATE, n as f64 * f0).1.powi(2))
                    .sum::<f64>()
            };
            10.0 * (power(14, 28) / power(1, 28)).log10()
        };
        let sitar = &[("buzz", 0.4), ("clearance", 0.0)][..];
        let slap = &[("buzz", 0.8), ("clearance", 0.4)][..];
        let (plain, sitar) = (highs(&[], 1.8), highs(sitar, 1.8));
        assert!(sitar > plain + 12.0, "sitar {sitar}, plain {plain} dB");
        let (early, late) = (highs(slap, 0.05), highs(slap, 1.8));
        let clean = highs(&[], 0.05);
        assert!(early > clean + 4.0, "slap {early}, plain {clean} dB");
        assert!(late < early - 5.0, "slap {early}, later {late} dB");
    }

    /// What the buzz makes above half the sample rate must not come back down
    /// between the partials.
    #[test]
    fn the_buzz_does_not_alias() {
        for midi in [64.0, 76.0, 83.0, 88.0, 95.0, 100.0] {
            for buzz in [0.1, 0.4] {
                let mut rig = Rig::new(&[
                    BARE,
                    &[
                        ("buzz", buzz),
                        ("stiffness", 0.0),
                        ("position", 0.1),
                        ("hardness", 1.0),
                        ("decay", 10.0),
                    ],
                ]);
                let x = rig.strike(midi, 1.0, 0.6);
                let x = at(&x, RATE, 0.1, 0.4);
                let f0 = hz(midi) as f64;
                let (_, note) = partial(x, RATE, f0);
                let first = (24_000.0 / f0).ceil() as usize;
                let worst = (first..first * 2)
                    .map(|n| 48_000.0 - n as f64 * f0)
                    .filter(|f| *f > 200.0 && (f / f0 - (f / f0).round()).abs() > 0.05)
                    .map(|f| db(partial(x, RATE, f).1) - db(note))
                    .fold(-200.0, f64::max);
                assert!(worst < -60.0, "{midi} buzz {buzz}: {worst} dB");
            }
        }
    }

    #[test]
    fn it_is_as_loud_everywhere() {
        // (A pick close to the bridge makes narrow pulses: at the top their peaks
        // would pass 1.5 before they are as loud as the rest.)
        let models: &[(&str, f64, &[(&str, f32)])] = &[
            ("default", 1.5, &[]),
            ("grand", 1.5, GRAND),
            ("pick", 4.0, &[("position", 0.08), ("hardness", 1.0)]),
            ("thumb", 2.0, &[("position", 0.35), ("hardness", 0.2)]),
            ("pickup", 3.0, &[("pickup", 0.15), ("body", 0.0)]),
            ("four", 3.0, &[("strings", 4.0), ("spread", 3.0)]),
            ("harmonic", 3.0, &[("harmonic", 2.0)]),
        ];
        for (name, near, settings) in models {
            for midi in [24.0, 36.0, 48.0, 57.0, 72.0, 84.0, 96.0] {
                let x = Rig::new(&[settings]).strike(midi, 1.0, 1.0);
                let level = db(loudness(&x, RATE) / 0.3);
                assert!(level.abs() < *near, "{name} {midi}: {level} dB");
                assert!(peak(&x) < 1.5, "{name} {midi}: peak {}", peak(&x));
            }
        }
    }

    #[test]
    fn the_sample_rate_is_not_in_the_sound() {
        for settings in [&[][..], GRAND, &[("pickup", 0.15), ("harmonic", 2.0)]] {
            for midi in [40.0, 64.0, 84.0] {
                let sound = |rate: f32| {
                    let x = Rig::at(rate, &[settings, &[("noise", 0.0)]]).strike(midi, 0.9, 1.0);
                    let f0 = hz(midi) as f64;
                    let mut levels = vec![db(loudness(&x, rate))];
                    for n in [1.0, 2.0, 4.0] {
                        levels.push(db(partial(at(&x, rate, 0.05, 0.4), rate, n * f0).1));
                    }
                    levels
                };
                let want = sound(48_000.0);
                for rate in [44_100.0, 96_000.0] {
                    for (i, (a, b)) in sound(rate).iter().zip(&want).enumerate() {
                        let near = if i == 0 { 0.3 } else { 1.0 };
                        assert!(
                            (a - b).abs() < near || *b < -50.0,
                            "{midi} at {rate}, {i}: {a} against {b} dB"
                        );
                    }
                }
            }
        }
    }

    /// A dark, loud note and then a very soft one, at many phases: only a click
    /// could be rough here.
    #[test]
    fn a_new_note_does_not_click() {
        let dark = &[
            ("position", 0.4),
            ("hardness", 0.0),
            ("damping", 0.8),
            ("release", 20.0),
        ];
        for strings in [1.0, 3.0] {
            let mut rig = Rig::new(&[BARE, dark, &[("strings", strings)]]);
            let first = rig.strike(45.0, 1.0, 0.5);
            let smooth = roughest(at(&first, RATE, 0.2, 0.2));
            for i in 0..12 {
                rig.strike(45.0, 1.0, 0.21 + 0.003 * i as f32);
                let x = rig.strike(if i % 2 == 0 { 45.0 } else { 52.0 }, 0.02, 0.1);
                let rough = roughest(&x);
                assert!(rough < 3.0 * smooth + 1e-4, "{rough} against {smooth}");
            }
        }
    }

    /// Each setting that acts on a sounding string, from end to end.
    #[test]
    fn no_setting_clicks() {
        let dark = &[
            ("position", 0.4),
            ("hardness", 0.0),
            ("damping", 0.7),
            ("decay", 20.0),
            ("width", 1.0),
        ];
        for (key, values) in [
            ("decay", [20.0, 1.0]),
            ("damping", [0.7, 1.0]),
            ("mute", [0.0, 1.0]),
            ("coupling", [0.0, 1.0]),
            ("spread", [0.0, 20.0]),
            ("tension", [0.0, 1.0]),
            ("pickup", [0.0, 0.5]),
            ("body", [0.0, 1.0]),
            ("body_size", [0.3, 3.0]),
            ("width", [0.0, 1.0]),
            ("gain", [0.2, 1.0]),
            ("release", [0.02, 20.0]),
            ("free_above", [200.0, 20_000.0]),
            ("position", [0.02, 0.5]),
            ("hardness", [0.0, 1.0]),
            ("stiffness", [0.0, 1.0]),
            ("harmonic", [1.0, 8.0]),
            ("detune_semi", [0.0, 2.0]),
            ("detune_cents", [0.0, 100.0]),
        ] {
            for strings in [1.0, 3.0] {
                for [from, to] in [values, [values[1], values[0]]] {
                    let mut rig = Rig::new(&[BARE, dark, &[("strings", strings)], &[(key, from)]]);
                    rig.strike(45.0, 1.0, 0.2);
                    let before = roughest(&rig.hold(0.05));
                    rig.set(key, to);
                    let rough = roughest(&rig.hold(0.1));
                    // (A quick slide bends the wave.)
                    let bends = if key.starts_with("detune") {
                        2e-3
                    } else {
                        8e-4
                    };
                    assert!(
                        rough < 4.0 * before + bends,
                        "{key} {from} to {to}, {strings} strings: {rough} against {before}"
                    );
                }
            }
        }
    }

    #[test]
    fn it_can_be_bent() {
        for settings in [&[][..], &[("stiffness", 0.6), ("strings", 3.0)]] {
            for midi in [40.0, 57.0, 76.0] {
                let mut rig = Rig::new(&[BARE, &[("decay", 20.0)], settings]);
                rig.strike(midi, 1.0, 0.3);
                rig.play(0.2, |t| 10.0 * t, None);
                rig.hz *= (2.0f32 / 12.0).exp2();
                let x = rig.hold(1.2);
                let want = hz(midi + 2.0) as f64;
                let off = cents(partial(at(&x, RATE, 0.1, 1.0), RATE, want).0, want);
                assert!(off.abs() < 1.5, "{midi}: {off} cents after a bend");
                // It is still the same bright string.
                let mut rig = Rig::new(&[BARE, &[("decay", 20.0)], settings]);
                rig.strike(midi + 1.0, 1.0, 0.5);
                let straight = rig.hold(1.2);
                let kept = db(rms(&x[..9_600])) - db(rms(&straight[..9_600]));
                assert!(kept.abs() < 2.0, "{midi}: {kept} dB");
            }
        }
    }

    /// The highs and the level of a note under vibrato are those of a still one.
    #[test]
    fn vibrato_costs_nothing() {
        let play = |cents: f32| {
            let mut rig = Rig::new(&[BARE, &[("decay", 10.0)]]);
            rig.strike(57.0, 1.0, 0.1);
            let wave = |t: f32| 0.01 * cents * (TAU * 5.5 * t).sin();
            let [x, _] = rig.play(2.0, wave, None);
            // The power above some 2 kHz, by a difference of differences.
            let highs: Vec<f32> = x.windows(3).map(|w| w[2] - 2.0 * w[1] + w[0]).collect();
            let late = at(&x, RATE, 1.0, 0.9);
            (db(rms(late)), db(rms(at(&highs, RATE, 1.0, 0.9))))
        };
        let (still, moving) = (play(0.0), play(30.0));
        assert!((still.0 - moving.0).abs() < 0.5, "{still:?} {moving:?}");
        assert!((still.1 - moving.1).abs() < 1.5, "{still:?} {moving:?}");
    }

    #[test]
    fn it_ends_in_silence() {
        let buzzing = &[("buzz", 0.5), ("pickup", 0.2)];
        for settings in [&[][..], GRAND, buzzing, PLAYERS] {
            let mut rig = Rig::new(&[settings]);
            for midi in [33.0, 57.0, 81.0] {
                rig.strike(midi, 1.0, 0.3);
                rig.release(4.0);
                let x = rig.release(0.1);
                assert!(rig.node.core.asleep, "{midi} is still awake");
                assert!(x.iter().all(|x| *x == 0.0), "{midi}: {}", peak(&x));
            }
        }
    }

    /// The longest, brightest, tightest coupled strings never gain anything.
    #[test]
    fn it_never_runs_away() {
        for (strings, buzz) in [(1.0, 0.0), (4.0, 0.0), (2.0, 1.0), (4.0, 1.0)] {
            for midi in [12.0, 45.0, 100.0] {
                let mut rig = Rig::new(&[&[
                    ("strings", strings),
                    ("buzz", buzz),
                    ("coupling", 1.0),
                    ("decay", 60.0),
                    ("decay_key", 0.0),
                    ("damping", 0.0),
                    ("spread", 30.0),
                    ("stiffness", 1.0),
                    ("tension", 1.0),
                    ("hardness", 1.0),
                ]]);
                let start = peak(&rig.strike(midi, 1.0, 1.0));
                rig.hold(3.0);
                let end = peak(&rig.hold(1.0));
                assert!(start < 2.0, "{strings} strings at {midi}: {start}");
                assert!(end < 1.1 * start, "{strings} at {midi}: {start} to {end}");
            }
        }
    }

    /// Noise into the string comes out as its pitch.
    #[test]
    fn a_sound_can_drive_it() {
        let mut rng = Rng::new(3);
        let noise: Vec<f32> = (0..96_000).map(|_| 0.3 * rng.bipolar()).collect();
        for midi in [45.0, 69.0] {
            let mut rig = Rig::new(&[BARE, &[("exciter", 2.0), ("stiffness", 0.0)]]);
            (rig.hz, rig.gate) = (hz(midi), 1.0);
            let [x, _] = rig.play(1.99, |_| 0.0, Some(&noise));
            let x = at(&x, RATE, 0.9, 1.0);
            assert!((0.05..0.8).contains(&rms(x)), "{midi}: {}", rms(x));
            let f0 = hz(midi) as f64;
            let (_, on) = partial(x, RATE, f0);
            let (s, off) = ((f0 * 1.5), 0.0f64);
            let off = off.max(partial(x, RATE, s).1);
            assert!(db(on) > db(off) + 20.0, "{midi}: {on} against {off}");
        }
    }

    /// Strings that ring as long as they can.
    const LIVELY: &[(&str, f32)] = &[
        ("exciter", 2.0),
        ("decay", 60.0),
        ("decay_key", 0.0),
        ("damping", 0.0),
        ("stiffness", 0.0),
        ("coupling", 0.0),
    ];

    #[test]
    fn a_sound_it_rings_to_does_not_pile_up() {
        for midi in [45.0, 96.0, 105.0] {
            for strings in [1.0, 4.0] {
                let mut rig = Rig::new(&[BARE, LIVELY, &[("strings", strings)]]);
                rig.set("spread", 0.0);
                (rig.hz, rig.gate) = (hz(midi), 1.0);
                let step = rig.hz as f64 / RATE as f64;
                let tone: Vec<f32> = (0..240_000)
                    .map(|i| (TAU64 * step * i as f64).sin() as f32)
                    .collect();
                let [x, _] = rig.play(4.99, |_| 0.0, Some(&tone));
                assert!(peak(&x) < 2.0, "{midi}, {strings} strings: {}", peak(&x));
                let held = rms(&x[192_000..]);
                assert!((0.1..1.0).contains(&held), "{midi}: {held}");
            }
        }
    }

    #[test]
    fn what_does_not_move_does_not_push_it_away() {
        for midi in [45.0, 105.0] {
            let mut rig = Rig::new(&[BARE, LIVELY]);
            (rig.hz, rig.gate) = (hz(midi), 1.0);
            let [x, _] = rig.play(0.99, |_| 0.0, Some(&[1.0; 48_000]));
            assert!(peak(&x) < 2.0, "{midi}: {}", peak(&x));
            // It plays its next note as if nothing had been.
            rig.set("exciter", 0.0);
            let x = rig.strike(midi, 1.0, 0.3);
            assert!(peak(&x) < 2.0, "{midi}: {} after it", peak(&x));
        }
    }

    #[test]
    fn a_soft_hammer_stays_soft_on_high_keys() {
        for (hardness, position) in [(0.0, 0.12), (0.3, 0.12), (0.3, 0.02), (0.6, 0.02)] {
            let settings = [("hardness", hardness), ("position", position)];
            let mut middle = 0.0;
            for midi in [72.0, 96.0, 102.0, 108.0, 114.0, 120.0] {
                let mut rig = Rig::new(&[GRAND, &settings]);
                let x = rig.strike(midi, 1.0, 0.3);
                assert!(peak(&x) < 2.0, "{midi} {settings:?}: {}", peak(&x));
                let mut rig = Rig::new(&[GRAND, &settings]);
                let x = rig.strike(midi, 0.05, 0.3);
                let level = db(rms(&x[..4_800]));
                if midi == 72.0 {
                    middle = level;
                }
                let up = level - middle;
                assert!(up < 6.0, "{midi} {settings:?}: {up} dB up");
            }
        }
    }

    #[test]
    fn a_finger_where_it_is_plucked_leaves_the_level() {
        // Plucked in the middle there is little of the eighth partial.
        for midi in [24.0, 45.0] {
            let level = |harmonic: f32| {
                let settings = [("harmonic", harmonic), ("position", 0.5)];
                let x = Rig::new(&[BARE, &settings]).strike(midi, 1.0, 0.3);
                assert!(peak(&x) < 2.5, "{midi}, {harmonic}: {}", peak(&x));
                db(rms(&x[..4_800]))
            };
            let up = level(8.0) - level(1.0);
            assert!(up < 5.0, "{midi}: {up} dB up");
        }
    }

    #[test]
    fn a_body_that_changes_its_size_gains_nothing() {
        let mut rig = Rig::new(&[&[("body", 1.0), ("decay", 20.0)]]);
        let mut top = peak(&rig.strike(24.0, 1.0, 0.05));
        for i in 0..750 {
            rig.set("body_size", if i % 2 == 0 { 0.5 } else { 3.0 });
            top = top.max(peak(&rig.hold(0.002_7)));
        }
        assert!(top < 3.0, "{top}");
    }

    #[test]
    fn a_stutter_does_not_pile_up() {
        // A key every other frame.
        let mut rig = Rig::new(&[&[("decay", 20.0), ("hardness", 1.0)]]);
        let gate: Vec<f32> = (0..BLOCK).map(|i| (i % 2) as f32).collect();
        let (pitch, gate) = (source(&[27.5; BLOCK]), source(&gate));
        let mut inputs = Inputs::new();
        inputs.insert(PortId::GlobalFrequency, &pitch);
        inputs.insert(PortId::CombinedGate, &gate);
        for _ in 0..20 {
            let (mut out, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut out);
            outputs.insert(PortId::AudioOutput1, &mut right);
            rig.node.render(&inputs, &mut outputs, BLOCK);
            drop(outputs);
            assert!(peak(&out) < 8.0, "{}", peak(&out));
        }
    }

    #[test]
    fn players_pluck_one_after_the_other() {
        // How many times the sound starts anew: a string that another player plucks.
        let starts = |scatter: f32| {
            let mut rig = Rig::new(&[PLAYERS, &[("scatter", scatter), ("body", 0.0)]]);
            let x = rig.strike(60.0, 1.0, 0.1);
            let level: Vec<f64> = x.chunks(48).map(rms).collect();
            let most = level.iter().fold(0.0f64, |a, b| a.max(*b));
            level.iter().position(|y| *y > 0.7 * most).unwrap()
        };
        assert!(starts(0.0) <= 4, "{} ms", starts(0.0));
        let apart = starts(40.0);
        assert!((5..45).contains(&apart), "{apart} ms");
        // It is as loud either way, and every time.
        let level = |rig: &mut Rig| db(loudness(&rig.strike(57.0, 1.0, 0.8), RATE));
        let mut scattered = Rig::new(&[PLAYERS]);
        let together = level(&mut Rig::new(&[PLAYERS, &[("scatter", 0.0)]]));
        let mut last = Vec::new();
        for _ in 0..12 {
            let own = level(&mut scattered);
            assert!((own - together).abs() < 3.0, "{own} against {together} dB");
            assert!(!last.contains(&own), "two notes are the same");
            last.push(own);
        }
        // One string has one player.
        let one = |scatter: f32| {
            let one = [("strings", 1.0), ("scatter", scatter)];
            Rig::new(&[&one]).strike(57.0, 1.0, 0.3)
        };
        assert!(one(0.0) == one(30.0));
    }

    #[test]
    fn the_wood_is_steady_at_every_rate_and_key() {
        for rate in [8_000.0, 44_100.0, 48_000.0, 192_000.0] {
            for midi in [12.0, 24.0, 40.0, 57.0, 72.0, 96.0, 120.0] {
                for body in [0.5, 1.0] {
                    let mut rig = Rig::at(rate, &[PLAYERS, &[("body", body), ("knock", 1.0)]]);
                    let x = rig.strike(midi, 1.0, 0.5);
                    let what = format!("{midi} at {rate}, body {body}: {}", peak(&x));
                    assert!(peak(&x) < 3.0 && peak(&x) > 0.05, "{what}");
                    let end = rig.release(2.0);
                    assert!(peak(at(&end, rate, 1.8, 0.1)) < 0.03, "{what}");
                }
            }
        }
    }

    /// Low notes sound on a large body: what is there of a double bass is not there
    /// of a violin.
    #[test]
    fn the_body_grows_with_the_note() {
        let low = |key: f32| {
            let set = [("body_key", key), ("scatter", 0.0), ("noise", 0.0)];
            let x = Rig::new(&[PLAYERS, &set]).strike(31.0, 1.0, 0.5);
            let of = |n: f64| partial(at(&x, RATE, 0.05, 0.4), RATE, n * hz(31.0) as f64).1;
            let many = (6..12).map(|n| of(n as f64).powi(2)).sum::<f64>().sqrt();
            db((of(1.0).powi(2) + of(2.0).powi(2)).sqrt() / many)
        };
        let (bass, violin) = (low(1.0), low(0.0));
        assert!(bass > violin + 8.0, "{bass} and {violin} dB");
    }
}
