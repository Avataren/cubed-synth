//! A drum: whatever is struck, shaken, scraped or clapped, one hit a note.
//!
//! Four layers, each with its own envelope, all started by the same blow:
//!
//! - *Tone*: the few low modes one hears as a pitch, up to eight decaying sines
//!   whose pitch falls after the blow (a struck skin is stretched, so it starts
//!   sharp). Their ratios are those of a drum skin, a wooden bar or a bell, or two
//!   modes to tune by hand.
//! - *Metal*: `808` is that machine's cymbal, six square waves that fit no scale.
//!   `Cymbal` is a real one: a plate has as many modes in one kilohertz as in the
//!   next, hundreds in all, far too many to add up one by one. A network of short
//!   delay lines has exactly that, a constant density of modes (as many per Hz as
//!   the lines are seconds long), so the cymbal is such a network, struck by a
//!   burst of noise, its highs dying first and, in a big one, arriving late
//!   (`bloom`): the blow bends the plate, and only its bending spills energy into
//!   the highs. `Jingles`, `Bells` and `Triangle` are banks of 32 tuned modes.
//! - *Noise*: filtered noise, or with `density` under 1 single grains of it (the
//!   beads of a shaker, drops, many hands), each with a colour and place of its
//!   own; the same grains strike the jingles and bells. `rattle` presses it
//!   against the tone, as a skin does to the wires under it.
//! - *Click*: the stick, the beater, the finger.
//!
//! `strikes` repeats the blow: the many hands of a clap, the notches of a guiro, a
//! flam, a roll. Velocity is force: harder is louder, and through `vel_tone`
//! brighter, richer in overtones and further bent. Every hit differs a little from
//! the last (`variation`).
//!
//! Left alone, a drum rings out (`play`: one shot). A hand can stop it when the key
//! is up (damped: an open hi-hat), or it goes on for as long as the key is down
//! (held: a whistle, rain, applause; strikes become a roll). `attack` and `hold`
//! come before the decay: a shaker's beads take their time, and a pressed hi-hat's
//! two cymbals go on hitting each other.
//!
//! Each layer at level 1 is about as loud as any other whatever its decay and
//! colour, as far as its peaks allow.

use cubed_simd::f32x4;

