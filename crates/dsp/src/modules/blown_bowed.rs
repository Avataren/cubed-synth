//! Winds and bowed strings: a wave that travels in a bore or on a string and
//! the reed, lips, air jet or bow that keeps it going.
//!
//! **Reed, cone and bow** share one loop. A bow divides its string in two, and
//! waves return upside down from both ends to where it touches. The string sticks
//! to the bow, slips once a period, and moves as a sawtooth: Helmholtz's motion. A
//! conical bore with its tip cut off to make room for the reed behaves the same
//! way, with the missing tip for the short side (the "cylindrical saxophone" of
//! Ollivier, Dalmont and Kergomard), and its reed shuts once a period as the
//! string slips. With both sides equally long it is a cylinder, whose even
//! partials cancel: a clarinet. The reed is Bernoulli's flow through a gap that
//! the pressure drop closes, the bow a friction that falls with the slip.
//!
//! **Flute and brass** have one bore of a whole period. A jet of air is slow to
//! bend and lips have a pitch of their own, so both answer the wave at the pitch
//! and nothing else. The jet swings over the edge of the hole, off its middle,
//! which makes the even partials; the lips open once a period, for a shorter time
//! the harder they are blown. In the bell of a loud horn the peaks of the wave
//! overtake its troughs, and it turns brassy.
//!
//! **Violin** is the bow again, for a violin and its larger kin: on a body of wood
//! with many modes ([`super::wood`]), held by an arm that is never quite steady, that
//! bites into the string and turns at the end of its stroke.
//!
//! A real player needs years to find the right register and pitch of such an
//! instrument. Here every note starts with the wave it is meant to settle on, a
//! leap in pitch takes the wave along, and a tuner listens to the loop and moves
//! its end, so a note speaks at once and in tune at any pressure.
//!
//! Pressure is the player's: it opens the tone and then makes it louder. "Position"
//! is where the player touches the wave: how far the tone holes are open (reed), how
//! narrow the cone is (cone), how far off the edge the jet is aimed (flute), how
//! tight the lips are (brass), or how near the bridge the bow is (bow). "Body size"
//! scales the instrument around the wave: its resonances, its bell, its losses.

use super::kit::{self, DcBlocker, DelayLine, Edge, Gate, Lane, Pitch, Rng};
use super::reed::bore::log2;
use super::wood::{ear, Wood};
use super::{Context, VoiceModule};
use crate::breath::{Breath, Line};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const MODEL: usize = 1;
const PRESSURE: usize = 2;
const VEL_PRESSURE: usize = 3;
const ATTACK: usize = 4;
const RELEASE: usize = 5;
const BITE: usize = 6;
const BRIGHTNESS: usize = 7;
const NOISE: usize = 8;
const POSITION: usize = 9;
const SIZE: usize = 10;
const BODY: usize = 11;
const DETUNE_OCT: usize = 12;
const DETUNE_SEMI: usize = 13;
const DETUNE_CENTS: usize = 14;
const GAIN: usize = 15;
const STROKE: usize = 16;

const REED: usize = 0;
const CONE: usize = 1;
const FLUTE: usize = 2;
const BRASS: usize = 3;
const BOW: usize = 4;
/// A bow on the string of a violin or one of its larger kin: the same loop as
/// [`BOW`], in a body of wood.
const VIOLIN: usize = 5;

const MODES: usize = 8;
const TAU: f32 = std::f32::consts::TAU;
/// Doublings per neper: `exp(x)` is `exp2(PER_E * x)`.
const PER_E: f32 = std::f32::consts::LOG2_E;
/// The most frames between two looks at the controls (0.67 ms at any rate).
const MOST_TICK: usize = 160;

/// The lowest pitch the lines have room for, and the highest that still leaves
/// the shortest line the two samples it needs.
const LOWEST_HZ: f32 = 24.0;
const HIGHEST_HZ: f32 = 5_000.0;

/// What sets one instrument family apart. Frequencies are those of a body of
/// size 1: a clarinet, an oboe, a concert flute, a trumpet, a violin.
struct Voicing {
    /// What a round trip leaves of the wave at the pitch.
    keep: f32,
    /// The cutoff of the losses at the open end or the bridge.
    loss_hz: f32,
    /// How far the tone opens, in Hz: when barely played, and what full pressure
    /// adds.
    open: (f32, f32),
    /// What radiates without help from the body: of everything, and of what is
    /// above the cutoff of the bell or the tone holes.
    dry: f32,
    shelf: f32,
    shelf_hz: f32,
    /// The body's resonances: Hz, Q, gain.
    modes: [(f32, f32, f32); MODES],
}

const NONE: (f32, f32, f32) = (1000.0, 1.0, 0.0);

const VOICINGS: [Voicing; 6] = [
    Voicing {
        keep: 0.92,
        loss_hz: 2500.0,
        open: (600.0, 14_000.0),
        dry: 0.5,
        shelf: 0.5,
        shelf_hz: 900.0,
        modes: [
            (1500.0, 1.5, 0.5),
            (3500.0, 1.5, 0.5),
            NONE,
            NONE,
            NONE,
            NONE,
            NONE,
            NONE,
        ],
    },
    Voicing {
        keep: 0.985,
        loss_hz: 3000.0,
        open: (250.0, 9_000.0),
        dry: 0.12,
        shelf: 0.3,
        shelf_hz: 1200.0,
        modes: [
            (1050.0, 1.6, 1.4),
            (2900.0, 2.0, 1.3),
            NONE,
            NONE,
            NONE,
            NONE,
            NONE,
            NONE,
        ],
    },
    Voicing {
        keep: 0.8,
        loss_hz: 1500.0,
        open: (700.0, 16_000.0),
        dry: 0.15,
        shelf: 1.0,
        shelf_hz: 1200.0,
        modes: [NONE; MODES],
    },
    Voicing {
        keep: 0.7,
        loss_hz: 1500.0,
        open: (700.0, 16_000.0),
        dry: 0.0,
        shelf: 0.6,
        shelf_hz: 2000.0,
        modes: [
            (1150.0, 1.4, 1.2),
            (2300.0, 1.6, 1.0),
            NONE,
            NONE,
            NONE,
            NONE,
            NONE,
            NONE,
        ],
    },
    Voicing {
        keep: 0.985,
        loss_hz: 5000.0,
        open: (500.0, 14_000.0),
        dry: 0.0,
        shelf: 0.1,
        shelf_hz: 2000.0,
        modes: [
            (275.0, 6.0, 0.9),
            (405.0, 14.0, -0.3),
            (460.0, 10.0, 1.1),
            (550.0, 10.0, -1.1),
            (800.0, 4.0, 0.8),
            (1150.0, 3.0, 0.7),
            (2600.0, 1.6, 1.4),
            (4000.0, 2.2, 0.4),
        ],
    },
    // Its resonances are those of `Wood`; what is left here is the air above them.
    Voicing {
        keep: 0.985,
        loss_hz: 5000.0,
        open: (300.0, 14_000.0),
        dry: 0.0,
        shelf: 0.12,
        shelf_hz: 5000.0,
        modes: [NONE; MODES],
    },
];

/// A value that moves in a straight line from tick to tick.
#[derive(Clone, Copy, Default)]
struct Ramp {
    value: f32,
    step: f32,
}

impl Ramp {
    /// Will be at `target` after `1 / each` frames; at once if it is to `jump`.
    fn aim(&mut self, target: f32, each: f32, jump: bool) {
        if jump {
            self.value = target;
        }
        self.step = (target - self.value) * each;
    }

    #[inline(always)]
    fn next(&mut self) -> f32 {
        self.value += self.step;
        self.value
    }
}

/// The body: resonances side by side, each a complex pole (a rotation that
/// decays), which stays put while its coefficients move and is exact at the
/// bottom of a double bass.
struct Body {
    model: usize,
    size: f32,
    hz: [f32; MODES],
    /// Half the bandwidth of each, Hz.
    half: [f32; MODES],
    /// The gain of the left side at each resonance.
    peak: [f32; MODES],
    cos: [f32; MODES],
    sin: [f32; MODES],
    /// How much of the imaginary part goes with the real one, so that a mode
    /// radiates nothing at 0 Hz.
    tilt: [f32; MODES],
    left: [f32; MODES],
    right: [f32; MODES],
    re: [f32; MODES],
    im: [f32; MODES],
}

impl Body {
    fn new() -> Body {
        Body {
            model: usize::MAX,
            size: 0.0,
            hz: [1000.0; MODES],
            half: [100.0; MODES],
            peak: [0.0; MODES],
            cos: [0.0; MODES],
            sin: [0.0; MODES],
            tilt: [0.0; MODES],
            left: [0.0; MODES],
            right: [0.0; MODES],
            re: [0.0; MODES],
            im: [0.0; MODES],
        }
    }

    fn tune(&mut self, model: usize, size: f32, rate: f32) {
        if self.model == model && self.size == size {
            return;
        }
        (self.model, self.size) = (model, size);
        for (k, (hz, q, gain)) in VOICINGS[model].modes.iter().enumerate() {
            let hz = (hz / size).min(0.4 * rate);
            let half = 0.5 * hz / q;
            let radius = kit::exp2(-POLE * half / rate);
            self.hz[k] = hz;
            self.half[k] = half;
            self.cos[k] = radius * kit::sin_cycle(hz / rate + 0.25);
            self.sin[k] = radius * kit::sin_cycle(hz / rate);
            self.tilt[k] = (1.0 - self.cos[k]) / self.sin[k];
            // The modes do not radiate to all sides alike.
            let lean = if k % 2 == 0 { 0.3 } else { -0.3 };
            self.peak[k] = gain * (1.0 + lean);
            // The real part peaks at half the gain of the pole.
            let gain = gain * 2.0 * (1.0 - radius);
            self.left[k] = gain * (1.0 + lean);
            self.right[k] = gain * (1.0 - lean);
        }
    }

    /// Adds what the first `N` resonances make of `x` to both sides.
    fn add<const N: usize>(
        &mut self,
        x: &[f32],
        mix: &mut Ramp,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let first = |a: &[f32; MODES]| -> [f32; N] { std::array::from_fn(|k| a[k]) };
        let (cos, sin, tilt) = (first(&self.cos), first(&self.sin), first(&self.tilt));
        let (gl, gr) = (first(&self.left), first(&self.right));
        let (mut re, mut im) = (first(&self.re), first(&self.im));
        for ((x, l), r) in x.iter().zip(left).zip(right) {
            let (mut yl, mut yr) = ([0.0f32; N], [0.0f32; N]);
            for k in 0..N {
                let a = cos[k] * re[k] - sin[k] * im[k] + *x;
                let b = sin[k] * re[k] + cos[k] * im[k];
                re[k] = a;
                im[k] = b;
                let y = a - tilt[k] * b;
                yl[k] = y * gl[k];
                yr[k] = y * gr[k];
            }
            // Folded in halves, which vectorizes where a plain sum would not.
            let fold = |y: &[f32; N]| {
                let half = N / 2;
                let mut sum = [0.0f32; MODES / 2];
                for k in 0..half {
                    sum[k] = y[k] + y[k + half];
                }
                (sum[0] + sum[2]) + (sum[1] + sum[3])
            };
            let mix = mix.next();
            *l += mix * fold(&yl);
            *r += mix * fold(&yr);
        }
        self.re[..N].copy_from_slice(&re);
        self.im[..N].copy_from_slice(&im);
    }

    /// What the left side makes of a sine at `hz`, real and imaginary.
    fn response(&self, hz: f32) -> (f32, f32) {
        let (mut re, mut im) = ([0.0f32; MODES], [0.0f32; MODES]);
        for k in 0..MODES {
            // The pole and its mirror image, and the peak at 1.
            let (a, b, h) = (hz - self.hz[k], hz + self.hz[k], self.half[k]);
            let (p, q) = (1.0 / (h * h + a * a), 1.0 / (h * h + b * b));
            let gain = self.peak[k] * h;
            let tilt = h / self.hz[k];
            re[k] = gain * (h * (p + q) + tilt * (a * p - b * q));
            im[k] = gain * (tilt * h * (p - q) - a * p - b * q);
        }
        (re.iter().sum(), im.iter().sum())
    }
}

