//! Electric pianos: a tine or a reed under a hammer, and the pickup it swings in front of.
//!
//! What is struck is nearly a pure tone. All that tells a Rhodes from a tuning fork is how
//! it is read: the pickup's field is a bell some millimetres wide, and what comes out is how
//! fast the field changes as the tip goes through it. A tip that swings little sees a
//! straight piece of the bell's flank and gives a sine; one that swings wide goes over the
//! top and out on the other side, and gives a row of harmonics as strong as the note itself
//! (the bark). As it dies away the note goes back from the one to the other, which no filter
//! does. How far beside the middle the tip rests (`voicing`) says how much of the octave
//! there is: in the middle nothing but it.
//!
//! So the voice is a few ringing modes, their sum taken through that bell:
//!
//! - the note, and close to it the tone bar the tine is mounted on, which beats with it;
//! - two short ones a fifth and more above, where the hammer sets bar and tine against each
//!   other: the knock;
//! - the tine's own overtones, seven, twenty and forty times the note: the bell. The pickup
//!   mixes them with the note, so they have sidebands as on the real one.
//!
//! The reeds of a Wurlitzer are read by their capacitance in a slot, which has the same shape.
//! They have no tone bar, swing wider for their size and die sooner.
//!
//! (Falaize and Helie, "Passive simulation of the nonlinear port-Hamiltonian modeling of a
//! Rhodes piano", 2017; Pfeifle, "Real-time physical model of a Wurlitzer and Rhodes electric
//! piano", DAFx 2017. The shape of the bell, how far the tips swing over the keys and how long
//! they ring were fitted to recordings of both.)