use super::kit::{self, exp2, sin_cycle, tanh, Edge, Gate, Lane, Oversample2, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const TONE_LEVEL: usize = 1;
const TONE_TYPE: usize = 2;
const TONE_FREQ: usize = 3;
const TONE_RATIO: usize = 4;
const TONE_MIX: usize = 5;
const TONE_DECAY: usize = 6;
const SWEEP: usize = 7;
const SWEEP_TIME: usize = 8;
const METAL_LEVEL: usize = 9;
const METAL_TYPE: usize = 10;
const METAL_FREQ: usize = 11;
const METAL_SPREAD: usize = 12;
const METAL_COLOR: usize = 13;
const METAL_DECAY: usize = 14;
const METAL_DAMP: usize = 15;
const METAL_BLOOM: usize = 16;
const METAL_SIZZLE: usize = 17;
const NOISE_LEVEL: usize = 18;
const NOISE_FILTER: usize = 19;
const NOISE_COLOR: usize = 20;
const NOISE_RES: usize = 21;
const NOISE_SWEEP: usize = 22;
const NOISE_DECAY: usize = 23;
const NOISE_TAIL: usize = 24;
const DENSITY: usize = 25;
const GRAIN: usize = 26;
const RATTLE: usize = 27;
const CLICK: usize = 28;
const CLICK_COLOR: usize = 29;
const STRIKES: usize = 30;
const STRIKE_GAP: usize = 31;
const STRIKE_SWELL: usize = 32;
const STRIKE_RUSH: usize = 33;
const PLAY: usize = 34;
const ATTACK: usize = 35;
const HOLD: usize = 36;
const DAMP_TIME: usize = 37;
const DRIVE: usize = 38;
const VELOCITY: usize = 39;
const VEL_TONE: usize = 40;
const VARIATION: usize = 41;
const KEYTRACK: usize = 42;
const WIDTH: usize = 43;
const DETUNE_OCT: usize = 44;
const DETUNE_SEMI: usize = 45;
const DETUNE_CENTS: usize = 46;
const GAIN: usize = 47;
const PARAMS: usize = 48;

/// Envelopes and coefficients are worked out this often, counted from the blow, and
/// what would click moves in a straight line between.
const TICK: usize = 16;
/// The parameters with a control input, in the order of [`Knobs`].
const LANES: [usize; 8] = [
    TONE_FREQ,
    TONE_DECAY,
    METAL_COLOR,
    METAL_DECAY,
    NOISE_COLOR,
    NOISE_DECAY,
    DENSITY,
    GAIN,
];
/// The settings that glide to a new value, in the order of [`Core::soft`].
const SOFT: [usize; 9] = [
    TONE_LEVEL,
    TONE_MIX,
    METAL_LEVEL,
    METAL_SIZZLE,
    METAL_BLOOM,
    NOISE_LEVEL,
    NOISE_RES,
    RATTLE,
    DRIVE,
];

const SQUARES: f32 = 0.0;
const CYMBAL: f32 = 1.0;
const JINGLES: f32 = 2.0;
const BELLS: f32 = 3.0;

const ONE_SHOT: f32 = 0.0;
const DAMPED: f32 = 1.0;
const HELD: f32 = 2.0;

/// An envelope is over here: -100 dB.
const SILENT: f32 = 1e-5;
/// The RMS of a layer over its loudest 100 ms, and the most a noise may have: its
/// peaks are three to four times that.
const LOUD: f32 = 0.3;
const LOUDEST_NOISE: f32 = 0.6;

pub struct Percussion {
    lanes: [Lane; LANES.len()],
    pitch: Pitch,
    gate: Gate,
    core: Core,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl VoiceModule for Percussion {
    const SPEC: NodeSpec = NodeSpec::module(
        "percussion",
        "Percussion",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Tone pitch"),
            modulated(PortId::ParamMod2, "Colour"),
            modulated(PortId::ParamMod3, "Decay"),
            modulated(PortId::ParamMod4, "Density"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("tone_level", "Tone", 0.0, 1.0, 1.0),
            ParamSpec::enumeration(
                "tone_type",
                "Tone type",
                &["Two modes", "Skin", "Wood", "Bell"],
                1,
            ),
            ParamSpec::float("tone_freq", "Tone pitch", 20.0, 8_000.0, 52.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("tone_ratio", "Second mode", 1.0, 8.0, 1.59).unit("x"),
            ParamSpec::float("tone_mix", "Overtones", 0.0, 1.0, 0.12),
            ParamSpec::float("tone_decay", "Tone decay", 0.01, 10.0, 0.45)
                .unit("s")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("sweep", "Pitch fall", -60.0, 60.0, 26.0).unit("st"),
            ParamSpec::float("sweep_time", "Fall time", 0.001, 1.0, 0.012)
                .unit("s")
                .log(),
            ParamSpec::float("metal_level", "Metal", 0.0, 1.0, 0.0),
            ParamSpec::enumeration(
                "metal_type",
                "Metal type",
                &["808", "Cymbal", "Jingles", "Bells", "Triangle"],
                1,
            ),
            ParamSpec::float("metal_freq", "Metal pitch", 100.0, 5_000.0, 540.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("metal_spread", "Metal spread", 0.0, 1.0, 1.0),
            ParamSpec::float("metal_color", "Metal colour", 200.0, 16_000.0, 6_000.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("metal_decay", "Metal decay", 0.01, 15.0, 0.5)
                .unit("s")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("metal_damp", "Metal darkening", 0.0, 1.0, 0.25),
            ParamSpec::float("metal_bloom", "Bloom", 0.0, 1.0, 0.5),
            ParamSpec::float("metal_sizzle", "Sizzle", 0.0, 1.0, 0.0),
            ParamSpec::float("noise_level", "Noise", 0.0, 1.0, 0.0),
            ParamSpec::enumeration(
                "noise_filter",
                "Noise filter",
                &["Low pass", "Band pass", "High pass"],
                1,
            ),
            ParamSpec::float("noise_color", "Noise colour", 40.0, 16_000.0, 2_500.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("noise_res", "Noise resonance", 0.0, 1.0, 0.1),
            ParamSpec::float("noise_sweep", "Noise sweep", -60.0, 60.0, 0.0).unit("st"),
            ParamSpec::float("noise_decay", "Noise decay", 0.005, 15.0, 0.2)
                .unit("s")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("noise_tail", "Noise tail", 0.0, 1.0, 0.0),
            ParamSpec::float("density", "Density", 0.0, 1.0, 1.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("grain", "Grain length", 0.2, 30.0, 1.0)
                .unit("ms")
                .log(),
            ParamSpec::float("rattle", "Rattle", 0.0, 1.0, 0.0),
            ParamSpec::float("click", "Click", 0.0, 1.0, 0.25),
            ParamSpec::float("click_color", "Click colour", 300.0, 12_000.0, 2_800.0)
                .unit("Hz")
                .log(),
            ParamSpec::int("strikes", "Strikes", 1.0, 32.0, 1.0),
            ParamSpec::float("strike_gap", "Strike gap", 3.0, 200.0, 11.0)
                .unit("ms")
                .log(),
            ParamSpec::float("strike_swell", "Strike swell", -1.0, 1.0, 0.0),
            ParamSpec::float("strike_rush", "Strike rush", -1.0, 1.0, 0.0),
            ParamSpec::enumeration("play", "Play", &["One shot", "Damped", "Held"], 0),
            ParamSpec::float("attack", "Attack", 0.0001, 5.0, 0.0001)
                .unit("s")
                .log(),
            ParamSpec::float("hold", "Hold", 0.0, 0.3, 0.0).unit("s"),
            ParamSpec::float("damp_time", "Damping time", 0.01, 2.0, 0.08)
                .unit("s")
                .log(),
            ParamSpec::float("drive", "Drive", 0.0, 1.0, 0.0),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::float("vel_tone", "Velocity to tone", 0.0, 1.0, 0.4),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.25),
            ParamSpec::float("keytrack", "Key tracking", 0.0, 1.0, 0.0),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.3),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0).unit("ct"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Percussion {
            lanes: LANES.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            core: Core::new(ctx),
            left: vec![0.0; ctx.block_size],
            right: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.core.set[index] = value;
        if let Some(lane) = LANES.iter().position(|l| *l == index) {
            self.lanes[lane].set(value);
        }
        if matches!(index, DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS) {
            let set = &self.core.set;
            let semitones = 12.0 * set[DETUNE_OCT] + set[DETUNE_SEMI] + 0.01 * set[DETUNE_CENTS];
            self.pitch.tune(semitones);
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.left.len());
        let core = &mut self.core;
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        if let (false, Some((i, Edge::Off))) = (core.sounding, edge) {
            // Nobody hears that key come up, but it may go down again in this block.
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        if !core.sounding && edge.is_none() {
            core.held = self.gate.is_on();
            super::silence(outputs, frames);
            return;
        }
        if !core.sounding {
            // What was set while it was silent is there at once.
            self.lanes.iter_mut().for_each(Lane::snap);
            core.snap();
        }
        let hz = self.pitch.fill(inputs, frames);
        let note = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) if !source.buffer.is_empty() => source.buffer,
            _ => &[440.0],
        };
        let knobs = Knobs {
            lane: self.lanes.each_mut().map(|lane| lane.fill(inputs, frames)),
            hz,
            note,
        };
        let left = &mut self.left[..frames];
        let right = &mut self.right[..frames];
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&knobs, left, right, at, to);
            at = to;
            let Some((i, what)) = edge else { break };
            match what {
                Edge::On => core.hit(&knobs, i, kit::velocity(inputs, i)),
                Edge::Off => core.let_go(),
            }
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        core.flush();
        let gain = knobs.lane[7];
        for (port, side) in [
            (PortId::AudioOutput0, &left),
            (PortId::AudioOutput1, &right),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                for ((out, x), gain) in out.iter_mut().zip(side.iter()).zip(gain) {
                    *out = x * gain;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.silence();
    }

    fn keeps_sounding(&self) -> bool {
        self.core.sounding && !self.core.held && self.core.pauses
    }
}

/// The block's control signals: the [`LANES`], the pitch with and without the
/// node's tuning and modulation.
struct Knobs<'a> {
    lane: [&'a [f32]; LANES.len()],
    hz: &'a [f32],
    note: &'a [f32],
}

// ---------------------------------------------------------------------------
// Small parts

/// A gain that moves in a straight line over a tick.
#[derive(Clone, Copy, Default)]
struct Ramp {
    now: f32,
    step: f32,
}

impl Ramp {
    #[inline]
    fn aim(&mut self, to: f32) {
        self.step = (to - self.now) * (1.0 / TICK as f32);
    }

    /// The value at frame `i` of a segment.
    #[inline(always)]
    fn at(&self, i: usize) -> f32 {
        self.now + self.step * (i + 1) as f32
    }

    #[inline]
    fn pass(&mut self, frames: usize) {
        self.now += self.step * frames as f32;
    }

    fn is_silent(&self) -> bool {
        self.now.abs() < SILENT && self.step == 0.0
    }
}

/// What an envelope that falls 60 dB in `seconds` keeps after `samples` samples.
#[inline(always)]
fn keep(seconds: f32, samples: f32, rate: f32) -> f32 {
    exp2(-9.965_784 * samples / (seconds * rate))
}

/// The share of its first power a sound that stays for `hold` seconds and then
/// falls 60 dB in `seconds` has on average over its first 100 ms.
fn first_tenth(hold: f32, seconds: f32) -> f32 {
    let x = seconds.max(1e-3) / 13.815_51;
    let left = (0.1 - hold).max(0.0);
    let falling = x * (1.0 - exp2(-left / x * std::f32::consts::LOG2_E));
    (10.0 * (hold + falling)).min(1.0)
}

/// `tan(pi f)` for `f` in 0..0.49: a filter's coefficient at `f` times the rate.
#[inline(always)]
fn warp(f: f32) -> f32 {
    sin_cycle(0.5 * f) / sin_cycle(0.5 * f + 0.25)
}

/// Where a sum of vectors begins: adding to a zero with this sign is free.
const NOTHING: f32x4 = f32x4::from_array([-0.0; 4]);

/// Eight lanes as two vectors.
#[inline(always)]
fn halves(x: [f32; 8]) -> [f32x4; 2] {
    let [a, b, c, d, e, f, g, h] = x;
    [
        f32x4::from_array([a, b, c, d]),
        f32x4::from_array([e, f, g, h]),
    ]
}

#[inline(always)]
fn eight([a, b]: [f32x4; 2]) -> [f32; 8] {
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}

/// The sum of the lanes.
#[inline(always)]
fn four(x: f32x4) -> f32 {
    (x[0] + x[2]) + (x[1] + x[3])
}

/// Eight streams of white noise.
#[derive(Clone, Copy)]
struct White([[u32; 4]; 2]);

impl White {
    fn new(rng: &mut Rng) -> White {
        White([(); 2].map(|_| std::array::from_fn(|_| rng.next_u32() | 1)))
    }

    /// The next sample of four of them, uniform in -1..1 (xorshift).
    #[inline(always)]
    fn next(&mut self, half: usize) -> f32x4 {
        let s = &mut self.0[half];
        let mut x = [0.0f32; 4];
        for k in 0..4 {
            s[k] ^= s[k] << 13;
        }
        for k in 0..4 {
            s[k] ^= s[k] >> 17;
        }
        for k in 0..4 {
            s[k] ^= s[k] << 5;
        }
        for k in 0..4 {
            x[k] = s[k] as i32 as f32;
        }
        f32x4::from_array(x) * f32x4::splat(1.0 / 2_147_483_648.0)
    }
}

/// The middle and the side of a sound, or the same of two filters' states: the
/// first two lanes, so that both go through at the price of one.
type Pair = f32x4;

fn pair(mid: f32, side: f32) -> Pair {
    f32x4::from_array([mid, side, 0.0, 0.0])
}

/// Four state-variable filters (the trapezoidal kind, which may move at any speed).
/// Its two steps are multiplied out into sums of the states and the input: a
/// sample's result waits for three operations of the last instead of eight.
#[derive(Clone, Copy, Default)]
struct Svf {
    s1: f32x4,
    s2: f32x4,
    /// What the first state, the second and the output are made of: so much of the
    /// first, the second and the input.
    next1: [f32x4; 3],
    next2: [f32x4; 3],
    out: [f32x4; 3],
}

const LOW_PASS: [f32; 3] = [0.0, 0.0, 1.0];
/// (1 at its middle, once it is multiplied by the damping.)
const BAND_PASS: [f32; 3] = [0.0, 1.0, 0.0];

/// The high-pass: what neither the band nor the lows have.
fn high_pass(damping: f32) -> [f32; 3] {
    [1.0, -damping, -1.0]
}

impl Svf {
    /// `warped`: see [`warp`]; `mix`: how much of the input, the band and the
    /// low-pass is heard.
    #[inline]
    fn aim(&mut self, warped: f32x4, damping: f32, mix: [f32; 3]) {
        let (one, two) = (f32x4::splat(1.0), f32x4::splat(2.0));
        let [all, band, low] = [
            f32x4::splat(mix[0]),
            f32x4::splat(mix[1]),
            f32x4::splat(mix[2]),
        ];
        let g = warped;
        let d = one / (one + g * (g + f32x4::splat(damping)));
        let gd = g * d;
        self.next1 = [two * d - one, f32x4::splat(0.0) - two * gd, two * gd];
        self.next2 = [two * gd, one - two * g * gd, two * g * gd];
        let through = band + low * g;
        self.out = [through * d, low - through * gd, all + through * gd];
    }

    #[inline(always)]
    fn next(&mut self, x: f32x4) -> f32x4 {
        let (s1, s2) = (self.s1, self.s2);
        self.s1 = self.next1[2] * x + (self.next1[0] * s1 + self.next1[1] * s2);
        self.s2 = self.next2[2] * x + (self.next2[0] * s1 + self.next2[1] * s2);
        self.out[2] * x + (self.out[0] * s1 + self.out[1] * s2)
    }

    fn flush(&mut self) {
        kit::flush(self.s1.as_mut_array());
        kit::flush(self.s2.as_mut_array());
    }

    fn silence(&mut self) {
        self.s1 = f32x4::splat(0.0);
        self.s2 = f32x4::splat(0.0);
    }
}

// ---------------------------------------------------------------------------
// Tone

/// The modes of a struck thing: their frequencies, how loud they are when struck
/// and how long they ring, all by the first one's.
struct Modes {
    ratio: [f32; 8],
    level: [f32; 8],
    ring: [f32; 8],
}

/// The second mode's ratio is a parameter.
const TWO_MODES: Modes = Modes {
    ratio: [1.0, 1.59, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    level: [1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ring: [1.0, 0.8, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
};

/// An ideal round membrane: the zeros of the Bessel functions.
const SKIN: Modes = Modes {
    ratio: [1.0, 1.594, 2.136, 2.296, 2.653, 2.918, 3.156, 3.501],
    level: [1.0, 0.8, 0.6, 0.55, 0.4, 0.4, 0.3, 0.3],
    ring: [1.0, 0.65, 0.5, 0.4, 0.36, 0.3, 0.27, 0.24],
};

/// A bar free at both ends, and between its bending modes the weaker twisting ones.
const WOOD: Modes = Modes {
    ratio: [1.0, 2.756, 5.404, 8.933, 1.87, 3.71, 6.33, 7.47],
    level: [1.0, 0.6, 0.35, 0.2, 0.2, 0.2, 0.15, 0.1],
    ring: [1.0, 0.5, 0.3, 0.2, 0.7, 0.4, 0.25, 0.2],
};

/// A folded or cast bell without a tuned hum: cowbell, agogo, the cup of a ride, the
/// shell of a timbale.
const BELL: Modes = Modes {
    ratio: [1.0, 1.482, 2.373, 3.263, 4.212, 4.931, 5.787, 6.913],
    level: [1.0, 0.7, 0.6, 0.5, 0.7, 0.35, 0.4, 0.4],
    ring: [1.0, 0.9, 0.7, 0.6, 0.5, 0.45, 0.4, 0.35],
};

#[derive(Clone)]
struct Tone {
    count: usize,
    ratio: [f32; 8],
    level: [f32; 8],
    ring: [f32; 8],
    phase: [f32; 8],
    /// Cycles a sample, and its change.
    turn: [f32; 8],
    bend: [f32; 8],
    env: [f32; 8],
    gain: [f32; 8],
    slope: [f32; 8],
    /// The pitch fall: a fast part and a slow one, in octaves.
    fall: [f32; 2],
    fall_keep: [f32; 2],
    norm: f32,
    awake: bool,
}

impl Tone {
    fn new() -> Tone {
        Tone {
            count: 8,
            ratio: SKIN.ratio,
            level: SKIN.level,
            ring: SKIN.ring,
            phase: [0.0; 8],
            turn: [0.0; 8],
            bend: [0.0; 8],
            env: [0.0; 8],
            gain: [0.0; 8],
            slope: [0.0; 8],
            fall: [0.0; 2],
            fall_keep: [0.0; 2],
            norm: 0.0,
            awake: false,
        }
    }

    /// Adds `n` frames of the modes to `out`, and writes the first mode's wave at
    /// full level to `wave`.
    #[inline(always)]
    fn run<const N: usize>(&mut self, out: &mut [f32], wave: &mut [f32]) {
        let (mut phase, mut turn, mut gain) = ([0.0f32; N], [0.0f32; N], [0.0f32; N]);
        let (mut bend, mut slope) = ([0.0f32; N], [0.0f32; N]);
        phase.copy_from_slice(&self.phase[..N]);
        turn.copy_from_slice(&self.turn[..N]);
        gain.copy_from_slice(&self.gain[..N]);
        bend.copy_from_slice(&self.bend[..N]);
        slope.copy_from_slice(&self.slope[..N]);
        for (out, wave) in out.iter_mut().zip(wave) {
            let (mut s, mut y) = ([0.0f32; N], [0.0f32; N]);
            for k in 0..N {
                s[k] = sin_cycle(phase[k]);
            }
            for k in 0..N {
                turn[k] += bend[k];
                gain[k] += slope[k];
                phase[k] += turn[k];
                y[k] = s[k] * gain[k];
            }
            *out += sum(&y);
            *wave = s[0];
        }
        for k in 0..N {
            self.phase[k] = phase[k] - phase[k].floor();
        }
        self.turn[..N].copy_from_slice(&turn);
        self.gain[..N].copy_from_slice(&gain);
    }
}

/// The sum of the lanes, added in fours.
#[inline(always)]
fn sum<const N: usize>(x: &[f32; N]) -> f32 {
    let mut four = [0.0f32; 4];
    for c in x.chunks_exact(4) {
        for i in 0..4 {
            four[i] += c[i];
        }
    }
    (four[0] + four[2]) + (four[1] + four[3])
}

// ---------------------------------------------------------------------------
// Metal: the 808's six squares

/// The Schmitt triggers of the TR-808, in Hz. The last but one pair is its cowbell.
const CLUSTER: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];

struct Squares {
    /// In cycles times 2^32: they wrap by themselves.
    phase: [u32; 8],
    /// Cycles a sample.
    turn: [f32; 8],
    level: [f32; 8],
    env: f32,
    gain: Ramp,
    norm: f32,
    /// The last two samples.
    before: [Pair; 2],
    filter: [Svf; 2],
}

impl Squares {
    fn new(rng: &mut Rng) -> Squares {
        Squares {
            phase: std::array::from_fn(|_| rng.next_u32()),
            turn: [0.0; 8],
            level: [0.0; 8],
            env: 0.0,
            gain: Ramp::default(),
            norm: 0.0,
            before: [Pair::default(); 2],
            filter: [Svf::default(); 2],
        }
    }

    /// The corners are rounded over two samples to either side (a four-point
    /// polyBLEP, the integral of a cubic B-spline), or they would fold back.
    #[inline(always)]
    fn run(&mut self, mid: &mut [f32], side: &mut [f32], width: f32) {
        // The other side of the room hears the same squares, half of them turned.
        const TURNED: [f32; 8] = [1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 0.0, 0.0];
        let level = self.level;
        let (mut per_turn, mut step) = ([0.0f32; 8], [0u32; 8]);
        for k in 0..8 {
            per_turn[k] = 1.0 / (self.turn[k] + 1e-9);
            step[k] = (self.turn[k] * 4_294_967_296.0) as u32;
        }
        let mut phase = self.phase;
        // (A pass of its own, which the compiler runs four frames at a time.)
        let (mut all, mut half) = ([0.0f32; TICK], [0.0f32; TICK]);
        let n = mid.len().min(TICK);
        for (all, half) in all[..n].iter_mut().zip(&mut half[..n]) {
            let (mut y, mut turned) = ([0.0f32; 8], [0.0f32; 8]);
            for k in 0..8 {
                phase[k] = phase[k].wrapping_add(step[k]);
            }
            for k in 0..8 {
                // The phase from -1/2 to 1/2: a square is its sign, and it turns at 0
                // and at the ends.
                let p = phase[k] as i32 as f32 * (1.0 / 4_294_967_296.0);
                let to_edge = 0.25 - (p.abs() - 0.25).abs();
                let far = to_edge * per_turn[k];
                // (Twice what is above zero.)
                let two = (2.0 - far) + (2.0 - far).abs();
                let one = (1.0 - far) + (1.0 - far).abs();
                let (two, one) = (two * two, one * one);
                let round = (two * two - 4.0 * one * one) * (1.0 / 192.0);
                y[k] = ((1.0 - round) * level[k]).copysign(p);
                turned[k] = y[k] * TURNED[k];
            }
            *all = sum(&y);
            *half = sum(&turned);
        }
        self.phase = phase;

        let (mut filter, [mut last, mut older]) = (self.filter, self.before);
        let (mut gain, slope) = (self.gain.now, self.gain.step);
        let (middle, ends) = (f32x4::splat(4.0 / 3.0), f32x4::splat(1.0 / 6.0));
        let squares = all.iter().zip(&half);
        for ((mid, side), (all, half)) in mid.iter_mut().zip(side).zip(squares) {
            // The rounding took some of the highs along: here they are again.
            let new = pair(*all, *half);
            let x = last * middle - (new + older) * ends;
            (last, older) = (new, last);
            let band = filter[0].next(x);
            let y = filter[1].next(band);
            gain += slope;
            *mid += y[0] * gain;
            *side += y[1] * gain * width;
        }
        (self.filter, self.before) = (filter, [last, older]);
        self.gain.now = gain;
    }
}

// ---------------------------------------------------------------------------
// Metal: a cymbal

const LINES: usize = 8;
/// How long the lines are for a metal pitch of 540 Hz, in ms: 69 ms together, so a
/// mode every 15 Hz, as in a 16 inch cymbal a millimetre thick. No two are near a
/// simple ratio, or the field would sing one note.
const LINE_MS: [f32; LINES] = [3.05, 4.31, 5.57, 7.19, 8.75, 10.79, 13.39, 16.01];
/// The blow lasts this long, in seconds to -60 dB.
const BLOW: f32 = 0.012;
/// The RMS of noise uniform in -1..1.
const NOISE_RMS: f32 = 0.577_350_3;
/// A blow that leaves the highs to come from the bending is noise below this (two
/// poles).
const SPLIT_HZ: f32 = 1_100.0;
/// The highs' decay is set here.
const DAMP_HZ: f32 = 10_000.0;
/// Which way each line is heard on either side: signs that no line's own echo
/// can add up in.
const HEARD_MID: [f32; LINES] = [1.0, 1.0, 1.0, -1.0, 1.0, 1.0, 1.0, -1.0];
const HEARD_SIDE: [f32; LINES] = [1.0, 1.0, -1.0, 1.0, 1.0, 1.0, -1.0, 1.0];
const EVEN: f32 = 0.353_553_4;

/// Another place to strike the plate: which way each line moves. Of the blow itself,
/// before any echo, both sides hear the same whatever the place (the signs agree
/// with a side's one more often than not), or some strokes would come out 6 dB
/// louder than others.
fn struck_at(rng: &mut Rng) -> [f32; LINES] {
    // Where the two sides hear a line with the same sign, and where not.
    const HALVES: [[usize; 4]; 2] = [[0, 1, 4, 5], [2, 3, 6, 7]];
    let chance = rng.next_u32();
    let mut ways = [[1.0, 1.0, 1.0, -1.0], [1.0, 1.0, -1.0, -1.0]];
    if chance & 1 == 1 {
        ways.swap(0, 1);
    }
    let up = if chance & 2 == 2 { 1.0 } else { -1.0 };
    let mut place = [0.0; LINES];
    for (half, mut ways) in HALVES.iter().zip(ways) {
        for i in (1..4).rev() {
            ways.swap(i, rng.next_u32() as usize % (i + 1));
        }
        for (line, way) in half.iter().zip(ways) {
            place[*line] = up * way * HEARD_MID[*line];
        }
    }
    place
}

struct Field {
    /// The plate runs at 44.1 or 48 kHz whatever the output does: its bending would
    /// push the energy as far up as there is room.
    rate: f32,
    stride: usize,
    up: [Oversample2; 2],
    spare: Option<(f32, f32)>,
    lines: Vec<[f32; LINES]>,
    at: usize,
    back: [usize; LINES],
    total: f32,
    /// Each line's loss filter: `y = pass * x + dull * y`.
    pass: [f32; LINES],
    dull: [f32; LINES],
    low: [f32; LINES],
    /// What the losses were worked out for.
    losses: [f32; 3],
    /// Where the plate is struck: how much goes into each line.
    place: [f32; LINES],
    noise: u32,
    split: [f32; 2],
    split_coef: f32,
    /// The part of a white blow's energy that is below the split.
    split_power: f32,
    blow: f32,
    /// How hard, and the envelope of what keeps it sizzling.
    force: f32,
    env: f32,
    /// What makes up for the part of the field its colour leaves unheard.
    norm: f32,
    lows_in: Ramp,
    highs_in: Ramp,
    /// How much the plate's bending couples its modes, and what bends it now.
    bend: Ramp,
    bent: f32,
    out: Ramp,
    /// What is radiated: a high-pass (lows go around the edge) and a low-pass.
    lift: f32,
    lifted: Pair,
    filter: Svf,
    awake: bool,
    /// For how many ticks nothing was heard.
    quiet: u32,
}

impl Field {
    fn new(ctx: &Context, rng: &mut Rng) -> Field {
        let stride = if ctx.sample_rate > 70_000.0 { 2 } else { 1 };
        let rate = ctx.sample_rate / stride as f32;
        let longest = LINE_MS[LINES - 1] * 0.001 * LONGEST * rate;
        Field {
            rate,
            stride,
            up: [Oversample2::new(), Oversample2::new()],
            spare: None,
            lines: vec![[0.0; LINES]; (longest as usize + 2).next_power_of_two()],
            at: 0,
            back: [64; LINES],
            total: 1.0,
            pass: [0.0; LINES],
            dull: [0.0; LINES],
            low: [0.0; LINES],
            losses: [0.0; 3],
            place: [0.0; LINES],
            noise: rng.next_u32() | 1,
            split: [0.0; 2],
            split_coef: kit::one_pole(SPLIT_HZ, rate),
            split_power: std::f32::consts::FRAC_PI_2 * SPLIT_HZ / rate,
            blow: 0.0,
            force: 0.0,
            env: 0.0,
            norm: 1.0,
            lows_in: Ramp::default(),
            highs_in: Ramp::default(),
            bend: Ramp::default(),
            bent: 0.0,
            out: Ramp::default(),
            lift: 0.0,
            lifted: Pair::default(),
            filter: Svf::default(),
            awake: false,
            quiet: 0,
        }
    }

    /// The lines' lengths for a plate of this pitch. Only while it is at rest: it
    /// would crackle.
    fn size(&mut self, pitch: f32, spread: f32) {
        let scale = (540.0 / pitch).max(0.1).min(LONGEST);
        let middle = 7.5f32;
        let mut total = 0;
        for (back, ms) in self.back.iter_mut().zip(LINE_MS) {
            let ms = middle * exp2((ms / middle).log2() * spread) * scale;
            *back = ((ms * 0.001 * self.rate) as usize | 1).clamp(9, self.lines.len() - 1);
            total += *back;
        }
        self.total = total as f32;
    }

    /// Losses for 60 dB in `decay` seconds in the lows and `highs` seconds at
    /// [`DAMP_HZ`]: a one-pole a line whose gain at both is what the line's length
    /// asks for.
    fn lose(&mut self, decay: f32, highs: f32) {
        let rate = self.rate;
        let losses = [decay, highs, self.total];
        if self.losses == losses {
            return;
        }
        self.losses = losses;
        let cos = sin_cycle(DAMP_HZ / rate + 0.25);
        for k in 0..LINES {
            let back = self.back[k] as f32;
            let low = keep(decay, back, rate);
            let ratio = keep(highs, back, rate) / low;
            let r2 = (ratio * ratio).min(0.999_999);
            let (a, b) = (1.0 - r2 * cos, 1.0 - r2);
            let dull = (a - (a * a - b * b).max(0.0).sqrt()) / b;
            self.pass[k] = low * (1.0 - dull);
            self.dull[k] = dull;
        }
    }

    fn run(&mut self, mid: &mut [f32], side: &mut [f32], width: f32) {
        let n = mid.len();
        let (mut m, mut s) = ([0.0f32; TICK], [0.0f32; TICK]);
        if self.stride == 1 {
            self.ring(&mut m[..n], &mut s[..n]);
        } else {
            // The frames come in pairs; the second of one may belong to the next run.
            let mut i = 0;
            if self.spare.is_some() && n > 0 {
                (m[0], s[0]) = self.spare.take().unwrap_or_default();
                i = 1;
            }
            let half = (n - i).div_ceil(2);
            let (mut a, mut b) = ([0.0f32; TICK], [0.0f32; TICK]);
            self.ring(&mut a[..half], &mut b[..half]);
            for (a, b) in a.iter().zip(&b).take(half) {
                let (x, y) = (self.up[0].up(*a), self.up[1].up(*b));
                (m[i], s[i]) = (x[0], y[0]);
                if i + 1 < n {
                    (m[i + 1], s[i + 1]) = (x[1], y[1]);
                } else {
                    self.spare = Some((x[1], y[1]));
                }
                i += 2;
            }
        }
        for i in 0..n {
            let gain = self.out.at(i);
            mid[i] += m[i] * gain;
            side[i] += s[i] * gain * width;
        }
        self.lows_in.pass(n);
        self.highs_in.pass(n);
        self.bend.pass(n);
        self.out.pass(n);
    }

    /// The plate itself: `mid.len()` frames, each `stride` of the output's.
    #[inline(always)]
    fn ring(&mut self, mid: &mut [f32], side: &mut [f32]) {
        let stride = self.stride;
        let lines = &mut self.lines[..];
        if lines.is_empty() {
            return;
        }
        let mask = lines.len() - 1;
        let back = self.back;
        let (pass, dull) = (halves(self.pass), halves(self.dull));
        let (place, heard_mid) = (halves(self.place), halves(HEARD_MID));
        let heard_side = halves(HEARD_SIDE);
        let (mut low, mut at) = (halves(self.low), self.at);
        let (mut split, mut bent) = (self.split, self.bent);
        let (mut noise, mut lifted, mut filter) = (self.noise, self.lifted, self.filter);
        let (even, lift) = (f32x4::splat(EVEN), f32x4::splat(self.lift));
        for i in 0..mid.len() {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            // White noise, but of signs alone: a short burst of it always has the same
            // energy, so that chance does not make one blow louder than the next.
            let x = f32::from_bits(NOISE_RMS.to_bits() ^ (noise & 0x8000_0000));
            split[0] += self.split_coef * (x - split[0]);
            split[1] += self.split_coef * (split[0] - split[1]);
            let at_frame = i * stride;
            let blow =
                split[1] * self.lows_in.at(at_frame) + (x - split[1]) * self.highs_in.at(at_frame);

            let tap = |k: usize| lines[at.wrapping_sub(back[k]) & mask][k];
            let a = f32x4::from_array([tap(0), tap(1), tap(2), tap(3)]);
            let b = f32x4::from_array([tap(4), tap(5), tap(6), tap(7)]);
            let a = a * pass[0] + low[0] * dull[0];
            let b = b * pass[1] + low[1] * dull[1];
            low = [a, b];
            // A plate that moves by more than its thickness stretches, which couples
            // its modes: energy wanders between them, mostly up. Turning pairs of
            // lines by an angle that follows the motion does that and, as a turn,
            // neither makes nor loses energy (tan of half the angle is `t`).
            let t = self.bend.at(at_frame) * bent;
            let d = 1.0 / (1.0 + t * t);
            let (cos, sin) = (f32x4::splat((1.0 - t * t) * d), f32x4::splat(2.0 * t * d));
            let (a, b) = (a * cos - b * sin, a * sin + b * cos);
            // A Hadamard matrix: every line feeds every line by the same share.
            let (a, b) = ((a + b) * even, (a - b) * even);
            let (a, b) = a.interleave(b);
            let (a, b) = (a + b, a - b);
            let (a, b) = a.interleave(b);
            let (a, b) = (a + b, a - b);
            let x = f32x4::splat(blow);
            let (a, b) = (a + x * place[0], b + x * place[1]);
            bent = b[2];
            lines[at & mask] = eight([a, b]);
            at = at.wrapping_add(1) & mask;

            let heard = pair(
                four(a * heard_mid[0] + b * heard_mid[1]),
                four(a * heard_side[0] + b * heard_side[1]),
            );
            let heard = heard * even;
            let v = (heard - lifted) * lift;
            let low = lifted + v;
            lifted = low + v;
            let heard = filter.next(heard - low);
            mid[i] = heard[0];
            side[i] = heard[1];
        }
        self.low = eight(low);
        (self.at, self.split, self.bent) = (at, split, bent);
        (self.noise, self.lifted, self.filter) = (noise, lifted, filter);
    }

    fn energy(&self) -> f32 {
        let last = self.lines[self.at.wrapping_sub(1) & (self.lines.len() - 1)];
        last.iter().map(|x| x * x).sum::<f32>()
    }
}

/// How far a full `bloom` bends a plate struck with all force.
const BEND: f32 = 3.0;
/// The largest plate's lines are this much longer than those of one of 540 Hz.
const LONGEST: f32 = 2.7;

// ---------------------------------------------------------------------------
// Metal: tuned modes

const BANK: usize = 32;

/// Which way a blow moves mode `i`: were it all one way, they would add up to a
/// spike.
#[inline(always)]
fn way(i: usize) -> f32 {
    if (i * 7) & 4 == 0 {
        1.0
    } else {
        -1.0
    }
}

/// 32 modes by the first one's frequency, in groups that are struck together.
struct Plates {
    /// Octaves above the metal pitch: always, and times the spread.
    fixed: [f32; BANK],
    spread: [f32; BANK],
    level: [f32; BANK],
    ring: [f32; BANK],
    place: [f32; BANK],
    group: usize,
}

impl Plates {
    /// Eight pairs of small discs: the first modes of a free round plate, each pair a
    /// little larger or smaller than the next.
    fn jingles() -> Plates {
        const DISC: [f32; 4] = [1.0, 1.73, 2.33, 3.91];
        const LEVEL: [f32; 4] = [0.45, 1.0, 0.9, 0.7];
        const SIZE: [f32; 8] = [0.0, 0.31, -0.22, 0.12, -0.4, 0.45, -0.1, 0.22];
        Plates::fill(4, |i| {
            let (disc, mode) = (i / 4, i % 4);
            let odd = [0.0, 0.021, -0.017, 0.009][(disc + mode) % 4];
            let place = [-0.9, 0.7, 0.2, -0.5, 0.9, -0.2, 0.5, -0.7][disc];
            let fixed = DISC[mode].log2() + odd;
            (
                fixed,
                SIZE[disc],
                LEVEL[mode],
                [1.0, 1.0, 0.9, 0.7][mode],
                place,
            )
        })
    }

    /// Sixteen small bells from low to high, two modes each. No two are cast alike:
    /// where the second mode lies differs most.
    fn bells() -> Plates {
        const SECOND: [f32; 8] = [2.05, 3.7, 2.6, 3.3, 2.1, 3.85, 2.8, 2.35];
        Plates::fill(2, |i| {
            let (bell, mode) = (i / 2, i % 2);
            let steps = bell as f32 * (30.0 / 15.0 / 12.0);
            let place = (bell as f32 / 7.5 - 1.0) * 0.8;
            let odd = [0.0, 0.03, -0.02, 0.015, -0.035][bell % 5];
            let fixed = [0.0, SECOND[bell % 8].log2()][mode];
            (
                fixed,
                steps + odd,
                [1.0, 0.8][mode],
                [1.0, 0.65][mode],
                place,
            )
        })
    }

    /// A bent steel rod: the bending modes of a bar, `(2n + 1)^2`, from the fourth
    /// on, shifted a little by the corners. The rod can swing two ways, so each mode
    /// is two that beat.
    fn triangle() -> Plates {
        const LEVEL: [f32; 16] = [
            0.3, 0.55, 0.9, 1.0, 0.75, 0.95, 0.6, 0.8, 0.5, 0.55, 0.4, 0.4, 0.3, 0.3, 0.2, 0.2,
        ];
        const SHIFT: [f32; 16] = [
            0.0, 0.031, -0.024, 0.018, -0.035, 0.012, 0.027, -0.02, 0.008, -0.03, 0.022, -0.011,
            0.03, -0.018, 0.01, 0.0,
        ];
        Plates::fill(32, |i| {
            let (mode, twin) = (i / 2, i % 2);
            let n = (2 * mode + 7) as f32 / 7.0;
            let fixed = 2.0 * n.log2() + SHIFT[mode];
            let split = [-1.0, 1.0][twin] * (0.0008 + 0.0011 * ((mode * 5) % 7) as f32 / 7.0);
            let level = LEVEL[mode] * [1.0, 0.7][twin];
            let place = [-0.5, 0.5][(mode + twin) % 2];
            (fixed, split, level, 1.0, place)
        })
    }

    fn fill(group: usize, f: impl Fn(usize) -> (f32, f32, f32, f32, f32)) -> Plates {
        let mut plates = Plates {
            fixed: [0.0; BANK],
            spread: [0.0; BANK],
            level: [0.0; BANK],
            ring: [0.0; BANK],
            place: [0.0; BANK],
            group,
        };
        for i in 0..BANK {
            let (fixed, spread, level, ring, place) = f(i);
            plates.fixed[i] = fixed;
            plates.spread[i] = spread;
            plates.level[i] = level;
            plates.ring[i] = ring;
            plates.place[i] = place;
        }
        plates
    }
}

/// The modes: decaying rotations whose imaginary part is heard, so that a blow (on
/// the real part) starts each at zero.
struct Bank {
    plates: [Plates; 3],
    kind: usize,
    re: [f32; BANK],
    im: [f32; BANK],
    cos: [f32; BANK],
    sin: [f32; BANK],
    /// What the rotations were worked out for.
    tuned: [f32; 4],
    /// How much of a blow each mode takes: none, if it is beyond what the sample rate
    /// can hold; less of the high ones, if it is a soft one (it lasts longer).
    takes: [f32; BANK],
    /// The loss of a soft blow, in octaves of level for each octave of pitch.
    dull: f32,
    /// How hard a blow is for the loudness of all of them struck at once.
    norm: f32,
    force: f32,
    out: Ramp,
    awake: bool,
}

impl Bank {
    fn new() -> Bank {
        Bank {
            plates: [Plates::jingles(), Plates::bells(), Plates::triangle()],
            kind: 0,
            re: [0.0; BANK],
            im: [0.0; BANK],
            cos: [0.0; BANK],
            sin: [0.0; BANK],
            tuned: [0.0; 4],
            takes: [0.0; BANK],
            dull: 0.0,
            norm: 0.0,
            force: 0.0,
            out: Ramp::default(),
            awake: false,
        }
    }

    fn tune(&mut self, hz: f32, spread: f32, decay: f32, damp: f32, rate: f32) {
        let tuned = [hz, spread, decay, damp];
        if self.tuned == tuned {
            return;
        }
        self.tuned = tuned;
        let plates = &self.plates[self.kind];
        let mut power = 0.0;
        for i in 0..BANK {
            let above = plates.fixed[i] + plates.spread[i] * spread;
            let turn = hz * exp2(above) / rate;
            let fits = ((0.47 - turn) * 20.0).max(0.0).min(1.0);
            let turn = turn.min(0.48);
            let ring = decay * plates.ring[i] * exp2(-damp * above.max(0.0));
            let kept = keep(ring, 1.0, rate);
            self.cos[i] = kept * sin_cycle(turn + 0.25);
            self.sin[i] = kept * sin_cycle(turn);
            let level = plates.level[i] * fits;
            self.takes[i] = level * exp2(-self.dull * above.max(0.0));
            power += 0.5 * level * level * first_tenth(0.0, ring);
        }
        self.norm = (LOUD / power.max(1e-4).sqrt()).min(0.55);
    }

    /// Strikes group `group` (all of it moves at once, some modes more than others,
    /// up or down).
    #[inline]
    fn strike(&mut self, group: usize, force: f32, uneven: f32, rng: &mut Rng) {
        let plates = &self.plates[self.kind];
        let first = (group * plates.group) % BANK;
        for i in first..(first + plates.group).min(BANK) {
            let level = self.takes[i] * (1.0 + uneven * rng.bipolar());
            self.re[i] += force * way(i) * level;
        }
        self.awake = true;
    }

    fn groups(&self) -> usize {
        BANK / self.plates[self.kind].group
    }

    #[inline(always)]
    fn run(&mut self, mid: &mut [f32], side: &mut [f32], width: f32, events: &Events) {
        let plates = &self.plates[self.kind];
        let (place, cos, sin) = (plates.place, self.cos, self.sin);
        let (mut re, mut im) = (self.re, self.im);
        let mut next = 0;
        for i in 0..mid.len() {
            while next < events.count && events.at[next] as usize == i {
                let (first, force) = (events.mode[next] as usize, events.blow[next]);
                for k in first..(first + plates.group).min(BANK) {
                    re[k] += force * way(k) * self.takes[k];
                }
                next += 1;
            }
            let (mut m, mut s) = ([0.0f32; BANK], [0.0f32; BANK]);
            for k in 0..BANK {
                let y = im[k] * cos[k] + re[k] * sin[k];
                re[k] = re[k] * cos[k] - im[k] * sin[k];
                im[k] = y;
                m[k] = y;
                s[k] = y * place[k];
            }
            let gain = self.out.at(i);
            mid[i] += sum(&m) * gain;
            side[i] += sum(&s) * gain * width;
        }
        (self.re, self.im) = (re, im);
        self.out.pass(mid.len());
    }

    fn energy(&self) -> f32 {
        let lanes = self.re.iter().zip(&self.im);
        lanes.map(|(re, im)| re * re + im * im).sum()
    }
}

// ---------------------------------------------------------------------------
// Noise

/// The grains that start within a segment: when, how hard, in which lane of the
/// noise and on which modes of the bank.
#[derive(Default)]
struct Events {
    count: usize,
    at: [u8; TICK],
    force: [f32; TICK],
    lane: [u8; TICK],
    place: [f32; TICK],
    /// The first mode, and how hard: 0 if the metal does not hear it.
    mode: [u8; TICK],
    blow: [f32; TICK],
}

/// The mean square of a grain's force.
const GRAIN_POWER: f32 = 0.463;

struct Hiss {
    white: White,
    filter: [Svf; 2],
    /// How much of the input, the band and the low-pass is heard.
    mix: [f32; 3],
    /// Each lane's own envelope (a grain's), its colour by the setting's and where
    /// it is heard.
    grain: [f32; 8],
    grain_keep: f32,
    /// How loud a grain is for how many there are when it starts: those that sound
    /// stay as they are when that changes.
    born: f32,
    tint: [f32; 8],
    place: [f32; 8],
    lane: usize,
    /// Single grains sound, or plain noise from two lanes.
    grainy: bool,
    env: f32,
    /// What rings on after it, softer and four times as long.
    tail: f32,
    gain: Ramp,
    norm: f32,
}

impl Hiss {
    fn new(rng: &mut Rng) -> Hiss {
        Hiss {
            white: White::new(rng),
            filter: [Svf::default(); 2],
            mix: BAND_PASS,
            grain: [0.0; 8],
            grain_keep: 1.0,
            born: 1.0,
            tint: [1.0; 8],
            place: [0.0; 8],
            lane: 0,
            grainy: false,
            env: 0.0,
            tail: 0.0,
            gain: Ramp::default(),
            norm: 0.0,
        }
    }

    /// `press`: a gain a frame. `H` fours of lanes sound.
    #[inline(always)]
    fn run<const H: usize>(
        &mut self,
        mid: &mut [f32],
        side: &mut [f32],
        width: f32,
        press: &[f32],
        events: &Events,
    ) {
        let mut place = halves(self.place);
        let keep = f32x4::splat(self.grain_keep);
        let (mut white, mut filter) = (self.white, self.filter);
        let mut grain = halves(self.grain);
        let (mut gain, slope) = (self.gain.now, self.gain.step);
        let mut next = 0;
        let frames = mid.iter_mut().zip(side).zip(press);
        for (i, ((mid, side), press)) in frames.enumerate() {
            while next < events.count.min(TICK) && events.at[next] as usize == i {
                let lane = events.lane[next] as usize & 7;
                grain[lane / 4][lane % 4] = events.force[next];
                place[lane / 4][lane % 4] = events.place[next];
                next += 1;
            }
            let (mut m, mut s) = (NOTHING, NOTHING);
            for h in 0..H {
                let y = filter[h].next(white.next(h) * grain[h]);
                grain[h] *= keep;
                m += y;
                s += y * place[h];
            }
            gain += slope;
            *mid += four(m) * gain * press;
            *side += four(s) * gain * press * width;
        }
        (self.grain, self.place) = (eight(grain), eight(place));
        (self.white, self.filter) = (white, filter);
        self.gain.now = gain;
    }
}

// ---------------------------------------------------------------------------
// All together

/// A retriggered tone's old wave fades out over this long, in seconds.
const GHOST: f32 = 0.004;

/// The other layers' old sound takes this long, to -60 dB.
const OLD: f32 = 0.015;

struct Core {
    rate: f32,
    rng: Rng,
    set: [f32; PARAMS],
    /// The [`SOFT`] settings as they are heard now, and a tick's step towards them.
    soft: [f32; SOFT.len()],
    soft_coef: f32,
    sounding: bool,
    held: bool,
    /// Its silence is not its end: a slow attack begins with one, and between
    /// strikes and drops there are some.
    pauses: bool,
    /// Frames until the next tick, and samples since the note's first blow.
    left: usize,
    age: f32,
    /// How far the attack has come, 0 to 1.
    rise: f32,

    /// The blow: velocity, the gain it gives, and what it and chance do to the pitch,
    /// the colours, the overtones and the decays.
    velocity: f32,
    force: f32,
    tune: f32,
    tint: f32,
    overtones: f32,
    longer: f32,
    /// The blows yet to come, which one this was, and frames to the next.
    strike: usize,
    more: bool,
    until: usize,

    note: f32,
    octaves: f32,

    tone: Tone,
    ghost: Tone,
    ghost_left: usize,
    squares: Squares,
    field: Field,
    bank: Bank,
    hiss: Hiss,
    /// The hazard left until the next grain, its rate a sample, and how hard a grain
    /// strikes the metal.
    due: f32,
    hazard: f32,
    shake: f32,
    /// How loud the squares and the noise were when this blow came: with a slow attack
    /// they would stop dead.
    old: [f32; 2],
    /// The click: where it is in its one second of life, its step, and its gain.
    click: f32,
    click_step: f32,
    click_gain: f32,
    drive: Ramp,
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let mut rng = Rng::new(ctx.seed);
        let set = std::array::from_fn(|i| Percussion::SPEC.params[i].default as f32);
        Core {
            rate: ctx.sample_rate,
            set,
            soft: SOFT.map(|i| set[i]),
            soft_coef: kit::time_coef(0.005, ctx.sample_rate / TICK as f32),
            sounding: false,
            held: false,
            pauses: false,
            left: 0,
            age: 0.0,
            rise: 1.0,
            velocity: 1.0,
            force: 1.0,
            tune: 1.0,
            tint: 1.0,
            overtones: 1.0,
            longer: 1.0,
            strike: 0,
            more: false,
            until: 0,
            note: 220.0,
            octaves: 0.0,
            tone: Tone::new(),
            ghost: Tone::new(),
            ghost_left: 0,
            squares: Squares::new(&mut rng),
            field: Field::new(ctx, &mut rng),
            bank: Bank::new(),
            hiss: Hiss::new(&mut rng),
            due: 0.5,
            hazard: 0.0,
            shake: 0.0,
            old: [0.0; 2],
            click: 1.0,
            click_step: 0.0,
            click_gain: 0.0,
            drive: Ramp::default(),
            rng,
        }
    }

    fn snap(&mut self) {
        self.soft = SOFT.map(|i| self.set[i]);
        self.drive = Ramp {
            now: self.set[DRIVE],
            step: 0.0,
        };
    }

    fn silence(&mut self) {
        self.sounding = false;
        self.held = false;
        self.more = false;
        self.left = 0;
        self.tone.awake = false;
        self.ghost_left = 0;
        self.old = [0.0; 2];
        self.click = 1.0;
        self.squares.env = 0.0;
        self.squares.gain = Ramp::default();
        self.squares.filter.iter_mut().for_each(Svf::silence);
        self.hiss.env = 0.0;
        self.hiss.tail = 0.0;
        self.hiss.gain = Ramp::default();
        self.hiss.filter.iter_mut().for_each(Svf::silence);
        self.bank.awake = false;
        self.bank.re = [0.0; BANK];
        self.bank.im = [0.0; BANK];
        if self.field.awake {
            self.field.awake = false;
            self.field.lines.fill([0.0; LINES]);
        }
        self.field.low = [0.0; LINES];
        self.field.filter.silence();
        self.field.up.iter_mut().for_each(Oversample2::reset);
        self.field.spare = None;
        self.field.lifted = Pair::default();
        self.field.lows_in = Ramp::default();
        self.field.highs_in = Ramp::default();
    }

    /// Once a block: what feeds back stays out of the denormals.
    fn flush(&mut self) {
        self.squares.filter.iter_mut().for_each(Svf::flush);
        self.field.filter.flush();
        if self.field.stride > 1 {
            self.field.up.iter_mut().for_each(Oversample2::flush);
        }
        self.hiss.filter.iter_mut().for_each(Svf::flush);
        kit::flush(&mut self.hiss.grain);
        kit::flush(&mut self.field.low);
        kit::flush(self.field.lifted.as_mut_array());
        kit::flush(&mut self.bank.re);
        kit::flush(&mut self.bank.im);
    }

    /// The note begins at frame `i`.
    fn hit(&mut self, knobs: &Knobs, i: usize, velocity: f32) {
        self.held = true;
        self.sounding = true;
        self.velocity = velocity;
        self.age = 0.0;
        self.strike = 0;
        self.blow(knobs, i);
    }

    /// The key comes up.
    fn let_go(&mut self) {
        self.held = false;
        if self.set[PLAY] == HELD {
            self.more = false;
        }
    }

    /// What the decay lanes say, shortened by a hand on it once the key is up.
    fn decay(&self, seconds: f32) -> f32 {
        if self.set[PLAY] == DAMPED && !self.held {
            seconds.min(self.set[DAMP_TIME])
        } else {
            seconds
        }
    }

    /// The drum's pitch by the one its settings give, at frame `i`.
    fn pitch(&mut self, knobs: &Knobs, i: usize) -> f32 {
        let note = knobs.note[i.min(knobs.note.len() - 1)]
            .max(1.0)
            .min(20_000.0);
        if note != self.note {
            self.note = note;
            self.octaves = (note / 220.0).log2();
        }
        knobs.hz[i] / note * exp2(self.set[KEYTRACK] * self.octaves) * self.tune
    }

    /// One strike of the hit: the first, or a repeat.
    fn blow(&mut self, knobs: &Knobs, i: usize) {
        let set = self.set;
        let vary = set[VARIATION];
        let hard = 1.0 - self.velocity;
        let mut chance = |amount: f32| amount * vary * self.rng.bipolar();
        // Half the velocity is 10 dB less.
        let mut force = exp2(1.7 * set[VELOCITY] * self.velocity.max(1e-3).log2());
        force *= 1.0 + chance(0.3);
        self.tune = exp2(chance(0.02));
        self.tint = exp2(chance(0.3) - 2.2 * set[VEL_TONE] * hard);
        self.overtones = (1.0 - set[VEL_TONE] * hard) * (1.0 + chance(0.4));
        self.longer = (1.0 - 0.4 * set[VEL_TONE] * hard) * (1.0 + chance(0.2));

        // How long the loudest 100 ms are full: always, if it is held.
        let full = if stands(&set) { 1.0 } else { set[HOLD] };
        let count = set[STRIKES] as usize;
        let endless = set[PLAY] == HELD && count > 1;
        self.more = self.strike + 1 < count || (endless && self.held);
        if count > 1 {
            let through = (self.strike as f32 / (count - 1) as f32).min(1.0);
            let swell = set[STRIKE_SWELL];
            let away = if swell > 0.0 { 1.0 - through } else { through };
            force *= exp2(-5.0 * swell.abs() * away);
            // It never takes the same time twice, nor hits as hard.
            force *= 1.0 + chance(0.6);
            let rush = if endless {
                0.0
            } else {
                set[STRIKE_RUSH] * (1.0 - 2.0 * through)
            };
            let gap = set[STRIKE_GAP] * 0.001 * self.rate * exp2(rush);
            self.until = (gap * (1.0 + chance(0.6))).max(TICK as f32) as usize;
        }
        self.force = force;
        self.left = 0;
        self.old = [self.squares.gain.now, self.hiss.gain.now];
        let pitch = self.pitch(knobs, i);
        let knob = |lane: usize| knobs.lane[lane][i];

        self.click = 0.0;
        self.click_step = set[CLICK_COLOR] * self.tint / (2.0 * self.rate);
        self.click_gain = force * set[CLICK] * exp2(-2.5 * set[VEL_TONE] * hard);

        if set[TONE_LEVEL] > 0.0 || self.tone.awake {
            self.strike_tone(knob(0) * pitch, knob(1), full);
        }
        self.squares.env = 0.0;
        if set[METAL_LEVEL] > 0.0 {
            self.strike_metal(knob(2) * pitch * self.tint, knob(3), pitch, full);
        }
        let decay = knob(5) * self.longer;
        self.hiss.env = force;
        self.hiss.tail = 0.3 * force * set[NOISE_TAIL];
        self.hiss.norm = LOUD / first_tenth(full, decay).sqrt();
        self.hiss.norm = self.hiss.norm.min(LOUDEST_NOISE);
        if self.hiss.gain.is_silent() {
            self.hiss.grain = [0.0; 8];
        }
        self.strike += 1;
    }

    fn strike_tone(&mut self, hz: f32, decay: f32, full: f32) {
        let set = &self.set;
        let tone = &mut self.tone;
        if tone.awake {
            self.ghost = tone.clone();
            self.ghost_left = (GHOST * self.rate) as usize;
            if self.more {
                // (It has to be gone when the next one takes its place.)
                self.ghost_left = self.ghost_left.min(self.until);
            }
            self.ghost.bend = [0.0; 8];
            let step = -1.0 / self.ghost_left as f32;
            self.ghost.slope = tone.gain.map(|g| g * step);
        }
        let modes = match set[TONE_TYPE] as usize {
            0 => &TWO_MODES,
            1 => &SKIN,
            2 => &WOOD,
            _ => &BELL,
        };
        tone.count = if set[TONE_TYPE] == 0.0 { 4 } else { 8 };
        tone.ratio = modes.ratio;
        if set[TONE_TYPE] == 0.0 {
            tone.ratio[1] = set[TONE_RATIO];
        }
        tone.level = modes.level;
        tone.ring = modes.ring;
        tone.phase = [0.0; 8];
        tone.gain = [0.0; 8];
        tone.env = [self.force; 8];
        // A stretched skin settles fast at first and then slowly.
        tone.fall = [0.85, 0.15].map(|part| part * set[SWEEP] / 12.0);
        if set[SWEEP] > 0.0 {
            tone.fall = tone.fall.map(|f| f * (0.6 + 0.4 * self.overtones.min(1.0)));
        }
        let tick = TICK as f32;
        tone.fall_keep = [1.0, 5.0].map(|slower| {
            exp2(-std::f32::consts::LOG2_E * tick / (slower * set[SWEEP_TIME] * self.rate))
        });
        let start = hz * exp2(tone.fall[0] + tone.fall[1]) / self.rate;
        tone.turn = tone.ratio.map(|r| (r * start).min(0.48));
        let mix = set[TONE_MIX] * self.overtones;
        let (mut power, mut peak) = (0.0, 0.0);
        for k in 0..tone.count {
            let level = tone.level[k] * if k == 0 { 1.0 } else { mix };
            let ring = decay * tone.ring[k];
            power += 0.5 * level * level * first_tenth(full, ring);
            peak += level;
        }
        tone.norm = (LOUD / power.max(1e-9).sqrt()).min(1.25 / (1.0 + 0.4 * (peak - 1.0)));
        tone.awake = true;
    }

    fn strike_metal(&mut self, color: f32, decay: f32, pitch: f32, full: f32) {
        let set = &self.set;
        let (spread, hz) = (set[METAL_SPREAD], set[METAL_FREQ] * pitch);
        let kind = set[METAL_TYPE];
        if kind == SQUARES {
            let squares = &mut self.squares;
            // How much of a square is within the band: its overtones fall with the
            // square of their number.
            let mut power = 0.0;
            for k in 0..6 {
                let level: f32 = if k > 3 { 1.0 } else { spread };
                squares.level[k] = level;
                let x = hz * CLUSTER[k] / 540.0 / color;
                let within = 0.5 * x / (1.0 + 0.3 * x * x * x);
                power += level * level * within;
            }
            squares.norm = LOUD / (power * first_tenth(full, decay)).max(1e-6).sqrt();
            squares.norm = squares.norm.min(LOUDEST_NOISE / power.max(1e-6).sqrt());
            squares.env = self.force;
        } else if kind == CYMBAL {
            let field = &mut self.field;
            if !field.awake {
                field.size(hz, spread);
            }
            field.awake = true;
            field.quiet = 0;
            let uneven = 0.2 + 0.6 * set[VARIATION];
            field.place = struck_at(&mut self.rng);
            for place in &mut field.place {
                *place *= EVEN * (1.0 + uneven * self.rng.bipolar());
            }
            let sizzle = 1.0 + set[METAL_SIZZLE] * set[METAL_SIZZLE];
            field.force = self.force / sizzle.sqrt()
                * (LOUD / first_tenth(full, decay).sqrt()).min(LOUDEST_NOISE);
            field.env = 1.0;
            field.blow = 1.0;
            let heard = 1.4 * color / self.tint / 24_000.0;
            // (And part of what blooms stays in the lows, where little of it is heard.)
            let high = (0.5 * (color / 1_000.0).log2()).max(0.0).min(1.0);
            let below = exp2(0.66 * high * (2.0 * set[METAL_BLOOM]).min(1.0));
            field.norm = below * ((1.0 + heard) / heard).sqrt();
        } else {
            let bank = &mut self.bank;
            let which = (kind - JINGLES) as usize;
            if bank.kind != which {
                bank.kind = which.min(2);
                bank.re = [0.0; BANK];
                bank.im = [0.0; BANK];
            }
            let damp = set[METAL_DAMP];
            bank.dull = 1.5 * set[VEL_TONE] * (1.0 - self.velocity);
            bank.tuned = [0.0; 4];
            bank.tune(hz, spread, decay, damp, self.rate);
            bank.out.now = self.soft[2];
            bank.force = self.force * bank.norm;
            let uneven = 0.25 + 0.5 * set[VARIATION];
            if kind == BELLS && set[STRIKES] > 1.0 {
                // One after the other, down the tree.
                let bell = bank.groups() - 1 - self.strike % bank.groups();
                bank.strike(bell, 2.0 * bank.force, 0.2, &mut self.rng);
            } else {
                for group in 0..bank.groups() {
                    let force = bank.force * (1.0 + uneven * self.rng.bipolar());
                    bank.strike(group, force, uneven, &mut self.rng);
                }
            }
        }
    }

    /// Renders frames `at..to`.
    fn run(
        &mut self,
        knobs: &Knobs,
        left: &mut [f32],
        right: &mut [f32],
        mut at: usize,
        to: usize,
    ) {
        while at < to {
            if !self.sounding {
                left[at..to].fill(0.0);
                right[at..to].fill(0.0);
                return;
            }
            if self.more && self.until == 0 {
                self.blow(knobs, at);
            }
            if self.left == 0 {
                self.tick(knobs, at);
                self.left = TICK;
            }
            let mut n = self.left.min(to - at);
            if self.more {
                n = n.min(self.until.max(1));
                self.until -= n.min(self.until);
            }
            self.segment(&mut left[at..at + n], &mut right[at..at + n]);
            self.left -= n;
            self.age += n as f32;
            at += n;
        }
    }

    /// Works out the next [`TICK`] frames' gains and coefficients.
    fn tick(&mut self, knobs: &Knobs, i: usize) {
        let set = self.set;
        for (now, index) in self.soft.iter_mut().zip(SOFT) {
            *now += self.soft_coef * (set[index] - *now);
        }
        let [tone_level, tone_mix, metal_level, sizzle, bloom, noise_level, noise_res, _, drive] =
            self.soft;
        let (rate, tick) = (self.rate, TICK as f32);
        let pitch = self.pitch(knobs, i);
        let knob = |lane: usize| knobs.lane[lane][i];
        let width = set[WIDTH];

        // The attack rises as a decay does backwards: slowly, then all at once. What
        // ends with the key dies away from wherever it has got to.
        let over = set[PLAY] != ONE_SHOT && !self.held;
        let through = ((self.age + tick) / (set[ATTACK] * rate).max(tick)).min(1.0);
        let rising = through < 1.0 && !over;
        if rising {
            self.rise = (exp2(5.0 * through) - 1.0) * (1.0 / 31.0);
        } else if !over {
            self.rise = 1.0;
        }
        let rise = self.rise;
        let begins = (set[ATTACK] + set[HOLD]) * rate;
        let stays = !over && (rising || self.age + tick < begins || stands(&set));
        let mut sounding = stays || self.more || self.click < 1.0 || self.ghost_left > 0;

        // Tone
        let decay = self.decay(knob(1));
        let tone = &mut self.tone;
        if tone.awake {
            let hz = knob(0) * pitch;
            for (fall, keep) in tone.fall.iter_mut().zip(tone.fall_keep) {
                *fall *= keep;
            }
            let base = hz * exp2(tone.fall[0] + tone.fall[1]) / rate;
            let mix = tone_mix * self.overtones;
            let mut loudest = 0.0f32;
            for k in 0..tone.count {
                let turn = tone.ratio[k] * base;
                let fits = ((0.48 - turn) * 16.0).max(0.0).min(1.0);
                tone.bend[k] = (turn.min(0.48) - tone.turn[k]) * (1.0 / tick);
                if !stays {
                    tone.env[k] *= keep(decay * tone.ring[k], tick, rate);
                }
                let level = tone.level[k] * if k == 0 { 1.0 } else { mix };
                let gain = tone.env[k] * level * fits * rise * tone.norm * tone_level;
                tone.slope[k] = (gain - tone.gain[k]) * (1.0 / tick);
                loudest = loudest.max(tone.env[k]);
            }
            tone.awake = loudest > SILENT;
            sounding |= tone.awake;
        }

        // Metal
        let fades = keep(OLD, tick, rate);
        self.old = self
            .old
            .map(|old| if old > SILENT { old * fades } else { 0.0 });
        let decay = self.decay(knob(3) * self.longer);
        let color = knob(2) * pitch * self.tint;
        let metal_hz = set[METAL_FREQ] * pitch;
        let damp = set[METAL_DAMP];
        let one_side = (1.0 + width * width).sqrt().recip();
        let squares = &mut self.squares;
        if squares.env > SILENT || !squares.gain.is_silent() {
            if !stays {
                squares.env *= keep(decay, tick, rate);
            }
            for k in 0..6 {
                squares.turn[k] = (metal_hz * CLUSTER[k] / 540.0 / rate).min(0.45);
            }
            let gone = 1.0 - (squares.env / self.force.max(1e-6)).min(1.0);
            let hz = color * exp2(-2.0 * damp * gone);
            let g = [hz, 0.7 * hz].map(|hz| f32x4::splat(warp((hz / rate).min(0.45))));
            squares.filter[0].aim(g[0], 0.7, BAND_PASS.map(|part| 0.7 * part));
            squares.filter[1].aim(g[1], 1.2, high_pass(1.2));
            squares
                .gain
                .aim((squares.env * rise * squares.norm * metal_level * one_side).max(self.old[0]));
            sounding |= squares.env > SILENT || squares.gain.now > SILENT;
        }
        let field = &mut self.field;
        if field.awake {
            let highs = decay * exp2(-3.0 * damp);
            field.lose(decay, highs);
            let long_rise = set[ATTACK] > 0.005;
            // The blow, unless it swells up from nothing.
            let blow = if long_rise { 0.0 } else { field.blow };
            field.blow *= keep(BLOW, tick, rate);
            // The energy the lines hold is their length times what one frame of them
            // has: a blow has to bring that, a noise has to make up for its losses.
            let white = field.rate / 3.0;
            let one_blow = (field.total * 13.8 / (white * BLOW)).sqrt();
            let steady = (field.total * 13.8 / (white * decay)).sqrt();
            if !stays {
                field.env *= keep(decay * 0.8, tick, rate);
            }
            let feed = if stays && (long_rise || set[HOLD] > 0.0 || stands(&set)) {
                rise.max(sizzle)
            } else {
                0.9 * sizzle * field.env
            };
            let blow = one_blow * field.force * blow;
            let feed = steady * field.force * feed;
            // The less the blow brings of the highs, the more of the lows.
            let highs = 1.0 - bloom;
            let split = field.split_power;
            let lows = ((1.0 - highs * highs * (1.0 - split)) / split).sqrt();
            field.lows_in.aim(blow * lows + feed);
            field.highs_in.aim(blow * highs + feed);
            field.bend.aim(BEND * bloom);
            let g = warp((0.5 * color / field.rate).min(0.45));
            field.lift = g / (1.0 + g);
            let g = warp((1.8 * color / field.rate).min(0.45));
            field.filter.aim(f32x4::splat(g), 1.4, LOW_PASS);
            field.out.aim(metal_level * field.norm * one_side);
            field.quiet = if field.energy() < 1e-10 && feed < SILENT {
                field.quiet + 1
            } else {
                0
            };
            field.awake = field.quiet < 200;
            sounding |= field.awake;
        }
        let bank = &mut self.bank;
        if bank.awake {
            bank.tune(metal_hz, set[METAL_SPREAD], decay, damp, rate);
            bank.out.aim(metal_level);
            bank.awake = bank.energy() > SILENT * SILENT;
            sounding |= bank.awake;
        }

        // Noise
        let mut decay = self.decay(knob(5) * self.longer);
        if self.more && self.until > 0 {
            decay = decay.min(2.5 * self.until as f32 / rate);
        }
        let density = knob(6);
        let tail_decay = self.decay(4.0 * knob(5) * self.longer);
        let hiss = &mut self.hiss;
        if !stays {
            hiss.env *= keep(decay, tick, rate);
            hiss.tail *= keep(tail_decay, tick, rate);
        }
        let ringing = hiss.env + hiss.tail;
        // (Its envelope shakes the jingles even if the noise is off.)
        let shaken = metal_level > 0.0 && (set[METAL_TYPE] == JINGLES || set[METAL_TYPE] == BELLS);
        if (ringing > SILENT && (noise_level > 1e-6 || shaken)) || !hiss.gain.is_silent() {
            let there = (hiss.env / self.force.max(1e-6)).min(1.0) * rise;
            let color = knob(4) * pitch * self.tint;
            let color = color * exp2(set[NOISE_SWEEP] * (1.0 / 12.0) * (1.0 - there));
            let grainy = density < 0.999;
            let q = 0.6 * exp2(5.5 * noise_res);
            let limit = 0.45 * rate;
            let damping = 1.0 / q;
            let target = match set[NOISE_FILTER] as usize {
                0 => LOW_PASS,
                1 => BAND_PASS.map(|part| damping * part),
                _ => high_pass(damping),
            };
            let start = !hiss.grainy && hiss.gain.is_silent();
            for (mix, target) in hiss.mix.iter_mut().zip(target) {
                *mix += if start { 1.0 } else { self.soft_coef } * (target - *mix);
            }
            // (No filter goes further up than that, nor does what is heard.)
            let heard = color.min(limit).min(20_000.0);
            let level = hiss.norm * noise_loudness(set[NOISE_FILTER], heard, q, rate);
            if grainy {
                // Chance grains of noise: their power is their number a second, times
                // how long each is.
                let per_second = 20.0 * exp2(8.643_856 * density);
                let length = set[GRAIN] * 0.001;
                self.hazard = per_second / rate;
                // (No more than there are lanes for.)
                let power = (per_second * length * 0.5).min(6.5) * GRAIN_POWER;
                hiss.born = (1.0 / power.sqrt()).min(4.0);
                hiss.born *= (1.0 + 0.3 * width * width).sqrt().recip();
                hiss.grain_keep = exp2(-std::f32::consts::LOG2_E / (length * rate));
                if !hiss.grainy {
                    hiss.grainy = true;
                }
            } else {
                if hiss.grainy || start {
                    hiss.grainy = false;
                }
                self.hazard = 0.0;
                let plain = (2.0 + 2.0 * width * width).sqrt().recip();
                hiss.grain = [plain, plain, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
                hiss.grain_keep = 1.0;
                hiss.tint = [1.0; 8];
                hiss.place = [1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            }
            let warped = |tint: f32| warp((color * tint).max(20.0).min(limit) / rate);
            if hiss.grainy {
                let mut g = [0.0; 8];
                for (g, tint) in g.iter_mut().zip(hiss.tint) {
                    *g = warped(tint);
                }
                for (filter, g) in hiss.filter.iter_mut().zip(halves(g)) {
                    filter.aim(g, damping, hiss.mix);
                }
            } else {
                hiss.filter[0].aim(f32x4::splat(warped(1.0)), damping, hiss.mix);
            }
            let gain = ringing * rise * level * noise_level;
            hiss.gain.aim(gain.max(self.old[1]));
            self.shake = if shaken {
                // (No louder for many grains than for one blow.)
                let hits = 0.1 * GRAIN_POWER * self.hazard * rate / self.bank.groups() as f32;
                ringing * rise * self.bank.norm / hits.max(1.0).sqrt()
            } else {
                0.0
            };
            sounding |= ringing > SILENT;
        } else {
            self.hazard = 0.0;
            hiss.gain = Ramp::default();
        }
        self.drive.aim(drive);
        self.sounding = sounding;
        let dripping = self.hiss.grainy && self.hiss.env + self.hiss.tail > 10.0 * SILENT;
        self.pauses = rising || self.more || dripping;
    }

    fn segment(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let width = self.set[WIDTH];
        let (mut mid, mut side) = ([0.0f32; TICK], [0.0f32; TICK]);
        let (mid, side) = (&mut mid[..n], &mut side[..n]);
        let mut wave = [0.0f32; TICK];
        let wave = &mut wave[..n];

        if self.ghost_left > 0 {
            let m = n.min(self.ghost_left);
            let mut unheard = [0.0; TICK];
            self.ghost.run::<8>(&mut mid[..m], &mut unheard[..m]);
            self.ghost_left -= m;
        }
        if self.tone.awake {
            if self.tone.count == 4 {
                self.tone.run::<4>(mid, wave);
            } else {
                self.tone.run::<8>(mid, wave);
            }
        }
        if self.click < 1.0 {
            for m in mid.iter_mut() {
                let left = (1.0 - self.click).max(0.0);
                *m += sin_cycle(2.0 * self.click) * left * left * self.click_gain;
                self.click += self.click_step;
            }
        }
        let events = self.events(n);
        if !self.squares.gain.is_silent() {
            self.squares.run(mid, side, width);
        }
        if self.field.awake {
            self.field.run(mid, side, width);
        }
        if self.bank.awake {
            self.bank.run(mid, side, width, &events);
        }
        if !self.hiss.gain.is_silent() {
            // The wires leave the skin and slap back, once a swing.
            let there = self.tone.env[0] / self.force.max(1e-6);
            let rattle = if self.tone.awake {
                self.soft[7] * there.min(1.0)
            } else {
                0.0
            };
            for w in wave.iter_mut() {
                let out = w.max(0.0);
                *w = 1.0 + rattle * (2.3 * out * out - 1.0);
            }
            if self.hiss.grainy {
                self.hiss.run::<2>(mid, side, width, wave, &events);
            } else {
                self.hiss.run::<1>(mid, side, width, wave, &events);
            }
        }

        for i in 0..n {
            left[i] = mid[i] + side[i];
            right[i] = mid[i] - side[i];
        }
        if self.drive.now > 1e-4 || self.drive.step != 0.0 {
            // How hard it is pushed, and the level after that.
            let push = |drive: f32| {
                let push = 1e-3 + 9.0 * drive * drive.max(0.0);
                (push, AIM / (tanh(push * AIM) * (1.0 + 0.8 * drive)))
            };
            let (from, to) = (push(self.drive.now), push(self.drive.at(n - 1)));
            let steps = [(to.0 - from.0) / n as f32, (to.1 - from.1) / n as f32];
            for side in [&mut *left, &mut *right] {
                for (i, x) in side.iter_mut().enumerate() {
                    let i = i as f32;
                    *x = tanh(*x * (from.0 + steps[0] * i)) * (from.1 + steps[1] * i);
                }
            }
        }
        self.drive.pass(n);
        for side in [left, right] {
            if any_above_one(side) {
                for x in side {
                    *x = hold_peaks(*x);
                }
            }
        }
    }

    /// The grains of the next `n` frames: a Poisson process.
    fn events(&mut self, n: usize) -> Events {
        let mut events = Events::default();
        if self.hazard <= 0.0 {
            return events;
        }
        for i in 0..n {
            self.due -= self.hazard;
            if self.due > 0.0 || events.count == TICK {
                continue;
            }
            // An exponential wait: `-ln(u)`.
            self.due = -(self.rng.unit() + 1e-7).ln();
            let force = 0.3 + 0.7 * self.rng.unit();
            let e = events.count;
            events.at[e] = i as u8;
            events.force[e] = force * self.hiss.born;
            let hiss = &mut self.hiss;
            hiss.lane = (hiss.lane + 1) % 8;
            events.lane[e] = hiss.lane as u8;
            hiss.tint[hiss.lane] = exp2(self.rng.bipolar() * 1.2 * self.set[VARIATION]);
            events.place[e] = 0.95 * self.rng.bipolar();
            if self.shake > 0.0 {
                let groups = self.bank.groups() as u32;
                let group = self.rng.next_u32() % groups;
                events.mode[e] = (group as usize * (BANK / groups as usize)) as u8;
                events.blow[e] = force * self.shake;
                self.bank.awake = true;
            }
            events.count += 1;
        }
        events
    }
}

/// Whether the sound does not decay as long as the gate is open. (Strikes do, or it
/// would not be a roll.)
fn stands(set: &[f32; PARAMS]) -> bool {
    set[PLAY] == HELD && set[STRIKES] < 2.0
}

/// The gain that brings filtered white noise (uniform, an RMS of 0.577) to an RMS of
/// 1 between 0 and 20 kHz.
fn noise_loudness(filter: f32, hz: f32, q: f32, rate: f32) -> f32 {
    const HEARD: f32 = 20_000.0;
    const HALF_PI: f32 = std::f32::consts::FRAC_PI_2;
    // Nothing gets past the end of the band; a resonance adds its own.
    let within = |part: f32| part / (1.0 + part);
    let peak = HALF_PI * hz * (q - 0.7) / HEARD;
    let part = match filter as usize {
        0 => within(1.1 * hz / HEARD) + peak,
        1 => within(HALF_PI * hz / q / HEARD),
        _ => (1.0 - 1.1 * hz / HEARD).max(0.08) + peak.max(0.0),
    };
    (3.0 * rate / (2.0 * HEARD) / part.max(1e-3)).sqrt()
}

/// What the drive leaves as loud as it was.
const AIM: f32 = 0.8;

fn any_above_one(x: &[f32]) -> bool {
    let mut top = [0.0f32; 4];
    let fours = x.chunks_exact(4);
    let rest = fours.remainder();
    for four in fours {
        for k in 0..4 {
            let size = four[k].abs();
            top[k] = if size > top[k] { size } else { top[k] };
        }
    }
    let rest = rest.iter().any(|x| x.abs() > 1.0);
    rest || top[0].max(top[1]).max(top[2].max(top[3])) > 1.0
}

/// Up to 1 as it is, then bending over to 1.5: layers that peak together do not get
/// louder than that.
#[inline(always)]
fn hold_peaks(x: f32) -> f32 {
    let size = x.abs();
    let over = (size - 1.0).max(0.0);
    let held = size.min(1.0) + 0.5 * tanh(2.0 * over);
    held.copysign(x)
}

#[cfg(test)]
mod tests {
    use rustfft::{num_complex::Complex32, FftPlanner};

    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules::{self, ModuleNode};
    use crate::seed::with_deterministic;

    const BLOCK: usize = 128;
    const RATE: f32 = 48_000.0;
    const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

    /// The General MIDI drums by key (0: other sounds), as this node plays them: how
    /// long the gate is open, in seconds, and what is not at its default (`gain` is
    /// up to the mix).
    const KIT: &str = "
27 high_q 0.1 tone_type=0 tone_mix=0 tone_freq=180 tone_decay=0.02 sweep=60
  sweep_time=0.007 hold=0.016 click=0.2 click_color=900 drive=0.3 vel_tone=0;
28 slap 0.1 tone_level=0 click=0.3 click_color=5000 noise_level=1 noise_filter=1
  noise_color=2100 noise_res=0.12 noise_sweep=-10 noise_decay=0.3 hold=0.02 strikes=2
  strike_gap=14 strike_swell=0.3;
29 scratch_push 0.2 tone_level=0 click=0 noise_level=1 noise_filter=1 noise_color=1200
  noise_res=0.45 noise_sweep=-28 noise_decay=0.07 attack=0.045 hold=0.05 drive=0.3;
30 scratch_pull 0.2 tone_level=0 click=0 noise_level=1 noise_filter=1 noise_color=600
  noise_res=0.5 noise_sweep=12 noise_decay=0.3 attack=0.004 hold=0.02 drive=0.4;
31 sticks 0.1 tone_type=2 tone_freq=1900 tone_mix=0.8 tone_decay=0.05 sweep=0 click=0.6
  click_color=4000 noise_level=0.5 noise_filter=1 noise_color=4200 noise_res=0.3
  noise_decay=0.07 noise_tail=0.4;
32 square_click 0.1 tone_level=0.3 tone_type=0 tone_ratio=3 tone_mix=0.5 tone_freq=400
  tone_decay=0.01 sweep=0 click=1 click_color=1500 vel_tone=0.1;
33 metronome_click 0.1 tone_type=2 tone_freq=1150 tone_mix=1 tone_decay=0.07 sweep=0
  click=0.9 click_color=2500 noise_level=0.6 noise_filter=1 noise_color=900
  noise_decay=0.06;
34 metronome_bell 0.1 tone_type=0 tone_freq=5476 tone_ratio=1.71 tone_mix=0.08
  tone_decay=1.2 sweep=0 click=0.6 click_color=3000 noise_level=0.4 noise_filter=1
  noise_color=2050 noise_res=0.6 noise_decay=0.12;
35 kick_acoustic 0.1 tone_freq=50 tone_mix=0.1 tone_decay=0.35 sweep=14 sweep_time=0.015
  click=0.3 click_color=1500 noise_level=0.22 noise_filter=1 noise_color=2500
  noise_decay=0.015 drive=0.1;
36 kick 0.1 tone_freq=58 tone_mix=0.08 tone_decay=0.28 sweep=22 sweep_time=0.01
  click=0.6 click_color=3000 noise_level=0.4 noise_filter=1 noise_color=2600
  noise_decay=0.017 drive=0.25;
37 side_stick 0.1 tone_level=0.7 tone_type=2 tone_freq=900 tone_mix=1 tone_decay=0.04
  sweep=0 click=0.7 click_color=1800 noise_level=0.8 noise_filter=1 noise_color=420
  noise_decay=0.07;
38 snare 0.1 tone_level=0.75 tone_type=1 tone_freq=172 tone_mix=0.35 tone_decay=0.28
  sweep=5 sweep_time=0.012 click=0.5 click_color=2500 noise_level=0.4 noise_filter=1
  noise_color=3200 noise_res=0 noise_decay=0.24 noise_tail=0.5 rattle=0.4 drive=0.15;
39 clap 0.1 tone_level=0 click=0 noise_level=1 noise_filter=1 noise_color=1400
  noise_res=0.25 noise_sweep=-6 noise_decay=0.13 noise_tail=0.7 strikes=4 strike_gap=11
  drive=0.2 width=0.6;
40 snare_tight 0.1 tone_level=0.9 tone_type=1 tone_freq=210 tone_mix=0.55
  tone_decay=0.24 sweep=7 sweep_time=0.008 click=0.6 click_color=3000 noise_level=0.4
  noise_filter=1 noise_color=2700 noise_res=0 noise_decay=0.2 noise_tail=0.15 rattle=0.5
  drive=0.25;
41 tom_floor_low 0.1 tone_freq=76 tone_mix=0.25 tone_decay=1.4 sweep=6 sweep_time=0.04
  click=0.3 click_color=2000 noise_level=0.3 noise_filter=1 noise_color=1200
  noise_decay=0.08 drive=0.15;
43 tom_floor_high 0.1 tone_freq=92 tone_mix=0.25 tone_decay=1.2 sweep=6 sweep_time=0.04
  click=0.3 click_color=2200 noise_level=0.3 noise_filter=1 noise_color=1300
  noise_decay=0.08 drive=0.15;
45 tom_low 0.1 tone_freq=112 tone_mix=0.25 tone_decay=1.05 sweep=5 sweep_time=0.04
  click=0.35 click_color=2400 noise_level=0.32 noise_filter=1 noise_color=1400
  noise_decay=0.08 drive=0.12;
47 tom_mid_low 0.1 tone_freq=138 tone_mix=0.25 tone_decay=0.95 sweep=5 sweep_time=0.04
  click=0.4 click_color=2600 noise_level=0.35 noise_filter=1 noise_color=1500
  noise_decay=0.08 drive=0.1;
48 tom_mid_high 0.1 tone_freq=165 tone_mix=0.25 tone_decay=0.85 sweep=5 sweep_time=0.035
  click=0.4 click_color=2800 noise_level=0.35 noise_filter=1 noise_color=1600
  noise_decay=0.07 drive=0.1;
50 tom_high 0.1 tone_freq=196 tone_mix=0.25 tone_decay=0.75 sweep=5 sweep_time=0.03
  click=0.45 click_color=3000 noise_level=0.35 noise_filter=1 noise_color=1800
  noise_decay=0.07 drive=0.1;
42 hat_closed 0.1 tone_level=0.12 tone_type=3 tone_freq=520 tone_mix=1 tone_decay=0.12
  sweep=0 click=0.25 click_color=5000 metal_level=1 metal_type=1 metal_freq=640
  metal_color=12500 metal_decay=0.16 metal_damp=0 metal_sizzle=0.2 hold=0.025;
44 hat_pedal 0.1 tone_level=0.1 tone_type=3 tone_freq=520 tone_mix=1 tone_decay=0.12
  sweep=0 click=0 metal_level=1 metal_type=1 metal_freq=640 metal_color=13000
  metal_decay=0.12 metal_damp=0 metal_sizzle=0.7 attack=0.008 hold=0.012;
46 hat_open 3 tone_level=0.15 tone_type=3 tone_freq=520 tone_mix=1 tone_decay=1.8
  sweep=0 click=0.25 click_color=5000 metal_level=1 metal_type=1 metal_freq=450
  metal_color=12000 metal_decay=2.6 metal_damp=0.2 metal_bloom=0.3 metal_sizzle=0.5
  hold=0.03 play=1 damp_time=0.12;
49 crash 0.1 tone_level=0 metal_level=1 metal_type=1 metal_freq=340 metal_color=4600
  metal_decay=3 metal_damp=0.13 metal_bloom=0.65 metal_sizzle=0.25 hold=0.012 click=0.25
  click_color=5000 width=0.6;
57 crash_2 0.1 tone_level=0 metal_level=1 metal_type=1 metal_freq=400 metal_color=5600
  metal_decay=2.5 metal_damp=0.1 metal_bloom=0.65 metal_sizzle=0.25 hold=0.012
  click=0.25 click_color=6000 width=0.6;
55 splash 0.1 tone_level=0 metal_level=1 metal_type=1 metal_freq=580 metal_color=9000
  metal_decay=1.4 metal_damp=0.08 metal_bloom=0.7 metal_sizzle=0.15 click=0.35
  click_color=5000 width=0.6;
52 china 0.1 tone_level=0 metal_level=1 metal_type=1 metal_freq=1050 metal_color=2300
  metal_decay=2.6 metal_damp=0.2 metal_bloom=0.8 metal_sizzle=0.3 hold=0.02 click=0.2
  click_color=4000 width=0.6;
51 ride 0.1 tone_level=0.08 tone_type=3 tone_freq=355 tone_mix=0.3 tone_decay=3 sweep=0
  metal_level=0.25 metal_type=1 metal_freq=570 metal_color=6400 metal_decay=3.4
  metal_damp=0.3 noise_level=0.8 noise_filter=2 noise_color=9500 noise_decay=0.08
  click=0.4 click_color=7000 width=0.4;
59 ride_2 0.1 tone_level=0.07 tone_type=3 tone_freq=390 tone_mix=0.3 tone_decay=3
  sweep=0 metal_level=0.25 metal_type=1 metal_freq=630 metal_color=7200 metal_decay=3
  metal_damp=0.25 noise_level=0.8 noise_filter=2 noise_color=10000 noise_decay=0.08
  click=0.4 click_color=8000 width=0.4;
53 ride_bell 0.1 tone_level=0.7 tone_type=3 tone_freq=2850 tone_mix=1 tone_decay=1.1
  sweep=0 metal_level=0.35 metal_type=1 metal_freq=630 metal_color=6000 metal_decay=3
  metal_damp=0.4 noise_level=0.5 noise_filter=2 noise_color=7000 noise_decay=0.04
  click=0.5 click_color=7000 width=0.4;
54 tambourine 0.1 tone_level=0 click=0.4 click_color=4600 metal_level=1 metal_type=2
  metal_freq=4400 metal_decay=0.4 metal_spread=1 metal_damp=0.1 noise_level=0.3
  noise_filter=1 noise_color=5500 noise_res=0.2 noise_decay=0.1 density=0.55 grain=0.6;
56 cowbell 0.1 tone_type=3 tone_freq=489 tone_mix=0.35 tone_decay=0.26 sweep=0 click=0.6
  click_color=5000 noise_level=0.4 noise_filter=1 noise_color=2700 noise_decay=0.06
  drive=0.3;
58 vibraslap 0.1 tone_level=0.2 tone_type=2 tone_freq=980 tone_mix=0.5 tone_decay=0.4
  sweep=0 click=0 noise_level=1 noise_filter=1 noise_color=2300 noise_res=0.2
  noise_decay=0.03 noise_tail=0.5 strikes=28 strike_gap=30 strike_swell=-0.7
  strike_rush=-0.3;
60 bongo_high 0.1 tone_freq=400 tone_mix=0.8 tone_decay=0.24 sweep=3 sweep_time=0.02
  click=0.4 click_color=4500 noise_level=0.5 noise_filter=1 noise_color=1900
  noise_res=0.3 noise_decay=0.06;
61 bongo_low 0.1 tone_freq=325 tone_mix=0.7 tone_decay=0.28 sweep=2.5 sweep_time=0.02
  click=0.4 click_color=4000 noise_level=0.4 noise_filter=1 noise_color=1300
  noise_res=0.3 noise_decay=0.08;
62 conga_mute 0.1 tone_freq=456 tone_mix=1 tone_decay=0.09 sweep=2 sweep_time=0.03
  click=0.4 click_color=2500 noise_level=0.35 noise_filter=1 noise_color=2500
  noise_res=0.15 noise_decay=0.045;
63 conga_open 0.1 tone_freq=273 tone_mix=0.35 tone_decay=0.5 sweep=1 sweep_time=0.02
  click=0.6 click_color=1500 noise_level=0.12 noise_filter=1 noise_color=1200
  noise_decay=0.08;
64 conga_low 0.1 tone_freq=205 tone_mix=0.3 tone_decay=0.55 sweep=1.5 sweep_time=0.02
  click=0.6 click_color=1200 noise_level=0.12 noise_filter=1 noise_color=900
  noise_decay=0.1;
65 timbale_high 0.1 tone_type=3 tone_freq=350 tone_mix=1 tone_decay=0.55 sweep=1
  sweep_time=0.03 click=0.6 click_color=5000 noise_level=0.6 noise_filter=1
  noise_color=900 noise_res=0.15 noise_decay=0.12 noise_tail=0.3 drive=0.45;
66 timbale_low 0.1 tone_type=3 tone_freq=264 tone_mix=1 tone_decay=0.7 sweep=1
  sweep_time=0.03 click=0.6 click_color=4000 noise_level=0.6 noise_filter=1
  noise_color=1100 noise_res=0.25 noise_decay=0.16 noise_tail=0.3 drive=0.45;
67 agogo_high 0.1 tone_type=3 tone_freq=1394 tone_mix=0.35 tone_decay=0.32 sweep=0
  click=0.4 click_color=6000 noise_level=0.4 noise_filter=1 noise_color=5900
  noise_decay=0.12 hold=0.01 drive=0.15;
68 agogo_low 0.1 tone_type=3 tone_freq=1046 tone_mix=0.5 tone_decay=0.36 sweep=0
  click=0.4 click_color=5500 noise_level=0.35 noise_filter=1 noise_color=4700
  noise_decay=0.15 hold=0.01 drive=0.1;
69 cabasa 0.1 tone_level=0 click=0 noise_level=1 noise_filter=2 noise_color=7000
  noise_res=0.1 noise_decay=0.02 attack=0.015 hold=0.04 density=0.85 grain=0.4
  vel_tone=0.2;
70 maracas 0.1 tone_level=0 click=0 noise_level=1 noise_filter=2 noise_color=6500
  noise_res=0.25 noise_decay=0.06 attack=0.002 density=0.8 grain=0.4;
71 whistle_short 0.15 tone_type=0 tone_ratio=1.05 tone_mix=0.4 tone_freq=2300
  tone_decay=0.05 sweep=1 sweep_time=0.012 click=0 attack=0.006 noise_level=0.12
  noise_filter=1 noise_color=5500 noise_res=0.2 noise_decay=0.05 play=2 vel_tone=0.1
  drive=0.4;
72 whistle_long 0.6 tone_type=0 tone_ratio=1.05 tone_mix=0.5 tone_freq=2000
  tone_decay=0.05 sweep=2 sweep_time=0.01 click=0 attack=0.008 noise_level=0.12
  noise_filter=1 noise_color=5000 noise_res=0.2 noise_decay=0.08 play=2 vel_tone=0.1
  drive=0.4;
73 guiro_short 0.1 tone_level=0 click=0.5 click_color=2500 noise_level=1 noise_filter=1
  noise_color=3200 noise_res=0.1 noise_decay=0.03 strikes=9 strike_gap=5.5
  strike_rush=-0.5;
74 guiro_long 0.1 tone_level=0 click=0.3 click_color=2200 noise_level=1 noise_filter=1
  noise_color=3000 noise_res=0.15 noise_decay=0.03 strikes=32 strike_gap=13
  strike_swell=0.25 strike_rush=0.5;
75 claves 0.1 tone_type=2 tone_freq=2240 tone_mix=0.08 tone_decay=0.1 sweep=0 click=0.25
  click_color=4000 hold=0.004 noise_level=0.08 noise_color=2500 noise_decay=0.05;
76 woodblock_high 0.1 tone_type=2 tone_freq=830 tone_mix=0.9 tone_decay=0.07 sweep=0
  click=0.7 click_color=2200 drive=0.3;
77 woodblock_low 0.1 tone_type=2 tone_freq=615 tone_mix=0.9 tone_decay=0.11 sweep=0
  click=0.6 click_color=1600 drive=0.2;
78 cuica_mute 0.1 tone_type=0 tone_ratio=2 tone_mix=0.35 tone_freq=720 tone_decay=0.1
  sweep=-7 sweep_time=0.02 attack=0.015 hold=0.08 click=0 noise_level=0.06
  noise_filter=1 noise_color=2500 noise_decay=0.05 drive=0.35;
79 cuica_open 0.1 tone_type=0 tone_ratio=2 tone_mix=0.45 tone_freq=510 tone_decay=0.25
  sweep=-10 sweep_time=0.05 attack=0.02 hold=0.16 click=0 noise_level=0.06
  noise_filter=1 noise_color=2000 noise_decay=0.12 drive=0.45;
80 triangle_mute 0.1 tone_level=0 metal_level=1 metal_type=4 metal_freq=1620
  metal_decay=0.3 metal_damp=0.45 click=0.35 click_color=8000 noise_level=0.2
  noise_filter=2 noise_color=7000 noise_decay=0.03;
81 triangle_open 0.1 tone_level=0 metal_level=1 metal_type=4 metal_freq=1620
  metal_decay=3.2 metal_damp=0.4 click=0.3 click_color=8000 noise_level=0.2
  noise_filter=2 noise_color=7000 noise_decay=0.05;
82 shaker 0.1 tone_level=0 click=0 noise_level=1 noise_filter=2 noise_color=6500
  noise_res=0.2 noise_decay=0.045 attack=0.012 hold=0.015 density=0.9 grain=0.4;
83 jingle_bell 0.1 tone_level=0 click=0 metal_level=1 metal_type=3 metal_freq=2250
  metal_spread=0.7 metal_decay=1.7 metal_damp=0.2 noise_level=0 noise_decay=0.2
  attack=0.025 hold=0.06 density=0.75 width=0.6;
84 bell_tree 0.1 tone_level=0 click=0 metal_level=1 metal_type=3 metal_freq=2200
  metal_spread=0.8 metal_decay=2 metal_damp=0.1 strikes=16 strike_gap=20
  strike_swell=0.15 strike_rush=-0.3 width=0.7;
85 castanets 0.1 tone_type=2 tone_freq=1620 tone_mix=0.95 tone_decay=0.025 sweep=0
  click=0.6 click_color=4000 noise_level=0.6 noise_filter=1 noise_color=4000
  noise_decay=0.018 strikes=2 strike_gap=9 strike_swell=-0.3;
86 surdo_mute 0.1 tone_type=0 tone_ratio=3.35 tone_mix=1 tone_freq=86 tone_decay=0.18
  sweep=3 sweep_time=0.03 click=0.4 click_color=1500 noise_level=0.6 noise_filter=1
  noise_color=260 noise_decay=0.13 hold=0.01 drive=0.4;
87 surdo_open 0.1 tone_type=0 tone_ratio=3.35 tone_mix=0.3 tone_freq=85 tone_decay=1.9
  sweep=2 sweep_time=0.03 click=0.4 click_color=1000 noise_level=0.3 noise_filter=1
  noise_color=300 noise_decay=0.3 drive=0.1;
0 tr808_kick 0.1 tone_type=0 tone_mix=0 tone_freq=48 tone_decay=1 sweep=12
  sweep_time=0.008 click=0.3 click_color=1200 drive=0.2;
0 tr808_snare 0.1 tone_level=0.6 tone_type=0 tone_ratio=1.85 tone_mix=0.7 tone_freq=180
  tone_decay=0.2 sweep=0 click=0.3 noise_level=0.7 noise_filter=2 noise_color=1800
  noise_decay=0.22;
0 tr808_hat_closed 0.1 tone_level=0 click=0 metal_level=1 metal_type=0 metal_color=10000
  metal_decay=0.12 metal_damp=0.1 vel_tone=0.1;
0 tr808_hat_open 1.5 tone_level=0 click=0 metal_level=1 metal_type=0 metal_color=10000
  metal_decay=0.9 metal_damp=0.1 vel_tone=0.1 play=1 damp_time=0.1;
0 tr808_cymbal 0.1 tone_level=0 click=0 metal_level=1 metal_type=0 metal_color=6500
  metal_decay=2.4 metal_damp=0.5 vel_tone=0.1;
0 tr808_cowbell 0.1 tone_level=0 click=0 metal_level=1 metal_type=0 metal_spread=0
  metal_freq=540 metal_color=1500 metal_decay=0.45 metal_damp=0.1 hold=0.008
  vel_tone=0.1;
0 tr808_clap 0.1 tone_level=0 click=0 noise_level=1 noise_filter=1 noise_color=1000
  noise_res=0.35 noise_decay=0.12 noise_tail=0.6 strikes=4 strike_gap=10 variation=0.1;
0 gunshot 0.1 tone_freq=70 tone_mix=0.3 tone_decay=0.35 sweep=30 sweep_time=0.02 click=1
  click_color=1200 noise_level=1 noise_filter=0 noise_color=7000 noise_res=0.1
  noise_sweep=-40 noise_decay=0.5 noise_tail=0.8 hold=0.01 drive=0.8 width=0.6;
0 applause 3 tone_level=0 click=0 noise_level=1 noise_filter=1 noise_color=1300
  noise_res=0.2 noise_decay=2 attack=1 density=0.42 grain=7 variation=0.7 play=2 width=1
  vel_tone=0.1;
0 rain 3 tone_level=0 click=0 noise_level=1 noise_filter=1 noise_color=5000
  noise_res=0.2 noise_decay=2.5 attack=1.5 density=0.85 grain=1.2 variation=1 play=2
  width=1 vel_tone=0.1;
0 surf 3 tone_level=0 click=0 noise_level=1 noise_filter=0 noise_color=2200
  noise_res=0.05 noise_sweep=-30 noise_decay=6 attack=3 width=1 vel_tone=0.1;
0 reverse_cymbal 1.6 tone_level=0 click=0 metal_level=1 metal_type=1 metal_freq=390
  metal_color=6000 metal_decay=2.5 metal_damp=0.1 attack=1.6 play=1 damp_time=0.05
  width=0.6;
0 brush_swirl 0.1 tone_level=0 click=0 noise_level=1 noise_filter=1 noise_color=4000
  noise_res=0.05 noise_sweep=-12 noise_decay=0.25 attack=0.15 density=0.9 grain=2
  width=0.5;
0 snare_roll 1 tone_level=0.5 tone_type=1 tone_freq=185 tone_mix=0.35 tone_decay=0.18
  sweep=2 click=0.25 noise_level=0.6 noise_filter=1 noise_color=3500 noise_res=0
  noise_decay=0.18 noise_tail=0.4 rattle=0.4 strikes=2 strike_gap=36 play=2
  variation=0.5;
0 footstep 0.1 tone_freq=80 tone_mix=0.4 tone_decay=0.06 sweep=8 click=0.2
  click_color=900 noise_level=0.7 noise_filter=1 noise_color=900 noise_decay=0.08
  density=0.7 grain=3 strikes=2 strike_gap=70 strike_swell=-0.3;
";

    struct Recipe {
        name: &'static str,
        gate: f32,
        settings: &'static str,
    }

    fn kit() -> impl Iterator<Item = Recipe> {
        KIT.split(';').filter_map(|entry| {
            let mut words = entry.trim().splitn(4, ' ');
            let _key: usize = words.next()?.parse().ok()?;
            Some(Recipe {
                name: words.next()?,
                gate: words.next()?.parse().ok()?,
                settings: words.next()?,
            })
        })
    }

    fn recipe(name: &str) -> &'static str {
        kit().find(|r| r.name == name).unwrap().settings
    }

    /// A drum with `settings` ("key=value ...") at gain 1.
    #[derive(Clone)]
    struct Take<'a> {
        settings: &'a str,
        seconds: f32,
        rate: f32,
        seed: u64,
        note: f32,
        /// When, how hard, and how long the gate is open, in seconds.
        hits: &'a [(f32, f32, f32)],
        /// Settings that change while it plays: when, which and to what.
        moves: &'a [(f32, &'a str, f32)],
    }

    const TAKE: Take<'static> = Take {
        settings: "",
        seconds: 1.0,
        rate: RATE,
        seed: 1,
        note: 220.0,
        hits: &[(0.0, 1.0, 0.1)],
        moves: &[],
    };

    impl Take<'_> {
        /// Left and right, and whether the node had said all it had to.
        fn play(&self) -> (Vec<f32>, Vec<f32>, bool) {
            let mut node = with_deterministic(self.seed, || {
                modules::build("percussion", self.rate, BLOCK).unwrap()
            });
            let module = node.as_module().unwrap();
            set(module, "gain", 1.0);
            for word in self.settings.split_whitespace() {
                let (key, value) = word.split_once('=').unwrap();
                set(module, key, value.parse().unwrap());
            }
            let frame = |seconds: f32| (seconds * self.rate) as usize;
            let frames = frame(self.seconds).next_multiple_of(BLOCK);
            let (mut gate, mut velocity) = (vec![0.0f32; frames], vec![1.0f32; frames]);
            for (at, force, length) in self.hits {
                let (on, off) = (frame(*at), frame(at + length).min(frames));
                velocity[on..].fill(*force);
                gate[on.saturating_sub(1)] = 0.0;
                gate[on..off].fill(1.0);
            }
            let note = vec![self.note; BLOCK];
            let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
            for at in (0..frames).step_by(BLOCK) {
                let block = at..at + BLOCK;
                for (when, key, value) in self.moves {
                    if block.contains(&frame(*when)) {
                        set(node.as_module().unwrap(), key, *value);
                    }
                }
                let gate = [source(&gate[block.clone()])];
                let velocity = [source(&velocity[block.clone()])];
                let note = [source(&note)];
                let mut inputs = Inputs::new();
                inputs.insert(PortId::CombinedGate, &gate);
                inputs.insert(PortId::GlobalVelocity, &velocity);
                inputs.insert(PortId::GlobalFrequency, &note);
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut left[block.clone()]);
                outputs.insert(PortId::AudioOutput1, &mut right[block]);
                node.process(&inputs, &mut outputs, BLOCK);
            }
            (left, right, !node.keeps_sounding())
        }

        fn left(&self) -> Vec<f32> {
            self.play().0
        }
    }

    fn source(buffer: &[f32]) -> ModulationSource<'_> {
        ModulationSource {
            buffer,
            amount: 1.0,
            mod_type: ModulationType::Additive,
            transformation: ModulationTransformation::None,
        }
    }

    fn set(module: &mut dyn ModuleNode, key: &str, value: f32) {
        let index = module.spec().param_index(key);
        module.set_param(index.unwrap_or_else(|| panic!("no {key}")), value);
    }

    /// The power by frequency of a Hann-windowed piece, and a bin's width in Hz.
    struct Spectrum(Vec<f32>, f32);

    impl Spectrum {
        fn of(x: &[f32], rate: f32) -> Spectrum {
            let n = 4 * x.len().next_power_of_two();
            let mut bins = vec![Complex32::default(); n];
            let step = std::f32::consts::TAU / x.len() as f32;
            for (i, x) in x.iter().enumerate() {
                bins[i].re = x * (0.5 - 0.5 * (step * (i as f32 + 0.5)).cos());
            }
            FftPlanner::new().plan_fft_forward(n).process(&mut bins);
            let power = bins[..n / 2].iter().map(|c| c.norm_sqr() + 1e-20);
            Spectrum(power.collect(), rate / n as f32)
        }

        fn bins(&self, low: f32, high: f32) -> &[f32] {
            let at = |hz: f32| ((hz / self.1) as usize).min(self.0.len());
            &self.0[at(low)..at(high)]
        }

        /// The power between two frequencies, in dB.
        fn band(&self, low: f32, high: f32) -> f32 {
            db(self.bins(low, high).iter().sum::<f32>()) * 0.5
        }

        /// The strongest partial between two frequencies.
        fn peak(&self, low: f32, high: f32) -> f32 {
            let bins = self.bins(low, high);
            let i = (1..bins.len() - 1)
                .max_by(|a, b| bins[*a].total_cmp(&bins[*b]))
                .unwrap();
            let [a, b, c] = [i - 1, i, i + 1].map(|i| bins[i].ln());
            let between = 0.5 * (a - c) / (a - 2.0 * b + c);
            ((low / self.1).floor() + i as f32 + between) * self.1
        }
    }

    fn db(x: f32) -> f32 {
        20.0 * (x + 1e-20).log10()
    }

    fn cents(a: f32, b: f32) -> f32 {
        1200.0 * (a / b).log2()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    /// The RMS of the loudest 100 ms.
    fn loudness(x: &[f32], rate: f32) -> f32 {
        let n = (0.1 * rate) as usize;
        let pieces = x.windows(n).step_by(n / 20);
        pieces.map(rms).fold(0.0, f32::max)
    }

    fn cut(x: &[f32], rate: f32, from: f32, to: f32) -> &[f32] {
        &x[(from * rate) as usize..(to * rate) as usize]
    }

    /// The seconds the level takes for 60 dB, from its fall between two times.
    fn ring(x: &[f32], rate: f32, from: f32, to: f32) -> f32 {
        let n = 12;
        let long = (to - from) / n as f32;
        let level = |i: usize| {
            let at = from + i as f32 * long;
            db(rms(cut(x, rate, at, at + long)))
        };
        let middle = (n - 1) as f32 / 2.0;
        let (mut rise, mut run) = (0.0, 0.0);
        for i in 0..n {
            let t = i as f32 - middle;
            rise += t * level(i);
            run += t * t;
        }
        -60.0 * long * run / rise
    }

    /// The largest jump between two samples that the wave itself does not explain:
    /// the third difference.
    fn roughness(x: &[f32]) -> f32 {
        let third = x
            .windows(4)
            .map(|x| (x[3] - 3.0 * x[2] + 3.0 * x[1] - x[0]).abs());
        third.fold(0.0, f32::max)
    }

    const TONE: &str = "click=0 variation=0 sweep=0 tone_mix=0 tone_type=0";
    const NOISE: &str = "tone_level=0 click=0 noise_level=1 variation=0";
    const METAL: &str = "tone_level=0 click=0 metal_level=1 variation=0";

    #[test]
    fn the_tone_has_the_pitch_it_is_set_to() {
        for rate in RATES {
            for hz in [41.2, 110.0, 440.0, 2_093.0, 6_000.0] {
                let settings = format!("{TONE} tone_decay=8 tone_freq={hz}");
                let x = Take {
                    settings: &settings,
                    seconds: 1.4,
                    rate,
                    ..TAKE
                }
                .left();
                let found = Spectrum::of(cut(&x, rate, 0.05, 1.4), rate).peak(0.9 * hz, 1.1 * hz);
                assert!(cents(found, hz).abs() < 1.0, "{hz} Hz at {rate}: {found}");
            }
        }
        // The key moves it only with key tracking, the tuning always.
        for (more, by) in [
            ("", 0.0),
            ("keytrack=1", 1_200.0),
            ("keytrack=0.5", 600.0),
            ("detune_oct=1 detune_semi=-5 detune_cents=30", 730.0),
        ] {
            let settings = format!("{TONE} tone_decay=8 tone_freq=300 {more}");
            let x = Take {
                settings: &settings,
                note: 440.0,
                ..TAKE
            }
            .left();
            let found = Spectrum::of(&x, RATE).peak(200.0, 900.0);
            assert!((cents(found, 300.0) - by).abs() < 1.0, "{more}: {found}");
        }
    }

    #[test]
    fn a_skin_has_the_modes_of_a_membrane() {
        let settings = "click=0 variation=0 sweep=0 tone_mix=1 tone_decay=4 tone_freq=200";
        let x = Take { settings, ..TAKE }.left();
        let heard = Spectrum::of(&x, RATE);
        for (mode, bessel) in [(1.594, 3.8317), (2.136, 5.1356), (2.296, 5.5201)] {
            let hz = 200.0 * bessel / 2.4048;
            let found = heard.peak(hz - 12.0, hz + 12.0);
            assert!(cents(found, hz).abs() < 5.0, "{mode}: {found} for {hz}");
        }
    }

    #[test]
    fn the_pitch_falls_to_the_tone() {
        // Turn by turn, from one zero crossing to the next: 24 semitones, most of
        // them within `sweep_time` and the rest five times slower.
        let settings = "click=0 variation=0 tone_type=0 tone_mix=0 tone_decay=5 \
             tone_freq=200 sweep=24 sweep_time=0.02";
        for rate in RATES {
            let take = Take {
                settings,
                rate,
                ..TAKE
            };
            let x = take.left();
            let crossings: Vec<f32> = (1..x.len())
                .filter(|i| x[i - 1] < 0.0 && x[*i] >= 0.0)
                .map(|i| (i as f32 - x[i] / (x[i] - x[i - 1])) / rate)
                .collect();
            for when in [0.004, 0.01, 0.02, 0.05, 0.1, 0.2, 0.8] {
                let i = crossings.iter().position(|t| *t > when).unwrap();
                let hz = 1.0 / (crossings[i] - crossings[i - 1]);
                let t = 0.5 * (crossings[i] + crossings[i - 1]);
                let by = 2_400.0 * (0.85 * (-t / 0.02).exp() + 0.15 * (-t / 0.1).exp());
                let off = cents(hz, 200.0) - by;
                assert!(off.abs() < 25.0, "{rate}: {hz} Hz at {when} s ({off} ct)");
            }
        }
    }

    #[test]
    fn everything_rings_as_long_as_it_says() {
        for (what, settings, seconds, within) in [
            (
                "a tone",
                format!("{TONE} tone_freq=150 tone_decay="),
                0.8,
                0.03,
            ),
            ("a noise", format!("{NOISE} noise_decay="), 0.8, 0.1),
            (
                "grains",
                format!("{NOISE} density=0.8 noise_decay="),
                0.8,
                0.15,
            ),
            (
                "808",
                format!("{METAL} metal_type=0 metal_damp=0 metal_decay="),
                0.8,
                0.06,
            ),
            (
                "a cymbal",
                format!("{METAL} metal_damp=0 metal_decay="),
                2.0,
                0.12,
            ),
            (
                "jingles",
                format!("{METAL} metal_type=2 metal_damp=0 metal_decay="),
                0.8,
                0.15,
            ),
            (
                "a triangle",
                format!("{METAL} metal_type=4 metal_damp=0 metal_decay="),
                2.0,
                0.1,
            ),
        ] {
            for rate in [44_100.0, 96_000.0] {
                let settings = format!("{settings}{seconds}");
                let take = Take {
                    settings: &settings,
                    seconds,
                    rate,
                    ..TAKE
                };
                let found = ring(&take.left(), rate, 0.1 * seconds, 0.75 * seconds);
                let off = found / seconds - 1.0;
                assert!(off.abs() < within, "{what} at {rate}: {found} s");
            }
        }
    }

    /// The highs of a crash come up while its lows already fall, and only if it is
    /// hit hard: the energy climbs through the plate's bending.
    #[test]
    fn a_crash_blooms_and_then_darkens() {
        let rise = |settings: &str, force: f32| {
            let mut rise = 0.0;
            for seed in 1..5 {
                let take = Take {
                    settings,
                    seconds: 1.3,
                    seed,
                    hits: &[(0.0, force, 0.1)],
                    ..TAKE
                };
                let x = take.left();
                let highs = |from, to| {
                    let heard = Spectrum::of(cut(&x, RATE, from, to), RATE);
                    heard.band(6_000.0, 12_000.0) - heard.band(300.0, 1_200.0)
                };
                rise += 0.25 * (highs(0.06, 0.1) - highs(0.0, 0.01));
            }
            rise
        };
        let crash = "tone_level=0 click=0 metal_level=1 metal_damp=0.3 metal_decay=3";
        let hard = rise(&format!("{crash} metal_bloom=1"), 1.0);
        let soft = rise(&format!("{crash} metal_bloom=1 vel_tone=0"), 0.1);
        let never = rise(&format!("{crash} metal_bloom=0"), 1.0);
        assert!(hard > 12.0, "{hard} dB");
        assert!(soft < hard - 6.0, "{soft} dB softly, {hard} dB hard");
        assert!(never.abs() < 5.0, "{never} dB without bloom");

        let take = Take {
            settings: recipe("crash"),
            seconds: 2.0,
            ..TAKE
        };
        let x = take.left();
        let highs = |from: f32| {
            let heard = Spectrum::of(cut(&x, RATE, from, from + 0.3), RATE);
            heard.band(8_000.0, 16_000.0) - heard.band(1_000.0, 4_000.0)
        };
        let (early, late) = (highs(0.1), highs(1.5));
        assert!(late < early - 4.0, "{early} dB of highs, then {late} dB");
    }

    /// Between a bell and a hiss: many partials to every octave, none of them the
    /// note, and unlike noise the same ones all the time.
    #[test]
    fn a_cymbal_is_neither_a_chord_nor_a_noise() {
        // How uneven the fine structure of a stretch is: the mean of the logs by the
        // log of the mean, in dB. White noise has 2.5.
        let uneven = |x: &[f32]| {
            let heard = Spectrum::of(x, RATE);
            let mut sum = 0.0;
            for i in 0..20 {
                let bins = heard.bins(2_000.0 + 200.0 * i as f32, 2_200.0 + 200.0 * i as f32);
                let mean = bins.iter().sum::<f32>() / bins.len() as f32;
                let logs = bins.iter().map(|b| b.log10()).sum::<f32>() / bins.len() as f32;
                sum += 10.0 * (mean.log10() - logs) / 20.0;
            }
            sum
        };
        // The same partials now and later: the spectra's likeness.
        let alike = |x: &[f32]| {
            let [a, b] = [(0.5, 1.0), (1.0, 1.5)].map(|(from, to)| {
                let heard = Spectrum::of(cut(x, RATE, from, to), RATE);
                let bins = heard.bins(2_000.0, 5_000.0);
                let logs: Vec<f32> = bins.iter().map(|b| b.log10()).collect();
                let mean = logs.iter().sum::<f32>() / logs.len() as f32;
                logs.iter().map(|l| l - mean).collect::<Vec<f32>>()
            });
            let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
            dot(&a, &b) / (dot(&a, &a) * dot(&b, &b)).sqrt()
        };
        let crash = Take {
            settings: "tone_level=0 click=0 metal_level=1 metal_damp=0 metal_decay=4",
            seconds: 1.6,
            ..TAKE
        }
        .left();
        let hiss = Take {
            settings: "tone_level=0 click=0 noise_level=1 noise_decay=4",
            seconds: 1.6,
            ..TAKE
        }
        .left();
        let of = |x: &[f32]| (uneven(cut(x, RATE, 0.5, 1.5)), alike(x));
        let ((crash_uneven, crash_alike), (hiss_uneven, hiss_alike)) = (of(&crash), of(&hiss));
        assert!(crash_uneven > hiss_uneven + 0.8);
        assert!(crash_alike > 0.35 && hiss_alike < 0.15);
        // No partial stands out as a note would.
        let heard = Spectrum::of(cut(&crash, RATE, 0.3, 1.3), RATE);
        let loudest = heard.0.iter().fold(0.0f32, |m, p| m.max(*p));
        let share = db(loudest * 6.0 / heard.0.iter().sum::<f32>()) * 0.5;
        assert!(share < -10.0, "one partial has {share} dB of it");
    }

    #[test]
    fn the_squares_do_not_fold_back() {
        // The two of the cowbell alone, whose overtones are known: what is not one
        // of them came down from beyond half the rate.
        for hz in [540.0, 1_500.0] {
            let settings = format!(
                "{METAL} metal_type=0 metal_spread=0 metal_freq={hz} metal_color=8000 \
                 metal_decay=15 play=2"
            );
            for rate in RATES {
                let take = Take {
                    settings: &settings,
                    seconds: 1.1,
                    rate,
                    hits: &[(0.0, 1.0, 2.0)],
                    ..TAKE
                };
                let heard = Spectrum::of(cut(&take.left(), rate, 0.05, 1.1), rate);
                let (mut own, mut folded) = (0.0, 0.0);
                for (i, power) in heard.0.iter().enumerate() {
                    let at = i as f32 * heard.1;
                    if !(200.0..18_000.0).contains(&at) {
                        continue;
                    }
                    let near = |base: f32| {
                        let n = (at / base).round();
                        n as i32 % 2 == 1 && (at - n * base).abs() < 12.0
                    };
                    if near(hz) || near(hz * 800.0 / 540.0) {
                        own += power;
                    } else {
                        folded += power;
                    }
                }
                let share = 0.5 * db(folded / own);
                assert!(share < -42.0, "{hz} Hz at {rate}: {share} dB");
            }
        }
        // And a mode that does not fit is not there.
        let settings = "tone_type=3 tone_mix=1 tone_freq=8000 tone_decay=2 sweep=0 click=0";
        let heard = Spectrum::of(&Take { settings, ..TAKE }.left(), RATE);
        let folded = heard.band(20.0, 7_800.0) - heard.band(7_900.0, 8_100.0);
        assert!(folded < -60.0, "{folded} dB");
    }

    #[test]
    fn a_layer_is_as_loud_as_another() {
        let check = |settings: String| {
            let take = Take {
                settings: &settings,
                seconds: 0.6,
                hits: &[(0.0, 1.0, 0.5)],
                ..TAKE
            };
            let (left, right, _) = take.play();
            let off = db(loudness(&left, RATE) / 0.3);
            assert!(off.abs() < 3.6, "{settings}: {off} dB");
            assert!(peak(&left).max(peak(&right)) <= 1.5, "{settings}");
        };
        for decay in [0.3, 1.0, 5.0] {
            for hz in [45, 150, 600, 2_400] {
                for kind in 0..4 {
                    check(format!(
                        "click=0 tone_type={kind} tone_freq={hz} tone_mix=0.5 tone_decay={decay}"
                    ));
                }
            }
            for color in [800, 3_000, 9_000] {
                for filter in 0..3 {
                    check(format!(
                        "tone_level=0 click=0 noise_level=1 noise_filter={filter} \
                         noise_color={color} noise_decay={decay}"
                    ));
                }
                check(format!(
                    "tone_level=0 click=0 metal_level=1 metal_color={color} \
                     metal_decay={decay}"
                ));
            }
            for density in [0.4, 0.7, 0.9] {
                check(format!(
                    "tone_level=0 click=0 noise_level=1 density={density} grain=2 \
                     noise_decay={decay} play=2"
                ));
            }
            for kind in 2..5 {
                check(format!(
                    "tone_level=0 click=0 metal_level=1 metal_type={kind} \
                     metal_freq=1800 metal_decay={decay}"
                ));
            }
        }
    }

    /// Every key of the kit: audible, within its limits at any force and rate, in
    /// tune with itself at another sample rate, and over when it is over.
    #[test]
    fn the_whole_kit_plays() {
        let mut keys = 0;
        for Recipe {
            name,
            gate,
            settings,
        } in kit()
        {
            keys += 1;
            let hits = [(0.0, 1.0, gate)];
            let take = Take {
                settings,
                seconds: 14.0,
                hits: &hits,
                ..TAKE
            };
            let (left, right, done) = take.play();
            let loud = loudness(&left, RATE);
            assert!((0.035..0.55).contains(&loud), "{name}: {loud}");
            let top = peak(&left).max(peak(&right));
            assert!((0.4..=1.5).contains(&top), "{name}: {top}");
            assert!(done, "{name} still sounds");
            assert_eq!(peak(&left[left.len() - 4_800..]), 0.0, "{name}");
            let mean = left.iter().sum::<f32>() / left.len() as f32;
            assert!(mean.abs() < 0.001, "{name}: {mean} of DC");

            let soft = Take {
                hits: &[(0.0, 0.5, gate)],
                seconds: 5.0,
                ..take.clone()
            };
            let by = db(loudness(&soft.left(), RATE) / loud);
            assert!((-16.0..-3.0).contains(&by), "{name} at half force: {by} dB");

            // What can be heard of it is the same at another rate, low and high.
            let heard = |rate: f32| {
                let take = Take {
                    rate,
                    seconds: 0.6,
                    ..take.clone()
                };
                let power = Spectrum::of(cut(&take.left(), rate, 0.0, 0.5), rate);
                let level =
                    |low, high| power.band(low, high) - 0.5 * db(rate * power.0.len() as f32);
                [level(20.0, 2_000.0), level(2_000.0, 19_000.0)]
            };
            let (low, high) = (heard(44_100.0), heard(96_000.0));
            let louder = low[0].max(low[1]);
            for (low, high) in low.iter().zip(high) {
                let by = high - low;
                assert!(
                    by.abs() < 2.5 || *low < louder - 25.0,
                    "{name} at 96 kHz: {by} dB"
                );
            }
        }
        assert!(keys >= 61, "{keys}");
    }

    #[test]
    fn force_makes_it_louder_and_brighter() {
        for (name, highs) in [
            ("kick", 3_000.0),
            ("snare", 4_000.0),
            ("hat_closed", 12_000.0),
            ("crash", 5_000.0),
            ("conga_open", 3_000.0),
            ("tambourine", 10_000.0),
        ] {
            let hit = |force: f32| {
                let take = Take {
                    settings: recipe(name),
                    seconds: 0.5,
                    hits: &[(0.03, force, 0.1)],
                    ..TAKE
                };
                let x = take.left();
                let heard = Spectrum::of(cut(&x, RATE, 0.0, 0.09), RATE);
                let bright = heard.band(highs, 20_000.0) - heard.band(20.0, 20_000.0);
                (db(loudness(&x, RATE)), bright)
            };
            let [soft, middle, hard] = [0.3, 0.6, 1.0].map(hit);
            assert!(soft.0 < middle.0 - 6.0 && middle.0 < hard.0 - 4.0, "{name}");
            assert!(soft.1 < middle.1 + 0.5 && middle.1 < hard.1 + 0.5, "{name}");
            assert!(soft.1 < hard.1 - 1.5, "{name}: {} to {} dB", soft.1, hard.1);
        }
    }

    #[test]
    fn no_two_hits_are_the_same_but_all_are_the_same_drum() {
        for name in ["kick", "snare", "hat_closed", "conga_open", "cowbell"] {
            let hits: Vec<(f32, f32, f32)> = (0..8).map(|i| (0.6 * i as f32, 0.8, 0.1)).collect();
            let take = Take {
                settings: recipe(name),
                seconds: 4.8,
                hits: &hits,
                ..TAKE
            };
            let x = take.left();
            let hit = |i: usize| cut(&x, RATE, 0.6 * i as f32, 0.6 * i as f32 + 0.3);
            let levels: Vec<f32> = (0..8).map(|i| db(rms(hit(i)))).collect();
            let span = levels.iter().fold(f32::MIN, |m, l| m.max(*l))
                - levels.iter().fold(f32::MAX, |m, l| m.min(*l));
            assert!((0.1..3.5).contains(&span), "{name}: {span} dB");
            for i in 1..8 {
                let (a, b) = (hit(i - 1), hit(i));
                let apart: Vec<f32> = a.iter().zip(b).map(|(a, b)| a - b).collect();
                assert!(rms(&apart) > 0.01 * rms(a), "{name}, hit {i}");
            }
        }
    }

    #[test]
    fn a_blow_on_a_ringing_drum_does_not_click() {
        // A pure low tone, struck again wherever it happens to be: the old one fades
        // under the new one and nothing jumps. (Both moving at once, and the fade,
        // are up to three times the slope of one.)
        let settings = format!("{TONE} tone_freq=60 tone_decay=5");
        for at in [0.301, 0.3043, 0.3085, 0.3121] {
            let hits = [(0.0, 1.0, 0.1), (at, 1.0, 0.1)];
            let take = Take {
                settings: &settings,
                seconds: 0.5,
                hits: &hits,
                ..TAKE
            };
            let x = take.left();
            let jump = |from, to| {
                let steps = cut(&x, RATE, from, to).windows(2);
                steps.map(|x| (x[1] - x[0]).abs()).fold(0.0, f32::max)
            };
            let (still, struck) = (jump(0.1, 0.29), jump(0.295, 0.33));
            assert!(struck < 3.0 * still, "at {at}: {struck} for {still}");
        }
    }

    #[test]
    fn what_is_turned_while_it_plays_does_not_click() {
        let settings = format!("{TONE} tone_freq=90 tone_decay=8 noise_filter=0 noise_color=100");
        for (key, value) in [
            ("tone_level", 0.3),
            ("tone_freq", 130.0),
            ("tone_decay", 0.5),
            ("detune_semi", 3.0),
            ("gain", 0.4),
            ("play", 1.0),
            ("hold", 0.2),
        ] {
            let moves = [(0.3, key, value)];
            let take = Take {
                settings: &settings,
                seconds: 0.6,
                hits: &[(0.0, 1.0, 1.0)],
                moves: &moves,
                ..TAKE
            };
            let x = take.left();
            let before = roughness(cut(&x, RATE, 0.1, 0.29));
            let after = roughness(cut(&x, RATE, 0.29, 0.5));
            assert!(
                after < 0.004 + 3.0 * before,
                "{key}: {after}, {before} before"
            );
        }
    }

    #[test]
    fn a_hand_stops_it_and_a_held_one_goes_on() {
        let tone = |play: &str| {
            let settings = format!("{TONE} tone_freq=300 tone_decay=0.5 damp_time=0.05 {play}");
            let take = Take {
                settings: &settings,
                seconds: 2.0,
                hits: &[(0.0, 1.0, 0.5)],
                ..TAKE
            };
            take.left()
        };
        let level = |x: &[f32], at: f32| db(rms(cut(x, RATE, at, at + 0.02)));
        let free = tone("play=0 tone_decay=5");
        let damped = tone("play=1 tone_decay=5");
        assert!((level(&free, 0.45) - level(&damped, 0.45)).abs() < 0.1);
        assert!(level(&free, 0.56) > -20.0 && level(&damped, 0.56) < -65.0);
        let held = tone("play=2");
        assert!((level(&held, 0.01) - level(&held, 0.47)).abs() < 0.2);
        let found = ring(&held, RATE, 0.52, 0.9);
        assert!((found - 0.5).abs() < 0.02, "{found} s");
    }

    #[test]
    fn strikes_come_when_they_are_due() {
        // The clap of an 808: bursts 10 ms apart. They are found by the rise of the
        // level over 2 ms.
        let starts = |settings: &str, seconds: f32| {
            let settings = format!("{NOISE} noise_decay=0.01 noise_color=6000 {settings}");
            let x = Take {
                settings: &settings,
                seconds,
                hits: &[(0.0, 1.0, 1.0)],
                ..TAKE
            }
            .left();
            let n = 96;
            let level: Vec<f32> = x.chunks(n).map(rms).collect();
            let mut found = Vec::new();
            for i in 0..level.len() {
                let before = if i < 2 { 0.0 } else { level[i - 2] };
                let since = found.last().map_or(9, |last| i - last);
                if level[i] > 0.02 && level[i] > 2.5 * before && since > 3 {
                    found.push(i);
                }
            }
            found
                .iter()
                .map(|i| *i as f32 * n as f32 / RATE)
                .collect::<Vec<f32>>()
        };
        let even = starts("strikes=6 strike_gap=30", 0.4);
        assert_eq!(even.len(), 6, "{even:?}");
        for (i, at) in even.iter().enumerate() {
            assert!((at - 0.03 * i as f32).abs() < 0.005, "{even:?}");
        }
        let faster = starts("strikes=6 strike_gap=30 strike_rush=0.8", 0.5);
        assert_eq!(faster.len(), 6, "{faster:?}");
        assert!(faster[1] - faster[0] > 1.5 * (faster[5] - faster[4]));
        // A roll goes on for as long as it is held, and no longer.
        let roll = starts("strikes=2 strike_gap=50 play=2", 1.4);
        assert!((18..=21).contains(&roll.len()), "{roll:?}");
        assert!(roll[roll.len() - 1] < 1.04, "{roll:?}");
    }

    #[test]
    fn grains_come_as_often_as_the_density_says() {
        // Few enough to count: `20 * 2^(8.64 * density)` a second.
        let settings = format!("{NOISE} density=0.1 grain=0.3 noise_color=8000 play=2");
        let take = Take {
            settings: &settings,
            seconds: 20.0,
            hits: &[(0.0, 1.0, 30.0)],
            ..TAKE
        };
        let x = take.left();
        let level: Vec<f32> = x.chunks(48).map(peak).collect();
        let starts =
            (2..level.len()).filter(|i| level[*i] > 0.02 && level[*i] > 4.0 * level[i - 1]);
        let a_second = starts.count() as f32 / 20.0;
        assert!((25.0..42.0).contains(&a_second), "{a_second}");
    }

    /// The key comes up and goes down again within one block, long after a short
    /// sound is over: the blow is neither lost nor put off to the next block.
    #[test]
    fn a_blow_on_a_silent_drum_comes_on_time() {
        let settings = format!("{TONE} tone_freq=500 tone_decay=0.05");
        let at = |frame: usize| frame as f32 / RATE + 1e-6;
        for (up, down, length) in [(24_010, 24_020, 40), (24_010, 24_020, 4_000)] {
            let hits = [(0.0, 1.0, at(up)), (at(down), 1.0, at(length))];
            let take = Take {
                settings: &settings,
                hits: &hits,
                ..TAKE
            };
            let x = take.left();
            assert_eq!(peak(&x[23_000..down]), 0.0);
            assert!(peak(&x[down..down + 60]) > 0.3, "{length} frames long");
        }
    }

    /// What is damped or held ends with the key even if it is still swelling.
    #[test]
    fn a_key_that_comes_up_early_ends_the_swell() {
        for settings in [
            format!("{NOISE} noise_decay=0.1 attack=1 play=2"),
            format!("{NOISE} noise_decay=5 damp_time=0.1 attack=1 play=1"),
            format!("{TONE} tone_freq=300 tone_decay=0.1 attack=1 play=2"),
            format!("{METAL} metal_decay=4 damp_time=0.1 attack=1 play=1"),
            format!("{TONE} tone_freq=300 tone_decay=0.1 hold=0.3 play=2"),
        ] {
            let up = if settings.contains("hold") { 0.05 } else { 0.5 };
            let take = Take {
                settings: &settings,
                hits: &[(0.0, 1.0, up)],
                ..TAKE
            };
            let x = take.left();
            let level = |at: f32| db(rms(cut(&x, RATE, at, at + 0.03)));
            let (before, after) = (level(up - 0.03), level(up + 0.002));
            assert!(after < before + 1.0, "{settings}: {before}, {after} dB");
            let later = level(up + 0.15);
            assert!(later < before - 35.0, "{settings}: {before}, {later} dB");
        }
    }

    #[test]
    fn a_roll_ends_with_the_key() {
        // However many strikes make a round of it.
        let settings = format!("{NOISE} noise_decay=0.01 strikes=32 strike_gap=60 play=2");
        let take = Take {
            settings: &settings,
            hits: &[(0.0, 1.0, 0.31)],
            ..TAKE
        };
        let x = take.left();
        assert!(peak(cut(&x, RATE, 0.2, 0.31)) > 0.1);
        assert!(peak(cut(&x, RATE, 0.34, 1.0)) < 1e-3);
    }

    /// The colour of a high key is beyond what is heard: the filter stops there, and
    /// so must what makes up for it.
    #[test]
    fn a_noise_is_as_loud_on_a_high_key() {
        for filter in 0..3 {
            for res in [0.0, 0.5] {
                let levels = [33, 57, 81, 93, 105].map(|key| {
                    let settings = format!(
                        "{NOISE} noise_filter={filter} noise_res={res} noise_color=6000 \
                         keytrack=1 play=2"
                    );
                    let take = Take {
                        settings: &settings,
                        seconds: 0.3,
                        note: 440.0 * ((key as f32 - 69.0) / 12.0).exp2(),
                        hits: &[(0.0, 1.0, 1.0)],
                        ..TAKE
                    };
                    db(rms(&take.left()[4_800..]))
                });
                let highest = levels.iter().fold(f32::MIN, |m, l| m.max(*l));
                let lowest = levels.iter().fold(f32::MAX, |m, l| m.min(*l));
                assert!(
                    highest - lowest < 10.0,
                    "filter {filter}, {res}: {levels:?} dB"
                );
            }
        }
    }

    /// A noise that falls apart into a few grains does not burst first: those that
    /// still sound do not get louder because fewer come after them.
    #[test]
    fn turning_the_density_down_is_no_blow() {
        let settings = format!("{NOISE} noise_level=0.4 grain=30 play=2");
        let (mut before, mut after) = (0.0, 0.0);
        for seed in 0..12 {
            let take = Take {
                settings: &settings,
                seconds: 0.4,
                seed,
                hits: &[(0.0, 1.0, 1.0)],
                moves: &[(0.3, "density", 0.1)],
                ..TAKE
            };
            let x = take.left();
            before += rms(cut(&x, RATE, 0.2, 0.3)).powi(2);
            after += rms(cut(&x, RATE, 0.305, 0.325)).powi(2);
        }
        let louder = 0.5 * db(after / before);
        assert!(louder < 2.5, "{louder} dB");
    }

    /// Whatever its settings: grains, strikes, all layers.
    #[test]
    fn the_block_size_is_not_in_the_drum() {
        for settings in [
            "tone_level=0 click=0 noise_level=0.8 density=0.85 grain=20 width=1 variation=1",
            "noise_level=0.7 density=0.4 metal_level=0.5 metal_type=3 strikes=5 play=2",
            "metal_level=0.5 metal_type=0 noise_level=0.4 noise_tail=1 strikes=9 drive=0.5",
        ] {
            let play = |sizes: &[usize]| {
                let mut node = with_deterministic(5, || {
                    modules::build("percussion", 44_100.0, BLOCK).unwrap()
                });
                for word in settings.split_whitespace() {
                    let (key, value) = word.split_once('=').unwrap();
                    set(node.as_module().unwrap(), key, value.parse().unwrap());
                }
                let gate: Vec<f32> = (0..20_000)
                    .map(|i| (i % 7_001 < 4_003) as u8 as f32)
                    .collect();
                let mut out = vec![0.0; gate.len()];
                let (mut at, mut i) = (0, 0);
                while at < gate.len() {
                    let to = (at + sizes[i % sizes.len()]).min(gate.len());
                    let gate = [source(&gate[at..to])];
                    let mut inputs = Inputs::new();
                    inputs.insert(PortId::CombinedGate, &gate);
                    let mut outputs = Outputs::new();
                    outputs.insert(PortId::AudioOutput0, &mut out[at..to]);
                    node.process(&inputs, &mut outputs, to - at);
                    (at, i) = (to, i + 1);
                }
                out
            };
            let (whole, parts) = (play(&[128]), play(&[1, 16, 111, 37, 64]));
            let pairs = whole.iter().zip(&parts);
            let apart = pairs.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(apart < 0.01 * peak(&whole), "{settings}: {apart}");
        }
    }

    /// However fast the strikes come, the wave each cuts short fades out.
    #[test]
    fn a_fast_roll_does_not_crackle() {
        for gap in [3.0, 4.0, 5.0] {
            let settings = format!(
                "{TONE} tone_freq=80 tone_mix=0 sweep=0 tone_decay=2 strikes=32 \
                 strike_gap={gap} strike_rush=1"
            );
            let take = Take {
                settings: &settings,
                seconds: 0.3,
                hits: &[(0.0, 1.0, 1.0)],
                ..TAKE
            };
            let x = take.left();
            let step = x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
            assert!(step < 0.05 * peak(&x), "{gap} ms: {step} of {}", peak(&x));
        }
    }
}