/// How loud a pressure sounds, against one of 0.6.
#[inline]
fn loudness(p: f32) -> f32 {
    if p < 0.6 {
        let x = p * (1.0 / 0.6);
        x * x.sqrt()
    } else {
        1.0 + 0.5 * (p - 0.6)
    }
}

/// The pressure that sounds as loud as that.
#[inline]
fn pressure_of(loud: f32) -> f32 {
    if loud < 1.0 {
        0.6 * kit::exp2(log2(loud.max(1e-6)) * (2.0 / 3.0))
    } else {
        0.6 + 2.0 * (loud - 1.0)
    }
}

pub struct BlownBowed {
    settings: Settings,
    vel_pressure: f32,
    tuning: [f32; 3],
    pressure: Lane,
    brightness: Lane,
    noise: Lane,
    position: Lane,
    gain: Lane,
    pitch: Pitch,
    gate: Gate,
    /// The line the note is in, if it is in one.
    line: Line,
    core: Core,
}

/// The settings that do not move with a control input.
#[derive(Clone, Copy)]
struct Settings {
    model: usize,
    size: f32,
    body: f32,
    attack: f32,
    release: f32,
    bite: f32,
    /// How long the bow is, in seconds: then it turns. 0 for one without an end.
    stroke: f32,
}

/// What the player does at a tick.
struct Controls {
    hz: f32,
    pressure: f32,
    /// What the velocity leaves of the pressure.
    soft: f32,
    /// How far the breath gives way between two notes of a line, in dB of the sound.
    down: f32,
    brightness: f32,
    noise: f32,
    position: f32,
}

/// What pressure and brightness make of the wave.
#[derive(Clone, Copy)]
struct Sound {
    /// Cutoffs of the losses in the loop and of what leaves the instrument.
    loss_hz: f32,
    tone_hz: f32,
    drive: f32,
    shape: f32,
    offset: f32,
    scale: f32,
}

/// What a note settles on.
struct Expected {
    power: f32,
    /// How far its partials would stand over its RMS if they all met.
    crest: f32,
    /// What brings breath that goes around or through the bore to that power.
    around: f32,
    through: f32,
    /// How loud it is to the ear, against that power.
    weight: f32,
}

/// What moves sample by sample.
#[derive(Clone, Copy, Default)]
struct Flow {
    /// Delays of the long and the short side, in samples.
    long: Ramp,
    short: Ramp,
    /// What the far end leaves of the wave.
    keep: Ramp,
    /// Breath pressure or the bow's speed, the shape of the reed, jet, lips or
    /// friction, and the jet's offset or the steepening of the wave in the bell.
    drive: Ramp,
    shape: Ramp,
    offset: Ramp,
    /// Turbulence in the loop.
    air: Ramp,
    /// The bow on the string (1) or off it (0).
    grip: Ramp,
    /// Brings the wave to an RMS of about 1.
    scale: Ramp,
    lp: f32,
    dc_x: f32,
    dc_y: f32,
    /// The wave at the pitch, as a rotating pointer.
    re: f32,
    im: f32,
    /// The sound of the bell last frame, what went in, and the steepest it was.
    steep: f32,
    before: f32,
    slope: f32,
}

/// Coefficients that hold for a tick.
#[derive(Clone, Copy, Default)]
struct Held {
    loss: f32,
    keep_short: f32,
    dc: f32,
    cos: f32,
    sin: f32,
    pull: f32,
    /// One over the reed's guess at the closing point.
    guess: f32,
}

/// The instrument itself.
struct Core {
    rate: f32,
    rng: Rng,
    /// The long side of the bore or string, and the short side between the reed
    /// or bow and its end (for brass, the bell in which the wave steepens).
    long: DelayLine,
    short: DelayLine,
    scratch: Vec<f32>,
    flow: Flow,
    held: Held,
    body: Body,
    wood: Wood,

    sounding: bool,
    gate: bool,
    /// The next tick starts from silence.
    fresh: bool,
    /// The bow or the breath is back after a rest in which the wave died away.
    again: bool,
    /// Periods for which the wave at the pitch has been too weak to be the note.
    weak: f32,
    model: usize,
    /// Ticks since another model was chosen while this one sounds.
    leaving: u32,
    tick: usize,
    clock: usize,
    velocity: f32,
    /// The settings on their way.
    size: f32,
    amount: f32,
    soft: f32,
    /// The breath or the bow arm, 0 to 1, and what the attack adds to it.
    env: f32,
    accent: f32,
    hush: f32,
    /// Seconds until the bow turns, and how much the last turn still takes away.
    bow: f32,
    turn: f32,
    hz: f32,
    wander: f32,
    drift: f32,

    hiss_low: f32,
    hiss_high: f32,
    hiss_c: (f32, f32, f32),
    direct: Ramp,
    /// The body in the sound, and the wave without one.
    mix: Ramp,
    bare: Ramp,
    tone: [f32; 2],
    tone_c: Ramp,
    shelf: f32,
    shelf_c: f32,
    blocker: DcBlocker,

    /// What the tuner has added to the length of the line, as a part of the
    /// period.
    corr: f32,
    last: f32,
    since: f32,
    armed: bool,
    good: u32,
    /// How much of what it finds the tuner corrects, and how far the pitch moves
    /// in a period: a sliding note is not one to tune by.
    trim: f32,
    slide: f32,
    /// Frames since the last leap in pitch.
    rested: f32,

    /// The power before the level is set, as measured, and as worked out.
    power: f32,
    heard: f32,
    prior: f32,
    crest: f32,
    /// What brings the breath around the bore and through it to the power of the
    /// tone.
    around: f32,
    through: f32,
    /// How loud a violin's note is to the ear, against its power.
    weight: f32,
    /// Ticks since it was last worked out, and for which controls.
    checked: usize,
    checked_at: [f32; 7],
    /// How fast the measured power is believed, per second: not while the note
    /// starts or ends.
    trust: f32,
    age: f32,
    level: Ramp,
}

/// Doublings per neper times two pi: a one-pole's coefficient is
/// `exp2(-POLE * hz / rate)`.
const POLE: f32 = 9.064_72;

/// The pressure drop over the reed for `q`, what the drop would be if no air
/// came through. The flow is Bernoulli's, `sqrt(drop)`, through a gap that the
/// drop closes: `drop + z (1 - drop) sqrt(drop) = q`, a cubic in the root of the
/// drop, solved by a guess that is exact at both ends and one step of Newton.
#[inline(always)]
fn reed(q: f32, z: f32, guess: f32) -> f32 {
    let a = q.abs();
    let sign = 1.0f32.copysign(q);
    let half = 0.5 * z;
    // Beyond what the guess was made for it would take air from nowhere, and the
    // wave would grow without end.
    let s = ((a + half * half).sqrt() - half) * (1.0 + guess * q.max(-1.0) * a.min(1.0));
    let s2 = s * s;
    let f = s2 + z * s * (1.0 - sign * s2) - a;
    let slope = 2.0 * s + z * (1.0 - 3.0 * sign * s2);
    let s = s - f / slope.max(0.1);
    if q >= 1.0 {
        q
    } else {
        sign * s * s
    }
}

/// Whether a bow plays it.
fn bowed(model: usize) -> bool {
    model == BOW || model == VIOLIN
}

/// 1 for the notes an instrument of this size has, all of which have about the
/// same lowest note times size, and less below them.
fn fits(hz: f32, size: f32) -> f32 {
    (hz * size * (1.0 / 130.0)).min(1.0)
}

/// How far off the middle of the edge the jet blows: 0 gives odd partials only.
/// High notes are blown closer to it.
fn offset_of(position: f32, hz: f32) -> f32 {
    (1.7 * position / (1.0 + hz * (1.0 / 1500.0))).min(1.1)
}