use super::fm6::{halfband, Decimator, SEGMENT, TAPS};
use super::kit::{self, sin_cycle, Edge, Gate, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const LANES: usize = 8;
type Lanes = [f32; LANES];
/// The most samples of the modes in a segment: they run at twice the host's rate, for what
/// the pickup makes of them.
const INNER: usize = 2 * SEGMENT;

/// 60 dB in octaves of amplitude.
const SIXTY: f32 = 9.966;
const MIDDLE_C: f32 = 261.63;
/// The least a mode swings, next to a hard stroke, that is not nothing.
const NOTHING: f32 = 1e-7;
/// The most widths of the pickup a tip swings to each side.
const WIDEST: f32 = 5.0;
/// So that it is about as loud as its neighbours at a gain of 0.5.
const LOUD: f32 = 0.42;

/// What is struck.
struct Kind {
    /// The modes, in times the note, in the bass and at the top of the keyboard.
    ratios: [Lanes; 2],
    /// How loud each is next to the note, at the middle of the setting it hangs on.
    loud: Lanes,
    /// Seconds to fall 60 dB at middle C, for all but the note and its bar.
    rings: Lanes,
    /// How long the hammer touches it at middle C, in seconds.
    contact: f32,
    /// How wide it swings at middle C under a full stroke, in widths of the pickup, and by
    /// how many octaves less an octave above. From A4 up it is stiff, and how many more.
    swing: [f32; 3],
}

const KINDS: [Kind; 2] = [
    Kind {
        ratios: [
            [1.0, 1.0, 1.52, 2.6, 7.35, 7.38, 20.0, 38.0],
            [1.0, 1.0, 1.55, 2.6, 6.3, 6.33, 17.6, 34.5],
        ],
        loud: [1.0, 0.12, 0.16, 0.07, 0.06, 0.035, 0.07, 0.03],
        rings: [1.0, 1.0, 0.25, 0.12, 1.6, 1.1, 0.3, 0.08],
        contact: 0.00042,
        swing: [1.0, 0.85, 1.1],
    },
    Kind {
        ratios: [
            [1.0, 1.0, 1.7, 3.1, 6.6, 6.64, 18.6, 36.0],
            [1.0, 1.0, 1.7, 3.1, 6.3, 6.34, 17.6, 34.5],
        ],
        loud: [1.0, 0.05, 0.2, 0.1, 0.035, 0.02, 0.03, 0.012],
        rings: [1.0, 1.0, 0.12, 0.06, 0.4, 0.3, 0.1, 0.04],
        contact: 0.0007,
        swing: [1.8, 0.45, 0.7],
    },
];
/// Which setting a mode hangs on.
const BAR: usize = 1;
const KNOCK: std::ops::Range<usize> = 2..4;

/// How a raised cosine of `x` cycles' length swings what it pushes, next to a blow of no
/// length.
fn reach(x: f32) -> f32 {
    if (x - 1.0).abs() < 1e-3 {
        return 0.5;
    }
    if x < 1e-3 {
        return 1.0;
    }
    sin_cycle(0.5 * x) / (std::f32::consts::PI * x * (1.0 - x * x))
}

/// What the pickup makes of a tip at `u` widths from its middle that moves at 1: the slope
/// of `1 / (1 + u^2)^2`.
#[inline(always)]
fn slope(u: f32) -> f32 {
    let q = 1.0 / (1.0 + u * u);
    -4.0 * u * (q * q * q)
}

/// The RMS of a sine of `swing` widths that goes through the pickup `rest` widths beside its
/// middle.
fn heard(swing: f32, rest: f32) -> f32 {
    const POINTS: usize = 24;
    let mut sum = 0.0;
    for i in 0..POINTS {
        // Half the turn is all of it: the way back is the way there.
        let at = (i as f32 + 0.5) * (0.5 / POINTS as f32) - 0.25;
        let y = slope(rest + swing * sin_cycle(at)) * sin_cycle(at + 0.25);
        sum += y * y;
    }
    swing * (sum * (1.0 / POINTS as f32)).sqrt()
}

/// `log2(x)` of a positive number.
fn log2(x: f32) -> f32 {
    x.max(1e-30).log2()
}

/// What moves the voice, at the start of a segment.
#[derive(Clone, Copy)]
struct Controls {
    hz: f32,
    swing: f32,
    voicing: f32,
    hardness: f32,
    tone: f32,
}

#[derive(Clone, Copy)]
struct Settings {
    kind: usize,
    vel_hardness: f32,
    vel_level: f32,
    bell: f32,
    knock: f32,
    bar: f32,
    decay: f32,
    decay_key: f32,
    damping: f32,
    release: f32,
    variation: f32,
    /// How much further than at A2 the deeper tines swing: 1 as they always did, 0 not at all.
    /// (A tine; a reed goes its own way.)
    bass_swing: f32,
}

/// Goes from one value to the next in a straight line.
#[derive(Clone, Copy, Default)]
struct Ramp {
    now: f32,
    step: f32,
}

impl Ramp {
    fn aim(&mut self, to: f32, samples: usize, fresh: bool) {
        if fresh {
            self.now = to;
        }
        self.step = (to - self.now) / samples as f32;
    }
}

struct Voice {
    rate: f32,
    /// Samples the modes make a frame: 2, or 1 if the host runs that fast.
    inner: usize,
    /// Seconds one of them lasts.
    step: f32,
    set: Settings,
    rng: Rng,

    /// Each mode as a point on a circle: where the tip is and how fast it goes.
    x: Lanes,
    y: Lanes,
    /// What turns them in a sample, and makes them smaller.
    turn: [Lanes; 2],
    /// The pitch that is for, and whether the falls have changed.
    turned: f32,
    stale: bool,
    ratio: Lanes,
    /// How fast each falls, in octaves a second.
    fall: Lanes,
    held: bool,

    /// The hammer's push into each mode, its length in samples and how much is done.
    push: Lanes,
    length: usize,
    pushed: usize,
    /// What a ringing tine loses to the hammer, in nepers.
    stops: f32,
    /// How far this stroke swings, before the setting, and how loud it is to be.
    amp: f32,
    level: f32,
    /// The key's own error in voicing.
    askew: f32,

    swing: Ramp,
    rest: Ramp,
    /// How loud that comes out next to how loud it should: what it is divided by.
    over: Ramp,
    /// The swing and the rest that were last asked for, and how loud they are.
    measured: ((f32, f32), f32),
    fresh: bool,
    /// Frames of the segment that are done.
    at: usize,
    /// The coil's and the amplifier's low-pass.
    filter: Lowpass,
}

/// Two poles, a little proud before they fall.
#[derive(Clone, Copy, Default)]
struct Lowpass {
    hz: f32,
    g: f32,
    a: f32,
    s: [f32; 2],
}

impl Lowpass {
    const DAMPING: f32 = 1.2;

    fn tune(&mut self, hz: f32, rate: f32) {
        if hz != self.hz {
            self.hz = hz;
            self.g = (std::f32::consts::PI * (hz / rate).min(0.45)).tan();
            self.a = 1.0 / (1.0 + self.g * (self.g + Self::DAMPING));
        }
    }

    #[inline(always)]
    fn next(&mut self, x: f32) -> f32 {
        let [s1, s2] = self.s;
        let band = self.a * (s1 + self.g * (x - s2));
        let low = s2 + self.g * band;
        self.s = [2.0 * band - s1, 2.0 * low - s2];
        low
    }
}

impl Voice {
    fn new(ctx: &Context) -> Voice {
        let inner = if ctx.sample_rate < 70_000.0 { 2 } else { 1 };
        Voice {
            rate: ctx.sample_rate,
            inner,
            step: 1.0 / (ctx.sample_rate * inner as f32),
            set: Settings {
                kind: 0,
                vel_hardness: 0.0,
                vel_level: 0.0,
                bell: 0.0,
                knock: 0.0,
                bar: 0.0,
                decay: 1.0,
                decay_key: 0.0,
                damping: 0.0,
                release: 0.1,
                variation: 0.0,
                bass_swing: 1.0,
            },
            rng: Rng::new(ctx.seed),
            x: [0.0; LANES],
            y: [0.0; LANES],
            turn: [[0.0; LANES]; 2],
            turned: 0.0,
            stale: true,
            ratio: [1.0; LANES],
            fall: [0.0; LANES],
            held: false,
            push: [0.0; LANES],
            length: 0,
            pushed: 0,
            stops: 0.0,
            amp: 0.5,
            level: 1.0,
            askew: 0.0,
            swing: Ramp::default(),
            rest: Ramp::default(),
            over: Ramp {
                now: 1.0,
                step: 0.0,
            },
            measured: ((-1.0, 0.0), 1.0),
            fresh: true,
            at: SEGMENT,
            filter: Lowpass::default(),
        }
    }

    fn stop(&mut self) {
        self.x = [0.0; LANES];
        self.y = [0.0; LANES];
        self.length = 0;
        self.pushed = 0;
        self.held = false;
        self.fresh = true;
        self.stale = true;
        self.filter.s = [0.0; 2];
        self.at = SEGMENT;
    }

    fn is_pushed(&self) -> bool {
        self.pushed < self.length
    }

    fn is_silent(&self) -> bool {
        let most = |v: &Lanes| v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        !self.is_pushed() && most(&self.x) + most(&self.y) < NOTHING
    }

    /// How fast the modes die away: by themselves, and under the damper.
    fn settle(&mut self, hz: f32) {
        let (set, kind) = (&self.set, &KINDS[self.set.kind]);
        let octaves = log2(hz / MIDDLE_C);
        let decay = set.decay * kit::exp2(-set.decay_key * octaves);
        // The overtones have twice or half their time at the ends of the setting.
        let short = kit::exp2((0.5 - set.damping) * 4.0 - 0.6 * octaves);
        let release = set.release * kit::exp2(-0.3 * octaves);
        for k in 0..LANES {
            let own = match k {
                0 => decay,
                BAR => 0.6 * decay,
                _ => (kind.rings[k] * short).min(decay),
            };
            let damped = if k <= BAR { release } else { 0.5 * release };
            let time = if self.held { own } else { own.min(damped) };
            self.fall[k] = SIXTY / time.max(0.002);
        }
        self.stale = true;
    }

    /// The hammer comes up.
    fn strike(&mut self, velocity: f32, c: &Controls) {
        let (set, kind) = (self.set, &KINDS[self.set.kind]);
        let hz = c.hz;
        let octaves = log2(hz / MIDDLE_C);
        let ringing = !self.is_silent();
        // One that sounds on at another pitch is another tine: nothing of it is left.
        let same = (hz / self.turned.max(1.0) - 1.0).abs() < 0.03;
        self.stops = match (ringing, same) {
            (false, _) => 0.0,
            (true, true) => 1.0,
            (true, false) => 4.0,
        };
        let deep = if set.kind == 0 {
            (octaves + 1.25).min(0.0) * (1.0 - set.bass_swing)
        } else {
            0.0
        };
        let stiff = kind.swing[1] * (octaves - deep) + kind.swing[2] * (octaves - 0.75).max(0.0);
        let amp = kit::exp2(1.6 * log2(velocity) - stiff);
        // A ring that is wider than this stroke will be comes down with the swing, as the
        // loudness goes up, or a soft stroke after a hard one would make it louder.
        if ringing && self.amp > amp {
            let less = amp / self.amp;
            for state in [&mut self.x, &mut self.y] {
                state.iter_mut().for_each(|x| *x *= less);
            }
            self.swing.now /= less;
        }
        self.amp = amp;
        self.fresh = !ringing;
        self.held = true;

        // Two notes are never quite alike, and no two tines of a piano are set quite alike.
        let some = set.variation;
        let mut own = Rng::new(0x71e5 ^ (12.0 * octaves + 60.5) as u64);
        let own = std::array::from_fn::<f32, 4, _>(|_| some * own.bipolar());
        let mut chance = |size: f32| some * size * self.rng.bipolar();
        self.askew = 0.09 * own[0];
        let hardness = c.hardness + 0.5 * set.vel_hardness * (velocity - 1.0) + chance(0.05);

        let top = ((octaves - 1.33) * 0.8).max(0.0).min(1.0);
        for k in 0..LANES {
            self.ratio[k] = kind.ratios[0][k] + (kind.ratios[1][k] - kind.ratios[0][k]) * top;
        }
        self.ratio[0] *= 1.0 + 0.0008 * own[1];
        // The tone bar is a third of a cycle a second off, a little more at the top.
        self.ratio[BAR] += (0.33 + 0.1 * own[2]) * kit::exp2(0.35 * octaves) / hz;

        let seconds = kind.contact * kit::exp2((0.5 - hardness) * 4.0 - 0.7 * octaves);
        let seconds = seconds.max(0.000_05).min(0.6 / hz).min(0.02);
        self.length = ((seconds / self.step) as usize).max(4);
        self.pushed = 0;

        // Under C5 the keys get softer, by 1.3 dB an octave: bass is loud enough with less.
        let low = 0.216 * (octaves - 1.0).min(0.0);
        self.level = kit::exp2(2.0 * set.vel_level * log2(velocity) + low + chance(0.05));
        // What the hammer does to the old ring it does to what it has given so far.
        let kept = if self.stops > 0.0 {
            (1.0 - (-self.stops).exp()) / self.stops
        } else {
            1.0
        };
        // (Low tines clang where high ones chime: less of it there.)
        let higher = 0.6 * octaves.max(-2.0).min(1.5);
        let bell = squared(2.0 * set.bell) * kit::exp2(higher + 0.5 * own[3] + chance(0.25));
        let knock = squared(2.0 * set.knock) * kit::exp2(chance(0.4));
        for k in 0..LANES {
            let part = match k {
                0 => 1.0 / reach(hz * seconds).max(0.2),
                BAR => 2.0 * set.bar,
                _ if KNOCK.contains(&k) => knock,
                _ => bell,
            };
            let size = self.amp * part * kind.loud[k] / self.ratio[k];
            let high = self.ratio[k] * hz * self.step;
            self.push[k] = if high < 0.4 { size / kept } else { 0.0 };
        }
        self.settle(hz);
        self.at = SEGMENT;
    }

    fn let_go(&mut self, hz: f32) {
        self.held = false;
        self.settle(hz);
        self.at = SEGMENT;
    }

    fn begin_segment(&mut self, c: &Controls) {
        self.at = 0;
        let fresh = std::mem::replace(&mut self.fresh, false);
        if c.hz != self.turned || self.stale {
            self.turned = c.hz;
            self.stale = false;
            for k in 0..LANES {
                let cycles = (self.ratio[k] * c.hz * self.step).min(0.5);
                let left = kit::exp2(-self.fall[k] * self.step);
                self.turn[0][k] = sin_cycle(cycles + 0.25) * left;
                self.turn[1][k] = sin_cycle(cycles) * left;
            }
        }
        // Six octaves from end to end.
        let kind = &KINDS[self.set.kind];
        let swing = kind.swing[0] * kit::exp2(6.0 * (c.swing - 0.5));
        // The harmonics reach some eight times the swing up; more than there is room for
        // would come back down.
        let room = (1.5 / (c.hz * self.step * 2.0) - 3.0).max(0.5) * (1.0 / 8.0);
        let swing = swing.min(room.min(WIDEST) / self.amp);
        let rest = 0.05 + 1.2 * c.voicing + self.askew;
        let samples = SEGMENT * self.inner;
        self.swing.aim(swing, samples, fresh);
        self.rest.aim(rest, samples, fresh);
        let through = (swing * self.amp, rest);
        if through != self.measured.0 {
            self.measured = (through, heard(through.0, rest).max(1e-4));
        }
        // (A bark is louder than the same power in one tone.)
        let bark = kit::exp2(-0.13 * through.0.min(3.0));
        let over = self.measured.1 / (LOUD * self.level * bark);
        self.over.aim(over, samples, fresh);
        self.filter.tune(c.tone, self.rate);
    }

    /// Writes the next `n` samples.
    fn render(&mut self, n: usize, out: &mut [f32; INNER]) {
        let n = n.min(INNER);
        let mut push = [0.0f32; INNER];
        let pushes = self.is_pushed();
        if pushes {
            let per = 1.0 / self.length as f32;
            for x in &mut push[..n.min(self.length - self.pushed)] {
                *x = per * (1.0 - sin_cycle((self.pushed as f32 + 0.5) * per + 0.25));
                self.pushed += 1;
            }
        }
        let (mut u, mut v) = ([0.0f32; INNER], [0.0f32; INNER]);
        let ([cos, sin], ratio) = (self.turn, self.ratio);
        let (mut x, mut y) = (self.x, self.y);
        for i in 0..n {
            if pushes {
                let keep = 1.0 - self.stops * push[i];
                for k in 0..LANES {
                    x[k] *= keep;
                    y[k] = y[k] * keep + self.push[k] * push[i];
                }
            }
            let mut fast = [0.0; LANES];
            for k in 0..LANES {
                let next = x[k] * cos[k] + y[k] * sin[k];
                y[k] = y[k] * cos[k] - x[k] * sin[k];
                x[k] = next;
                fast[k] = y[k] * ratio[k];
            }
            u[i] = together(&x);
            v[i] = together(&fast);
        }
        (self.x, self.y) = (x, y);
        let (swing, rest, over) = (self.swing, self.rest, self.over);
        for i in 0..INNER {
            let t = i as f32;
            let swing = swing.now + swing.step * t;
            let at = rest.now + rest.step * t + swing * u[i];
            out[i] = slope(at) * swing * v[i] / (over.now + over.step * t);
        }
        for ramp in [&mut self.swing, &mut self.rest, &mut self.over] {
            ramp.now += ramp.step * n as f32;
        }
    }
}

#[inline(always)]
fn together(x: &Lanes) -> f32 {
    ((x[0] + x[4]) + (x[1] + x[5])) + ((x[2] + x[6]) + (x[3] + x[7]))
}

fn squared(x: f32) -> f32 {
    x * x
}

// ---------------------------------------------------------------------------
// The module

const MODEL: usize = 1;
const SWING: usize = 2;
const VOICING: usize = 3;
const HARDNESS: usize = 4;
const VEL_HARDNESS: usize = 5;
const VEL_LEVEL: usize = 6;
const BELL_LEVEL: usize = 7;
const KNOCK_LEVEL: usize = 8;
const TONE_BAR: usize = 9;
const DECAY: usize = 10;
const DECAY_KEY: usize = 11;
const DAMPING: usize = 12;
const RELEASE: usize = 13;
const TONE: usize = 14;
const VARIATION: usize = 15;
const OCT: usize = 16;
const SEMI: usize = 17;
const CENTS: usize = 18;
const GAIN: usize = 19;
const BASS_SWING: usize = 20;

pub struct Tines {
    voice: Voice,
    pitch: Pitch,
    detune: [f32; 3],
    gate: Gate,
    swing: Lane,
    voicing: Lane,
    hardness: Lane,
    tone: Lane,
    gain: Lane,
    taps: [f32; TAPS],
    half: Decimator,
    /// Frames since nothing swings any more, and after how many the filters have run out.
    quiet: usize,
    after: usize,
}

impl VoiceModule for Tines {
    const SPEC: NodeSpec = NodeSpec::module(
        "tines",
        "Tines and reeds",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Swing"),
            modulated(PortId::ParamMod2, "Voicing"),
            modulated(PortId::ParamMod3, "Hardness"),
            modulated(PortId::ParamMod4, "Tone"),
        ],
        &[audio_out(PortId::AudioOutput0, "Out")],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("model", "Model", &["Tine", "Reed"], 0),
            ParamSpec::float("swing", "Swing", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod1),
            ParamSpec::float("voicing", "Voicing", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod2),
            ParamSpec::float("hardness", "Hammer hardness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("vel_hardness", "Velocity to hardness", 0.0, 1.0, 0.5),
            ParamSpec::float("vel_level", "Velocity to level", 0.0, 1.0, 0.75),
            ParamSpec::float("bell", "Bell", 0.0, 1.0, 0.5),
            ParamSpec::float("knock", "Knock", 0.0, 1.0, 0.5),
            ParamSpec::float("tone_bar", "Tone bar", 0.0, 1.0, 0.5),
            ParamSpec::float("decay", "Decay", 0.2, 60.0, 14.0)
                .unit("s")
                .log(),
            ParamSpec::float("decay_key", "Decay over the keys", 0.0, 2.0, 0.8),
            ParamSpec::float("damping", "Damping", 0.0, 1.0, 0.5),
            ParamSpec::float("release", "Release", 0.02, 10.0, 0.25)
                .unit("s")
                .log(),
            ParamSpec::float("tone", "Tone", 500.0, 20_000.0, 7_000.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.5),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0)
                .unit("cents")
                .step(1.0),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::float("bass_swing", "Bass swing", 0.0, 1.0, 1.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Tines {
            voice: Voice::new(ctx),
            pitch: Pitch::new(ctx),
            detune: [0.0; 3],
            gate: Gate::default(),
            swing: lane(SWING),
            voicing: lane(VOICING),
            hardness: lane(HARDNESS),
            tone: lane(TONE),
            gain: lane(GAIN),
            taps: halfband(),
            half: Decimator::new(),
            quiet: usize::MAX,
            after: (0.05 * ctx.sample_rate) as usize,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let set = &mut self.voice.set;
        match index {
            // (Another model is struck with the next note.)
            MODEL => set.kind = (value as usize).min(KINDS.len() - 1),
            SWING => self.swing.set(value),
            VOICING => self.voicing.set(value),
            HARDNESS => self.hardness.set(value),
            VEL_HARDNESS => set.vel_hardness = value,
            VEL_LEVEL => set.vel_level = value,
            BELL_LEVEL => set.bell = value,
            KNOCK_LEVEL => set.knock = value,
            TONE_BAR => set.bar = value,
            DECAY | DECAY_KEY | DAMPING | RELEASE => {
                match index {
                    DECAY => set.decay = value,
                    DECAY_KEY => set.decay_key = value,
                    DAMPING => set.damping = value,
                    _ => set.release = value,
                }
                if self.voice.turned > 0.0 {
                    self.voice.settle(self.voice.turned);
                }
            }
            TONE => self.tone.set(value),
            VARIATION => set.variation = value,
            BASS_SWING => set.bass_swing = value,
            OCT | SEMI | CENTS => {
                self.detune[index - OCT] = value;
                let [oct, semi, cents] = self.detune;
                self.pitch.tune(12.0 * oct + semi + 0.01 * cents);
            }
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let Some(out) = outputs.get_mut(&PortId::AudioOutput0) else {
            return;
        };
        let hz = self.pitch.fill(inputs, frames.min(out.len()));
        let frames = hz.len();
        let out = &mut out[..frames];
        let swing = self.swing.fill(inputs, frames);
        let voicing = self.voicing.fill(inputs, frames);
        let hardness = self.hardness.fill(inputs, frames);
        let tone = self.tone.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let port = PortId::CombinedGate;
        let voice = &mut self.voice;
        let controls = |i: usize| Controls {
            hz: hz[i],
            swing: swing[i],
            voicing: voicing[i],
            hardness: hardness[i],
            tone: tone[i],
        };

        let mut edge = self.gate.next(inputs, port, 0, frames);
        let mut at = 0;
        while at < frames {
            if let Some((_, turns)) = edge.filter(|(i, _)| *i == at) {
                match turns {
                    Edge::On => {
                        voice.strike(kit::velocity(inputs, at).max(1e-3), &controls(at));
                        self.quiet = 0;
                    }
                    Edge::Off => voice.let_go(hz[at]),
                }
                edge = self.gate.next(inputs, port, at + 1, frames);
            }
            let end = edge.map_or(frames, |(i, _)| i);
            if self.quiet > self.after {
                out[at..end].fill(0.0);
                at = end;
                continue;
            }
            if voice.at >= SEGMENT {
                self.quiet = if voice.is_silent() {
                    self.quiet + SEGMENT
                } else {
                    0
                };
                voice.begin_segment(&controls(at));
            }
            let n = (SEGMENT - voice.at).min(end - at);
            let mut made = [0.0; INNER];
            voice.render(n * voice.inner, &mut made);
            voice.at += n;
            let part = &mut out[at..at + n];
            if voice.inner == 2 {
                self.half.run(&self.taps, &made, part);
            } else {
                part.copy_from_slice(&made[..n]);
            }
            for (x, gain) in part.iter_mut().zip(&gain[at..]) {
                *x = voice.filter.next(*x) * gain;
            }
            at += n;
            if self.quiet > self.after {
                voice.stop();
                self.half = Decimator::new();
            }
        }
        for state in [&mut voice.x, &mut voice.y] {
            kit::flush(state);
        }
        kit::flush(&mut voice.filter.s);
    }

    fn reset(&mut self) {
        self.voice.stop();
        self.gate.reset();
        self.half = Decimator::new();
        self.quiet = usize::MAX;
        for lane in [
            &mut self.swing,
            &mut self.voicing,
            &mut self.hardness,
            &mut self.tone,
            &mut self.gain,
        ] {
            lane.snap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules::{ModuleNode, VoiceNode};
    use crate::traits::AudioNode;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;

    /// The node with a keyboard in front of it.
    struct Rig {
        node: VoiceNode<Tines>,
        rate: f32,
        hz: f32,
        velocity: f32,
        gate: bool,
    }

    impl Rig {
        fn new(rate: f32, settings: &[(usize, f32)]) -> Rig {
            let ctx = Context {
                sample_rate: rate,
                block_size: BLOCK,
                seed: 5,
            };
            let mut rig = Rig {
                node: VoiceNode::new(&ctx),
                rate,
                hz: 220.0,
                velocity: 1.0,
                gate: false,
            };
            for (index, value) in settings {
                rig.set(*index, *value);
            }
            rig
        }

        fn set(&mut self, index: usize, value: f32) {
            ModuleNode::set_param(&mut self.node, index, value);
        }

        /// The next `seconds`, with `wild` on all that can be modulated.
        fn play_with(&mut self, seconds: f32, wild: Option<&dyn Fn(usize) -> f32>) -> Vec<f32> {
            let blocks = (seconds * self.rate / BLOCK as f32).ceil() as usize;
            let mut out = Vec::with_capacity(blocks * BLOCK);
            for block in 0..blocks {
                let still = |x: f32| [x; BLOCK];
                let (hz, gate) = (still(self.hz), still(self.gate as u8 as f32));
                let velocity = still(self.velocity);
                let moved: Vec<f32> = (0..BLOCK)
                    .map(|i| wild.map_or(0.0, |f| f(block * BLOCK + i)))
                    .collect();
                let source = |buffer| {
                    [ModulationSource {
                        buffer,
                        amount: 1.0,
                        mod_type: ModulationType::Additive,
                        transformation: ModulationTransformation::None,
                    }]
                };
                let sources = [
                    (PortId::GlobalFrequency, source(&hz[..])),
                    (PortId::CombinedGate, source(&gate[..])),
                    (PortId::GlobalVelocity, source(&velocity[..])),
                    (PortId::FrequencyMod, source(&moved[..])),
                    (PortId::ParamMod1, source(&moved[..])),
                    (PortId::ParamMod2, source(&moved[..])),
                    (PortId::ParamMod3, source(&moved[..])),
                    (PortId::ParamMod4, source(&moved[..])),
                ];
                let mut inputs = Inputs::new();
                for (port, source) in &sources[..if wild.is_some() { 8 } else { 3 }] {
                    inputs.insert(*port, source);
                }
                let mut made = [0.0; BLOCK];
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut made);
                self.node.process(&inputs, &mut outputs, BLOCK);
                drop(outputs);
                out.extend_from_slice(&made);
            }
            out
        }

        fn play(&mut self, seconds: f32) -> Vec<f32> {
            self.play_with(seconds, None)
        }

        /// A note after silence.
        fn note(&mut self, hz: f32, velocity: f32, seconds: f32) -> Vec<f32> {
            self.gate = false;
            self.play(0.1);
            self.node.reset();
            (self.hz, self.velocity, self.gate) = (hz, velocity, true);
            self.play(seconds)
        }
    }

    /// How much of `hz` there is in `x`.
    fn part(x: &[f32], hz: f64, rate: f32) -> f64 {
        let turn = std::f64::consts::TAU;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let window = 1.0 - (turn * (i as f64 + 0.5) / x.len() as f64).cos();
            let phase = turn * hz * i as f64 / rate as f64;
            re += window * *v as f64 * phase.cos();
            im -= window * *v as f64 * phase.sin();
        }
        2.0 * re.hypot(im) / x.len() as f64
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-12).log10()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// How strong the harmonics from the second on are next to the note.
    fn bark(x: &[f32], hz: f32) -> f64 {
        let over: f64 = (2..9)
            .map(|n| part(x, (n as f32 * hz) as f64, RATE).powi(2))
            .sum();
        db(over.sqrt() / part(x, hz as f64, RATE))
    }

    #[test]
    fn every_key_is_in_tune() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for model in [0.0, 1.0] {
                // (A bar beside it pulls at the tine: that is what it is for.)
                let mut rig = Rig::new(rate, &[(MODEL, model), (TONE_BAR, 0.0)]);
                for key in (28..=100).step_by(12) {
                    let hz = 440.0 * 2f32.powf((key - 69) as f32 / 12.0);
                    let x = rig.note(hz, 0.7, 0.6);
                    let x = &x[(0.1 * rate) as usize..];
                    let near = |cents: f64| part(x, hz as f64 * 2f64.powf(cents / 1200.0), rate);
                    let here = near(0.0);
                    let wide = 1200.0 * (1.0 + 1.0 / hz as f64).log2();
                    assert!(near(-wide) < here && near(wide) < here, "{model} {key}");
                }
            }
        }
    }

    #[test]
    fn a_hard_stroke_is_louder_and_barks_and_the_bark_goes_first() {
        for model in [0.0, 1.0] {
            let mut rig = Rig::new(RATE, &[(MODEL, model), (VARIATION, 0.0)]);
            for hz in [82.4, 220.0, 440.0] {
                let mut last = (-200.0, -200.0);
                for velocity in [0.2, 0.45, 0.8] {
                    let x = rig.note(hz, velocity, 3.0);
                    let early = &x[4_800..14_400];
                    let now = (db(rms(early)), bark(early, hz));
                    assert!(now.0 > last.0 + 3.0, "{hz} {velocity}: {now:?} {last:?}");
                    assert!(now.1 > last.1 + 2.0, "{hz} {velocity}: {now:?} {last:?}");
                    let late = bark(&x[134_400..144_000], hz);
                    assert!(late < now.1 - 2.0, "{hz} {velocity}: {late} {now:?}");
                    last = now;
                }
            }
        }
    }

    /// The short tines of the treble hardly swing: struck hard they are bells, not reeds.
    #[test]
    fn a_high_tine_stays_pure() {
        let mut rig = Rig::new(RATE, &[(VARIATION, 0.0)]);
        let bark = |rig: &mut Rig, hz| bark(&rig.note(hz, 0.9, 0.4)[4_800..], hz);
        let [low, middle, high] = [110.0, 440.0, 1_396.9].map(|hz| bark(&mut rig, hz));
        assert!(low > middle && middle > high + 6.0, "{low} {middle} {high}");
        assert!(high < -20.0, "{high}");
    }

    #[test]
    fn the_keys_are_as_loud_as_their_neighbours() {
        for model in [0.0, 1.0] {
            let mut rig = Rig::new(RATE, &[(MODEL, model)]);
            let mut loud = Vec::new();
            for key in 28..=100 {
                let hz = 440.0 * 2f32.powf((key - 69) as f32 / 12.0);
                loud.push(db(rms(&rig.note(hz, 0.7, 0.25))));
            }
            for (i, three) in loud.windows(3).enumerate() {
                let off = three[1] - 0.5 * (three[0] + three[2]);
                assert!(off.abs() < 1.5, "model {model}, key {}: {off}", i + 29);
            }
        }
    }

    #[test]
    fn strokes_are_alike_but_never_the_same() {
        let mut rig = Rig::new(RATE, &[]);
        let first = rig.note(220.0, 0.7, 0.4);
        let second = rig.note(220.0, 0.7, 0.4);
        assert!(first != second);
        assert!((db(rms(&first)) - db(rms(&second))).abs() < 1.5);
        // Without variation they are.
        rig.set(VARIATION, 0.0);
        assert!(rig.note(220.0, 0.7, 0.2) == rig.note(220.0, 0.7, 0.2));
    }

    #[test]
    fn a_key_let_go_ends_the_note_without_a_click() {
        let mut rig = Rig::new(RATE, &[(RELEASE, 0.2)]);
        let x = rig.note(220.0, 0.8, 0.5);
        rig.gate = false;
        let y = rig.play(1.0);
        // Nothing moves faster than it did while the note was held.
        let step = |x: &[f32]| x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step(&y[..960]) <= 1.05 * step(&x[12_000..]));
        assert!(db(rms(&y[9_600..14_400]) / rms(&x[12_000..])) < -40.0);
        // And then there is nothing at all.
        assert!(y[40_000..].iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_key_struck_again_is_no_click() {
        let mut rig = Rig::new(RATE, &[(BELL_LEVEL, 0.0), (KNOCK_LEVEL, 0.0)]);
        let jump = |x: &[f32]| {
            x.windows(3)
                .fold(0.0f32, |m, w| m.max((w[2] - 2.0 * w[1] + w[0]).abs()))
        };
        for hz in [55.0, 220.0, 880.0] {
            let alone = jump(&rig.note(hz, 0.9, 0.3));
            rig.gate = false;
            rig.play(0.01);
            rig.gate = true;
            let again = jump(&rig.play(0.3));
            assert!(again < 2.5 * alone, "{hz}: {again} after {alone}");
            // Taken for another key.
            rig.gate = false;
            rig.play(0.01);
            (rig.gate, rig.hz) = (true, 1.5 * hz);
            let other = jump(&rig.play(0.3));
            assert!(other < 6.0 * alone, "{hz}: {other} after {alone}");
        }
    }

    #[test]
    fn nothing_makes_it_run_wild() {
        let ends = |low: bool| {
            Tines::SPEC
                .params
                .iter()
                .enumerate()
                .skip(1)
                .map(move |(i, p)| (i, p.value_at(if low { 0.0 } else { 1.0 })))
        };
        for rate in [8_000.0, 44_100.0, 192_000.0] {
            for low in [true, false] {
                let mut rig = Rig::new(rate, &ends(low).collect::<Vec<_>>());
                rig.set(OCT, 0.0);
                rig.set(MODEL, low as u8 as f32);
                for hz in [8.0, 440.0, 12_000.0] {
                    for wild in [false, true] {
                        let fast = |i: usize| if (i / 3).is_multiple_of(2) { 3.0 } else { -3.0 };
                        rig.gate = false;
                        rig.play(0.02);
                        (rig.gate, rig.hz) = (true, hz);
                        let x = rig.play_with(0.2, wild.then_some(&fast));
                        let peak = x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                        assert!(
                            x.iter().all(|x| x.is_finite()) && peak < 40.0,
                            "{rate} {low} {hz} {wild}: {peak}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_soft_stroke_does_not_lift_what_still_rings() {
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        for hz in [55.0, 220.0, 880.0] {
            let mut rig = Rig::new(RATE, &[]);
            let hard = peak(&rig.note(hz, 1.0, 0.3));
            rig.gate = false;
            rig.play(0.005);
            (rig.gate, rig.velocity) = (true, 0.1);
            let soft = peak(&rig.play(0.3));
            assert!(soft < 1.3 * hard, "{hz}: {soft} after {hard}");
        }
        // Struck low, bent up by octaves while it rings, and struck there.
        let mut rig = Rig::new(RATE, &[(OCT, -5.0)]);
        let low = peak(&rig.note(220.0, 0.9, 0.12));
        rig.set(OCT, 5.0);
        let bent = peak(&rig.play(0.02));
        rig.gate = false;
        rig.play(0.005);
        rig.gate = true;
        let high = peak(&rig.play(0.1));
        assert!(bent.max(high) < 2.0 * low.max(0.3), "{low}, {bent}, {high}");
    }
}
