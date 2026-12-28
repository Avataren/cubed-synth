//! A combustion engine, from a one-cylinder two-stroke to a V12 or a truck's
//! diesel: a crankshaft that fires its cylinders in turn, their exhaust pulses
//! through one or two pipes and a muffler, the intake's gulps through its own
//! pipe, the block's knock. Two inputs drive it, as a vehicle does: speed
//! (`rpm`) and `load`, the throttle.
//!
//! What comes from where:
//!
//! - A pulse is a sum of decaying exponentials that starts at the exact instant
//!   the exhaust valve opens, between samples, and rises through three poles: its
//!   spectrum falls 24 dB an octave above the rise, so nothing is left to fold
//!   back at any speed, without oversampling.
//! - More load is a higher, steeper pulse (the pressure left in the cylinder; a
//!   strong wave steepens in the pipe) with more noise in it, a hotter and so
//!   shorter-sounding pipe, and an open throttle that lets the intake be heard.
//! - No two strokes are alike: each cylinder has a strength of its own, each
//!   stroke a random one, more at idle, and a strong stroke speeds the crank up.
//! - Lifting off leaves fuel in the pipe that pops for a second or two (`crackle`),
//!   with a stroke or a moment after it.
//! - The firing order is where a burble comes from: strokes that come late
//!   (`uneven`: a V-twin), headers of different lengths (`headers`: a boxer), two
//!   pipes that take turns irregularly (a cross-plane V8).
//!
//! `quality` says what the gas sounds like. "Classic" has white noise in the intake, in the
//! knock and wherever gas flows, which lies over the engine as one even hiss. "Clean" has
//! noise only while a stroke rushes out, more than the pipe has all the time, dulled as
//! gas in a pipe is; the knock is a blow on the block; and what is over 1 kHz comes from the
//! strokes themselves: `edge` is how steep their waves have become on their way, and how much
//! of it is heard as the open end of a pipe throws it, which has little use for lows.
//!
//! `cubed-mixer` has an engine voice too (its `engine` module): a car complete with
//! tyres and wind that a game drives without a patch. This one is the part of a
//! patch: per voice, for filters, envelopes and other generators to work on.
//!
//! The gate is the ignition: a note starts the engine (on the `starter` motor first, if it
//! has one and `start` is above 0), letting go stops it.