/// `atan(x)` for a filter's phase, within 1e-3 up to 1.
fn atan(x: f32) -> f32 {
    let x2 = x * x;
    x * (15.0 + 4.0 * x2) / (15.0 + 9.0 * x2)
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let rate = ctx.sample_rate;
        let room = (rate / LOWEST_HZ * 1.6) as usize + 8;
        let tick = ((rate / 1500.0) as usize).max(1).min(MOST_TICK);
        let mut core = Core {
            rate,
            rng: Rng::new(ctx.seed),
            long: DelayLine::new(room),
            short: DelayLine::new(room),
            scratch: vec![0.0; room],
            flow: Flow::default(),
            held: Held::default(),
            body: Body::new(),
            wood: Wood::new(rate),
            sounding: false,
            gate: false,
            fresh: false,
            again: false,
            weak: 0.0,
            model: REED,
            leaving: 0,
            tick,
            clock: 0,
            velocity: 1.0,
            size: 1.0,
            amount: 0.0,
            soft: 1.0,
            env: 0.0,
            accent: 0.0,
            hush: 0.0,
            bow: 0.0,
            turn: 0.0,
            hz: 440.0,
            wander: 0.0,
            drift: 0.0,
            hiss_low: 0.0,
            hiss_high: 0.0,
            hiss_c: (0.0, 0.0, 0.0),
            direct: Ramp::default(),
            mix: Ramp::default(),
            bare: Ramp::default(),
            tone: [0.0; 2],
            tone_c: Ramp::default(),
            shelf: 0.0,
            shelf_c: 0.1,
            blocker: DcBlocker::new(12.0, rate),
            corr: 0.0,
            last: 0.0,
            since: 0.0,
            armed: false,
            good: 0,
            trim: 0.0,
            slide: 0.0,
            rested: 0.0,
            power: 1.0,
            heard: 1.0,
            prior: 1.0,
            crest: 1.0,
            around: 0.0,
            through: 0.0,
            weight: 1.0,
            checked: 0,
            checked_at: [0.0; 7],
            trust: 0.0,
            age: 0.0,
            level: Ramp::default(),
        };
        let (low, high) = (kit::one_pole(5000.0, rate), kit::one_pole(500.0, rate));
        // White noise has the same power in every sample, so what is under a
        // given frequency thins out as the rate goes up.
        core.hiss_c = (low, high, 2.6 * (rate / 48_000.0).sqrt());
        core
    }

    fn note_on(&mut self, velocity: f32) {
        self.velocity = velocity;
        self.gate = true;
        self.accent = 1.0;
        (self.bow, self.turn) = (0.0, 0.0);
        self.clock = 0;
        if self.sounding {
            self.hush = 0.008;
            self.again = self.age > 0.004;
        } else {
            self.sounding = true;
            self.fresh = true;
            self.env = 0.0;
            self.hush = 0.0;
        }
        self.age = 0.0;
    }

    fn note_off(&mut self) {
        self.gate = false;
        self.clock = 0;
        self.age = 0.0;
    }

    /// Where along the string or bore the bow or reed is.
    fn place(&self, c: &Controls, size: f32, period: f32) -> f32 {
        let place = match self.model {
            // A cylinder, where both sides are the same length: odd partials only.
            // Less so with every hole that opens.
            REED => {
                let up = (self.hz * size * (1.0 / 450.0)).max(0.4).min(2.0);
                0.5 - (0.015 + 0.06 * c.position * c.position) * up
            }
            // The missing tip of a cone acts as a short side of that length, so
            // it is a larger part of the shorter tube of a high note.
            CONE => {
                let base = 0.28 * kit::exp2(-1.6 * c.position);
                let along = (self.hz * size * (1.0 / 500.0)).max(0.25).min(4.0);
                (base * along.sqrt()).max(0.09).min(0.3)
            }
            _ => 0.25 * kit::exp2(-1.5 * c.position) * (1.0 + 0.12 * c.noise * self.drift),
        };
        place.max(3.0 / period).min(0.5)
    }

    /// The bow arm: never quite steady, and at the end of the bow it turns.
    fn arm(&mut self, s: &Settings, c: &Controls, p: f32, dt: f32) -> f32 {
        if self.gate && s.stroke > 0.0 {
            if self.bow <= 0.0 {
                // The first look sets the length of the first bow.
                if self.age > dt {
                    self.turn = 1.0;
                    self.accent = 0.5;
                }
                self.bow = s.stroke * (0.7 + 0.6 * self.rng.unit());
            }
            self.bow -= dt;
        }
        self.turn *= kit::exp2(-PER_E * dt / 0.03);
        let sway = (0.6 * self.wander + 0.6 * self.drift).max(-2.0).min(2.0);
        let sway = 1.0 + 1.6 * c.noise * sway;
        (p * sway * (1.0 - 0.45 * self.turn)).max(0.0).min(1.0)
    }

    fn control(&mut self, s: &Settings, c: &Controls) {
        let each = 1.0 / self.tick as f32;
        let dt = self.tick as f32 / self.rate;
        // What has no smoothing of its own gets it here.
        let quick = if self.fresh {
            1.0
        } else {
            (dt * 70.0).min(1.0)
        };
        self.size += (s.size - self.size) * if self.fresh { 1.0 } else { 0.5 * quick };
        self.amount += (s.body - self.amount) * quick;
        self.soft += (c.soft - self.soft) * quick;
        // Far below its range an instrument's body has nothing to resonate with.
        let s = &Settings {
            size: self.size,
            body: self.amount * fits(c.hz, self.size),
            ..*s
        };
        let c = &Controls {
            pressure: c.pressure * self.soft,
            ..*c
        };
        if self.model != s.model && !self.fresh {
            // Another instrument: this one stops first.
            if self.leaving < 10 {
                self.leaving += 1;
                let rest = if self.leaving < 10 { 0.5 } else { 0.0 };
                self.level.aim(self.level.value * rest, each, false);
                // Nothing else moves on: a gain in the loop that did would pass 1.
                let flow = &mut self.flow;
                for ramp in [
                    &mut flow.long,
                    &mut flow.short,
                    &mut flow.keep,
                    &mut flow.drive,
                    &mut flow.shape,
                    &mut flow.offset,
                    &mut flow.air,
                    &mut flow.grip,
                    &mut flow.scale,
                    &mut self.direct,
                    &mut self.mix,
                    &mut self.bare,
                    &mut self.tone_c,
                ] {
                    ramp.step = 0.0;
                }
                return;
            }
            self.clear();
            self.fresh = true;
        }
        self.model = s.model;
        self.leaving = 0;
        let model = s.model;
        let fresh = std::mem::take(&mut self.fresh);
        let v = &VOICINGS[model];

        // The breath or the arm.
        self.hush -= dt;
        // The tongue stops a sounding note for a moment. One that has nearly died
        // away has its attack from where it is.
        let stopped = 1.0 - 0.8 * s.bite;
        let (target, time) = match (self.gate, self.hush > 0.0 && self.env > stopped) {
            (true, true) => (stopped, 0.003),
            (true, false) => (1.0, s.attack * (0.6 - 0.3 * self.velocity)),
            (false, _) => (0.0, s.release * 0.22),
        };
        self.env += (target - self.env) * (1.0 - kit::exp2(-PER_E * dt / time.max(1e-4)));
        self.accent *= kit::exp2(-PER_E * dt / (0.03 * s.size.sqrt()));
        self.age += dt;
        self.trust = match (
            self.gate && self.env > 0.9 && self.hush < 0.0,
            self.age < 0.4,
        ) {
            (false, _) => 0.0,
            (true, true) => 7.0,
            // A violin's own hills and valleys stay in a note.
            (true, false) if self.model == VIOLIN => 0.4,
            (true, false) => 1.7,
        };
        let accent = self.accent * s.bite * (0.3 + 0.7 * self.velocity);
        let mut p = (c.pressure * self.env * (1.0 + 0.3 * accent)).min(1.0);
        if c.down > 0.0 && !bowed(model) {
            p = pressure_of(loudness(p) * kit::db_gain(-c.down));
        }

        // Nobody blows or bows quite steadily: noise below about 4 Hz moves the
        // pitch, noise below 1 Hz the place of the bow. Both have an RMS of 1.
        for (y, hz) in [(&mut self.wander, 4.0), (&mut self.drift, 1.0)] {
            let k = (TAU * hz * dt).min(1.0);
            *y += k * (self.rng.bipolar() * (6.0 / k).sqrt() - *y);
        }

        if model == VIOLIN {
            p = self.arm(s, c, p, dt);
        }

        // Pitch: the attack slides up to it.
        let scoop = [15.0, 20.0, 25.0, 60.0, 15.0, 15.0][model];
        let unsure = if model == VIOLIN { 40.0 } else { 7.0 };
        let cents = self.wander * c.noise * unsure - accent * scoop;
        let hz = (c.hz * kit::exp2(cents * (1.0 / 1200.0)))
            .max(LOWEST_HZ)
            .min(HIGHEST_HZ.min(0.11 * self.rate));
        let ratio = self.hz / hz;
        let period = self.rate / hz;
        // A leap, not a slide. Pitch that is modulated fast and far gets no more
        // than two in a period, or this would cost too much.
        self.rested += self.tick as f32;
        let leap = !(0.95..1.06).contains(&ratio) && self.rested > 0.5 * period;
        if leap {
            self.rested = 0.0;
            // What the tuner found is mostly a few samples, whatever the period: a
            // smaller part of a longer one.
            self.corr /= ratio.max(1.0);
        }
        let jump = fresh || leap;
        self.hz = hz;
        let turn = hz / self.rate;
        let part = self.tick as f32 / period;
        let slide = if fresh {
            0.0
        } else {
            (ratio - 1.0).abs() / part
        };
        self.slide = slide.max(self.slide * kit::exp2(-0.5 * part)).min(1.0);
        self.trim = 0.08 * (1.0 - 300.0 * self.slide).max(0.0);
        let w = TAU * turn;
        let (sin, cos) = (kit::sin_cycle(turn), kit::sin_cycle(turn + 0.25));

        // The losses at the far end: a one-pole, its gain at the pitch made up
        // for and its delay taken off the line.
        let place = self.place(c, s.size, period);
        let mut sound = self.sound(s, c, place, p);
        let pole = kit::exp2(-POLE * sound.loss_hz / self.rate);
        let mag = (1.0 - pole) / (1.0 - 2.0 * pole * cos + pole * pole).sqrt();
        let lag = atan(pole * sin / (1.0 - pole * cos)) / w;
        // The reed, jet, lips or bow shift the pitch a little: by this much, as
        // the tuner has found it, and by what it finds now.
        let shift = match model {
            REED | CONE => 0.22 / period,
            BOW | VIOLIN => 0.11 / period,
            FLUTE => -0.003 - 0.000_13 * hz.sqrt(),
            _ => -(0.002 + 0.004 * p + 5.5e-6 * hz),
        };
        let length = period * (1.0 + shift + self.corr);

        let two_sided = matches!(model, REED | CONE | BOW | VIOLIN);
        let held = &mut self.held;
        held.loss = 1.0 - pole;
        let (long, short, keep);
        if two_sided {
            // Off the string the bow damps it no more, and it rings.
            let rings = bowed(model) && !self.gate;
            keep = (if rings { 0.999 } else { v.keep } / mag).min(0.995);
            held.keep_short = if rings { 1.0 } else { 0.985 };
            short = place * period - 1.0;
            long = length - place * period - lag - 1.0;
        } else {
            keep = v.keep / mag;
            held.dc = 1.0 - 0.06 * w;
            // The blocker's lead at the pitch makes up for some of the line.
            long = length - lag - 1.0 + 0.06 / w;
            short = 0.25 * period;
        }
        // A pole at the pitch that keeps to its own frequency within a third.
        let radius = 1.0 - w * (1.0 / 6.0);
        (held.cos, held.sin) = (radius * cos, radius * sin);
        held.pull = 2.0 * (1.0 - radius);

        if model == BRASS {
            // How far the wave gets on its way to a shock, where its steepest
            // part would stand upright. High notes have less far to go before
            // their partials leave the audible range.
            let way = (p * (0.3 + 1.2 * c.brightness)).min(0.8) * fits(hz, s.size);
            sound.offset = way / (1.0 + (hz * (1.0 / 900.0)) * (hz * (1.0 / 900.0)));
            sound.offset /= self.flow.slope.max(1e-3);
            // Slowly: what it sags between two periods bends the wave, and puts a
            // tone of its own beside every partial.
            self.flow.slope *= kit::exp2(-0.05 * part);
        }
        let half = 0.5 * sound.shape;
        self.held.guess = 1.0 / ((1.0 + half * half).sqrt() - half) - 1.0;

        // Air that is let go dies away in its own register, and only a leap from what
        // is left of it goes wrong.
        let again = std::mem::take(&mut self.again) && (bowed(model) || (leap && self.env < 0.1));
        if fresh {
            self.seed(place, period, sound.drive);
        } else if jump {
            self.stretch(ratio, 1.15 * period);
        }
        if two_sided && !fresh {
            // The wave at the pitch when the string slips, or the reed shuts, once a
            // period. Another register has little of it.
            let slips = sound.drive * std::f32::consts::FRAC_2_PI / place;
            let own = slips * kit::sin_cycle(0.5 * place);
            let there = self.flow.re * self.flow.re + self.flow.im * self.flow.im;
            self.weak = if self.gate && there < 0.25 * own * own {
                self.weak + part
            } else {
                0.0
            };
            if again || self.weak > 2.0 {
                let round = (0.5 * hz / sound.loss_hz).max(2.0 * turn);
                self.renew(place, period, sound.drive, round, own, [long, short]);
            }
        }
        // The more breath, the less tone.
        let tone = (1.0 - c.noise * c.noise).max(0.03);
        let (blown, heard) = if two_sided { (1.0, tone) } else { (tone, 1.0) };
        let flow = &mut self.flow;
        flow.long.aim(long, each, jump);
        flow.short.aim(short, each, jump);
        flow.keep.aim(keep, each, jump);
        flow.drive.aim(sound.drive * blown, each, fresh);
        flow.shape.aim(sound.shape, each, fresh);
        flow.offset.aim(sound.offset, each, jump);
        flow.grip
            .aim(if self.gate { 1.0 } else { 0.0 }, each, fresh);
        flow.scale.aim(sound.scale * heard, each, fresh);

        // Breath in the tone, relative to it: a quiet note is mostly air.
        let airy = |air: f32, p: f32| (air * (0.6 / p.max(0.05)).sqrt()).min(1.5);
        let grip = if model == VIOLIN { 1.0 } else { 0.5 };
        let air = airy(1.2 * c.noise * c.noise + grip * accent, p);

        let open = 1.0 - kit::exp2(-POLE * sound.tone_hz / self.rate);
        self.tone_c.aim(open, each, fresh);
        self.shelf_c = 1.0 - kit::exp2(-POLE * v.shelf_hz / (s.size * self.rate));
        self.body.tune(model, s.size, self.rate);
        if model == VIOLIN {
            self.wood.tune(s.size);
        }
        self.mix.aim(s.body, each, fresh);
        self.bare.aim((1.0 - s.body) * (1.0 - s.body), each, fresh);

        // Where the power goes from here, after a new note or a turn of a knob.
        self.checked += 1;
        let now = [
            c.pressure,
            c.brightness,
            c.position,
            c.noise,
            s.body,
            s.size,
            // (The hills of the wood are narrow.)
            hz * if model == VIOLIN { 0.005 } else { 1.0 / 800.0 },
        ];
        let far = |a: &f32, b: &f32| (a - b).abs() > 0.03 * (1.0 + b);
        let moved = self.checked >= 8 && now.iter().zip(&self.checked_at).any(|(a, b)| far(a, b));
        if jump || moved {
            let settled = self.sound(s, c, place, c.pressure);
            let expected = self.expect(s, place, &settled);
            let air = airy(1.2 * c.noise * c.noise, c.pressure);
            // In a flute or a horn most of the breath goes through the bore, which
            // gives it a pitch.
            (self.around, self.through) = (expected.around, 1.0);
            self.weight = expected.weight;
            if !two_sided {
                (self.around, self.through) = (0.35 * expected.around, expected.through);
            }
            let with_air = tone * tone + 0.7 * air * air;
            let prior = expected.power * with_air;
            // Partials seldom all meet, but the steepened wave of a horn has more of
            // them than counted here.
            let meet = match model {
                BRASS => {
                    let up = hz * s.size * (1.0 / 130.0);
                    1.0 + 1.1 * c.pressure / (1.0 + up * up)
                }
                CONE => 0.7,
                _ => 0.8,
            };
            let share = tone * tone / with_air;
            self.crest = expected.crest * meet * share + 3.5 * (1.0 - share);
            // (In a violin no note tells how loud the next one is.)
            self.power = if fresh || model == VIOLIN {
                prior
            } else {
                self.power * prior / self.prior
            };
            self.prior = prior;
            (self.checked, self.checked_at) = (0, now);
        }
        self.flow.air.aim(air * self.through, each, fresh);
        // The hair bites into the string before that swings, and is heard over it.
        let (mut swell, mut scratch) = (1.0, 0.0);
        if model == VIOLIN && self.gate {
            let slow = s.size.sqrt();
            let hard = s.bite * (0.3 + 0.7 * self.velocity);
            let gone = |t60: f32| kit::exp2(-PER_E * self.age / (t60 * slow));
            swell += 0.5 * hard * gone(0.12);
            let loud = self.env * self.env.sqrt();
            // (Against the deep notes of the larger ones it would be all there is of a
            // short one above 1 kHz.)
            scratch = 0.7 / s.size.max(0.5) * hard * gone(0.022) / loud.max(0.1);
        }
        self.direct.aim((air + scratch) * self.around, each, fresh);
        let loud = loudness(p);
        // A wave of few, sharp peaks sounds as loud with less behind it.
        let loud = 0.27 * loud * swell;
        let loud = loud * (1.35 / (self.crest * loud + 0.1)).max(0.5).min(1.0);
        self.heard += (self.power - self.heard) * if fresh { 1.0 } else { (dt * 300.0).min(1.0) };
        self.level.aim(
            loud / (self.weight * self.heard).max(1e-6).sqrt(),
            each,
            false,
        );
        if !self.gate && self.env < 3e-4 {
            self.clear();
        }
    }

    /// The wave at pressure `p`, by what is known of each instrument.
    fn sound(&self, s: &Settings, c: &Controls, place: f32, p: f32) -> Sound {
        let v = &VOICINGS[self.model];
        let hz = self.hz;
        // Near the bridge the corner that runs along the string is sharper.
        let near = if bowed(self.model) {
            1.6 * (c.position - 0.5)
        } else {
            0.0
        };
        let bright = kit::exp2((c.brightness - 0.5) * 3.0 + near) / s.size.sqrt();
        let least = if bowed(self.model) { 3.0 } else { 2.0 };
        let loss_hz = v.loss_hz * bright * (0.3 + 1.1 * p) + least * hz;
        // High on a string a violin's corner is as round as the string is short.
        let own = if self.model == VIOLIN { 3.0 } else { 1.5 };
        let tone_hz = (v.open.0 + v.open.1 * p * p) * bright + own * hz;
        let (drive, shape, offset, scale) = match self.model {
            REED => {
                let drive = 0.5 + 0.02 * p + 0.38 * p * p;
                // Just past the least that makes a reed swing, it does not swing far.
                let far = 1.0 - kit::exp2(-13.0 * (drive - 0.33));
                (drive, 0.2 + 0.4 * p, 0.0, 1.0 / (drive * far.sqrt()))
            }
            CONE => {
                // The narrower the pulse, the less it takes to shut the reed
                // for good.
                let room = (place * (1.0 / 0.15)).min(1.0);
                let drive = 0.36 + 0.14 * p * room * room;
                let rms = ((1.0 - place) / place).sqrt();
                (drive, 0.55, 0.0, 1.0 / (drive * rms))
            }
            BOW | VIOLIN => (0.15, 21.0 * place, 0.0, 3.46 * place / 0.15),
            FLUTE => (
                1.0,
                (1.5 + 4.0 * p) / (1.0 + hz * (1.0 / 4000.0)),
                offset_of(c.position, hz * s.size),
                1.1 * (1.0 - v.keep),
            ),
            // The lips: a pulse `exp(narrow (cos - 1))`, narrow in doublings.
            _ => {
                let tight = kit::exp2(3.0 * (c.position - 0.5));
                let narrow = (0.8 + 15.0 * p * p * fits(hz, s.size)) * tight;
                let swell = 1.0 + p * (0.6 + 1.9 * p);
                let scale = 2.2 * (1.0 - v.keep) / swell.sqrt();
                (1.0, PER_E * narrow, 0.0, scale)
            }
        };
        Sound {
            loss_hz: loss_hz.min(0.4 * self.rate),
            tone_hz: tone_hz.min(0.45 * self.rate),
            drive,
            shape,
            offset,
            scale,
        }
    }

    /// What the note will settle on, worked out from the wave, the bore and the
    /// body, so that it starts at the right level.
    fn expect(&self, s: &Settings, place: f32, sound: &Sound) -> Expected {
        // Every partial at first, then one for a band of them.
        const PARTIALS: [(f32, f32); 18] = [
            (1.0, 1.0),
            (2.0, 1.0),
            (3.0, 1.0),
            (4.0, 1.0),
            (5.0, 1.0),
            (6.0, 1.0),
            (7.0, 1.0),
            (8.0, 1.5),
            (10.0, 2.0),
            (12.0, 2.5),
            (15.0, 3.5),
            (19.0, 4.5),
            (24.0, 5.5),
            (30.0, 7.0),
            (38.0, 9.0),
            (48.0, 11.0),
            (60.0, 14.0),
            (76.0, 18.0),
        ];
        const POINTS: usize = 24;
        let v = &VOICINGS[self.model];
        let &Sound {
            loss_hz,
            tone_hz,
            shape,
            offset,
            scale,
            ..
        } = sound;
        let mut wave = [0.0f32; POINTS];
        let mut mean = 0.0;
        if self.model == FLUTE || self.model == BRASS {
            for (i, y) in wave.iter_mut().enumerate() {
                let u = kit::sin_cycle(i as f32 / POINTS as f32 + 0.25);
                *y = if self.model == FLUTE {
                    kit::tanh(shape * (u - offset))
                } else {
                    kit::exp2(shape * (u - 1.0))
                };
                mean += *y / POINTS as f32;
            }
        }
        let bare = (1.0 - s.body) * (1.0 - s.body);
        // The power gain from the wave to the left side.
        let radiated = |hz: f32| {
            let x = hz * s.size / v.shelf_hz;
            let high = v.shelf / (1.0 + x * x);
            let fall = 1.0 / (1.0 + (hz / tone_hz) * (hz / tone_hz));
            if self.model == VIOLIN {
                let wood = if hz < 9.0 * self.hz {
                    self.wood.power(hz)
                } else {
                    self.wood.power_about(hz)
                };
                let wood = s.body * s.body * (wood + v.shelf * high * x * x);
                return fall * fall * (wood + bare * bare);
            }
            let (re, im) = self.body.response(hz);
            let re = s.body * (re + v.dry + high * x * x) + bare;
            let im = s.body * (im + high * x);
            fall * fall * (re * re + im * im)
        };
        let (mut total, mut peak, mut heard) = (0.0, 0.0, 0.0);
        for (n, many) in PARTIALS {
            let hz = n * self.hz;
            if hz > 0.45 * self.rate {
                break;
            }
            let fall = |cut: f32| 1.0 / (1.0 + (hz / cut) * (hz / cut));
            let source = match self.model {
                REED | CONE => {
                    let s = kit::sin_cycle(0.5 * n * place);
                    let norm = std::f32::consts::PI * (place * (1.0 - place)).sqrt() * n;
                    2.0 * (s / norm) * (s / norm) * fall(1.5 * loss_hz)
                }
                BOW | VIOLIN => 0.61 / (n * n) * fall(1.5 * loss_hz),
                _ => {
                    let mut sum = 0.0;
                    for (i, y) in wave.iter().enumerate() {
                        sum += (*y - mean) * kit::sin_cycle(n * i as f32 / POINTS as f32 + 0.25);
                    }
                    let kept = v.keep * (fall(loss_hz) / (fall(loss_hz * n))).sqrt();
                    let a = 2.0 / POINTS as f32 * sum * scale / (1.0 - kept);
                    if n > 11.0 {
                        0.0
                    } else {
                        0.5 * a * a
                    }
                }
            };
            let power = source * radiated(hz);
            total += many * power;
            peak += many * (2.0 * power).sqrt();
            heard += many * power * ear(hz);
        }
        let total = total.max(1e-4);
        // The breath, in four bands of about an octave: around the instrument,
        // and through the bore, which lets its own harmonics through.
        const HISS: [(f32, f32); 4] = [
            (900.0, 0.12),
            (2000.0, 0.25),
            (4500.0, 0.35),
            (10_000.0, 0.28),
        ];
        let (mut around, mut through) = (1e-6, 1e-6);
        for (hz, part) in HISS {
            let part = part * radiated(hz);
            let (turn, own) = (hz / loss_hz, self.hz / loss_hz);
            let kept = v.keep * v.keep * (1.0 + own * own) / (1.0 + turn * turn);
            around += part;
            through += part * scale * scale / (1.0 - kept.min(0.95));
        }
        Expected {
            power: total,
            crest: peak / total.sqrt(),
            around: (total / around).sqrt().min(20.0),
            through: (total / through).sqrt().min(20.0),
            weight: if self.model == VIOLIN {
                (heard / total).max(0.25).min(4.0)
            } else {
                1.0
            },
        }
    }

    fn clear(&mut self) {
        self.sounding = self.gate;
        self.long.clear();
        self.short.clear();
        self.flow = Flow::default();
        self.body.re = [0.0; MODES];
        self.body.im = [0.0; MODES];
        self.wood.clear();
        (self.tone, self.shelf) = ([0.0; 2], 0.0);
        self.blocker.reset();
        self.level = Ramp::default();
        (self.env, self.corr, self.last, self.since) = (0.0, 0.0, 0.0, 0.0);
        self.armed = false;
        self.good = 0;
        self.weak = 0.0;
    }

    /// Fills the lines with the wave the note settles on, so that it speaks at
    /// once and in its own register.
    fn seed(&mut self, place: f32, period: f32, drive: f32) {
        let n = (period * 1.5) as usize + 4;
        for i in 0..n {
            let at = (i as f32 - n as f32) / period + 2.0;
            if matches!(self.model, REED | CONE | BOW | VIOLIN) {
                // Helmholtz's motion: one corner that runs around.
                let saw = |x: f32| (x - x.floor() - 0.5) * drive / place;
                self.short.write(saw(at));
                self.long.write(-saw(at - place + 1.0));
            } else {
                self.long.write(kit::sin_cycle(at + 0.25));
                self.short.write(0.0);
            }
        }
        if matches!(self.model, FLUTE | BRASS) {
            self.flow.re = 0.7;
        }
    }

    /// Leads the wave back to the one the note settles on, in step with what is
    /// there: a string that rang on without its bow has lost the corner that the
    /// bow needs, and a wave that was shaken too hard falls into another register.
    /// What is about to arrive at the bow or reed stays, so nothing jumps.
    /// Its corner is `round` of a period long.
    fn renew(
        &mut self,
        place: f32,
        period: f32,
        drive: f32,
        round: f32,
        own: f32,
        delays: [f32; 2],
    ) {
        let (re, im) = (self.flow.re, self.flow.im);
        // The slip is `place` long, and halfway through it the pitch is at its
        // lowest.
        let at = im.atan2(re) / TAU + 0.5 * place + 1.5;
        let size = drive / place;
        let saw = |x: f32| {
            let x = x - x.floor();
            (x - 0.5).max(0.5 - x * (1.0 - round) / round) * size
        };
        let lines = [
            (&mut self.long, at - place, -1.0),
            (&mut self.short, at, 1.0),
        ];
        for ((line, at, sign), delay) in lines.into_iter().zip(delays) {
            let n = (delay.max(1.0) as usize + 4).min(self.scratch.len());
            for (i, y) in self.scratch[..n].iter_mut().enumerate() {
                let new = (1.0 - i as f32 / delay.max(1.0)).max(0.0);
                let old = line.tap(i);
                *y = old + new * (sign * saw(at - i as f32 / period) - old);
            }
            for y in self.scratch[..n].iter().rev() {
                line.write(*y);
            }
        }
        let grow = own / (re * re + im * im).sqrt().max(1e-6);
        (self.flow.re, self.flow.im) = (re * grow, im * grow);
        self.weak = 0.0;
    }

    /// The tube or string is now `ratio` times as long, and the wave in it with
    /// it: the note goes on in the register it was in.
    fn stretch(&mut self, ratio: f32, room: f32) {
        let n = (room as usize + 8).min(self.scratch.len());
        let step = 1.0 / ratio;
        for line in [&mut self.long, &mut self.short] {
            for (i, y) in self.scratch[..n].iter_mut().enumerate() {
                let back = i as f32 * step;
                *y = if back < 1.0 {
                    line.linear(back)
                } else {
                    line.cubic(back)
                };
            }
            for y in self.scratch[..n].iter().rev() {
                line.write(*y);
            }
        }
    }

    /// The next frames, at most up to the next tick.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(MOST_TICK);
        let (left, right) = (&mut left[..n], &mut right[..n]);
        let mut hiss = [0.0f32; MOST_TICK];
        let hiss = &mut hiss[..n];
        // State is copied to locals here and below, which keeps it in registers.
        let (low, high, gain) = self.hiss_c;
        let (mut rng, mut a, mut b) = (self.rng.clone(), self.hiss_low, self.hiss_high);
        for h in hiss.iter_mut() {
            a += low * (rng.bipolar() - a);
            b += high * (a - b);
            *h = (a - b) * gain;
        }
        (self.rng, self.hiss_low, self.hiss_high) = (rng, a, b);
        let mut wave = [0.0f32; MOST_TICK];
        let wave = &mut wave[..n];
        let mut pitch = [0.0f32; MOST_TICK];
        let pitch = &mut pitch[..n];
        match self.model {
            REED => self.swing::<REED>(hiss, wave, pitch),
            CONE => self.swing::<CONE>(hiss, wave, pitch),
            FLUTE => self.swing::<FLUTE>(hiss, wave, pitch),
            BRASS => self.swing::<BRASS>(hiss, wave, pitch),
            _ => self.swing::<BOW>(hiss, wave, pitch),
        }
        self.listen(pitch);

        let v = &VOICINGS[self.model];
        let (mut mix, mut bare, mut direct) = (self.mix, self.bare, self.direct);
        let (mut open, [mut a, mut b], mut c) = (self.tone_c, self.tone, self.shelf);
        let mut blocker = self.blocker;
        for ((x, h), (l, r)) in wave
            .iter_mut()
            .zip(hiss)
            .zip(left.iter_mut().zip(right.iter_mut()))
        {
            let y = blocker.next(*x) + direct.next() * *h;
            let open = open.next();
            a += open * (y - a);
            b += open * (a - b);
            c += self.shelf_c * (b - c);
            let plain = mix.next() * (v.dry * b + v.shelf * (b - c)) + bare.next() * b;
            *x = b;
            *l = plain;
            *r = plain;
        }
        (self.bare, self.direct, self.tone_c) = (bare, direct, open);
        (self.tone, self.shelf, self.blocker) = ([a, b], c, blocker);
        let mix = &mut self.mix;
        match self.model {
            FLUTE => {}
            BOW => self.body.add::<MODES>(wave, mix, left, right),
            VIOLIN => {
                for x in wave.iter_mut() {
                    *x *= mix.next();
                }
                self.wood.run(wave, left, right);
            }
            _ => self.body.add::<4>(wave, mix, left, right),
        }
        if self.trust > 0.0 {
            let power = left.iter().map(|x| x * x).sum::<f32>() / n as f32;
            let part = n as f32 / self.rate * self.trust;
            self.power += (power - self.power) * part.min(1.0);
        }
        for (l, r) in left.iter_mut().zip(right) {
            let level = self.level.next();
            *l *= level;
            *r *= level;
        }
    }

    /// The loop of one model: `wave` is what leaves it, `pitch` its fundamental.
    fn swing<const MODEL: usize>(&mut self, hiss: &[f32], wave: &mut [f32], pitch: &mut [f32]) {
        let mut f = self.flow;
        let h = self.held;
        for ((hiss, wave), pitch) in hiss.iter().zip(wave).zip(pitch) {
            let air = f.air.next() * hiss;
            f.lp += h.loss * (self.long.linear(f.long.next()) - f.lp);
            let seen = if matches!(MODEL, REED | CONE | BOW) {
                // A wave comes back from both ends, upside down. Between them the
                // string or air column moves at their sum, and the reed or bow
                // adds to that what it can.
                let far = -f.keep.next() * f.lp;
                let end = self.short.cubic(f.short.next());
                let near = -h.keep_short * end;
                let both = far + near;
                let (drive, shape) = (f.drive.next(), f.shape.next());
                let sum = if MODEL == BOW {
                    // Friction holds while the string is as fast as the bow and
                    // lets go when it is not. A slipping string hisses.
                    let slip = drive - both;
                    let q = (slip * shape).abs() + 0.75;
                    let q = q * q;
                    let hold = (1.0 / (q * q)).min(1.0);
                    both + f.grip.next() * (slip * hold + 0.1 * drive * air * (1.2 - hold))
                } else {
                    let breath = drive * (1.0 + 0.15 * air);
                    breath - reed(breath - both, shape, h.guess)
                };
                self.long.write(sum - far);
                self.short.write(sum - near);
                *wave = f.scale.next()
                    * match MODEL {
                        BOW => end,
                        // What leaves the bell has no gap where the reed's own
                        // pressure has one.
                        CONE => sum + 0.3 * far,
                        _ => sum,
                    };
                sum
            } else {
                let y = f.lp - f.dc_x + h.dc * f.dc_y + 1e-20;
                (f.dc_x, f.dc_y) = (f.lp, y);
                let back = f.keep.next() * y;
                // The jet or the lips see the wave at the pitch and no other: a
                // jet is slow to bend, lips have a pitch of their own. They swing
                // as far as they go whatever its size, so the note always speaks.
                let u = f.re / (f.re * f.re + f.im * f.im + 1e-9).sqrt();
                let shape = f.shape.next();
                let push = if MODEL == FLUTE {
                    kit::tanh(shape * (u - f.offset.next()))
                } else {
                    kit::exp2(shape * (u - 1.0))
                };
                let push = push * f.drive.next();
                let sum = back + push + air;
                self.long.write(sum);
                if MODEL == BRASS {
                    // High pressure travels faster: the wave steepens on its way
                    // out, and a loud note is brassy.
                    let x = sum * f.scale.next();
                    self.short.write(x);
                    f.slope = f.slope.max((x - f.before).abs());
                    f.before = x;
                    let early = f.offset.next() * f.steep.max(-4.0).min(4.0);
                    f.steep = self.short.cubic(f.short.next() - early);
                    *wave = f.steep;
                } else {
                    *wave = sum * f.scale.next();
                }
                back
            };
            let re = h.cos * f.re - h.sin * f.im + h.pull * seen;
            f.im = h.sin * f.re + h.cos * f.im;
            f.re = re;
            *pitch = re;
        }
        self.flow = f;
    }

    /// Times the wave from one upward crossing to the next and corrects the line
    /// by a part of what is missing: whatever the reed, lips, jet or bow do to
    /// the pitch, the note stays in tune.
    fn listen(&mut self, pitch: &[f32]) {
        let want = self.hz / self.rate;
        for x in pitch {
            self.since += want;
            if self.last < 0.0 && *x >= 0.0 {
                let part = x / (x - self.last);
                let off = self.since - part * want - 1.0;
                if self.armed && off.abs() < 0.12 {
                    self.good += 1;
                    if self.good > 2 {
                        self.corr = (self.corr - self.trim * off).max(-0.15).min(0.15);
                    }
                } else {
                    self.good = 0;
                }
                self.since = part * want;
                self.armed = true;
            }
            self.last = *x;
        }
    }
}

impl VoiceModule for BlownBowed {
    const SPEC: NodeSpec = NodeSpec::module(
        "blown_bowed",
        "Wind and bow",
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
            modulated(PortId::ParamMod4, "Position"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration(
                "model",
                "Model",
                &["Reed", "Cone", "Flute", "Brass", "Bow", "Violin"],
                0,
            ),
            ParamSpec::float("pressure", "Pressure", 0.0, 1.0, 0.6).modulated_by(PortId::ParamMod1),
            ParamSpec::float("vel_pressure", "Velocity", 0.0, 1.0, 0.6),
            ParamSpec::float("attack", "Attack", 0.003, 1.0, 0.04)
                .unit("s")
                .log(),
            ParamSpec::float("release", "Release", 0.02, 3.0, 0.15)
                .unit("s")
                .log(),
            ParamSpec::float("bite", "Bite", 0.0, 1.0, 0.4),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("noise", "Breath", 0.0, 1.0, 0.15).modulated_by(PortId::ParamMod3),
            ParamSpec::float("position", "Position", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod4),
            ParamSpec::float("size", "Body size", 0.5, 8.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("body", "Body", 0.0, 1.0, 0.7),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0).unit("cents"),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::float("stroke", "Bow stroke", 0.0, 10.0, 0.0).unit("s"),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let default = |index: usize| Self::SPEC.params[index].default as f32;
        BlownBowed {
            settings: Settings {
                model: REED,
                size: default(SIZE),
                body: default(BODY),
                attack: default(ATTACK),
                release: default(RELEASE),
                bite: default(BITE),
                stroke: default(STROKE),
            },
            vel_pressure: default(VEL_PRESSURE),
            tuning: [0.0; 3],
            pressure: lane(PRESSURE),
            brightness: lane(BRIGHTNESS),
            noise: lane(NOISE),
            position: lane(POSITION),
            gain: lane(GAIN),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            line: Line::default(),
            core: Core::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let settings = &mut self.settings;
        match index {
            MODEL => settings.model = (value as usize).min(VIOLIN),
            PRESSURE => self.pressure.set(value),
            VEL_PRESSURE => self.vel_pressure = value,
            ATTACK => settings.attack = value,
            RELEASE => settings.release = value,
            BITE => settings.bite = value,
            BRIGHTNESS => self.brightness.set(value),
            NOISE => self.noise.set(value),
            POSITION => self.position.set(value),
            SIZE => settings.size = value,
            BODY => settings.body = value,
            DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS => {
                self.tuning[index - DETUNE_OCT] = value;
                let [oct, semi, cents] = self.tuning;
                self.pitch.tune(oct * 12.0 + semi + cents * 0.01);
            }
            GAIN => self.gain.set(value),
            STROKE => settings.stroke = value,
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
        let noise = self.noise.fill(inputs, frames);
        let position = self.position.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let core = &mut self.core;
        if self.line.joins() {
            core.velocity = kit::velocity(inputs, 0);
        }
        let mut at = 0;
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        while at < frames {
            if let Some((i, kind)) = edge {
                if i == at {
                    match kind {
                        Edge::On => core.note_on(kit::velocity(inputs, i)),
                        Edge::Off => core.note_off(),
                    }
                    edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
                }
            }
            let stop = edge.map_or(frames, |(i, _)| i);
            if core.sounding && core.clock == 0 {
                core.control(
                    &self.settings,
                    &Controls {
                        hz: hz[at],
                        pressure: pressure[at],
                        soft: 1.0 - self.vel_pressure * (1.0 - core.velocity),
                        down: self.line.breath.at(at, frames),
                        brightness: brightness[at],
                        noise: noise[at],
                        position: position[at],
                    },
                );
                core.clock = core.tick;
            }
            if !core.sounding {
                left[at..stop].fill(0.0);
                right[at..stop].fill(0.0);
                at = stop;
                continue;
            }
            let end = stop.min(at + core.clock);
            core.render(&mut left[at..end], &mut right[at..end]);
            core.clock -= end - at;
            at = end;
        }
        for i in 0..frames {
            left[i] *= gain[i];
            right[i] *= gain[i];
        }
    }

    fn breathe(&mut self, breath: &Breath) {
        self.line.breath = *breath;
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.gate = false;
        self.core.clear();
        (self.core.wander, self.core.drift) = (0.0, 0.0);
        (self.core.hiss_low, self.core.hiss_high) = (0.0, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};

    const RATE: f32 = 48_000.0;
    const MODELS: [&str; 6] = ["reed", "cone", "flute", "brass", "bow", "violin"];

    /// Instruments: model, size, position, and the lowest and highest note.
    const INSTRUMENTS: [(&str, usize, f32, f32, f32, f32); 20] = [
        ("violin", BOW, 1.0, 0.5, 55.0, 100.0),
        ("viola", BOW, 1.25, 0.5, 48.0, 91.0),
        ("cello", BOW, 2.6, 0.5, 36.0, 81.0),
        ("double bass", BOW, 4.2, 0.5, 28.0, 67.0),
        ("violin in wood", VIOLIN, 1.0, 0.75, 55.0, 100.0),
        ("cello in wood", VIOLIN, 2.4, 0.65, 36.0, 81.0),
        ("double bass in wood", VIOLIN, 3.6, 0.55, 28.0, 67.0),
        ("trumpet", BRASS, 1.0, 0.5, 52.0, 86.0),
        ("horn", BRASS, 3.3, 0.35, 34.0, 77.0),
        ("trombone", BRASS, 2.2, 0.5, 40.0, 77.0),
        ("tuba", BRASS, 5.0, 0.3, 26.0, 65.0),
        ("soprano sax", CONE, 0.9, 0.3, 56.0, 88.0),
        ("tenor sax", CONE, 1.8, 0.3, 44.0, 76.0),
        ("baritone sax", CONE, 2.7, 0.3, 36.0, 69.0),
        ("oboe", CONE, 1.0, 0.8, 58.0, 93.0),
        ("bassoon", CONE, 2.3, 0.7, 34.0, 76.0),
        ("clarinet", REED, 1.0, 0.5, 50.0, 94.0),
        ("bass clarinet", REED, 2.0, 0.5, 34.0, 77.0),
        ("flute", FLUTE, 1.0, 0.5, 59.0, 98.0),
        ("piccolo", FLUTE, 0.5, 0.5, 74.0, 108.0),
    ];

    fn hz(note: f32) -> f32 {
        440.0 * ((note - 69.0) / 12.0).exp2()
    }

    /// A moment of a performance.
    #[derive(Clone, Copy)]
    struct Now {
        hz: f32,
        gate: f32,
        velocity: f32,
    }

    fn held(note: f32) -> impl Fn(f32) -> Now {
        move |_| Now {
            hz: hz(note),
            gate: 1.0,
            velocity: 1.0,
        }
    }

    /// Plays `score`, a function of the time, and turns `knobs` (time, parameter,
    /// value) on the way. The left side at gain 1.
    fn play(
        rate: f32,
        secs: f32,
        set: &[(usize, f32)],
        knobs: &[(f32, usize, f32)],
        score: impl Fn(f32) -> Now,
    ) -> Vec<f32> {
        const BLOCK: usize = 128;
        let mut node = BlownBowed::new(&Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed: 5,
        });
        node.set_param(GAIN, 1.0);
        for (index, value) in set {
            node.set_param(*index, *value);
        }
        let mut out = Vec::new();
        for start in (0..(secs * rate) as usize).step_by(BLOCK) {
            let at = |i: usize| (start + i) as f32 / rate;
            for (_, index, value) in knobs.iter().filter(|k| (at(0)..at(BLOCK)).contains(&k.0)) {
                node.set_param(*index, *value);
            }
            let now: [Now; BLOCK] = std::array::from_fn(|i| score(at(i)));
            let lanes = [
                (PortId::GlobalFrequency, now.map(|n| n.hz)),
                (PortId::CombinedGate, now.map(|n| n.gate)),
                (PortId::GlobalVelocity, now.map(|n| n.velocity)),
            ];
            let sources = lanes.each_ref().map(|(_, lane)| {
                [ModulationSource {
                    buffer: lane,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }]
            });
            let mut inputs = Inputs::new();
            for ((port, _), source) in lanes.iter().zip(&sources) {
                inputs.insert(*port, source);
            }
            let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left);
            outputs.insert(PortId::AudioOutput1, &mut right);
            node.render(&inputs, &mut outputs, BLOCK);
            out.extend_from_slice(&left);
        }
        out
    }

    fn part(x: &[f32], rate: f32, from: f32, to: f32) -> &[f32] {
        &x[(from * rate) as usize..(to * rate) as usize]
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |most, x| most.max(x.abs()))
    }

    fn loudest(x: &[f32], rate: f32) -> f32 {
        let long = (0.1 * rate) as usize;
        x.windows(long)
            .step_by(long / 8)
            .map(rms)
            .fold(0.0, f32::max)
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-9).log10()
    }