use super::kit::{self, exp2, DcBlocker, DelayLine, Edge, Gate, Lane, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const CYLINDERS: usize = 1;
const CYCLE: usize = 2;
const LAYOUT: usize = 3;
const UNEVEN: usize = 4;
const HEADERS: usize = 5;
const RPM: usize = 6;
const LOAD: usize = 7;
const IDLE: usize = 8;
const REDLINE: usize = 9;
const INERTIA: usize = 10;
const START: usize = 11;
const DISPLACEMENT: usize = 12;
const PIPE: usize = 13;
const RESONANCE: usize = 14;
const MUFFLER: usize = 15;
const INTAKE: usize = 16;
const INTAKE_PIPE: usize = 17;
const NOISE: usize = 18;
const CLATTER: usize = 19;
const ROUGH: usize = 20;
const LOPE: usize = 21;
const CRACKLE: usize = 22;
const WIDTH: usize = 23;
const GAIN: usize = 24;
const STARTER: usize = 25;
const QUALITY: usize = 26;
const EDGE: usize = 27;
const PARAMS: usize = 28;

const MAX_CYLINDERS: usize = 12;
/// The strongest wave an open pipe throws, against a stroke at idle of about a third.
const MOST: f32 = 0.9;
/// Coefficients are worked out this often, counted from the engine's start.
const TICK: usize = 16;
/// The other bank's pipe is this much longer, and the listener further from it.
const BANK_LENGTH: f32 = 1.17;
const BANK_LEVEL: f32 = 0.75;
/// The knock comes this part of a cycle before the exhaust opens (130 degrees of
/// 720).
const KNOCK_LEAD: f32 = 0.18;
/// The longest pipe there and back in the slowest gas, in seconds.
const LONGEST: f32 = 2.0 * 6.0 * BANK_LENGTH / 460.0;

/// The strokes of a cross-plane four (270, 180, 90, 180 degrees apart).
const CROSS_FOUR: [f32; 4] = [0.0, 0.375, 0.625, 0.75];
/// Pops that may be on their way at once, beside the strokes.
const POPS: usize = 4;
/// How fast a starter turns an engine (rpm), and the pitch of its whine.
const STARTER_RPM: f32 = 230.0;
const STARTER_HZ: f32 = 420.0;

/// Which pipe the cylinders fire into, by firing order: a cross-plane V8 fires
/// left, right, left, left, right, left, right, right.
const CROSS_PLANE: [u8; 8] = [0, 1, 0, 0, 1, 0, 1, 1];

pub struct Engine {
    rpm: Lane,
    load: Lane,
    crackle: Lane,
    muffler: Lane,
    gain: Lane,
    gate: Gate,
    core: Core,
}

impl VoiceModule for Engine {
    const SPEC: NodeSpec = NodeSpec::module(
        "engine",
        "Combustion engine",
        Category::Generator,
        &[
            system(PortId::CombinedGate, "Gate"),
            modulated(PortId::ParamMod1, "Speed"),
            modulated(PortId::ParamMod2, "Load"),
            modulated(PortId::ParamMod3, "Crackle"),
            modulated(PortId::ParamMod4, "Muffler"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
            audio_out(PortId::AudioOutput2, "Exhaust"),
            audio_out(PortId::AudioOutput3, "Intake and block"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::int("cylinders", "Cylinders", 1.0, MAX_CYLINDERS as f64, 4.0),
            ParamSpec::enumeration("cycle", "Cycle", &["Four-stroke", "Two-stroke"], 0),
            ParamSpec::enumeration(
                "layout",
                "Exhaust",
                &["One pipe", "Two banks", "Cross-plane"],
                0,
            ),
            ParamSpec::float("uneven", "Uneven firing", 0.0, 1.0, 0.0),
            ParamSpec::float("headers", "Uneven headers", 0.0, 10.0, 0.0).unit("ms"),
            ParamSpec::float("rpm", "Speed", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod1),
            ParamSpec::float("load", "Load", 0.0, 1.0, 0.3).modulated_by(PortId::ParamMod2),
            ParamSpec::float("idle", "Idle", 100.0, 4_000.0, 850.0).unit("rpm"),
            ParamSpec::float("redline", "Redline", 500.0, 20_000.0, 6_500.0).unit("rpm"),
            ParamSpec::float("inertia", "Inertia", 0.0, 2.0, 0.06).unit("s"),
            ParamSpec::float("start", "Start and stop", 0.0, 4.0, 0.0).unit("s"),
            ParamSpec::float("displacement", "Cylinder size", 0.05, 3.0, 0.5)
                .unit("l")
                .log(),
            ParamSpec::float("pipe", "Exhaust length", 0.2, 6.0, 2.2)
                .unit("m")
                .log(),
            ParamSpec::float("resonance", "Resonance", 0.0, 1.0, 0.6),
            ParamSpec::float("muffler", "Muffler", 0.0, 1.0, 0.35).modulated_by(PortId::ParamMod4),
            ParamSpec::float("intake", "Intake", 0.0, 1.0, 0.35),
            ParamSpec::float("intake_pipe", "Intake length", 0.1, 1.5, 0.45)
                .unit("m")
                .log(),
            ParamSpec::float("noise", "Gas noise", 0.0, 1.0, 0.35),
            ParamSpec::float("clatter", "Clatter", 0.0, 1.0, 0.15),
            ParamSpec::float("rough", "Roughness", 0.0, 1.0, 0.25),
            ParamSpec::float("lope", "Lope", 0.0, 1.0, 0.0),
            ParamSpec::float("crackle", "Crackle", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod3),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.4),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::boolean("starter", "Starter motor", true).fresh(0.0),
            ParamSpec::enumeration("quality", "Quality", &["Classic", "Clean"], 0).fresh(1.0),
            ParamSpec::float("edge", "Edge of the strokes", 0.0, 1.0, 0.0).fresh(0.4),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Engine {
            rpm: lane(RPM),
            load: lane(LOAD),
            crackle: lane(CRACKLE),
            muffler: lane(MUFFLER),
            gain: lane(GAIN),
            gate: Gate::default(),
            core: Core::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            RPM => self.rpm.set(value),
            LOAD => self.load.set(value),
            CRACKLE => self.crackle.set(value),
            MUFFLER => self.muffler.set(value),
            GAIN => self.gain.set(value),
            _ => self.core.set(index, value),
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let port = PortId::CombinedGate;
        let core = &mut self.core;
        let controls = Controls {
            rpm: self.rpm.fill(inputs, frames),
            load: self.load.fill(inputs, frames),
            crackle: self.crackle.fill(inputs, frames),
            muffler: self.muffler.fill(inputs, frames),
        };
        let gain = self.gain.fill(inputs, frames);
        let mut at = 0;
        while at < frames {
            let edge = self.gate.next(inputs, port, at, frames);
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&controls, at, to);
            at = to;
            if let Some((i, edge)) = edge {
                core.ignition(edge == Edge::On);
                // The edge's own frame, so the next search starts after it.
                core.run(&controls, i, i + 1);
                at = i + 1;
            }
        }
        core.flush();
        let (exhaust, block, side) = (&core.exhaust, &core.block, &core.side);
        let mut write = |port, part: &dyn Fn(usize) -> f32| {
            if let Some(out) = outputs.get_mut(&port) {
                for i in 0..frames {
                    out[i] = part(i) * gain[i];
                }
            }
        };
        write(PortId::AudioOutput0, &|i| exhaust[i] + block[i] + side[i]);
        write(PortId::AudioOutput1, &|i| exhaust[i] + block[i] - side[i]);
        write(PortId::AudioOutput2, &|i| exhaust[i]);
        write(PortId::AudioOutput3, &|i| block[i]);
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.stop();
    }

    fn keeps_sounding(&self) -> bool {
        self.core.running
    }
}

/// The block's control signals.
struct Controls<'a> {
    rpm: &'a [f32],
    load: &'a [f32],
    crackle: &'a [f32],
    muffler: &'a [f32],
}

/// The exponentials of an exhaust pulse: the blowdown, the piston's push after
/// it, and the three of the rise.
const POLES: usize = 5;

/// Decays per sample, and what a pulse of height 1 adds to each exponential.
#[derive(Clone, Copy, Default)]
struct Shape {
    /// Decay rates, per sample.
    rate: [f32; POLES],
    decay: [f32; POLES],
    blow: [f32; POLES],
    push: [f32; POLES],
}

impl Shape {
    /// Time constants in samples: the two decays and the rise.
    fn new(blow: f32, push: f32, rise: f32) -> Shape {
        let rise = rise.min(0.4 * blow.min(push));
        let b = [1.0 / rise, 1.6 / rise, 2.5 / rise];
        let (blow, push) = (1.0 / blow, 1.0 / push);
        let rate = [blow, push, b[0], b[1], b[2]];
        let part = |a: f32| {
            // Partial fractions of b0 b1 b2 / ((s + a)(s + b0)(s + b1)(s + b2)).
            let all = b[0] * b[1] * b[2];
            [
                all / ((b[0] - a) * (b[1] - a) * (b[2] - a)),
                all / ((a - b[0]) * (b[1] - b[0]) * (b[2] - b[0])),
                all / ((a - b[1]) * (b[0] - b[1]) * (b[2] - b[1])),
                all / ((a - b[2]) * (b[0] - b[2]) * (b[1] - b[2])),
            ]
        };
        let (p, q) = (part(blow), part(push));
        Shape {
            rate,
            decay: rate.map(neg_exp),
            blow: [p[0], 0.0, p[1], p[2], p[3]],
            push: [0.0, q[0], q[1], q[2], q[3]],
        }
    }
}

/// `e^-x`.
#[inline(always)]
fn neg_exp(x: f32) -> f32 {
    exp2(x * -std::f32::consts::LOG2_E)
}

/// A pipe closed at the valve and open at the end, where part of the wave turns
/// back upside down, the highs less than the lows: it rings at odd multiples of
/// c / 4L.
struct Pipe {
    line: DelayLine,
    delay: f32,
    step: f32,
    low: f32,
}

impl Pipe {
    fn new(seconds: f32, ctx: &Context) -> Pipe {
        Pipe {
            line: DelayLine::new((seconds * ctx.sample_rate) as usize + 8),
            delay: 0.0,
            step: 0.0,
            low: 0.0,
        }
    }

    /// The length there and back, to reach over the next tick.
    fn aim(&mut self, samples: f32) {
        let samples = samples.min(self.line.max_delay()).max(2.0);
        if self.delay == 0.0 {
            self.delay = samples;
        }
        self.step = (samples - self.delay) * (1.0 / TICK as f32);
    }

    /// What leaves the open end while `x` comes in at the valve.
    #[inline(always)]
    fn next(&mut self, x: f32, reflect: f32, damp: f32) -> f32 {
        self.delay += self.step;
        // One less: the sample written last is one old already.
        let end = self.line.cubic(self.delay - 1.0);
        self.low += damp * (end - self.low);
        let back = reflect * self.low;
        self.line.write(x - back);
        end - back
    }

    fn clear(&mut self) {
        self.line.clear();
        self.delay = 0.0;
        self.low = 0.0;
    }
}

struct Core {
    rate: f32,
    rng: Rng,
    /// The settings as set, and as they glide.
    set: [f32; PARAMS],
    now: [f32; PARAMS],
    glide: f32,
    started: bool,

    // The crank.
    count: usize,
    /// When in the cycle each stroke fires, into which pipe, how strong.
    angle: [f32; MAX_CYLINDERS],
    bank: [u8; MAX_CYLINDERS],
    strength: [f32; MAX_CYLINDERS],
    luck: [f32; MAX_CYLINDERS],
    /// Which part of the longest header each cylinder's is longer by.
    header: [f32; MAX_CYLINDERS],
    /// When (on the clock, in samples) what is on its way reaches the collector:
    /// the strokes, by their place in the order, then the pops. And the first.
    due: [f64; MAX_CYLINDERS + POPS],
    bang: [f32; POPS],
    first_due: f64,
    clock: f64,
    phase: f32,
    fire_next: usize,
    knock_next: usize,
    /// Speed and load, smoothed twice.
    speed: [f32; 2],
    load: [f32; 2],
    speed_coef: f32,
    load_coef: f32,
    cycles_per_rpm: f32,
    /// The part of its speed the engine turns at while it starts and stops.
    spin: f32,
    catch_coef: f32,
    stall_coef: f32,
    /// Seconds the starter has left to turn it, how loud it whines, its phase.
    cranking: f32,
    whine: f32,
    whine_phase: f32,
    level: f32,
    on: bool,
    running: bool,
    /// How much faster than its speed the crank turns after a strong stroke.
    lead: f32,
    streak: f32,
    /// Fuel left in the pipe.
    fuel: f32,

    // Coefficients, per tick.
    tick: usize,
    shape: Shape,
    blow: f32,
    push: f32,
    spread: f32,
    streaks: f32,
    follow: f32,
    pops: f32,
    gas: f32,
    bang_noise: f32,
    rush: f32,
    rush_coef: f32,
    reflect: f32,
    intake_decay: [f32; 3],
    intake_rate: [f32; 3],
    intake_part: [f32; 3],
    intake_level: f32,
    chamber: f32,
    dull: f32,
    knock: f32,

    clean: bool,
    /// How many pops there should have been since the last one.
    waiting: f32,
    /// How fast the mean of the flow follows it.
    even: f32,
    wind_coef: f32,
    /// What the end of the pipe adds over `bark_coef`.
    bark: f32,
    bark_coef: f32,

    // The sound.
    /// Dulled noise, for the exhaust and (twice) for the intake.
    wind: [f32; 2],
    /// What flows through each pipe all the time.
    steady: [f32; 2],
    /// The lows of the exhaust and of what is apart in it.
    lows: [f32; 2],
    pulses: [[f32; POLES]; 2],
    pop: [f32; 2],
    pop_decay: f32,
    gulp: [f32; 3],
    pipes: [Pipe; 3],
    muffle: DelayLine,
    chamber_delay: f32,
    dulled: [f32; 2],
    dc: [DcBlocker; 2],
    hit: f32,
    hit_decay: f32,
    ring: Ring,
    apart: f32,
    exhaust: Vec<f32>,
    block: Vec<f32>,
    /// Left less right, halved.
    side: Vec<f32>,
}

/// What comes of one frame.
struct Frame {
    exhaust: f32,
    block: f32,
    side: f32,
}

/// Four decaying resonances side by side.
#[derive(Clone, Copy, Default)]
struct Ring {
    a: [f32; 4],
    b: [f32; 4],
    re: [f32; 4],
    im: [f32; 4],
    level: [f32; 4],
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let mut rng = Rng::new(ctx.seed);
        let pipe = |seconds| Pipe::new(seconds, ctx);
        let strength = std::array::from_fn(|_| rng.bipolar());
        let header = std::array::from_fn(|_| rng.unit());
        let dc = DcBlocker::new(14.0, ctx.sample_rate);
        Core {
            rate: ctx.sample_rate,
            rng,
            set: [0.0; PARAMS],
            now: [0.0; PARAMS],
            glide: kit::time_coef(0.02, ctx.sample_rate / TICK as f32),
            started: false,
            count: 0,
            angle: [0.0; MAX_CYLINDERS],
            bank: [0; MAX_CYLINDERS],
            strength,
            luck: [1.0; MAX_CYLINDERS],
            header,
            due: [f64::INFINITY; MAX_CYLINDERS + POPS],
            bang: [0.0; POPS],
            first_due: f64::INFINITY,
            clock: 0.0,
            phase: 0.0,
            fire_next: 0,
            knock_next: 0,
            speed: [0.0; 2],
            load: [0.0; 2],
            speed_coef: 1.0,
            load_coef: kit::time_coef(0.015, ctx.sample_rate),
            cycles_per_rpm: 0.0,
            spin: 0.0,
            catch_coef: 1.0,
            stall_coef: 1.0,
            cranking: 0.0,
            whine: 0.0,
            whine_phase: 0.0,
            level: 0.0,
            on: false,
            running: false,
            lead: 0.0,
            streak: 0.0,
            fuel: 0.0,
            tick: 0,
            shape: Shape::default(),
            blow: 0.0,
            push: 0.0,
            spread: 0.0,
            streaks: 0.0,
            follow: 0.0,
            pops: 0.0,
            gas: 0.0,
            bang_noise: 0.0,
            rush: 0.0,
            rush_coef: 0.0,
            reflect: 0.0,
            intake_decay: [0.0; 3],
            intake_rate: [0.0; 3],
            intake_part: [0.0; 3],
            intake_level: 0.0,
            chamber: 0.0,
            dull: 0.0,
            knock: 0.0,
            clean: false,
            waiting: 0.0,
            even: 0.0,
            wind_coef: 0.0,
            bark: 0.0,
            bark_coef: 0.0,
            wind: [0.0; 2],
            steady: [0.0; 2],
            lows: [0.0; 2],
            pulses: [[0.0; POLES]; 2],
            pop: [0.0; 2],
            pop_decay: 0.0,
            gulp: [0.0; 3],
            pipes: [pipe(LONGEST), pipe(LONGEST), pipe(0.01)],
            muffle: DelayLine::new((0.004 * ctx.sample_rate) as usize + 8),
            chamber_delay: 0.8 / 480.0 * ctx.sample_rate,
            dulled: [0.0; 2],
            dc: [dc; 2],
            hit: 0.0,
            hit_decay: 0.0,
            ring: Ring::default(),
            apart: 0.0,
            side: vec![0.0; ctx.block_size],
            exhaust: vec![0.0; ctx.block_size],
            block: vec![0.0; ctx.block_size],
        }
    }

    fn set(&mut self, index: usize, value: f32) {
        self.set[index] = match index {
            // A cylinder twice as wide does everything twice as slow.
            DISPLACEMENT => (value * 2.0).cbrt(),
            _ => value,
        };
        if !self.started {
            self.now[index] = self.set[index];
        }
        match index {
            CYLINDERS | LAYOUT | UNEVEN => self.arrange(),
            INERTIA => {
                // Never less than a game's frame: a control that steps at 60 Hz
                // must not be heard to.
                self.speed_coef = kit::time_coef(0.5 * value.max(0.025), self.rate);
            }
            START => {
                self.catch_coef = kit::time_coef(value * 0.12, self.rate);
                self.stall_coef = kit::time_coef(value * 0.3, self.rate);
            }
            CYCLE => self.cycles_per_rpm = if value == 0.0 { 1.0 } else { 2.0 } / 120.0,
            _ => {}
        }
    }

    /// Works out the firing order.
    fn arrange(&mut self) {
        let n = (self.set[CYLINDERS] as usize).clamp(1, MAX_CYLINDERS);
        self.count = n;
        for k in 0..n {
            // Every other stroke is late, by up to half an interval.
            let late = if k % 2 == 1 {
                0.5 * self.set[UNEVEN]
            } else {
                0.0
            };
            self.angle[k] = (k as f32 + late) / n as f32;
            if n == 4 && self.set[LAYOUT] == 2.0 {
                self.angle[k] = CROSS_FOUR[k];
            }
            self.bank[k] = match self.set[LAYOUT] as usize {
                0 => 0,
                1 => (k % 2) as u8,
                _ if n == 4 => 0,
                _ => CROSS_PLANE[k % 8],
            };
        }
        self.fire_next = self.after(self.phase);
        self.knock_next = self.after(wrap(self.phase + KNOCK_LEAD));
    }

    /// The first stroke later in the cycle than `phase`.
    fn after(&self, phase: f32) -> usize {
        let later = self.angle[..self.count].iter().position(|a| *a > phase);
        later.unwrap_or(0)
    }

    fn ignition(&mut self, on: bool) {
        self.on = on;
        if on && !self.running {
            self.running = true;
            self.tick = 0;
            self.cranking = 0.55 * self.set[START] * self.set[STARTER];
            self.spin = if self.cranking > 0.0 { 0.1 } else { 1.0 };
            // A different place in the cycle every time.
            self.phase = self.rng.unit();
            self.fire_next = self.after(self.phase);
            self.knock_next = self.after(wrap(self.phase + KNOCK_LEAD));
            self.started = false;
            // Settings that changed while it stood still are there already.
            self.now = self.set;
        }
    }

    /// Silence, ready for the next start.
    fn stop(&mut self) {
        self.running = false;
        self.on = false;
        self.level = 0.0;
        self.pulses = [[0.0; POLES]; 2];
        self.pop = [0.0; 2];
        self.gulp = [0.0; 3];
        self.wind = [0.0; 2];
        self.steady = [0.0; 2];
        self.lows = [0.0; 2];
        for pipe in &mut self.pipes {
            pipe.clear();
        }
        self.muffle.clear();
        self.dulled = [0.0; 2];
        self.apart = 0.0;
        self.whine = 0.0;
        self.cranking = 0.0;
        self.due = [f64::INFINITY; MAX_CYLINDERS + POPS];
        self.first_due = f64::INFINITY;
        self.clock = 0.0;
        self.hit = 0.0;
        self.ring.re = [0.0; 4];
        self.ring.im = [0.0; 4];
        for dc in &mut self.dc {
            dc.reset();
        }
        self.fuel = 0.0;
        self.lead = 0.0;
        self.streak = 0.0;
        self.waiting = 0.0;
    }

    fn flush(&mut self) {
        for pulse in &mut self.pulses {
            kit::flush(pulse);
        }
        kit::flush(&mut self.pop);
        kit::flush(&mut self.steady);
        kit::flush(&mut self.lows);
        kit::flush(&mut self.gulp);
        kit::flush(&mut self.dulled);
        kit::flush(std::slice::from_mut(&mut self.apart));
        kit::flush(&mut self.ring.re);
        kit::flush(&mut self.ring.im);
        kit::flush(std::slice::from_mut(&mut self.hit));
        for pipe in &mut self.pipes {
            kit::flush(std::slice::from_mut(&mut pipe.low));
        }
    }

    /// The coefficients for the next ticks' frames.
    fn control(&mut self, crackle: f32, muffler: f32) {
        for i in 0..PARAMS {
            self.now[i] += self.glide * (self.set[i] - self.now[i]);
        }
        self.started = true;
        let now = &self.now;
        let rate = self.rate;
        let ms = rate * 0.001;
        let size = now[DISPLACEMENT];
        let (speed, load) = (self.speed[1], self.load[1]);
        let rpm = self.rpm();
        let fires = (rpm * self.cycles_per_rpm * self.count as f32).max(0.5);
        let per_sample = fires / rate;

        // The exhaust pulse: a blowdown of a few milliseconds, cut short when
        // the strokes come fast, on the piston's slower push.
        let blow = 1.0 / (1.0 / (2.4 * ms * size) + 1.2 * per_sample);
        let push = 1.0 / (1.0 / (28.0 * ms) + 1.7 * per_sample);
        self.clean = now[QUALITY] >= 0.5;
        // A strong wave runs up on itself in the pipe, until its front is a wall.
        let steep = 1.0 - now[EDGE] * (0.55 + 0.3 * load);
        let rise = (size * ms * (0.45 - 0.33 * load) * steep).max(2.0);
        self.shape = Shape::new(blow, push, rise);
        self.bark = 3.0 * now[EDGE];
        self.bark_coef = kit::one_pole(600.0 / size.sqrt(), rate);
        // An engine that is switched off, or not yet running, still pumps air.
        self.cranking = (self.cranking - TICK as f32 / rate).max(0.0);
        let lit = self.on && self.cranking <= 0.0;
        let burn = if lit { 1.0 } else { 0.35 };
        // Fast strokes run into each other, which takes from their swing; an
        // engine gets louder with speed all the same.
        let haste = (1.0 + fires * (1.0 / 160.0)).sqrt();
        self.blow = burn * haste * (0.36 + 0.64 * load);
        self.push = burn * haste * (0.2 + 0.2 * load);

        // How much one stroke differs from the next: at idle, more.
        let slack = (1.0 - load) * (1.0 - speed) * (1.0 - speed);
        self.spread = now[ROUGH] * (0.12 + 0.45 * slack);
        self.streaks = now[LOPE] * (0.1 + 0.9 * slack);
        self.follow = 0.05 * (now[ROUGH] + 1.5 * now[LOPE]) * (0.2 + 0.8 * slack);

        // Fuel gathers under load and burns off in the pipe after it.
        let toward = if load > self.fuel { 6.0 } else { 0.7 };
        self.fuel += (load - self.fuel) * (toward * TICK as f32 / rate).min(1.0);
        let lifted = (1.0 - load * 3.0).max(0.0) * (speed * 3.0).min(1.0);
        self.pops = crackle * lifted * (0.1 + self.fuel).min(1.0) * 0.8;
        self.pop_decay = neg_exp(1.0 / (3.0 * ms * size));

        self.rush_coef = kit::one_pole(900.0 + 1_900.0 * load, rate);
        // As much power at every rate and colour.
        let kept = (0.12 * (2.0 - self.rush_coef) / self.rush_coef).sqrt();
        self.gas = now[NOISE] * (0.4 + load) * 1.5 * kept;
        self.bang_noise = 1.6 * kept;
        if self.clean {
            // It may be bright, as there is none of it between the strokes.
            let coef = kit::one_pole(1_400.0 + 2_600.0 * load, rate);
            self.wind_coef = coef;
            let kept = (0.12 * (2.0 - coef) / coef).sqrt();
            self.gas = now[NOISE] * (0.4 + load) * 1.5 * kept;
            self.bang_noise = 3.5 * kept;
            self.even = (0.6 * per_sample).min(0.1);
        }
        // Hot gas carries sound faster.
        let sound = rate / (470.0 + 110.0 * load);
        self.reflect = 0.93 * now[RESONANCE];
        self.pipes[0].aim(2.0 * now[PIPE] * sound);
        self.pipes[1].aim(2.0 * now[PIPE] * BANK_LENGTH * sound);
        self.pipes[2].aim(2.0 * now[INTAKE_PIPE] * rate / 345.0);

        let gulp = 1.0 / (1.0 / (24.0 * ms) + 2.0 * per_sample);
        let r0 = 1.0 / (0.8 * ms * size).min(gulp * 0.35).max(2.0);
        let (k, r1) = (1.0 / gulp, 1.7 * r0);
        self.intake_rate = [k, r0, r1];
        self.intake_decay = self.intake_rate.map(neg_exp);
        self.intake_part = [
            r0 * r1 / ((r0 - k) * (r1 - k)),
            r0 * r1 / ((k - r0) * (r1 - r0)),
            r0 * r1 / ((k - r1) * (r0 - r1)),
        ];
        self.intake_level = now[INTAKE] * (0.12 + 0.88 * load) * burn;

        self.chamber = 0.62 * muffler;
        // From open to a sofa over it, and more gets past it the harder it blows.
        let flow = 1.0 + 0.9 * speed * (0.4 + 0.6 * load);
        let hz = (15_000.0 * exp2(-5.4 * muffler) * flow).min(0.4 * rate);
        self.dull = 1.0 - neg_exp(std::f32::consts::TAU * hz / rate);

        self.knock = now[CLATTER] * now[CLATTER] * (0.55 + 0.45 * speed.max(load)) * burn;
        self.hit_decay = neg_exp(1.0 / (0.5 * ms * size));
        for (i, (hz, time, level)) in [
            (430.0, 5.0, 1.1),
            (1_150.0, 3.5, 0.8),
            (2_300.0, 2.6, 1.0),
            (4_700.0, 1.5, 0.9),
        ]
        .into_iter()
        .enumerate()
        {
            let turn = (hz / (size * rate)).min(0.45);
            let decay = neg_exp(1.0 / (time * ms * size));
            self.ring.a[i] = decay * kit::sin_cycle(turn + 0.25);
            self.ring.b[i] = decay * kit::sin_cycle(turn);
            // The same loudness at every rate and size.
            self.ring.level[i] = level * (0.35 / (time * ms * size)).sqrt();
        }
    }

    fn rpm(&self) -> f32 {
        let (idle, redline) = (self.now[IDLE], self.now[REDLINE]);
        (idle + (redline - idle) * self.speed[1]).max(30.0) * self.spin.max(0.02)
    }

    /// The next exhaust valve opened `ago` samples before now: its pulse sets
    /// out through the header.
    fn open_valve(&mut self, ago: f32) {
        let k = self.fire_next;
        self.fire_next = if k + 1 < self.count { k + 1 } else { 0 };
        let header = self.now[HEADERS] * self.header[k] * 0.001 * self.rate;
        // Out of the way before the cylinder's next.
        let cycle = self.rate / (self.rpm() * self.cycles_per_rpm);
        self.send(k, header.min(0.8 * cycle) - ago);
    }

    /// Puts slot `i` on its way, to arrive in `samples`.
    fn send(&mut self, i: usize, samples: f32) {
        self.due[i] = self.clock + samples as f64;
        self.first_due = self.first_due.min(self.due[i]);
    }

    /// Everything that has arrived by now goes into the pipe.
    fn arrive(&mut self) {
        for i in 0..self.due.len() {
            if self.due[i] <= self.clock {
                let ago = (self.clock - self.due[i]) as f32;
                self.due[i] = f64::INFINITY;
                if i < MAX_CYLINDERS {
                    self.fire(i, ago);
                } else {
                    let bang = self.bang[i - MAX_CYLINDERS];
                    self.pulse(0, bang * 1.8, 0.0, ago);
                    self.pop[0] += bang;
                }
            }
        }
        self.first_due = self.due.iter().copied().fold(f64::INFINITY, f64::min);
    }

    /// Adds a pulse that began `ago` samples before now to a pipe.
    fn pulse(&mut self, bank: usize, blow: f32, push: f32, ago: f32) {
        let shape = &self.shape;
        for i in 0..POLES {
            let add = blow * shape.blow[i] + push * shape.push[i];
            self.pulses[bank][i] += add * neg_exp(shape.rate[i] * ago);
        }
    }

    /// The pulse of stroke `k`.
    fn fire(&mut self, k: usize, ago: f32) {
        let bank = self.bank[k] as usize & 1;
        self.streak = 0.72 * self.streak + 0.7 * self.rng.bipolar();
        let own = 0.35 * self.now[ROUGH] * self.strength[k];
        let shot = own + self.spread * self.rng.bipolar() + self.streaks * self.streak;
        let mut height = (1.0 + shot).max(0.08) * self.luck[k];
        // A stroke that misses leaves its fuel to the cylinder's next.
        let misses = self.rng.unit() < 0.22 * self.streaks;
        self.luck[k] = 1.0;
        if misses {
            height *= 0.15;
            self.luck[k] = 1.45;
        }
        // A strong stroke pushes the crank on.
        self.lead += 0.5 * (self.follow * (height - 1.0) - self.lead);
        let mut pops = self.pops > 0.0;
        if pops && self.clean {
            // Few cylinders have few strokes to pop with: each is the likelier to. And what
            // has long been due comes: no overrun goes by without.
            let likely = self.pops * 0.55 * (8.0 / self.count as f32).sqrt().max(1.0);
            self.waiting += likely;
            pops = self.rng.unit() < likely || self.waiting > 1.2;
            if pops {
                self.waiting = 0.0;
            }
        } else if pops {
            pops = self.rng.unit() < self.pops * 0.55;
        }
        if pops {
            let u = self.rng.unit();
            // (Without a hiss over them none has to be as loud as a shot to be heard.)
            let (least, luck) = if self.clean { (0.6, 0.6) } else { (0.5, 2.4) };
            let bang = self.pops.sqrt() * (least + luck * u * u * u);
            if self.rng.next_u32() & 1 == 0 {
                height += bang * 2.2;
                self.pop[bank] += bang;
            } else {
                // Lit further down the pipe, a moment later.
                let slot = (self.rng.next_u32() >> 8) as usize % POPS;
                self.bang[slot] = bang;
                let wait = (0.004 + 0.03 * self.rng.unit()) * self.rate;
                self.send(MAX_CYLINDERS + slot, wait);
            }
        }
        self.pulse(bank, height * self.blow, height.min(1.6) * self.push, ago);
        // A cylinder half a cycle away begins to breathe in.
        let gulp = self.intake_level * (1.0 + 0.5 * shot).max(0.2);
        for i in 0..3 {
            self.gulp[i] += gulp * self.intake_part[i] * neg_exp(self.intake_rate[i] * ago);
        }
    }

    fn run(&mut self, controls: &Controls<'_>, from: usize, to: usize) {
        if !self.running {
            self.exhaust[from..to].fill(0.0);
            self.block[from..to].fill(0.0);
            self.side[from..to].fill(0.0);
            return;
        }
        for i in from..to {
            if !self.started {
                self.speed = [controls.rpm[i]; 2];
                self.load = [controls.load[i]; 2];
            }
            self.speed[0] += self.speed_coef * (controls.rpm[i] - self.speed[0]);
            self.speed[1] += self.speed_coef * (self.speed[0] - self.speed[1]);
            self.load[0] += self.load_coef * (controls.load[i] - self.load[0]);
            self.load[1] += self.load_coef * (self.load[0] - self.load[1]);
            if self.tick == 0 {
                self.control(controls.crackle[i], controls.muffler[i]);
            }
            self.tick = (self.tick + 1) % TICK;
            let frame = self.frame();
            self.exhaust[i] = frame.exhaust;
            self.block[i] = frame.block;
            self.side[i] = frame.side;
            if !self.on && self.level < 1e-5 {
                self.stop();
                self.exhaust[i + 1..to].fill(0.0);
                self.block[i + 1..to].fill(0.0);
                self.side[i + 1..to].fill(0.0);
                return;
            }
        }
    }

    #[inline(always)]
    fn frame(&mut self) -> Frame {
        // The crank turns; whoever's turn it was since the last frame fires.
        let (target, coef) = if self.cranking > 0.0 && self.on {
            let turned = (STARTER_RPM / self.now[IDLE].max(1.0)).min(1.0);
            (turned, self.load_coef)
        } else if self.on {
            (1.0, self.catch_coef)
        } else {
            (0.0, self.stall_coef)
        };
        self.spin += coef * (target - self.spin);
        let coasting = self.on || self.spin > 0.06;
        let level = if coasting { 1.0 } else { 0.0 };
        self.level += 0.004 * (48_000.0 / self.rate) * (level - self.level);
        let step = (self.rpm() * (1.0 + self.lead) * self.cycles_per_rpm / self.rate).min(0.05);
        self.clock += 1.0;
        let before = self.phase;
        self.phase += step;
        let mut turns = 0;
        while turns < self.count {
            let angle = self.angle[self.fire_next];
            // Past it, in this turn or the one that begins in this frame.
            let past = if angle > before {
                self.phase - angle
            } else {
                self.phase - 1.0 - angle
            };
            if past < 0.0 || past >= step {
                break;
            }
            self.open_valve(past / step);
            turns += 1;
        }
        if self.first_due <= self.clock {
            self.arrive();
        }
        // The knock's turn runs ahead of the exhaust's. Both ends of the step are
        // rounded as the next frame rounds them: a stroke that fell in between
        // would be waited for a whole cycle.
        let ahead = before + KNOCK_LEAD;
        let turn = if ahead >= 1.0 { 1.0 } else { 0.0 };
        let angle = self.angle[self.knock_next];
        let next = if angle > ahead - turn {
            angle
        } else {
            angle + 1.0
        };
        if self.phase + KNOCK_LEAD - turn >= next {
            self.knock_next = (self.knock_next + 1) % self.count;
            let u = self.rng.unit();
            self.hit += self.knock * (0.35 + self.now[ROUGH] * u + 0.65 * u * u);
        }
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }

        // Gas rushing through a port is dull, less so under load.
        self.rush += self.rush_coef * (self.rng.bipolar() - self.rush);
        let noise = self.rush;
        let mut hiss = self.rng.bipolar();
        if self.clean {
            self.wind[0] += self.wind_coef * (hiss - self.wind[0]);
            self.wind[1] += self.wind_coef * (noise - self.wind[1]);
        }
        let mut banks = [0.0f32; 2];
        for b in 0..2 {
            let pulse = &mut self.pulses[b];
            let mut flow = 0.0;
            for i in 0..POLES {
                flow += pulse[i];
                pulse[i] *= self.shape.decay[i];
            }
            self.pop[b] *= self.pop_decay;
            let rush = if self.clean {
                self.steady[b] += self.even * (flow - self.steady[b]);
                let burst = (flow - self.steady[b]).max(0.0);
                self.wind[0] * (self.gas * burst + self.bang_noise * self.pop[b])
            } else {
                noise * (self.gas * flow.max(0.0) + self.bang_noise * self.pop[b])
            };
            banks[b] = flow + rush;
        }
        let damp = self.dull_pipe();
        let a = self.pipes[0].next(banks[0], self.reflect, damp);
        let b = self.pipes[1].next(banks[1], self.reflect, damp);
        let out = self.dc[0].next(a + BANK_LEVEL * b);
        let out = self.thrown(0, out);
        // The muffler: a chamber the wave bounces about in, and wool.
        let held = self.muffle.linear(self.chamber_delay);
        let out = out + self.chamber * (held - out);
        self.muffle.write(out);
        self.dulled[0] += self.dull * (out - self.dulled[0]);
        self.dulled[1] += self.dull * (self.dulled[0] - self.dulled[1]);

        let mut gulp = 0.0;
        for i in 0..3 {
            gulp += self.gulp[i];
            self.gulp[i] *= self.intake_decay[i];
        }
        let gust = if self.clean {
            3.0 * self.wind[1]
        } else {
            0.9 * hiss
        };
        let breath = -gulp * (1.0 + gust * self.now[NOISE]);
        let intake = self.dc[1].next(self.pipes[2].next(breath, 0.8, 0.3 * damp + 0.05));

        if self.clean {
            // A blow, and what is loose rattles along.
            hiss = 0.45 + 0.35 * hiss;
        }
        let x = self.hit * hiss;
        self.hit *= self.hit_decay;
        let ring = &mut self.ring;
        let (mut knock, mut odd) = (0.0, 0.0);
        for i in 0..4 {
            let (re, im) = (ring.re[i], ring.im[i]);
            ring.re[i] = re * ring.a[i] - im * ring.b[i] + x;
            ring.im[i] = re * ring.b[i] + im * ring.a[i];
            let part = ring.im[i] * ring.level[i];
            knock += part;
            odd += if i % 2 == 0 { part } else { -part };
        }
        let whining = self.cranking > 0.0 && self.on;
        if whining || self.whine > 1e-4 {
            self.whine += self.load_coef * (whining as u8 as f32 - self.whine);
            let hz = STARTER_HZ * self.rpm() / STARTER_RPM;
            self.whine_phase = wrap(self.whine_phase + (hz / self.rate).min(0.1));
            let p = self.whine_phase;
            let tone =
                kit::sin_cycle(p) + 0.5 * kit::sin_cycle(2.0 * p) + 0.3 * kit::sin_cycle(3.0 * p);
            let chug = 0.6 + 0.4 * kit::sin_cycle(self.phase * self.count as f32);
            knock += (0.05 * tone + 0.03 * noise) * chug * self.whine;
        }

        // Two pipes come out left and right, the block has its own two sides.
        let apart = if self.set[LAYOUT] == 0.0 {
            0.0
        } else {
            0.5 * (a - BANK_LEVEL * b)
        };
        let apart = self.thrown(1, apart);
        self.apart += self.dull * (apart - self.apart);
        let side = self.now[WIDTH] * (self.apart * 0.9 + 0.7 * odd);
        let level = self.level;
        Frame {
            exhaust: self.dulled[1] * level * 1.15,
            block: (intake * 1.2 + knock) * level,
            side: side * level,
        }
    }

    /// What the open end of a pipe makes of what comes out of it.
    #[inline(always)]
    fn thrown(&mut self, k: usize, x: f32) -> f32 {
        if self.bark <= 0.0 {
            return x;
        }
        self.lows[k] += self.bark_coef * (x - self.lows[k]);
        let y = x + self.bark * (x - self.lows[k]);
        // The air there gives way to what is too strong.
        y / (1.0 + y * y * (1.0 / (MOST * MOST))).sqrt()
    }

    /// How much of the highs turns back at a pipe's end: about 3 kHz and up
    /// leaves.
    #[inline(always)]
    fn dull_pipe(&self) -> f32 {
        (18_000.0 / self.rate).min(0.6)
    }
}

#[inline(always)]
fn wrap(phase: f32) -> f32 {
    phase - phase.floor()
}