    /// Amplitude and phase of the partial at `f` cycles a sample (squared Hann).
    fn partial(x: &[f32], f: f64) -> (f64, f64) {
        let turn = |f: f64| (std::f64::consts::TAU * f).sin_cos();
        let ((s, c), (ws, wc)) = (turn(f), turn(1.0 / x.len() as f64));
        let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
        let ((mut sin, mut cos), (mut wsin, mut wcos)) = ((0.0f64, 1.0f64), (0.0f64, 1.0f64));
        for x in x {
            let window = (0.5 - 0.5 * wcos) * (0.5 - 0.5 * wcos);
            re += window * *x as f64 * cos;
            im -= window * *x as f64 * sin;
            sum += 0.5 * window;
            (sin, cos) = (sin * c + cos * s, cos * c - sin * s);
            (wsin, wcos) = (wsin * wc + wcos * ws, wcos * wc - wsin * ws);
        }
        ((re * re + im * im).sqrt() / sum, im.atan2(re))
    }

    /// How far the partial next to `hz` is off, in cents, by its phase advance.
    fn cents(x: &[f32], hz: f32, rate: f32) -> f64 {
        let f = (hz / rate) as f64;
        let mut now = f;
        for hop in [(3.0 / f) as usize, x.len() / 3] {
            let long = x.len() - x.len() / 3;
            let a = partial(&x[..long], now).1;
            let b = partial(&x[hop..hop + long], now).1;
            let turn = (b - a) / std::f64::consts::TAU - now * hop as f64;
            now += (turn - turn.round()) / hop as f64;
        }
        1200.0 * (now / f).log2()
    }

    /// The partials 1 to `many` of `hz`.
    fn partials(x: &[f32], hz: f32, rate: f32, many: usize) -> Vec<f64> {
        (1..=many)
            .map(|n| (n as f32 * hz / rate) as f64)
            .take_while(|f| *f < 0.49)
            .map(|f| partial(x, f).0)
            .collect()
    }

    /// The bell's steepening follows how steep the wave is. Where that wavers, every
    /// partial gets neighbours that fit no key.
    #[test]
    fn a_held_horn_has_nothing_between_its_partials() {
        let set = [
            (MODEL, BRASS as f32),
            (PRESSURE, 0.8),
            (BRIGHTNESS, 0.7),
            (NOISE, 0.0),
        ];
        for key in [60.0, 67.0] {
            let (rate, hz) = (RATE, hz(key));
            let x = play(rate, 2.0, &set, &[], held(key));
            let x = &x[x.len() / 2..];
            let loudest = partials(x, hz, rate, 6).into_iter().fold(0.0, f64::max);
            // Between the partials, past the skirts of the window.
            let stray = (20..600)
                .map(|n| n as f32 * 0.1)
                .filter(|n| (0.15..0.85).contains(&n.fract()))
                .map(|n| partial(x, (n * hz / rate) as f64).0)
                .fold(0.0, f64::max);
            let under = db(stray / loudest);
            assert!(under < -52.0, "key {key}: {under:.1} dB");
        }
    }

    /// The middle of the spectrum, in partials.
    fn centroid(partials: &[f64]) -> f64 {
        let power: f64 = partials.iter().map(|a| a * a).sum();
        let sum: f64 = partials
            .iter()
            .zip(1..)
            .map(|(a, n)| a * a * n as f64)
            .sum();
        sum / power
    }

    #[test]
    fn every_reed_and_flute_speaks_in_tune_from_its_lowest_to_its_highest_note() {
        speaks_in_tune(&[REED, CONE, FLUTE]);
    }

    #[test]
    fn every_horn_and_string_speaks_in_tune_from_its_lowest_to_its_highest_note() {
        speaks_in_tune(&[BRASS, BOW]);
    }

    #[test]
    fn every_violin_speaks_in_tune_from_its_lowest_to_its_highest_note() {
        speaks_in_tune(&[VIOLIN]);
    }

    fn speaks_in_tune(models: &[usize]) {
        let played = INSTRUMENTS.iter().filter(|i| models.contains(&i.1));
        for &(name, model, size, position, low, high) in played {
            for step in 0..5 {
                let note = (low + (high - low) * step as f32 / 4.0).round();
                for (pressure, velocity) in
                    [(0.08, 1.0), (0.3, 1.0), (0.6, 0.1), (0.6, 1.0), (1.0, 1.0)]
                {
                    let set = [
                        (MODEL, model as f32),
                        (SIZE, size),
                        (POSITION, position),
                        (PRESSURE, pressure),
                        (NOISE, 0.0),
                    ];
                    let x = play(RATE, 0.75, &set, &[], |_| Now {
                        hz: hz(note),
                        gate: 1.0,
                        velocity,
                    });
                    let x = part(&x, RATE, 0.3, 0.75);
                    let what =
                        format!("{name}, note {note}, pressure {pressure}, velocity {velocity}");
                    let off = cents(x, hz(note), RATE);
                    assert!(off.abs() < 3.0, "{what}: {off:.1} cents off");
                    // In its own register: nothing between the partials (a lower one)
                    // and the odd ones are there (a higher one).
                    let own = partials(x, hz(note), RATE, 12);
                    let most = own.iter().fold(0.0f64, |a, b| a.max(*b));
                    let lower = partials(x, hz(note) / 6.0, RATE, 11);
                    for (n, a) in (1..).zip(&lower).filter(|(n, _)| n % 6 != 0) {
                        assert!(db(a / most) < -30.0, "{what}: a partial at {n}/6");
                    }
                    let odd = own.iter().step_by(2).fold(0.0f64, |a, b| a.max(*b));
                    assert!(db(odd / most) > -12.0, "{what}: an octave up");
                }
            }
        }
    }

    fn spectrum(note: f32, set: &[(usize, f32)]) -> Vec<f64> {
        let x = play(RATE, 1.0, set, &[], held(note));
        partials(part(&x, RATE, 0.4, 1.0), hz(note), RATE, 24)
    }

    #[test]
    fn each_family_has_its_own_spectrum() {
        let set = |model: usize| [(MODEL, model as f32), (NOISE, 0.0), (BODY, 0.0)];
        let rel = |a: &[f64], n: usize, m: usize| db(a[n - 1] / a[m - 1]);
        // A clarinet's bore is closed at one end: hardly any even partials low down.
        let reed = spectrum(50.0, &set(REED));
        assert!(
            rel(&reed, 2, 1) < -25.0 && rel(&reed, 2, 3) < -15.0,
            "{reed:?}"
        );
        assert!(rel(&reed, 3, 1) > -20.0, "{reed:?}");
        // A cone has them all.
        let cone = spectrum(50.0, &set(CONE));
        assert!(
            rel(&cone, 2, 1) > -6.0 && rel(&cone, 3, 1) > -6.0,
            "{cone:?}"
        );
        // A flute is its first two partials, and the third is well below.
        let flute = spectrum(67.0, &set(FLUTE));
        assert!((-12.0..3.0).contains(&rel(&flute, 2, 1)), "{flute:?}");
        assert!(rel(&flute, 4, 1) < -15.0, "{flute:?}");
        // Blown across the middle of the edge, as pan pipes are, the jet makes odd
        // partials only.
        let mut pan = set(FLUTE).to_vec();
        pan.push((POSITION, 0.0));
        let pan = spectrum(67.0, &pan);
        assert!(
            rel(&pan, 2, 1) < -35.0 && rel(&pan, 3, 1) > -25.0,
            "{pan:?}"
        );
    }

    #[test]
    fn the_bow_moves_the_string_as_helmholtz_saw_it() {
        // At a quarter of the string the wave has no fourth partial, further on
        // no longer. Behind it the sawtooth falls by 6 dB an octave.
        let set = |position: f32| {
            [
                (MODEL, BOW as f32),
                (NOISE, 0.0),
                (BODY, 0.0),
                (POSITION, position),
            ]
        };
        let (over, near) = (spectrum(43.0, &set(0.0)), spectrum(43.0, &set(1.0)));
        assert!(db(over[3] / over[2]) < -15.0, "{over:?}");
        assert!(db(near[3] / near[2]) > -8.0, "{near:?}");
        // Nearer the bridge is brighter.
        assert!(
            centroid(&near) > 1.15 * centroid(&over),
            "{near:?} {over:?}"
        );
    }

    #[test]
    fn playing_harder_opens_the_tone_and_not_only_the_level() {
        for (model, name) in MODELS.iter().enumerate() {
            for note in [50.0, 65.0] {
                let blown = |pressure: f32| {
                    let set = [(MODEL, model as f32), (NOISE, 0.0), (PRESSURE, pressure)];
                    let x = play(RATE, 1.0, &set, &[], held(note));
                    let x = part(&x, RATE, 0.4, 1.0);
                    (rms(x), centroid(&partials(x, hz(note), RATE, 24)))
                };
                let (soft, hard) = (blown(0.2), blown(1.0));
                assert!(hard.0 > 2.0 * soft.0, "{name} {note}: {soft:?} {hard:?}");
                let least = if model == BRASS { 1.5 } else { 1.08 };
                assert!(hard.1 > least * soft.1, "{name} {note}: {soft:?} {hard:?}");
            }
        }
    }

    #[test]
    fn the_level_is_the_same_for_every_model_note_and_setting() {
        for (model, name) in MODELS.iter().enumerate() {
            for note in [24.0, 36.0, 48.0, 57.0, 72.0, 84.0, 96.0] {
                for set in [
                    vec![],
                    vec![(NOISE, 0.6)],
                    vec![(NOISE, 1.0)],
                    vec![(BODY, 0.0), (NOISE, 0.0)],
                    vec![(BODY, 1.0), (NOISE, 0.0)],
                    vec![(BRIGHTNESS, 0.0)],
                    vec![(POSITION, 0.0)],
                    vec![(POSITION, 1.0)],
                    vec![(SIZE, 3.0)],
                    vec![(PRESSURE, 1.0), (BRIGHTNESS, 0.8)],
                ] {
                    let what = format!("{name}, note {note}, {set:?}");
                    let set = [vec![(MODEL, model as f32)], set].concat();
                    let x = play(RATE, 0.6, &set, &[], held(note));
                    let level = loudest(&x, RATE);
                    // 3 dB around 0.3. Below the range of all but the largest
                    // instruments a wave of a few sharp peaks is held back.
                    let mut least = if note < 40.0 { 0.19 } else { 0.21 };
                    let mut most = 0.425;
                    // A violin's notes are alike to the ear, which hears less of the
                    // low ones.
                    if model == VIOLIN {
                        (least, most) = (0.12, if note < 40.0 { 0.75 } else { 0.5 });
                    }
                    assert!((least..most).contains(&level), "{what}: {level:.3}");
                    let most = if note < 40.0 { 1.9 } else { 1.5 };
                    let most = if model == VIOLIN { 1.3 * most } else { most };
                    assert!(peak(&x) < most, "{what}: peak {:.2}", peak(&x));
                }
            }
        }
    }

    #[test]
    fn a_violins_notes_are_equally_loud_to_the_ear() {
        for size in [1.0, 2.4] {
            let mut all = Vec::new();
            for step in 0..12 {
                let note = 55.0 + 2.0 * step as f32 - 12.0 * (size - 1.0);
                let set = [
                    (MODEL, VIOLIN as f32),
                    (NOISE, 0.0),
                    (BODY, 1.0),
                    (SIZE, size),
                ];
                let x = play(RATE, 1.0, &set, &[], held(note));
                let own = partials(part(&x, RATE, 0.4, 1.0), hz(note), RATE, 60);
                let power: f64 = (1..)
                    .zip(&own)
                    .map(|(n, a)| a * a * ear(n as f32 * hz(note)) as f64)
                    .sum();
                all.push(0.5 * db(power));
            }
            let mean = all.iter().sum::<f64>() / all.len() as f64;
            assert!(
                all.iter().all(|x| (x - mean).abs() < 3.0),
                "size {size}: {all:.1?}"
            );
        }
    }

    /// The arm that is not steady and the bow that turns are only in that model, and
    /// only where they are asked for.
    #[test]
    fn a_bow_turns_at_the_end_of_its_stroke() {
        let long = |stroke: f32| {
            let set = [
                (MODEL, VIOLIN as f32),
                (NOISE, 0.0),
                (BITE, 0.5),
                (STROKE, stroke),
            ];
            let x = play(RATE, 4.0, &set, &[], held(62.0));
            assert!(peak(&x) < 1.5 && kink(&x[4800..]) < 0.4);
            x.chunks(1200).skip(16).map(rms).collect::<Vec<f32>>()
        };
        let deep = |x: &[f32]| {
            let mean = x.iter().sum::<f32>() / x.len() as f32;
            x.iter().filter(|y| **y < 0.8 * mean).count()
        };
        let (never, turns) = (long(0.0), long(1.0));
        assert_eq!(deep(&never), 0, "{never:.2?}");
        assert!(deep(&turns) >= 3, "{turns:.2?}");
        // A bow elsewhere has no end.
        let old = |stroke: f32| {
            let set = [(MODEL, BOW as f32), (STROKE, stroke)];
            play(RATE, 1.5, &set, &[], held(62.0))
        };
        assert!(old(0.0) == old(0.3));
    }

    /// Seconds until the note has 70 % of its final level.
    fn onset(x: &[f32]) -> f32 {
        let end = rms(part(x, RATE, 0.4, 0.6));
        let long = 240;
        let at = x.windows(long).position(|w| rms(w) > 0.7 * end);
        (at.unwrap_or(x.len()) + long / 2) as f32 / RATE
    }

    #[test]
    fn a_hard_attack_is_quicker_and_brighter_and_starts_with_a_noise() {
        for (model, name) in MODELS.iter().enumerate() {
            let hit = |velocity: f32, bite: f32| {
                let set = [(MODEL, model as f32), (NOISE, 0.0), (BITE, bite)];
                play(RATE, 0.6, &set, &[], move |_| Now {
                    hz: hz(69.0),
                    gate: 1.0,
                    velocity,
                })
            };
            let (soft, hard) = (hit(0.2, 0.4), hit(1.0, 0.4));
            let (slow, fast) = (onset(&soft), onset(&hard));
            assert!(fast < 0.045 && slow < 0.12, "{name}: {fast} {slow}");
            assert!(slow > 1.3 * fast, "{name}: {fast} {slow}");
            assert!(rms(&hard) > 1.8 * rms(&soft), "{name}");
            // What is left between the partials: breath, or the bow's scratch.
            let noise = |x: &[f32]| {
                let x = part(x, RATE, 0.0, 0.05);
                let of = |f: f32| partial(x, (f / RATE) as f64).0;
                (2..12).map(|n| of(440.0 * (n as f32 + 0.5))).sum::<f64>()
            };
            let (none, full) = (noise(&hit(1.0, 0.0)), noise(&hit(1.0, 1.0)));
            assert!(full > 1.5 * none, "{name}: {none} {full}");
        }
    }

    #[test]
    fn breath_goes_from_none_to_nothing_else() {
        for (model, name) in MODELS.iter().enumerate() {
            let note = 60.0;
            // How much is not a partial, in dB of the whole.
            let share = |noise: f32| {
                let set = [(MODEL, model as f32), (NOISE, noise), (BITE, 0.0)];
                let x = play(RATE, 1.6, &set, &[], held(note));
                let x = part(&x, RATE, 0.4, 1.6);
                // Short pieces, for a pitch that is never quite steady.
                let tone: Vec<f64> = x
                    .chunks_exact(4800)
                    .map(|x| {
                        let own = partials(x, hz(note), RATE, 40);
                        let tone: f64 = own.iter().map(|a| 0.5 * a * a).sum();
                        1.0 - tone / (rms(x) * rms(x)) as f64
                    })
                    .collect();
                let mean = tone.iter().sum::<f64>() / tone.len() as f64;
                10.0 * mean.max(1e-5).log10()
            };
            let (none, some, half, all) = (share(0.0), share(0.15), share(0.6), share(1.0));
            assert!(none < -25.0, "{name}: {none:.1} dB at 0");
            assert!(some < -12.0, "{name}: {some:.1} dB at 0.15");
            assert!((-12.0..-1.0).contains(&half), "{name}: {half:.1} dB at 0.6");
            assert!(all > -1.5, "{name}: {all:.1} dB at 1");
        }
    }

    #[test]
    fn a_leap_of_any_size_arrives_in_tune_and_in_its_register() {
        for (model, name) in MODELS.iter().enumerate() {
            for (from, by) in [
                (45.0, 1.0),
                (45.0, 7.0),
                (45.0, 12.0),
                (45.0, 19.0),
                (45.0, 24.0),
                (81.0, -1.0),
                (81.0, -7.0),
                (81.0, -12.0),
                (81.0, -19.0),
                (81.0, -24.0),
                (57.0, 5.0),
                (70.0, -4.0),
            ] {
                let to = from + by;
                let what = format!("{name}, {from} to {to}");
                let set = [(MODEL, model as f32), (NOISE, 0.0)];
                let slurred = play(RATE, 1.1, &set, &[], |t| Now {
                    hz: hz(if t < 0.4 { from } else { to }),
                    gate: 1.0,
                    velocity: 1.0,
                });
                let fresh = play(RATE, 1.1, &set, &[], held(to));
                let (slurred, fresh) =
                    (part(&slurred, RATE, 0.6, 1.1), part(&fresh, RATE, 0.6, 1.1));
                let off = cents(slurred, hz(to), RATE);
                assert!(off.abs() < 3.0, "{what}: {off:.1} cents off");
                let (a, b) = (
                    partials(slurred, hz(to), RATE, 6),
                    partials(fresh, hz(to), RATE, 6),
                );
                let most = b.iter().fold(0.0f64, |a, b| a.max(*b));
                for (n, (a, b)) in (1..).zip(a.iter().zip(&b)) {
                    if db(b / most) > -25.0 {
                        assert!(
                            db(a / b).abs() < 2.5,
                            "{what}: partial {n} by {:.1} dB",
                            db(a / b)
                        );
                    }
                }
            }
        }
    }

    /// The largest second difference: a step or a kink in the wave.
    fn kink(x: &[f32]) -> f32 {
        x.windows(3)
            .map(|x| (x[2] - 2.0 * x[1] + x[0]).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn turning_a_knob_or_striking_again_does_not_click() {
        let score = |t: f32| Now {
            hz: hz(57.0),
            // Again and at once: two frames of silence at 0.6 s.
            gate: if (0.6..0.6 + 2.5 / RATE).contains(&t) {
                0.0
            } else {
                1.0
            },
            velocity: if t < 0.6 { 0.6 } else { 1.0 },
        };
        for (model, name) in MODELS.iter().enumerate() {
            let set = [(MODEL, model as f32), (NOISE, 0.0), (BITE, 0.0)];
            let knob = |index: usize, value: f32| (0.4, index, value);
            for turned in [
                vec![],
                vec![knob(PRESSURE, 0.2)],
                vec![knob(PRESSURE, 0.95)],
                vec![knob(POSITION, 0.0)],
                vec![knob(POSITION, 1.0)],
                vec![knob(BODY, 0.0)],
                vec![knob(BRIGHTNESS, 0.2)],
                vec![knob(NOISE, 0.1)],
                vec![knob(MODEL, ((model + 1) % 5) as f32)],
                vec![knob(DETUNE_CENTS, 50.0)],
            ] {
                let x = play(RATE, 0.9, &set, &turned, score);
                let before = kink(part(&x, RATE, 0.2, 0.39));
                let after = kink(part(&x, RATE, 0.7, 0.9));
                let turn = kink(part(&x, RATE, 0.39, 0.69));
                let most = before.max(after);
                assert!(turn < 1.6 * most + 0.01, "{name} {turned:?}: {turn} {most}");
            }
        }
    }

    #[test]
    fn bends_and_vibrato_are_smooth_and_keep_their_level() {
        for (model, name) in MODELS.iter().enumerate() {
            let set = [
                (MODEL, model as f32),
                (NOISE, 0.0),
                (BITE, 0.0),
                (BODY, 0.0),
            ];
            let steady = |note: f32| {
                let x = play(RATE, 0.6, &set, &[], held(note));
                let x = part(&x, RATE, 0.3, 0.6);
                (kink(x), rms(x))
            };
            // An octave in a quarter of a second, and half a semitone six times
            // a second.
            for (depth, bend) in [
                (12.0, (|t| (t * 4.0).min(1.0)) as fn(f32) -> f32),
                (0.5, |t| (TAU * 6.0 * t).sin()),
            ] {
                let x = play(RATE, 0.9, &set, &[], |t| Now {
                    hz: hz(60.0 + depth * bend((t - 0.4).max(0.0))),
                    gate: 1.0,
                    velocity: 1.0,
                });
                let x = part(&x, RATE, 0.39, 0.9);
                let (low, high) = (steady(60.0), steady(60.0 + depth));
                assert!(
                    kink(x) < 1.3 * low.0.max(high.0) + 0.005,
                    "{name} by {depth}"
                );
                for level in x.chunks_exact(2400).map(rms) {
                    let (least, most) = (0.75 * low.1.min(high.1), 1.3 * low.1.max(high.1));
                    assert!((least..most).contains(&level), "{name} by {depth}: {level}");
                }
            }
            // And the vibrato is as wide as it was played.
            let wide = play(RATE, 0.9, &set, &[], |t| Now {
                hz: hz(if t < 0.4 { 60.0 } else { 60.5 }),
                gate: 1.0,
                velocity: 1.0,
            });
            let off = cents(part(&wide, RATE, 0.42, 0.52), hz(60.5), RATE);
            assert!(off.abs() < 4.0, "{name}: {off:.1} cents late");
        }
    }

    #[test]
    fn a_released_note_ends_as_air_or_as_a_string_and_then_in_silence() {
        for (model, name) in MODELS.iter().enumerate() {
            let set = [(MODEL, model as f32)];
            let x = play(RATE, 1.6, &set, &[], |t| Now {
                hz: hz(57.0),
                gate: if t < 0.5 { 1.0 } else { 0.0 },
                velocity: 1.0,
            });
            let held = rms(part(&x, RATE, 0.4, 0.5));
            let level = |from: f32| db((rms(part(&x, RATE, from, from + 0.02)) / held) as f64);
            // It dies away, it is not cut off, and it is over in time.
            assert!(
                (-14.0..0.5).contains(&level(0.51)),
                "{name}: {}",
                level(0.51)
            );
            assert!(
                (-60.0..-12.0).contains(&level(0.6)),
                "{name}: {}",
                level(0.6)
            );
            assert!(part(&x, RATE, 1.3, 1.6).iter().all(|x| *x == 0.0), "{name}");
            let end = x.iter().rposition(|x| *x != 0.0).unwrap();
            assert!(x[end].abs() < 2e-3, "{name}: ends at {}", x[end]);
        }
    }

    #[test]
    fn nothing_folds_back_and_the_sample_rate_is_not_heard() {
        for (model, name) in MODELS.iter().enumerate() {
            // The hills of a violin's wood are not at quite the same place at every
            // rate, so its string is heard alone.
            let body = if model == VIOLIN { 0.0 } else { 0.5 };
            let set = [
                (MODEL, model as f32),
                (NOISE, 0.0),
                (PRESSURE, 0.8),
                (BODY, body),
            ];
            for note in [57.0, 91.0, 101.0] {
                let sound = |rate: f32| {
                    let x = play(rate, 0.9, &set, &[], held(note));
                    let x = part(&x, rate, 0.4, 0.9).to_vec();
                    (partials(&x, hz(note), rate, 5), rms(&x), x)
                };
                let (at_48, level, x) = sound(48_000.0);
                // All that is not a partial.
                let f = (hz(note) / RATE) as f64;
                let tone: f64 = (1..)
                    .map(|n| n as f64 * f)
                    .take_while(|f| *f < 0.495)
                    .map(|f| 0.5 * partial(&x, f).0.powi(2))
                    .sum();
                let rest = (1.0 - tone / (level * level) as f64).max(1e-6);
                assert!(
                    rest < 0.004,
                    "{name} {note}: {:.1} dB between",
                    10.0 * rest.log10()
                );
                for rate in [44_100.0, 96_000.0] {
                    let (other, other_level, _) = sound(rate);
                    let off = db((other_level / level) as f64);
                    assert!(off.abs() < 1.5, "{name} {note} at {rate}: {off:.1} dB");
                    let most = at_48.iter().fold(0.0f64, |a, b| a.max(*b));
                    for (n, (a, b)) in (1..).zip(other.iter().zip(&at_48)) {
                        let off = db(a / b);
                        let there = db(b / most) > -20.0;
                        // (The bow has a little more left up there than the winds.)
                        let high = model == VIOLIN && n as f32 * hz(note) > 10_000.0;
                        assert!(
                            !there || off.abs() < if high { 5.0 } else { 3.0 },
                            "{name} {note} at {rate}: partial {n} {off:.1} dB"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_reed_takes_and_never_gives() {
        for z in [0.2f32, 0.4, 0.55, 0.6] {
            let half = 0.5 * z;
            let guess = 1.0 / ((1.0 + half * half).sqrt() - half) - 1.0;
            for i in -400..=400 {
                // Up to a hundred times the closing pressure, either way.
                let q = (i as f32 * 0.005).powi(3) * 12.5;
                let drop = reed(q, z, guess);
                assert!(
                    drop * q >= 0.0 && drop.abs() <= q.abs() * 1.001,
                    "reed({q}, {z}) = {drop}"
                );
            }
        }
        // What that is for: a siren on a low note.
        for (model, name) in MODELS.iter().enumerate() {
            let set = [(MODEL, model as f32), (NOISE, 0.0)];
            let x = play(RATE, 1.8, &set, &[], |t| Now {
                hz: if t < 0.8 {
                    (hz(28.0) + 200.0 * (TAU * 4.0 * t).sin()).max(1.0)
                } else {
                    hz(28.0)
                },
                gate: 1.0,
                velocity: 1.0,
            });
            assert!(peak(&x) < 2.0, "{name}: a peak of {}", peak(&x));
            let after = rms(part(&x, RATE, 1.3, 1.8));
            assert!((0.18..0.4).contains(&after), "{name}: {after} after it");
        }
    }

    #[test]
    fn a_note_after_a_rest_is_the_note_a_new_voice_plays() {
        // A voice is seldom new: its last note has died away and is still in the
        // lines, of another length and without the shape the bow gave it.
        for (model, from, to, set) in [
            (BOW, 84.0, 84.0, vec![(POSITION, 1.0), (RELEASE, 1.0)]),
            (BOW, 84.0, 60.0, vec![(POSITION, 0.0)]),
            (BOW, 72.0, 48.0, vec![]),
            (BOW, 74.0, 72.0, vec![(SIZE, 4.0)]),
            (CONE, 60.0, 36.0, vec![(POSITION, 0.0)]),
            (REED, 81.0, 45.0, vec![]),
        ] {
            let what = format!("{}, {from} and then {to}, {set:?}", MODELS[model]);
            let set = [vec![(MODEL, model as f32), (NOISE, 0.0)], set].concat();
            let x = play(RATE, 1.5, &set, &[], |t| Now {
                hz: hz(if t < 0.3 { from } else { to }),
                gate: if (0.3..0.6).contains(&t) { 0.0 } else { 1.0 },
                velocity: 1.0,
            });
            let again = part(&x, RATE, 0.6, 1.5);
            let new = play(RATE, 0.9, &set, &[], held(to));
            let early = |x: &[f32]| rms(part(x, RATE, 0.05, 0.15)) as f64;
            let off = db(early(again) / early(&new));
            assert!(off.abs() < 3.0, "{what}: {off:.1} dB at the start");
            let late = |x: &[f32]| partials(part(x, RATE, 0.5, 0.9), hz(to), RATE, 6);
            let (again, new) = (late(again), late(&new));
            let most = new.iter().fold(0.0f64, |a, b| a.max(*b));
            for (n, (a, b)) in (1..).zip(again.iter().zip(&new)) {
                let off = db(a / b);
                assert!(
                    db(b / most) < -20.0 || off.abs() < 3.0,
                    "{what}: partial {n} by {off:.1} dB"
                );
            }
        }
    }

    #[test]
    fn a_slow_attack_is_as_slow_on_a_voice_that_has_played() {
        for (model, name) in MODELS.iter().enumerate() {
            let set = [
                (MODEL, model as f32),
                (NOISE, 0.0),
                (BITE, 0.0),
                (ATTACK, 1.0),
                (RELEASE, 0.02),
            ];
            let x = play(RATE, 1.0, &set, &[], |t| Now {
                hz: hz(60.0),
                gate: if (0.75..0.77).contains(&t) { 0.0 } else { 1.0 },
                velocity: 1.0,
            });
            let start = |from: f32| rms(part(&x, RATE, from, from + 0.1)) as f64;
            let off = db(start(0.77) / start(0.0));
            assert!(off < 6.0, "{name}: {off:.1} dB louder the second time");
        }
    }

    #[test]
    fn another_model_while_everything_moves_stays_in_bounds() {
        // Settings that change at every block, as a patch that is turned over while
        // it sounds, and a new model in the middle of it.
        for start in 0..5 {
            let mut knobs = Vec::new();
            for block in 0..500 {
                let t = (block as f32 + 0.5) * 128.0 / RATE;
                knobs.push((t, PRESSURE, (block % 2) as f32));
                knobs.push((t, BRIGHTNESS, (block % 3) as f32 * 0.5));
                knobs.push((t, POSITION, (block / 2 % 2) as f32));
                if block % 7 == 6 {
                    knobs.push((t, MODEL, ((start + block / 7) % 5) as f32));
                }
            }
            let x = play(RATE, 1.3, &[(MODEL, start as f32)], &knobs, held(45.0));
            assert!(peak(&x) < 3.0, "from {start}: a peak of {}", peak(&x));
        }
    }

    #[test]
    fn a_reset_is_a_new_instrument() {
        for (model, name) in MODELS.iter().enumerate() {
            let node = || {
                let mut node = BlownBowed::new(&Context {
                    sample_rate: RATE,
                    block_size: 128,
                    seed: 5,
                });
                node.set_param(MODEL, model as f32);
                node
            };
            let sound = |node: &mut BlownBowed| {
                let one = [1.0f32; 128];
                let gate = [ModulationSource {
                    buffer: &one,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }];
                let mut inputs = Inputs::new();
                inputs.insert(PortId::CombinedGate, &gate);
                let mut out = Vec::new();
                for _ in 0..40 {
                    let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
                    let mut outputs = Outputs::new();
                    outputs.insert(PortId::AudioOutput0, &mut left);
                    outputs.insert(PortId::AudioOutput1, &mut right);
                    node.render(&inputs, &mut outputs, 128);
                    out.extend_from_slice(&left);
                }
                out
            };
            let mut played = node();
            let first = sound(&mut played);
            played.reset();
            // But for its luck, which goes on.
            played.core.rng = Rng::new(5);
            for (a, b) in sound(&mut played).iter().zip(&first) {
                assert!((a - b).abs() < 1e-5, "{name}: {a} {b}");
            }
        }
    }
}
