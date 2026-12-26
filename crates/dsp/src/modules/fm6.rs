//! Six sine operators that modulate each other's phase: the synthesis of the
//! Yamaha DX7, with its 32 algorithms, envelopes, level and velocity curves and
//! key scaling, so what is known about programming one holds here.
//!
//! An operator is `level * envelope * sin(2 pi (phase + what modulates it))`. At
//! level 99 a modulator swings its target's phase by two cycles, a modulation
//! index of 4 pi. Levels fall 0.75 dB a step, envelopes move in straight lines of
//! dB (a rise bends: fast while it is low), and all of that is in one unit here,
//! octaves of amplitude above the floor at -90 dB.
//!
//! What a DX7 does not do is stay clean: a bright patch played high folds its
//! sidebands back as noise that is not in tune. The operators run at twice the
//! rate here (88 to 96 kHz whatever the host's rate is), a half-band filter takes
//! out what is above the hearing range, and where a note's sidebands would still
//! reach round to it the modulation is held back just enough
//! ([`Voice::hold_back`]). Within that rate the result is exact: an operator is a
//! function of time that is looked at more often, not a filter that runs faster.
//!
//! The feedback is the exception, because it is a recursion: the DX7 feeds an
//! operator the mean of its last two samples, which keeps it from flipping at
//! every sample when the feedback is strong. The mean is of the same moments
//! here, 20 and 40 microseconds back, so it breaks into noise where a DX7 does.
//!
//! Reading a DX7 patch: rates, levels, scaling depths and curves are the same
//! numbers. The break point is the MIDI note, 17 above the DX7's number.
//! `op_level` is what a full velocity reaches, where a DX7 has it at about 100 and
//! goes 0.7 dB per step of sensitivity beyond.

mod wobble;

use self::wobble::{Settings as Wobbles, Wobble};
use super::kit::{self, DcBlocker, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const OPS: usize = 6;
/// Frames between two steps of the envelopes and of everything else that is no
/// sound. In between amplitudes move in straight lines.
pub(super) const SEGMENT: usize = 16;
/// The most samples an operator makes in a segment.
const INNER: usize = 2 * SEGMENT;

// ---------------------------------------------------------------------------
// Algorithms

/// Who modulates whom. Operators count from 0 here; a modulator always has a
/// higher number than its target, so running from the last to the first has every
/// operator's modulation ready.
struct Algorithm {
    carriers: u8,
    /// Per operator, a bit for each operator that modulates it.
    from: [u8; OPS],
    /// The operator whose output is fed back, and the one that takes it: itself,
    /// or in algorithms 4 and 6 the top of its own stack.
    feedback: (usize, usize),
    /// Per operator, everything above it, however far.
    above: [u8; OPS],
}

const fn algorithm(carriers: &[u8], links: &[(u8, u8)], feedback: (usize, usize)) -> Algorithm {
    let mut a = Algorithm {
        carriers: 0,
        from: [0; OPS],
        feedback: (feedback.0 - 1, feedback.1 - 1),
        above: [0; OPS],
    };
    let mut i = 0;
    while i < carriers.len() {
        a.carriers |= 1 << (carriers[i] - 1);
        i += 1;
    }
    i = 0;
    while i < links.len() {
        a.from[links[i].1 as usize - 1] |= 1 << (links[i].0 - 1);
        i += 1;
    }
    let mut k = OPS;
    while k > 0 {
        k -= 1;
        let mut j = k + 1;
        while j < OPS {
            if a.from[k] >> j & 1 == 1 {
                a.above[k] |= 1 << j | a.above[j];
            }
            j += 1;
        }
    }
    a
}

/// The operators whose bits are set, lowest first.
#[inline(always)]
fn bits(mut set: u8) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let lowest = set.trailing_zeros() as usize;
        set &= set.wrapping_sub(1);
        (lowest < OPS).then_some(lowest)
    })
}

/// The DX7's algorithms 1 to 32: the operators that sound, the pairs of
/// modulator and target, and the feedback.
const ALGORITHMS: [Algorithm; 32] = [
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 4), (6, 5)], (6, 6)),
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 4), (6, 5)], (2, 2)),
    algorithm(&[1, 4], &[(2, 1), (3, 2), (5, 4), (6, 5)], (6, 6)),
    algorithm(&[1, 4], &[(2, 1), (3, 2), (5, 4), (6, 5)], (4, 6)),
    algorithm(&[1, 3, 5], &[(2, 1), (4, 3), (6, 5)], (6, 6)),
    algorithm(&[1, 3, 5], &[(2, 1), (4, 3), (6, 5)], (5, 6)),
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 3), (6, 5)], (6, 6)),
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 3), (6, 5)], (4, 4)),
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 3), (6, 5)], (2, 2)),
    algorithm(&[1, 4], &[(2, 1), (3, 2), (5, 4), (6, 4)], (3, 3)),
    algorithm(&[1, 4], &[(2, 1), (3, 2), (5, 4), (6, 4)], (6, 6)),
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 3), (6, 3)], (2, 2)),
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 3), (6, 3)], (6, 6)),
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 4), (6, 4)], (6, 6)),
    algorithm(&[1, 3], &[(2, 1), (4, 3), (5, 4), (6, 4)], (2, 2)),
    algorithm(&[1], &[(2, 1), (3, 1), (4, 3), (5, 1), (6, 5)], (6, 6)),
    algorithm(&[1], &[(2, 1), (3, 1), (4, 3), (5, 1), (6, 5)], (2, 2)),
    algorithm(&[1], &[(2, 1), (3, 1), (4, 1), (5, 4), (6, 5)], (3, 3)),
    algorithm(&[1, 4, 5], &[(2, 1), (3, 2), (6, 4), (6, 5)], (6, 6)),
    algorithm(&[1, 2, 4], &[(3, 1), (3, 2), (5, 4), (6, 4)], (3, 3)),
    algorithm(&[1, 2, 4, 5], &[(3, 1), (3, 2), (6, 4), (6, 5)], (3, 3)),
    algorithm(&[1, 3, 4, 5], &[(2, 1), (6, 3), (6, 4), (6, 5)], (6, 6)),
    algorithm(&[1, 2, 4, 5], &[(3, 2), (6, 4), (6, 5)], (6, 6)),
    algorithm(&[1, 2, 3, 4, 5], &[(6, 3), (6, 4), (6, 5)], (6, 6)),
    algorithm(&[1, 2, 3, 4, 5], &[(6, 4), (6, 5)], (6, 6)),
    algorithm(&[1, 2, 4], &[(3, 2), (5, 4), (6, 4)], (6, 6)),
    algorithm(&[1, 2, 4], &[(3, 2), (5, 4), (6, 4)], (3, 3)),
    algorithm(&[1, 3, 6], &[(2, 1), (4, 3), (5, 4)], (5, 5)),
    algorithm(&[1, 2, 3, 5], &[(4, 3), (6, 5)], (6, 6)),
    algorithm(&[1, 2, 3, 6], &[(4, 3), (5, 4)], (5, 5)),
    algorithm(&[1, 2, 3, 4, 5], &[(6, 5)], (6, 6)),
    algorithm(&[1, 2, 3, 4, 5, 6], &[], (6, 6)),
];

// ---------------------------------------------------------------------------
// The DX7's curves

/// What an envelope or an operator at full level is above the floor.
const TOP: f32 = 15.0;

/// A level of 0 to 99 in the DX7's own steps of 0.75 dB, 0 to 127: one a step
/// from 20 up, and faster to silence below.
fn level_steps(level: f32) -> f32 {
    const LOW: [f32; 21] = [
        0.0, 5.0, 9.0, 13.0, 17.0, 20.0, 23.0, 25.0, 27.0, 29.0, 31.0, 33.0, 35.0, 37.0, 39.0,
        41.0, 42.0, 43.0, 45.0, 46.0, 48.0,
    ];
    if level >= 20.0 {
        return 28.0 + level;
    }
    let level = level.max(0.0);
    let i = level as usize;
    LOW[i] + (level - i as f32) * (LOW[i + 1] - LOW[i])
}

/// An envelope level in octaves. The envelope has half the resolution.
fn envelope_octaves(level: f32) -> f32 {
    ((level_steps(level) as i32) & !1) as f32 * 0.125
}

/// How fast an envelope moves, in octaves of amplitude a second. `rate` is 0 to
/// 99, `scaling` what the key adds to it in the envelope's own 64 rates; four of
/// those double the speed.
fn envelope_speed(rate: f32, scaling: f32) -> f32 {
    let rate = (rate * (41.0 / 64.0)).trunc() + scaling;
    let rate = rate.max(0.0).min(63.0) * 0.25;
    let whole = rate as i32;
    let double = f32::from_bits(((whole + 127) as u32) << 23);
    0.042_057 * (1.0 + (rate - whole as f32)) * double
}

/// What a key adds to the envelopes' rates for each step of an operator's key speed.
fn up_keys(note: f32) -> f32 {
    (note * (1.0 / 3.0) - 7.0).max(0.0).min(31.0) * 0.125
}

/// How long a stage lasts that has nowhere to go because its level is the one
/// before: the DX7 waits then. (A fit to times measured on the instrument.) The key's
/// `scaling` counts as in [`envelope_speed`].
fn envelope_wait(rate: f32, scaling: f32) -> f32 {
    let rate = (rate + scaling * (64.0 / 41.0)).min(99.0);
    40.0 * (kit::exp2(-0.16 * rate) - kit::exp2(-0.16 * 99.0))
}

/// `log2(x)` for a normal positive `x`, error under 2e-6.
#[inline(always)]
fn log2(x: f32) -> f32 {
    let bits = x.max(1e-30).to_bits();
    let whole = (bits >> 23) as i32 - 127;
    let part = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000);
    let t = (part - std::f32::consts::SQRT_2) / (part + std::f32::consts::SQRT_2);
    let t2 = t * t;
    whole as f32 + 0.5 + t * (2.885_390_1 + t2 * (0.961_796_7 + t2 * 0.590_64))
}

// ---------------------------------------------------------------------------
// Settings

const ALGORITHM: usize = 1;
const FEEDBACK: usize = 2;
const MOD_DEPTH: usize = 3;
const MOD_SHIFT: usize = 4;
const EG_TIME: usize = 5;
const WIDTH: usize = 6;
const OCT: usize = 7;
const SEMI: usize = 8;
const CENTS: usize = 9;
const GAIN: usize = 10;
/// The first operator's first parameter.
const FIRST_OP: usize = 11;
const PER_OP: usize = 19;
/// What came later: the rest of a DX7's voice.
const REST: usize = FIRST_OP + OPS * PER_OP;
const TRANSPOSE: usize = REST;
const STARTS_IN_STEP: usize = REST + 1;
const FULL_TOUCH: usize = REST + 2;
const LFO_WAVE: usize = REST + 3;
const LFO_SPEED: usize = REST + 4;
const LFO_DELAY: usize = REST + 5;
const LFO_SYNC: usize = REST + 6;
const LFO_PITCH: usize = REST + 7;
const LFO_LEVEL: usize = REST + 8;
const LFO_SENSE: usize = REST + 9;
/// Four rates and four levels.
const PITCH_EG: usize = REST + 10;
const RINGS_ON: usize = REST + 18;
const TREMOLO: usize = REST + 19;

const CURVES: &[&str] = &["Linear", "Curved", "Linear, curved", "Curved, linear"];

/// The node's own parameters, then the same nineteen for each operator: its
/// number and the level it starts with. The envelope they all start with is one of
/// a struck thing that rings for some seconds.
#[rustfmt::skip]
macro_rules! params {
    ([$($own:expr,)*] [$($late:expr,)*] $(($n:literal, $level:literal))*) => {
        &[
            $($own,)*
            $(
                ParamSpec::float(
                    concat!("op", $n, "_ratio"), concat!("Op ", $n, " ratio"), 0.25, 64.0, 1.0,
                ).log(),
                ParamSpec::float(
                    concat!("op", $n, "_detune"), concat!("Op ", $n, " detune"), -50.0, 50.0, 0.0,
                ).unit("cents"),
                ParamSpec::boolean(
                    concat!("op", $n, "_fixed"), concat!("Op ", $n, " fixed pitch"), false,
                ),
                ParamSpec::float(
                    concat!("op", $n, "_hz"), concat!("Op ", $n, " fixed at"), 0.1, 10_000.0, 440.0,
                ).unit("Hz").log(),
                ParamSpec::float(
                    concat!("op", $n, "_level"), concat!("Op ", $n, " level"), 0.0, 99.0, $level,
                ).step(1.0),
                ParamSpec::float(
                    concat!("op", $n, "_vel"), concat!("Op ", $n, " velocity"), 0.0, 7.0, 2.0,
                ).step(1.0),
                ParamSpec::float(
                    concat!("op", $n, "_key_rate"), concat!("Op ", $n, " key speed"), 0.0, 7.0, 3.0,
                ).step(1.0),
                ParamSpec::int(
                    concat!("op", $n, "_key_break"), concat!("Op ", $n, " break key"), 0.0, 127.0, 60.0,
                ).unit("note"),
                ParamSpec::float(
                    concat!("op", $n, "_key_below"), concat!("Op ", $n, " level below key"), -99.0, 99.0, 0.0,
                ).step(1.0),
                ParamSpec::float(
                    concat!("op", $n, "_key_above"), concat!("Op ", $n, " level above key"), -99.0, 99.0, 0.0,
                ).step(1.0),
                ParamSpec::enumeration(
                    concat!("op", $n, "_key_curve"), concat!("Op ", $n, " key curve"), CURVES, 0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_r1"), concat!("Op ", $n, " rate 1"), 0.0, 99.0, 96.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_r2"), concat!("Op ", $n, " rate 2"), 0.0, 99.0, 35.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_r3"), concat!("Op ", $n, " rate 3"), 0.0, 99.0, 26.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_r4"), concat!("Op ", $n, " rate 4"), 0.0, 99.0, 60.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_l1"), concat!("Op ", $n, " level 1"), 0.0, 99.0, 99.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_l2"), concat!("Op ", $n, " level 2"), 0.0, 99.0, 88.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_l3"), concat!("Op ", $n, " level 3"), 0.0, 99.0, 0.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_l4"), concat!("Op ", $n, " level 4"), 0.0, 99.0, 0.0,
                ),
            )*
            $($late,)*
            $(
                ParamSpec::int(
                    concat!("op", $n, "_tremolo"), concat!("Op ", $n, " tremolo"), 0.0, 3.0, 0.0,
                ),
            )*
        ]
    };
}

/// An operator's settings.
#[derive(Clone, Copy, Default)]
struct Op {
    ratio: f32,
    detune: f32,
    fixed: bool,
    hz: f32,
    /// In the DX7's steps, 0 to 127.
    level: f32,
    vel: f32,
    key_rate: f32,
    key_break: f32,
    key_below: f32,
    key_above: f32,
    /// Whether the level goes the curved way below and above the break.
    curved: [bool; 2],
    rates: [f32; 4],
    levels: [f32; 4],
    /// How much of the tremolo it takes, 0 to 3.
    tremolo: f32,
    /// A carrier goes to its last level when the key is up, and fades from there.
    rings_on: bool,
}

impl Op {
    fn set(&mut self, field: usize, value: f32) {
        match field {
            0 => self.ratio = value,
            1 => self.detune = value,
            2 => self.fixed = value != 0.0,
            3 => self.hz = value,
            4 => self.level = level_steps(value),
            5 => self.vel = value,
            6 => self.key_rate = value,
            7 => self.key_break = value,
            8 => self.key_below = value,
            9 => self.key_above = value,
            10 => {
                self.curved = match value as i32 {
                    0 => [false, false],
                    1 => [true, true],
                    2 => [false, true],
                    _ => [true, false],
                }
            }
            11..=14 => self.rates[field - 11] = value,
            15..=18 => self.levels[field - 15] = envelope_octaves(value),
            _ => {}
        }
    }

    /// What the key does to the level, in steps of 0.75 dB. Depth 99 is 24 dB an
    /// octave in a straight line; the curve is 6 dB after two octaves, 25 after
    /// four. (The DX7 moves in groups of three keys; there is no reason to keep
    /// its stairs.)
    fn key_steps(&self, note: f32) -> f32 {
        let away = note - self.key_break;
        let (depth, curved) = if away < 0.0 {
            (self.key_below, self.curved[0])
        } else {
            (self.key_above, self.curved[1])
        };
        if depth == 0.0 {
            return 0.0;
        }
        let group = away.abs() * (1.0 / 3.0);
        let steps = if curved {
            // The DX7's table within a step: exponential for six octaves, then
            // straight on.
            let near = group.min(24.0);
            1.9 * (kit::exp2(near * 0.25) - 1.0) + 0.3 * near + 16.0 * (group - near)
        } else {
            group * 7.95
        };
        steps * depth * (1.0 / 99.0)
    }
}

// ---------------------------------------------------------------------------
// Envelopes

/// Where an operator's envelope is. Its level includes the operator's own, its
/// velocity and its key scaling, as in the DX7: the floor cuts all of it.
#[derive(Clone, Copy)]
struct Envelope {
    /// Octaves above the floor, 0 to 15.
    level: f32,
    /// 0 to 2 run to the first three levels, `HELD` stays at the third, `RELEASE`
    /// runs to the fourth.
    stage: usize,
    /// Seconds this stage still waits.
    wait: f32,
}

const HELD: usize = 3;
const RELEASE: usize = 4;
const DONE: usize = 5;

impl Envelope {
    const IDLE: Envelope = Envelope {
        level: 0.0,
        stage: DONE,
        wait: 0.0,
    };

    /// Where the stage goes, given the operator's `offset`.
    fn target(stage: usize, op: &Op, offset: f32, carrier: bool) -> f32 {
        let at = match stage {
            0..=2 => op.levels[stage],
            HELD => op.levels[2],
            // The DX7 holds a carrier's last level for ever once the key is up. A
            // voice has to end, so here it is only where the note begins, or it
            // rings on for some seconds.
            RELEASE if carrier && !op.rings_on => return 0.0,
            DONE if carrier => return 0.0,
            _ => op.levels[3],
        };
        (at + offset).max(0.0).min(TOP + 2.0)
    }

    fn enter(&mut self, stage: usize, op: &Op, offset: f32, scaling: f32, carrier: bool) {
        self.stage = stage;
        self.wait = 0.0;
        if stage < HELD {
            let target = Self::target(stage, op, offset, carrier);
            let delayed = stage == 0 && op.levels[0] == 0.0;
            if delayed || (target - self.level).abs() < 1e-3 {
                self.wait =
                    envelope_wait(op.rates[stage], scaling) * if delayed { 0.05 } else { 1.0 };
            }
        }
    }

    /// Moves on by `time` seconds.
    fn advance(&mut self, time: f32, op: &Op, offset: f32, scaling: f32, carrier: bool) {
        // The least a carrier's release falls a second: 20 seconds to silence.
        const SLOWEST: f32 = TOP / 20.0;
        let mut left = time;
        // One turn a stage at most; a step is shorter than any stage worth having.
        for _ in 0..4 {
            let target = Self::target(self.stage, op, offset, carrier);
            if self.stage == DONE && carrier && op.rings_on {
                self.level = (self.level - TOP / 8.0 * left).max(0.0);
                return;
            }
            if self.stage == HELD || self.stage == DONE {
                // It is there already, unless the level was turned while held.
                let missing = target - self.level;
                self.level = if missing.abs() < 1e-3 {
                    target
                } else {
                    self.level + missing * (1.0 - kit::exp2(-360.0 * left))
                };
                return;
            }
            if self.wait > 0.0 {
                self.level = target;
                self.wait -= left;
                if self.wait > 0.0 {
                    return;
                }
                left = -self.wait;
            } else {
                let releases = self.stage == RELEASE;
                let rate = op.rates[if releases { 3 } else { self.stage }];
                let mut speed = envelope_speed(rate, scaling);
                if releases && carrier {
                    speed = speed.max(SLOWEST);
                }
                let after = if target > self.level {
                    // A rise starts at -50 dB at once and aims beyond the top.
                    const AIM: f32 = 16.5;
                    let from = AIM - self.level.max(6.7).min(target);
                    AIM - from * kit::exp2(-std::f32::consts::LOG2_E * speed * left)
                } else {
                    self.level - speed * left
                };
                if (after < target) == (self.level < target) && after != target {
                    self.level = after;
                    return;
                }
                let way = (after - self.level).abs();
                left *= if way > 0.0 {
                    1.0 - ((target - self.level).abs() / way).min(1.0)
                } else {
                    1.0
                };
                self.level = target;
            }
            self.enter(self.stage + 1, op, offset, scaling, carrier);
        }
    }
}

// ---------------------------------------------------------------------------
// From twice the rate to the host's

/// Taps on each side of the half-band filter's centre that are not zero.
pub(super) const TAPS: usize = 16;
const PAST: usize = 2 * TAPS - 1;

/// Halves the rate: a windowed half-band FIR, flat to 20 kHz at 48 kHz and 80 dB
/// down where something would fold back below that. It is linear in phase and
/// falls silent by itself.
#[derive(Clone)]
pub(super) struct Decimator {
    even: [f32; PAST + SEGMENT],
    odd: [f32; PAST + SEGMENT],
}

/// The filter's odd taps, from the centre outwards.
pub(super) fn halfband() -> [f32; TAPS] {
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..40 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    };
    let taps: [f64; TAPS] = std::array::from_fn(|i| {
        let at = (2 * i + 1) as f64;
        let window = bessel(8.0 * (1.0 - (at / (2 * TAPS) as f64).powi(2)).sqrt()) / bessel(8.0);
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        sign * window / (std::f64::consts::PI * at)
    });
    // With the centre's half, 1 for what does not move.
    let sum: f64 = taps.iter().sum();
    taps.map(|t| (0.25 * t / sum) as f32)
}

impl Decimator {
    pub(super) fn new() -> Decimator {
        Decimator {
            even: [0.0; PAST + SEGMENT],
            odd: [0.0; PAST + SEGMENT],
        }
    }

    pub(super) fn run(&mut self, taps: &[f32; TAPS], x: &[f32], out: &mut [f32]) {
        let n = out.len().min(SEGMENT);
        for (i, pair) in x.chunks_exact(2).take(n).enumerate() {
            self.even[PAST + i] = pair[0];
            self.odd[PAST + i] = pair[1];
        }
        // Whole segments are the rule, and with a length the compiler knows the sums
        // stay in registers.
        let mut whole = [0.0; SEGMENT];
        for (part, sum) in whole.chunks_exact_mut(LANES).enumerate() {
            let mut lanes = [0.0; LANES];
            let at = part * LANES;
            // The centre is the even sample `TAPS - 1` frames back.
            for (i, lane) in lanes.iter_mut().enumerate() {
                *lane = 0.5 * self.even[TAPS + at + i];
            }
            for (i, tap) in taps.iter().enumerate() {
                let near = &self.odd[TAPS - 1 - i + at..][..LANES];
                let far = &self.odd[TAPS + i + at..][..LANES];
                for j in 0..LANES {
                    lanes[j] += tap * (near[j] + far[j]);
                }
            }
            sum.copy_from_slice(&lanes);
            if at + LANES >= n {
                break;
            }
        }
        out[..n].copy_from_slice(&whole[..n]);
        self.even.copy_within(n..n + PAST, 0);
        self.odd.copy_within(n..n + PAST, 0);
    }
}

// ---------------------------------------------------------------------------
// The voice

/// What moves the voice, at the start of a segment.
#[derive(Clone, Copy)]
struct Controls {
    hz: f32,
    /// The key played, whatever the node's own tuning.
    note: f32,
    depth: f32,
    feedback: f32,
    shift: f32,
    time: f32,
    width: f32,
}

/// Operators per vector register or two; the last lanes stay empty.
const LANES: usize = 8;
type Lanes = [f32; LANES];

/// A value per operator that moves in a straight line through a segment.
#[derive(Clone, Copy)]
struct Ramps {
    now: Lanes,
    to: Lanes,
    step: Lanes,
}

impl Ramps {
    const ZERO: Ramps = Ramps {
        now: [0.0; LANES],
        to: [0.0; LANES],
        step: [0.0; LANES],
    };

    /// Heads for `to` over the next samples, from where it is.
    #[inline(always)]
    fn aim(&mut self, to: &Lanes, per_sample: f32) {
        for k in 0..LANES {
            self.to[k] = to[k];
            self.step[k] = (to[k] - self.now[k]) * per_sample;
        }
    }

    /// Moves on, onto the end itself if that is where it `ended`.
    #[inline(always)]
    fn pass(&mut self, samples: f32, ended: bool) {
        if ended {
            self.now = self.to;
        } else {
            for k in 0..LANES {
                self.now[k] += self.step[k] * samples;
            }
        }
    }

    /// Whether operator `k` has nothing, now and at the segment's end.
    #[inline(always)]
    fn is_zero(&self, k: usize) -> bool {
        self.now[k] == 0.0 && self.to[k] == 0.0
    }
}

/// The same for one value.
#[derive(Clone, Copy, Default)]
struct Ramp {
    now: f32,
    to: f32,
    step: f32,
}

impl Ramp {
    #[inline(always)]
    fn aim(&mut self, to: f32, per_sample: f32) {
        self.to = to;
        self.step = (to - self.now) * per_sample;
    }

    #[inline(always)]
    fn pass(&mut self, samples: f32, ended: bool) {
        self.now = if ended {
            self.to
        } else {
            self.now + self.step * samples
        };
    }
}

struct Voice {
    /// Seconds a frame.
    frame: f32,
    /// Samples the operators make a frame: 2, or 1 if the host runs that fast.
    inner: usize,
    /// Cycles a sample of the operators at 1 Hz.
    cycle: f32,
    /// How far back the feedback looks, in samples: a DX7's one sample.
    lag: usize,
    /// The highest frequency that does not come back into the hearing range.
    top: f32,
    /// How far sidebands may reach by the estimate of [`Voice::hold_back`].
    reach: f32,
    /// How much of the way a setting goes in a segment.
    glide: f32,

    ops: [Op; OPS],
    algorithm: usize,
    /// The algorithm to change to once the sound is down, and how far down it is.
    next: usize,
    duck: f32,
    /// What makes the carriers' sum as loud as one alone, and whether settings
    /// moved it.
    norm: f32,
    settled: bool,
    /// The carriers' gains on each side at `norm` and `width`.
    places: [Lanes; 2],
    width: f32,
    /// The next segment is a note's first: settings jump to where they are.
    fresh: bool,

    /// The velocity's place on its curve, 0 where an operator has its level, down to -1.
    touch: f32,
    /// The velocity at which it has it.
    full_touch: f32,
    /// The operators begin a note in step, and not wherever they are.
    in_step: bool,
    wobble: Wobble,
    /// Frames since the wobble was looked at.
    unseen: usize,
    envelopes: [Envelope; OPS],
    offsets: [f32; OPS],
    ratios: [f32; OPS],
    phases: Lanes,
    /// Cycles per cycle of the note, or per sample for a fixed pitch.
    steps: Lanes,
    amps: Ramps,
    /// What a modulator's wave is worth in its target's phase, and a carrier's on
    /// each side.
    links: Ramps,
    sides: [Ramps; 2],
    feedback: Ramp,
    /// The last samples of the operator that is fed back.
    past: [f32; PAST_LOOP],
    /// Per carrier, how much of its modulation is let through.
    held: [f32; OPS],
    /// Frames of the segment that are done.
    at: usize,
}

/// 0, 1, 2, ...
const COUNT: [f32; INNER] = {
    let mut c = [0.0; INNER];
    let mut i = 0;
    while i < INNER {
        c[i] = i as f32;
        i += 1;
    }
    c
};

/// The amplitude of a carrier at level 99: an RMS of 0.32, of which modulation and
/// decay take some.
const LOUD: f32 = 0.45;
/// How far a modulator at level 99 swings its target, in cycles.
const SWING: f32 = 2.0;
/// Over how many Hz a carrier fades that is too high to be heard.
const FADE: f32 = 6_000.0;
/// Room for the feedback's memory at any rate.
const PAST_LOOP: usize = 8;

impl Voice {
    fn new(sample_rate: f32) -> Voice {
        let inner = if sample_rate < 70_000.0 { 2 } else { 1 };
        let rate = sample_rate * inner as f32;
        Voice {
            frame: 1.0 / sample_rate,
            inner,
            cycle: 1.0 / rate,
            lag: ((rate / 48_000.0).round() as usize).clamp(1, PAST_LOOP / 2),
            reach: 0.66 * rate,
            // A slow host has less than the hearing range to keep clean.
            top: rate - (0.45 * sample_rate).min(18_000.0),
            glide: kit::time_coef(0.004, sample_rate / SEGMENT as f32),
            ops: [Op::default(); OPS],
            algorithm: 0,
            next: 0,
            duck: 1.0,
            norm: 1.0,
            settled: false,
            places: [[0.0; LANES]; 2],
            width: 0.0,
            fresh: true,
            touch: 0.0,
            full_touch: 1.0,
            in_step: true,
            wobble: Wobble::new(),
            unseen: 0,
            envelopes: [Envelope::IDLE; OPS],
            offsets: [0.0; OPS],
            ratios: [1.0; OPS],
            phases: [0.0; LANES],
            steps: [1.0; LANES],
            amps: Ramps::ZERO,
            links: Ramps::ZERO,
            sides: [Ramps::ZERO; 2],
            feedback: Ramp::default(),
            past: [0.0; PAST_LOOP],
            held: [1.0; OPS],
            at: SEGMENT,
        }
    }

    fn reset(&mut self) {
        self.envelopes = [Envelope::IDLE; OPS];
        self.wobble.stop();
        self.amps = Ramps::ZERO;
        self.past = [0.0; PAST_LOOP];
        // Operators that do not begin in step go on from where they are: those at whole ratios
        // stay in step for ever, the others meet differently in every note.
        if self.in_step {
            self.phases = [0.0; LANES];
        }
        self.at = SEGMENT;
        self.start_over();
    }

    /// What need not glide while nothing sounds.
    fn start_over(&mut self) {
        self.algorithm = self.next;
        self.duck = 1.0;
        self.settled = false;
        self.fresh = true;
    }

    fn is_carrier(&self, op: usize) -> bool {
        ALGORITHMS[self.algorithm].carriers >> op & 1 == 1
    }

    fn set_op(&mut self, k: usize, field: usize, value: f32) {
        let Some(op) = self.ops.get_mut(k) else {
            return;
        };
        let was = op.fixed;
        op.set(field, value);
        if op.fixed != was {
            // Another unit: nothing to glide between.
            self.ratios[k] = if op.fixed { op.hz } else { op.ratio };
        }
        self.settled = false;
    }

    /// Whether nothing comes from the voice, now and until the segment ends.
    fn is_silent(&self) -> bool {
        (0..OPS).all(|k| !self.is_carrier(k) || self.amps.is_zero(k))
    }

    /// Whether the two sides differ, or are about to.
    fn is_spread(&self) -> bool {
        self.sides[0].now != self.sides[1].now
    }

    /// Where an operator's envelope is moved to by its level, the key and the
    /// velocity, in octaves.
    fn offset(&self, op: &Op, note: f32) -> f32 {
        let level = (op.level + op.key_steps(note)).min(127.0);
        // The DX7's velocity curve: 12 dB times the sensitivity, times the touch.
        (level - 133.0) * 0.125 + 1.984 * op.vel * self.touch
    }

    fn note_on(&mut self, velocity: f32, note: f32) {
        // The DX7's table of velocities is this power within 1 %.
        let place = |velocity: f32| kit::exp2(0.313 * log2(velocity.max(1e-4)));
        let full = if self.full_touch < 1.0 {
            place(self.full_touch)
        } else {
            1.0
        };
        self.touch = place(velocity) - full;
        // Below -60 dB a note begins afresh, all operators in step. One that still
        // sounds goes on from where it is: jumping back would click.
        let carriers = (0..OPS).filter(|k| self.is_carrier(*k));
        let loudest = carriers.fold(0.0f32, |m, k| m.max(self.amps.now[k]));
        let fresh = loudest < 1e-3;
        if fresh {
            if self.in_step {
                self.phases = [0.0; LANES];
            }
            self.past = [0.0; PAST_LOOP];
            self.start_over();
        }
        self.see_wobble(1.0);
        self.wobble.note_on(fresh);
        for k in 0..OPS {
            let op = self.ops[k];
            let carrier = self.is_carrier(k);
            let offset = self.offset(&op, note);
            self.offsets[k] = offset;
            if fresh {
                self.envelopes[k].level = (op.levels[3] + offset).max(0.0);
            }
            self.envelopes[k].enter(0, &op, offset, op.key_rate * up_keys(note), carrier);
        }
        self.at = SEGMENT;
    }

    /// Brings what moves the voice up to now.
    fn see_wobble(&mut self, faster: f32) {
        let frames = std::mem::take(&mut self.unseen);
        self.wobble.pass(frames as f32 * self.frame, faster);
    }

    fn note_off(&mut self) {
        self.wobble.note_off();
        for k in 0..OPS {
            if self.envelopes[k].stage < RELEASE {
                self.envelopes[k].stage = RELEASE;
                self.envelopes[k].wait = 0.0;
            }
        }
        self.at = SEGMENT;
    }

    /// Works out where everything goes in the next [`SEGMENT`] frames.
    fn begin_segment(&mut self, c: &Controls) {
        let per_sample = 1.0 / (SEGMENT * self.inner) as f32;
        let fresh = std::mem::replace(&mut self.fresh, false);
        let glide = if fresh { 1.0 } else { self.glide };

        // Another algorithm is another set of wires: the sound goes down for a
        // moment, they change, it comes back.
        if self.next != self.algorithm && self.duck <= 0.0 {
            self.algorithm = self.next;
            self.settled = false;
        }
        let stay = self.next == self.algorithm;
        let rewired = !self.settled && self.duck <= 0.0;
        let level = self.duck + if stay { 1.0 / 12.0 } else { -1.0 / 12.0 };
        self.duck = level.max(0.0).min(1.0);

        // Detuning is in cents at middle C and gets smaller up the keyboard, as a
        // DX7's does, so the beating does not double with every octave.
        let spread = kit::exp2(((c.note - 60.0) * (-0.4 / 12.0)).max(-3.0).min(3.0)) / 1200.0;
        let time = SEGMENT as f32 * self.frame / c.time;
        self.see_wobble(1.0 / c.time);
        let bent = self.wobble.now();
        let up_keys = up_keys(c.note);
        let mut levels = [0.0; LANES];
        let mut bends = [0.0; LANES];
        let mut steps = [0.0; LANES];
        let mut pitches = [0.0; LANES];
        for k in 0..OPS {
            let op = &self.ops[k];
            if op.level == 0.0 && self.amps.is_zero(k) {
                // Its envelope waits where it is until there is something to hear.
                self.envelopes[k].level = 0.0;
                continue;
            }
            let carrier = self.is_carrier(k);
            let target = self.offset(op, c.note);
            let missing = target - self.offsets[k];
            let moved = if missing.abs() < 1e-4 {
                missing
            } else {
                missing * glide
            };
            self.offsets[k] += moved;
            let envelope = &mut self.envelopes[k];
            // What lies on the floor stays there: how far under it the sum would be
            // is not known, and it may well have ended.
            if envelope.level > 0.0 {
                envelope.level = (envelope.level + moved).max(0.0).min(TOP + 2.0);
            }
            let scaling = op.key_rate * up_keys;
            envelope.advance(time, op, self.offsets[k], scaling, carrier);
            levels[k] = (envelope.level - wobble::dip(bent.level, op.tremolo)).max(0.0);

            let target = if op.fixed { op.hz } else { op.ratio };
            let missing = target - self.ratios[k];
            self.ratios[k] = if missing.abs() < 1e-5 * target {
                target
            } else {
                self.ratios[k] + missing * glide
            };
            let detune = op.detune * if op.fixed { 1.0 / 1200.0 } else { spread };
            bends[k] = detune + if carrier { 0.0 } else { c.shift * (1.0 / 12.0) };
            if !op.fixed {
                bends[k] += bent.pitch;
            }
            steps[k] = self.ratios[k] * if op.fixed { self.cycle } else { 1.0 };
            pitches[k] = self.ratios[k] * if op.fixed { 1.0 } else { c.hz };
        }
        for k in 0..LANES {
            // An octave above the floor is 1 here: the floor itself is silence.
            levels[k] = (kit::exp2(levels[k]) - 1.0) * (1.0 / 32_767.0);
            let bend = kit::exp2(bends[k]);
            self.steps[k] = steps[k] * bend;
            pitches[k] *= bend;
        }
        self.amps.aim(&levels, per_sample);

        // Up to 1 it opens in a straight line, then it doubles with every step: a
        // whole cycle at 7.
        let feedback = if c.feedback < 1.0 {
            c.feedback * (1.0 / 64.0)
        } else {
            kit::exp2(c.feedback - 7.0)
        };
        let shares = self.hold_back(&pitches, c.depth, feedback, fresh);
        self.feedback.aim(feedback, per_sample);

        if !self.settled || c.width != self.width {
            self.width = c.width;
            self.level_carriers(glide);
        }
        let mut links = [0.0; LANES];
        for k in 0..OPS {
            links[k] = SWING * c.depth * shares[k];
        }
        let mut sides = self.places.map(|side| side.map(|gain| gain * self.duck));
        for k in 0..OPS {
            if pitches[k] > self.top - FADE {
                // A carrier up there would come back itself.
                let heard = ((self.top - pitches[k]) * (1.0 / FADE)).max(0.0);
                sides[0][k] *= heard;
                sides[1][k] *= heard;
            }
        }
        if fresh || rewired {
            self.links.now = links;
            self.sides[0].now = if fresh { sides[0] } else { [0.0; LANES] };
            self.sides[1].now = if fresh { sides[1] } else { [0.0; LANES] };
        }
        self.links.aim(&links, per_sample);
        self.sides[0].aim(&sides[0], per_sample);
        self.sides[1].aim(&sides[1], per_sample);
        self.at = 0;
    }

    /// Works out how loud each carrier is on each side, on the way to where its
    /// settings have it.
    fn level_carriers(&mut self, glide: f32) {
        let norm = self.carrier_norm();
        self.norm += (norm - self.norm) * glide;
        self.settled = (norm - self.norm).abs() < 1e-4;
        let places = places(ALGORITHMS[self.algorithm].carriers);
        for k in 0..OPS {
            let place = 0.8 * self.width * places[k];
            self.places[0][k] = LOUD * self.norm * (1.0 - place).max(0.0).sqrt();
            self.places[1][k] = LOUD * self.norm * (1.0 + place).max(0.0).sqrt();
        }
    }

    /// One over how loud the carriers are together, next to the loudest alone, so
    /// an algorithm with six of them is as loud as one with one. Carriers at one
    /// pitch begin in step and add up as amplitudes at first, apart from what
    /// modulation makes of them; others add up as powers.
    fn carrier_norm(&self) -> f32 {
        const IN_STEP: f32 = 0.5;
        let level = |k: usize| kit::exp2((self.ops[k].level - 127.0) * 0.125);
        let carriers = || (0..OPS).filter(|k| self.is_carrier(*k) && self.ops[*k].level > 0.0);
        let loudest = carriers().fold(0.0f32, |m, k| m.max(level(k)));
        let mut power = 0.0;
        for i in carriers() {
            for j in carriers() {
                let (a, b) = (&self.ops[i], &self.ops[j]);
                let apart = (a.ratio / b.ratio - 1.0).abs() > 0.02;
                power += level(i) / loudest * level(j) / loudest
                    * if i == j {
                        1.0
                    } else if a.fixed || b.fixed || apart {
                        0.0
                    } else {
                        IN_STEP
                    };
            }
        }
        if power > 1.0 {
            1.0 / power.sqrt()
        } else {
            1.0
        }
    }

    /// How much of its modulation each modulator passes on: 1, but less where a
    /// carrier's sidebands would reach so high that they come back into the
    /// hearing range.
    ///
    /// Sidebands reach as far as Carson's rule has it, the frequency times the
    /// index, and a little further until they are 60 dB down. A chain multiplies
    /// that link by link. The weights are fitted to measured spectra of several
    /// hundred random pairs and chains: what comes back is mostly under -80 dB, and
    /// between -45 and -70 where this has to hold back hard.
    fn hold_back(&mut self, hz: &Lanes, depth: f32, feedback: f32, fresh: bool) -> [f32; OPS] {
        const FULL: f32 = 2.0 * std::f32::consts::TAU;
        let algorithm = &ALGORITHMS[self.algorithm];
        let mut own = [0.0; OPS];
        let mut index = [0.0; OPS];
        for k in 0..OPS {
            let amp = self.amps.now[k].max(self.amps.to[k]);
            index[k] = FULL * depth * amp;
            own[k] = hz[k];
            if k == algorithm.feedback.1 && feedback > 0.0 {
                // Fed back, an operator has harmonics of its own, up to a saw's. Past
                // that it is noise, and noise that comes back is still noise.
                let loud = self.amps.to[algorithm.feedback.0];
                let swing = std::f32::consts::TAU * feedback * loud;
                let tone = ((2.4 - swing) * 2.5).max(0.0).min(1.0);
                own[k] *= 1.0 + 3.0 * tone * swing.min(2.0).powi(4);
            }
        }
        // Mostly there is no danger, and that takes no roots to see: the cube root
        // of x is at most (x + 2) / 3.
        let is_carrier = |k: usize| algorithm.carriers >> k & 1 == 1;
        let mut most = own;
        for k in (0..OPS).rev() {
            let (slope, more) = if is_carrier(k) {
                (2.0, 1.62)
            } else {
                (1.04, 0.27)
            };
            for j in bits(algorithm.from[k]) {
                if index[j] > 0.0 {
                    most[k] += most[j] * (slope * index[j] + more);
                }
            }
        }
        let safe = (0..OPS).all(|k| !is_carrier(k) || most[k] <= self.reach);
        if safe {
            self.held = [1.0; OPS];
            return [1.0; OPS];
        }
        let mut shares = [1.0f32; OPS];
        // Each carrier's share follows from the last one: a held tone needs one
        // round a segment, a new note finds its own first.
        for _ in 0..if fresh { 10 } else { 1 } {
            shares = [1.0; OPS];
            for k in (0..OPS).filter(|k| is_carrier(*k)) {
                for j in bits(algorithm.above[k]) {
                    shares[j] = shares[j].min(self.held[k]);
                }
            }
            let mut extent = own;
            for k in (0..OPS).rev() {
                for j in bits(algorithm.from[k]) {
                    let index = index[j] * shares[j];
                    if index > 1e-4 {
                        let root = kit::exp2(log2(index) * (1.0 / 3.0));
                        let orders = if is_carrier(k) {
                            index + 3.0 * root - 0.38
                        } else {
                            0.7 * index + root - 0.38
                        };
                        extent[k] += extent[j] * orders.max(0.0);
                    }
                }
                if is_carrier(k) {
                    let (room, needs) = (self.reach - own[k], extent[k] - own[k]);
                    let fits = (room.max(0.0) / needs.max(1.0)).min(4.0);
                    self.held[k] =
                        (self.held[k].max(1e-4) * fits.sqrt() * fits.sqrt().sqrt()).min(1.0);
                }
            }
        }
        shares
    }

    /// Frames until the next segment.
    fn room(&self) -> usize {
        SEGMENT - self.at
    }

    /// Writes the next frames at the operators' own rate, one per value of `hz` (no
    /// more than [`room`](Voice::room)). The right side is left out if it is not
    /// wanted.
    fn render(&mut self, hz: &[f32], left: &mut [f32; INNER], right: Option<&mut [f32; INNER]>) {
        let frames = hz.len();
        let n = (frames * self.inner).min(INNER);
        // How far the note's own phase has come, in cycles.
        let mut turn = [0.0f32; INNER];
        let mut total = 0.0;
        let steady = hz.iter().all(|h| *h == hz[0]);
        if steady {
            let step = hz[0] * self.cycle;
            for (t, i) in turn.iter_mut().zip(&COUNT) {
                *t = step * i;
            }
            total = step * n as f32;
        } else {
            for (pair, h) in turn[..n].chunks_mut(self.inner).zip(hz) {
                for t in pair {
                    *t = total;
                    total += h * self.cycle;
                }
            }
        }

        let algorithm = &ALGORITHMS[self.algorithm];
        let mut waves = [[0.0f32; INNER]; OPS];
        let mut sounds = [false; OPS];
        let looped = self.feedback.now > 0.0 || self.feedback.to > 0.0;
        let (tail, head) = algorithm.feedback;
        for k in (0..OPS).rev() {
            if looped && k == head {
                match head - tail {
                    0 => self.looped([head], n, &turn, &mut waves),
                    1 => self.looped([head, head - 1], n, &turn, &mut waves),
                    _ => self.looped([head, head - 1, head - 2], n, &turn, &mut waves),
                }
            }
            sounds[k] = !self.amps.is_zero(k);
            if !sounds[k] || (looped && (tail..=head).contains(&k)) {
                continue;
            }
            let mut push = [0.0f32; INNER];
            for j in bits(algorithm.from[k]).filter(|j| sounds[*j]) {
                add(&mut push, &waves[j], &self.links, j, n);
            }
            let turn = if self.ops[k].fixed { &COUNT } else { &turn };
            let (phase, step) = (self.phases[k], self.steps[k]);
            let (amp, slope) = (self.amps.now[k], self.amps.step[k]);
            let wave = &mut waves[k];
            for i in 0..n {
                let at = phase + step * turn[i] + push[i];
                wave[i] = kit::sin_cycle(at) * (amp + slope * COUNT[i]);
            }
        }

        // What the feedback remembers, should it be turned up now.
        self.past.copy_within(n.min(PAST_LOOP).., 0);
        let new = n.min(PAST_LOOP);
        self.past[PAST_LOOP - new..].copy_from_slice(&waves[tail][n - new..n]);

        left.fill(0.0);
        for k in bits(algorithm.carriers).filter(|k| sounds[*k]) {
            add(left, &waves[k], &self.sides[0], k, n);
        }
        if let Some(right) = right {
            right.fill(0.0);
            for k in bits(algorithm.carriers).filter(|k| sounds[*k]) {
                add(right, &waves[k], &self.sides[1], k, n);
            }
        }
        self.pass(frames, total);
    }

    /// Lets the time of `frames` go by, in which the note turned `total` cycles.
    fn pass(&mut self, frames: usize, total: f32) {
        let n = (frames * self.inner) as f32;
        self.at += frames;
        self.unseen += frames;
        let ended = self.at >= SEGMENT;
        for k in 0..OPS {
            let turned = if self.ops[k].fixed { n } else { total };
            let phase = self.phases[k] + self.steps[k] * turned;
            self.phases[k] = phase - phase as i32 as f32;
        }
        self.amps.pass(n, ended);
        self.links.pass(n, ended);
        self.sides[0].pass(n, ended);
        self.sides[1].pass(n, ended);
        self.feedback.pass(n, ended);
    }

    /// The operators in the feedback's path, first to last, a sample at a time.
    /// Nothing outside the path modulates them, in any algorithm.
    #[inline(always)]
    fn looped<const N: usize>(
        &self,
        path: [usize; N],
        n: usize,
        turn: &[f32; INNER],
        waves: &mut [[f32; INNER]; OPS],
    ) {
        let mut heard = [0.0f32; PAST_LOOP + INNER];
        heard[..PAST_LOOP].copy_from_slice(&self.past);
        let turns = path.map(|k| if self.ops[k].fixed { &COUNT } else { turn });
        let near = PAST_LOOP - self.lag;
        let far = near - self.lag;
        for i in 0..n {
            let mean = 0.5 * (heard[near + i] + heard[far + i]);
            let mut push = mean * (self.feedback.now + self.feedback.step * COUNT[i]);
            let mut wave = 0.0;
            for (at, k) in path.into_iter().enumerate() {
                let phase = self.phases[k] + self.steps[k] * turns[at][i];
                let amp = self.amps.now[k] + self.amps.step[k] * COUNT[i];
                wave = kit::sin_cycle(phase + push) * amp;
                waves[k][i] = wave;
                push = wave * (self.links.now[k] + self.links.step[k] * COUNT[i]);
            }
            heard[PAST_LOOP + i] = wave;
        }
    }
}

/// Adds operator `k`'s wave to `out`, times its place on a ramp.
#[inline(always)]
fn add(out: &mut [f32; INNER], wave: &[f32; INNER], gain: &Ramps, k: usize, n: usize) {
    let (now, step) = (gain.now[k], gain.step[k]);
    for i in 0..n.min(INNER) {
        out[i] += wave[i] * (now + step * COUNT[i]);
    }
}

/// Where the carriers stand from left to right, -1 to 1, when they are spread:
/// the first of an odd number in the middle, the others in pairs, the first pair
/// widest.
fn places(carriers: u8) -> [f32; OPS] {
    let count = carriers.count_ones() as usize;
    let (middle, pairs) = (count % 2, count / 2);
    let mut places = [0.0; OPS];
    let mut nth = 0;
    for (k, place) in places.iter_mut().enumerate() {
        if carriers >> k & 1 == 0 {
            continue;
        }
        if nth >= middle {
            let pair = (nth - middle) / 2;
            let side = if (nth - middle) % 2 == 0 { -1.0 } else { 1.0 };
            *place = side * (1.0 - pair as f32 / pairs as f32);
        }
        nth += 1;
    }
    places
}

// ---------------------------------------------------------------------------
// The module

pub struct Fm6 {
    voice: Voice,
    pitch: Pitch,
    /// The node's tuning in semitones, and its three settings.
    tuning: f32,
    detune: [f32; 3],
    /// Semitones by which another key is meant than the one that is played.
    transpose: f32,
    gate: Gate,
    feedback: Lane,
    depth: Lane,
    shift: Lane,
    time: Lane,
    width: Lane,
    gain: Lane,
    taps: [f32; TAPS],
    halves: [Decimator; 2],
    /// The two sides run apart (and not one copied to the other).
    wide: bool,
    /// A modulator that is not in tune puts a slow swing under the sound.
    blockers: [DcBlocker; 2],
    /// Frames since the operators fell silent, up to when nothing is left.
    quiet: usize,
    /// Frames after which the filters have run out.
    settle: usize,
}

impl Fm6 {
    fn tune(&mut self) {
        let [oct, semi, cents] = self.detune;
        self.tuning = 12.0 * oct + semi + 0.01 * cents;
        self.pitch.tune(self.tuning + self.transpose);
    }

    /// The settings of [`REST`].
    fn set_rest(&mut self, index: usize, value: f32) {
        let voice = &mut self.voice;
        let set: &mut Wobbles = &mut voice.wobble.set;
        match index {
            STARTS_IN_STEP => voice.in_step = value != 0.0,
            FULL_TOUCH => voice.full_touch = value,
            RINGS_ON => voice
                .ops
                .iter_mut()
                .for_each(|op| op.rings_on = value != 0.0),
            LFO_WAVE => set.wave = value as usize,
            LFO_SPEED => set.hz = wobble::speed(value),
            LFO_DELAY => set.delay = value,
            LFO_SYNC => set.sync = value != 0.0,
            LFO_PITCH => set.to_pitch = value,
            LFO_LEVEL => set.to_level = value,
            LFO_SENSE => set.sense = value,
            _ if index >= TREMOLO => {
                if let Some(op) = voice.ops.get_mut(index - TREMOLO) {
                    op.tremolo = value;
                }
            }
            _ => {
                let i = index - PITCH_EG;
                if i < 4 {
                    set.rates[i] = wobble::pitch_speed(value);
                } else {
                    set.levels[i - 4] = wobble::pitch_level(value);
                }
            }
        }
    }
}

impl VoiceModule for Fm6 {
    const SPEC: NodeSpec = NodeSpec::module(
        "fm6",
        "FM, six operators",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Mod depth"),
            modulated(PortId::ParamMod2, "Feedback"),
            modulated(PortId::ParamMod3, "Envelope time"),
            modulated(PortId::ParamMod4, "Modulator shift"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        params!([
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::int("algorithm", "Algorithm", 1.0, 32.0, 5.0),
            ParamSpec::float("feedback", "Feedback", 0.0, 7.0, 0.0).modulated_by(PortId::ParamMod2),
            ParamSpec::float("mod_depth", "Mod depth", 0.0, 2.0, 1.0)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("mod_shift", "Modulator shift", -24.0, 24.0, 0.0)
                .unit("st")
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("eg_time", "Envelope time", 0.25, 4.0, 1.0)
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.0),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0)
                .unit("cents")
                .step(1.0),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
        ] [
            ParamSpec::int("transpose", "Transpose", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::boolean("in_step", "Operators start in step", true),
            ParamSpec::float("full_touch", "Full level at velocity", 0.3, 1.0, 1.0),
            ParamSpec::enumeration("lfo_wave", "LFO wave", wobble::WAVES, 0),
            ParamSpec::int("lfo_speed", "LFO speed", 0.0, 99.0, 35.0),
            ParamSpec::int("lfo_delay", "LFO delay", 0.0, 99.0, 0.0),
            ParamSpec::boolean("lfo_sync", "LFO starts with the key", true),
            ParamSpec::int("lfo_pitch", "LFO to pitch", 0.0, 99.0, 0.0),
            ParamSpec::int("lfo_level", "LFO to level", 0.0, 99.0, 0.0),
            ParamSpec::int("lfo_sense", "Pitch sensitivity", 0.0, 7.0, 3.0),
            ParamSpec::int("pitch_r1", "Pitch rate 1", 0.0, 99.0, 99.0),
            ParamSpec::int("pitch_r2", "Pitch rate 2", 0.0, 99.0, 99.0),
            ParamSpec::int("pitch_r3", "Pitch rate 3", 0.0, 99.0, 99.0),
            ParamSpec::int("pitch_r4", "Pitch rate 4", 0.0, 99.0, 99.0),
            ParamSpec::int("pitch_l1", "Pitch level 1", 0.0, 99.0, 50.0),
            ParamSpec::int("pitch_l2", "Pitch level 2", 0.0, 99.0, 50.0),
            ParamSpec::int("pitch_l3", "Pitch level 3", 0.0, 99.0, 50.0),
            ParamSpec::int("pitch_l4", "Pitch level 4", 0.0, 99.0, 50.0),
            ParamSpec::boolean("rings_on", "Last level rings on", false),
        ] (1, 99.0)(2, 74.0)(3, 0.0)(4, 0.0)(5, 0.0)(6, 0.0)),
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Fm6 {
            voice: Voice::new(ctx.sample_rate),
            pitch: Pitch::new(ctx),
            tuning: 0.0,
            detune: [0.0; 3],
            transpose: 0.0,
            gate: Gate::default(),
            feedback: lane(FEEDBACK),
            depth: lane(MOD_DEPTH),
            shift: lane(MOD_SHIFT),
            time: lane(EG_TIME),
            width: lane(WIDTH),
            gain: lane(GAIN),
            taps: halfband(),
            halves: [Decimator::new(), Decimator::new()],
            wide: false,
            blockers: [DcBlocker::new(6.0, ctx.sample_rate); 2],
            quiet: usize::MAX,
            settle: (0.4 * ctx.sample_rate) as usize,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            ALGORITHM => self.voice.next = (value as usize).clamp(1, ALGORITHMS.len()) - 1,
            FEEDBACK => self.feedback.set(value),
            MOD_DEPTH => self.depth.set(value),
            MOD_SHIFT => self.shift.set(value),
            EG_TIME => self.time.set(value),
            WIDTH => self.width.set(value),
            OCT | SEMI | CENTS => {
                self.detune[index - OCT] = value;
                self.tune();
            }
            TRANSPOSE => {
                self.transpose = value;
                self.tune();
            }
            _ if index > TRANSPOSE => self.set_rest(index, value),
            GAIN => self.gain.set(value),
            _ if index >= FIRST_OP => {
                let (op, field) = ((index - FIRST_OP) / PER_OP, (index - FIRST_OP) % PER_OP);
                self.voice.set_op(op, field, value);
            }
            _ => {}
        }
    }

    fn runs_on(&self) -> bool {
        true
    }

    fn rest(&mut self, samples: usize) {
        self.voice.unseen += samples;
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [Some(left), Some(right)] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1])
        else {
            return;
        };
        let frames = frames.min(left.len()).min(right.len());
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let hz = self.pitch.fill(inputs, frames);
        let feedback = self.feedback.fill(inputs, frames);
        let depth = self.depth.fill(inputs, frames);
        let shift = self.shift.fill(inputs, frames);
        let time = self.time.fill(inputs, frames);
        let width = self.width.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let port = PortId::CombinedGate;
        let frames = hz.len();
        let voice = &mut self.voice;

        let mut edge = self.gate.next(inputs, port, 0, frames);
        let mut at = 0;
        while at < frames {
            let note = 69.0 + 12.0 * log2(hz[at] * (1.0 / 440.0)) - self.tuning;
            if let Some((_, turns)) = edge.filter(|(i, _)| *i == at) {
                match turns {
                    Edge::On => {
                        voice.note_on(kit::velocity(inputs, at), note);
                        self.quiet = 0;
                    }
                    Edge::Off => voice.note_off(),
                }
                edge = self.gate.next(inputs, port, at + 1, frames);
            }
            if voice.room() == 0 {
                voice.begin_segment(&Controls {
                    hz: hz[at],
                    note,
                    depth: depth[at],
                    feedback: feedback[at],
                    shift: shift[at],
                    time: time[at],
                    width: width[at],
                });
                if width[at] > 0.0 && !self.wide {
                    self.halves[1] = self.halves[0].clone();
                    self.blockers[1] = self.blockers[0];
                }
                self.wide = width[at] > 0.0 || voice.is_spread();
            }
            let end = edge.map_or(frames, |(i, _)| i);
            let n = voice.room().min(end - at);
            let (l, r) = (&mut left[at..at + n], &mut right[at..at + n]);
            let hz = &hz[at..at + n];
            at += n;

            // Without a carrier the filters run out and then there is nothing.
            if voice.is_silent() {
                self.quiet = self.quiet.saturating_add(n);
            } else {
                self.quiet = 0;
            }
            if self.quiet > self.settle {
                voice.pass(n, 0.0);
                l.fill(0.0);
                r.fill(0.0);
                if self.quiet - n <= self.settle {
                    self.halves = [Decimator::new(), Decimator::new()];
                    self.blockers.iter_mut().for_each(DcBlocker::reset);
                }
                continue;
            }

            let (mut a, mut b) = ([0.0; INNER], [0.0; INNER]);
            voice.render(hz, &mut a, self.wide.then_some(&mut b));
            let sides = [(l, &a), (r, &b)];
            for (side, (out, made)) in sides.into_iter().enumerate() {
                if side == 1 && !self.wide {
                    break;
                }
                if voice.inner == 2 {
                    self.halves[side].run(&self.taps, made, out);
                } else {
                    out.copy_from_slice(&made[..n]);
                }
                let blocker = &mut self.blockers[side];
                for x in out {
                    *x = blocker.next(*x);
                }
            }
            if !self.wide {
                right[at - n..at].copy_from_slice(&left[at - n..at]);
            }
        }
        for ((l, r), g) in left.iter_mut().zip(right).zip(gain) {
            *l *= g;
            *r *= g;
        }
    }

    fn reset(&mut self) {
        self.voice.reset();
        self.gate.reset();
        self.halves = [Decimator::new(), Decimator::new()];
        self.blockers.iter_mut().for_each(DcBlocker::reset);
        self.quiet = usize::MAX;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use std::f64::consts::TAU;

    const A3: f32 = 220.0;

    fn hz(note: f32) -> f32 {
        440.0 * ((note - 69.0) / 12.0).exp2()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.abs().max(1e-12).log10()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    /// A node by its settings' names, and what is played on it.
    struct Player {
        node: Fm6,
        rate: f32,
        hz: f32,
        velocity: f32,
        gate: f32,
    }

    const BLOCK: usize = 128;

    impl Player {
        fn new(rate: f32) -> Player {
            let mut node = Fm6::new(&Context {
                sample_rate: rate,
                block_size: BLOCK,
                seed: 1,
            });
            for (i, p) in Fm6::SPEC.params.iter().enumerate().skip(1) {
                node.set_param(i, p.default as f32);
            }
            let mut player = Player {
                node,
                rate,
                hz: A3,
                velocity: 1.0,
                gate: 0.0,
            };
            player.set("gain", 1.0);
            player
        }

        /// Every operator silent, with an envelope that is on or off.
        fn plain(rate: f32, algorithm: usize) -> Player {
            let mut player = Player::new(rate);
            player.set("algorithm", algorithm as f32);
            for n in 1..=OPS {
                for (field, value) in [("level", 0.0), ("vel", 0.0), ("key_rate", 0.0)] {
                    player.op(n, field, value);
                }
                player.envelope(n, [99, 99, 99, 99], [99, 99, 99, 0]);
            }
            player
        }

        fn set(&mut self, key: &str, value: f32) {
            let index = Fm6::SPEC.param_index(key).expect(key);
            assert_eq!(Fm6::SPEC.params[index].sanitize(value), value, "{key}");
            self.node.set_param(index, value);
        }

        fn op(&mut self, n: usize, field: &str, value: f32) {
            self.set(&format!("op{n}_{field}"), value);
        }

        fn envelope(&mut self, n: usize, rates: [u8; 4], levels: [u8; 4]) {
            for i in 0..4 {
                self.op(n, &format!("r{}", i + 1), rates[i] as f32);
                self.op(n, &format!("l{}", i + 1), levels[i] as f32);
            }
        }

        fn on(&mut self, hz: f32, velocity: f32) -> &mut Player {
            (self.gate, self.hz, self.velocity) = (1.0, hz, velocity);
            self
        }

        fn off(&mut self) -> &mut Player {
            self.gate = 0.0;
            self
        }

        fn sides(&mut self, seconds: f32) -> (Vec<f32>, Vec<f32>) {
            let (mut left, mut right) = (Vec::new(), Vec::new());
            let mut rest = (seconds * self.rate).round() as usize;
            while rest > 0 {
                let n = rest.min(BLOCK);
                rest -= n;
                let ports = [
                    (PortId::GlobalFrequency, self.hz),
                    (PortId::CombinedGate, self.gate),
                    (PortId::GlobalVelocity, self.velocity),
                ];
                let buffers = ports.map(|(port, value)| (port, vec![value; n]));
                let sources = buffers.each_ref().map(|(port, buffer)| {
                    let source = ModulationSource {
                        buffer: buffer.as_slice(),
                        amount: 1.0,
                        mod_type: ModulationType::Additive,
                        transformation: ModulationTransformation::None,
                    };
                    (*port, [source])
                });
                let mut inputs = Inputs::new();
                for (port, source) in &sources {
                    inputs.insert(*port, source);
                }
                let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut l);
                outputs.insert(PortId::AudioOutput1, &mut r);
                self.node.render(&inputs, &mut outputs, n);
                left.extend(l);
                right.extend(r);
            }
            (left, right)
        }

        fn play(&mut self, seconds: f32) -> Vec<f32> {
            self.sides(seconds).0
        }
    }

    /// The four-term Blackman-Harris window: its side lobes are 92 dB down.
    fn window(i: usize, n: usize) -> f64 {
        let t = TAU * i as f64 / n as f64;
        0.358_75 - 0.488_29 * t.cos() + 0.141_28 * (2.0 * t).cos() - 0.011_68 * (3.0 * t).cos()
    }

    /// The amplitude of the sine at `hz` in `x`.
    fn partial(x: &[f32], hz: f64, rate: f32) -> f64 {
        let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = window(i, x.len());
            let at = TAU * hz * i as f64 / rate as f64;
            re += w * *v as f64 * at.cos();
            im += w * *v as f64 * at.sin();
            sum += w;
        }
        2.0 * (re * re + im * im).sqrt() / sum
    }

    /// The power spectrum and the width of its bins in Hz.
    fn spectrum(x: &[f32], rate: f32) -> (Vec<f64>, f64) {
        let n = x.len();
        let mut bins: Vec<_> = (0..n)
            .map(|i| rustfft::num_complex::Complex::new(x[i] as f64 * window(i, n), 0.0))
            .collect();
        rustfft::FftPlanner::new()
            .plan_fft_forward(n)
            .process(&mut bins);
        let power = bins[..n / 2].iter().map(|c| c.norm_sqr()).collect();
        (power, rate as f64 / n as f64)
    }

    /// How much of the sound below 18 kHz is not in tune with `hz`, in dB.
    fn out_of_tune(x: &[f32], hz: f64, rate: f32) -> f64 {
        let (power, bin) = spectrum(x, rate);
        let (mut off, mut all) = (1e-30, 1e-30);
        for (i, p) in power.iter().enumerate() {
            let f = i as f64 * bin;
            if f < 18_000.0 {
                all += p;
                if (f - (f / hz).round() * hz).abs() > 6.0 * bin {
                    off += p;
                }
            }
        }
        10.0 * (off / all).log10()
    }

    fn centroid(x: &[f32], rate: f32) -> f64 {
        let (power, bin) = spectrum(x, rate);
        let weighed = power.iter().enumerate().map(|(i, p)| i as f64 * bin * p);
        weighed.sum::<f64>() / power.iter().sum::<f64>()
    }

    /// The Bessel function of the first kind, by its series.
    fn bessel(order: i32, x: f64) -> f64 {
        let n = order.unsigned_abs();
        let mut term = (1..=n).fold(1.0, |t, k| t * x / 2.0 / k as f64);
        let mut sum = term;
        for k in 1..80 {
            term *= -(x / 2.0).powi(2) / (k as f64 * (k + n) as f64);
            sum += term;
        }
        if order < 0 && n % 2 == 1 {
            -sum
        } else {
            sum
        }
    }

    /// The pitch in Hz over time, from one rising zero to the next, of a lone sine.
    fn pitches(x: &[f32], rate: f32) -> Vec<(f64, f64)> {
        let mut crossed = Vec::new();
        for i in 1..x.len() {
            if x[i - 1] < 0.0 && x[i] >= 0.0 {
                crossed.push(i as f64 - x[i] as f64 / (x[i] - x[i - 1]) as f64);
            }
        }
        let pair = |w: &[f64]| (w[0] / rate as f64, rate as f64 / (w[1] - w[0]));
        crossed.windows(2).map(pair).collect()
    }

    /// One carrier alone.
    fn sine(rate: f32) -> Player {
        let mut p = Player::plain(rate, 32);
        p.op(1, "level", 99.0);
        p
    }

    #[test]
    fn the_lfo_has_the_dx7s_speed_depth_and_delay() {
        for (value, hz) in [(0.0, 0.0625), (1.0, 0.125), (35.0, 5.63), (99.0, 49.26)] {
            assert!(
                (wobble::speed(value) / hz - 1.0).abs() < 0.01,
                "speed {value}"
            );
        }
        let vibrato = |delay: f32| {
            let mut p = sine(48_000.0);
            for (key, value) in [("lfo_pitch", 99.0), ("lfo_sense", 7.0), ("lfo_speed", 35.0)] {
                p.set(key, value);
            }
            p.set("lfo_delay", delay);
            let x = p.on(1_000.0, 1.0).play(1.0);
            pitches(&x, 48_000.0)
        };
        // An octave up and down, five and a half times a second, from the first moment.
        let mut all = vibrato(0.0);
        all.retain(|(t, _)| *t > 0.005);
        let (low, high) = all
            .iter()
            .fold((f64::MAX, 0.0f64), |(l, h), (_, f)| (l.min(*f), h.max(*f)));
        assert!(
            (low - 502.0).abs() < 15.0 && (high - 1_990.0).abs() < 50.0,
            "{low} {high}"
        );
        let up = all
            .windows(2)
            .filter(|w| w[0].1 < 1_000.0 && w[1].1 >= 1_000.0);
        assert!((5..=6).contains(&up.count()));
        // At 50 it waits a third of a second and opens in another.
        let bent = |from: f64, to: f64| {
            let late = vibrato(50.0);
            let of = late.iter().filter(|(t, _)| (from..to).contains(t));
            of.fold(0.0f64, |m, (_, f)| m.max((f / 1_000.0).log2().abs()))
        };
        assert!(bent(0.02, 0.31) < 0.001, "{}", bent(0.02, 0.31));
        assert!((0.1..0.9).contains(&bent(0.35, 0.5)), "{}", bent(0.35, 0.5));
        assert!(bent(0.7, 1.0) > 0.95, "{}", bent(0.7, 1.0));
    }

    #[test]
    fn the_pitch_has_an_envelope() {
        let mut p = sine(48_000.0);
        // From an octave below up to the note at 64 thirty-seconds of 21.3 seconds an octave.
        for (key, value) in [("pitch_l4", 18.0), ("pitch_r1", 60.0), ("pitch_r4", 60.0)] {
            p.set(key, value);
        }
        let x = p.on(1_000.0, 1.0).play(0.6);
        let speed = wobble::pitch_speed(60.0) as f64;
        for (t, hz) in pitches(&x, 48_000.0).into_iter().filter(|(t, _)| *t > 0.01) {
            let want = (t * speed - 1.0).min(0.0);
            let got = (hz / 1_000.0).log2();
            assert!((got - want).abs() < 0.02, "at {t}: {got}, not {want}");
        }
        assert_eq!(wobble::pitch_level(50.0), 0.0);
        assert_eq!(wobble::pitch_level(0.0), -4.0);
        assert_eq!(wobble::pitch_level(17.0), -33.0 / 32.0);
        assert_eq!(wobble::pitch_level(84.0), 34.0 / 32.0);
        assert_eq!(wobble::pitch_level(99.0), 127.0 / 32.0);
    }

    #[test]
    fn a_tremolo_takes_from_the_operators_that_feel_it() {
        let swing = |sense: f32, depth: f32| {
            let mut p = sine(48_000.0);
            p.op(1, "tremolo", sense);
            p.set("lfo_level", depth);
            let x = p.on(1_000.0, 1.0).play(0.6);
            let levels: Vec<f64> = x[4_800..].chunks(480).map(|c| db(rms(c))).collect();
            let most = levels.iter().fold(f64::MIN, |m, x| m.max(*x));
            most - levels.iter().fold(f64::MAX, |m, x| m.min(*x))
        };
        assert!(swing(0.0, 99.0) < 0.1);
        assert!(swing(3.0, 0.0) < 0.1);
        let (some, more) = (swing(1.0, 60.0), swing(3.0, 60.0));
        assert!(
            (0.5..4.0).contains(&some) && more > some + 6.0,
            "{some} {more}"
        );
        assert!(swing(3.0, 99.0) > 40.0);
    }

    /// All voices of a DX7 share an LFO: one that rested is where one is that played.
    #[test]
    fn a_free_lfo_runs_on_while_the_voice_rests() {
        let last = |rested: bool| {
            let mut p = sine(48_000.0);
            for (key, value) in [("lfo_pitch", 99.0), ("lfo_sense", 7.0), ("lfo_sync", 0.0)] {
                p.set(key, value);
            }
            if rested {
                p.node.rest(48_000 + 777);
            } else {
                p.on(500.0, 1.0).play(0.3);
                p.off().play(1.0 - 0.3 + 777.0 / 48_000.0);
            }
            let x = p.on(1_000.0, 1.0).play(0.2);
            pitches(&x, 48_000.0)
                .into_iter()
                .filter(|(t, _)| *t > 0.02)
                .collect::<Vec<_>>()
        };
        for ((_, a), (_, b)) in last(true).into_iter().zip(last(false)) {
            assert!((a / b).log2().abs() < 0.02, "{a} {b}");
        }
    }

    #[test]
    fn a_last_level_rings_on_if_it_may() {
        let after = |rings_on: f32, from: f32| {
            let mut p = sine(48_000.0);
            p.envelope(1, [99, 99, 99, 99], [99, 99, 99, 99]);
            p.set("rings_on", rings_on);
            p.on(1_000.0, 1.0).play(0.2);
            db(rms(&p.off().play(from + 0.1)[(from * 48_000.0) as usize..]))
        };
        assert!(after(0.0, 0.3) < -100.0);
        assert!(
            (-18.0..-8.0).contains(&after(1.0, 0.3)),
            "{}",
            after(1.0, 0.3)
        );
        assert!(
            (-70.0..-40.0).contains(&after(1.0, 4.0)),
            "{}",
            after(1.0, 4.0)
        );
        assert!(after(1.0, 9.0) < -100.0);
    }

    #[test]
    fn transposed_it_is_the_note_of_another_key() {
        // The key's speed and its level go with it.
        let play = |transpose: f32, hz: f32| {
            let mut p = Player::new(48_000.0);
            p.op(1, "key_above", -40.0);
            p.set("transpose", transpose);
            p.on(hz, 0.8).play(0.3)
        };
        for (a, b) in play(12.0, 440.0).into_iter().zip(play(0.0, 880.0)) {
            assert!((a - b).abs() < 1e-3, "{a} {b}");
        }
    }

    #[test]
    fn the_algorithms_are_the_dx7s() {
        // Carriers and the operator with the feedback, from the chart on its lid.
        let carriers = [
            2, 2, 2, 2, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 3, 3, 4, 4, 4, 5, 5, 3, 3, 3, 4,
            4, 5, 6,
        ];
        let feedback = [
            6, 2, 6, 6, 6, 6, 6, 4, 2, 3, 6, 2, 6, 6, 2, 6, 2, 3, 6, 3, 3, 6, 6, 6, 6, 6, 3, 5, 6,
            5, 6, 6,
        ];
        for (i, a) in ALGORITHMS.iter().enumerate() {
            assert_eq!(a.carriers.count_ones(), carriers[i], "{}", i + 1);
            assert_eq!(a.feedback.1 + 1, feedback[i], "{}", i + 1);
            let mut used = a.carriers;
            for (k, from) in a.from.iter().enumerate() {
                assert!(*from == 0 || from.trailing_zeros() as usize > k, "{i}");
                used |= from;
            }
            assert_eq!(used, 0b11_1111, "{}: an operator without a place", i + 1);
            // The feedback's loop runs down one stack, and nothing else feeds it.
            let (tail, head) = a.feedback;
            assert_eq!(a.from[head], 0);
            for k in tail..head {
                assert_eq!(a.from[k], 1 << (k + 1));
            }
        }
        assert_eq!(ALGORITHMS[0].above[2], 0b11_1000);
        assert_eq!(ALGORITHMS[17].from[0], 0b00_1110);
    }

    #[test]
    fn a_pair_has_the_spectrum_bessel_says() {
        for (note, ratio, level) in [
            (33.0, 1.0, 80.0),
            (57.0, 3.0, 88.0),
            (60.0, 14.0, 70.0),
            (69.0, 2.0, 99.0),
            (93.0, 3.0, 80.0),
        ] {
            let hz = hz(note);
            let mut p = Player::plain(48_000.0, 5);
            p.op(1, "level", 99.0);
            p.op(2, "level", level);
            p.op(2, "ratio", ratio);
            let x = p.on(hz, 1.0).play(1.0);
            let index = 2.0 * TAU * ((level as f64 - 99.0) / 8.0).exp2();
            // sin(a + I sin(b)) is the sum of J_n(I) sin(a + n b); what is below
            // zero is reflected, upside down.
            for harmonic in 1..60 {
                let f = harmonic as f64 * hz as f64;
                if f > 19_000.0 {
                    break;
                }
                let mut want = 0.0;
                for order in -60..=60 {
                    let at = 1 + order * ratio as i32;
                    if at.abs() == harmonic {
                        want += bessel(order, index) * at.signum() as f64;
                    }
                }
                // What the blocker of what does not move takes from the lowest.
                let passed = 1.0 / (1.0 + (6.0 / f).powi(2)).sqrt();
                let got = partial(&x[24_000..], f, 48_000.0) / LOUD as f64 / passed;
                assert!(
                    (want.abs() - got).abs() < 1e-3,
                    "{ratio}:1 at {hz}, index {index}, harmonic {harmonic}: {got}, not {want}"
                );
            }
        }
    }

    #[test]
    fn it_is_in_tune() {
        let cents = |p: &mut Player, base: f32, want: f64| {
            let x = p.on(base, 1.0).play(1.1);
            let rate = p.rate as f64;
            // The phase of the partial in two windows half a second apart.
            let phase = |from: usize| {
                let n = 8_192;
                let (mut re, mut im) = (0.0, 0.0);
                for i in 0..n {
                    let at = TAU * want * (from + i) as f64 / rate;
                    re += window(i, n) * x[from + i] as f64 * at.cos();
                    im -= window(i, n) * x[from + i] as f64 * at.sin();
                }
                im.atan2(re)
            };
            let apart = p.rate as usize / 2;
            let turned = phase(4_000 + apart) - phase(4_000);
            let turned = turned - (turned / TAU).round() * TAU;
            1_200.0 * (1.0 + turned / TAU * 2.0 / want).log2()
        };
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for note in [24, 45, 69, 88, 108] {
                let mut p = Player::plain(rate, 32);
                p.op(1, "level", 99.0);
                let off = cents(&mut p, hz(note as f32), hz(note as f32) as f64);
                assert!(off.abs() < 0.01, "note {note} at {rate}: {off} cents");
            }
        }
        let mut p = Player::plain(48_000.0, 32);
        p.op(1, "level", 99.0);
        p.op(1, "ratio", 1.5);
        for (key, value) in [
            ("detune_oct", 1.0),
            ("detune_semi", -7.0),
            ("detune_cents", 30.0),
        ] {
            p.set(key, value);
        }
        let want = 1.5 * hz(57.0 + 12.0 - 7.0 + 0.3) as f64;
        assert!(cents(&mut p, A3, want).abs() < 0.01);
        // An operator's own detuning holds at middle C and is less higher up; a
        // fixed one stays where it is.
        let mut p = Player::plain(48_000.0, 32);
        p.op(1, "level", 99.0);
        p.op(1, "detune", 10.0);
        assert!(cents(&mut p, hz(60.0), hz(60.1) as f64).abs() < 0.02);
        assert!(cents(&mut p, hz(90.0), hz(90.05) as f64).abs() < 0.02);
        p.op(1, "detune", 0.0);
        p.op(1, "fixed", 1.0);
        p.op(1, "hz", 300.0);
        assert!(cents(&mut p, hz(90.0), 300.0).abs() < 0.02);
    }

    #[test]
    fn feedback_goes_from_a_sine_to_a_saw_to_noise() {
        // y = sin(a + b y) has harmonics 2 J_n(n b) / (n b).
        let harmonics = |feedback: f32, f: f32| {
            let mut p = Player::plain(48_000.0, 32);
            p.op(6, "level", 99.0);
            p.set("feedback", feedback);
            let x = p.on(f, 1.0).play(1.0)[24_000..].to_vec();
            let first = partial(&x, f as f64, 48_000.0);
            let all: Vec<f64> = (2..9)
                .map(|n| partial(&x, n as f64 * f as f64, 48_000.0) / first)
                .collect();
            (all, out_of_tune(&x, f as f64, 48_000.0))
        };
        for feedback in [2.0f32, 3.0, 4.0] {
            let swing = TAU * (feedback as f64 - 7.0).exp2();
            let ideal = |n: f64| bessel(n as i32, n * swing) / n;
            let (got, noise) = harmonics(feedback, 65.4);
            for (i, got) in got.iter().enumerate() {
                let want = ideal(i as f64 + 2.0) / ideal(1.0);
                assert!(
                    (db(*got) - db(want)).abs() < 0.35,
                    "feedback {feedback}, harmonic {}: {got}, not {want}",
                    i + 2
                );
            }
            assert!(noise < -85.0, "{noise}");
        }
        // As far as it goes without breaking up it is a clean saw.
        let (saw, noise) = harmonics(5.0, 1_046.5);
        assert!(saw[0] > 0.35 && saw[6] > 0.055 && noise < -85.0, "{saw:?}");
        // At the end it is noise, as loud at any rate.
        let noise = |rate: f32| {
            let mut p = Player::plain(rate, 32);
            p.op(6, "level", 99.0);
            p.set("feedback", 7.0);
            let x = p.on(1_000.0, 1.0).play(1.0);
            assert!(out_of_tune(&x[x.len() / 2..], 1_000.0, rate) > -3.0);
            let (power, bin) = spectrum(&x[x.len() / 2..], rate);
            let low = power[..(10_000.0 / bin) as usize].iter().sum::<f64>();
            10.0 * (low / (power.len() as f64).powi(2)).log10()
        };
        let base = noise(48_000.0);
        for rate in [44_100.0, 96_000.0] {
            assert!((noise(rate) - base).abs() < 1.5, "{rate}");
        }
    }

    /// Bright patches, high up: what a DX7 folds back.
    #[test]
    fn high_notes_are_clean() {
        let mut worst = -200.0f64;
        for (algorithm, ratios, levels, feedback) in [
            (5, [1.0, 14.0, 1.0], [99.0, 75.0, 0.0], 0.0),
            (5, [1.0, 14.0, 1.0], [99.0, 99.0, 0.0], 0.0),
            (5, [1.0, 1.0, 1.0], [99.0, 99.0, 0.0], 0.0),
            (3, [1.0, 3.0, 1.0], [99.0, 85.0, 85.0], 0.0),
            (3, [1.0, 1.0, 7.0], [99.0, 99.0, 99.0], 0.0),
            (2, [1.0, 1.0, 1.0], [99.0, 90.0, 0.0], 5.5),
            (2, [1.0, 5.0, 1.0], [99.0, 80.0, 0.0], 6.0),
        ] {
            for note in [72.3, 84.2, 96.1, 105.0] {
                let mut p = Player::plain(48_000.0, algorithm);
                p.set("feedback", feedback);
                for n in 0..3 {
                    p.op(n + 1, "ratio", ratios[n]);
                    p.op(n + 1, "level", levels[n]);
                }
                let f = hz(note);
                let x = p.on(f, 1.0).play(0.7);
                let alias = out_of_tune(&x[12_000..], f as f64, 48_000.0);
                assert!(
                    alias < -42.0,
                    "algorithm {algorithm}, {ratios:?} at {levels:?}, note {note}: {alias} dB"
                );
                worst = worst.max(alias);
            }
        }
        assert!(worst > -120.0, "nothing measured");
        // A note that needs no holding back gets none.
        let mut p = Player::plain(48_000.0, 5);
        p.op(1, "level", 99.0);
        p.op(2, "level", 64.0);
        p.op(2, "ratio", 14.0);
        p.on(hz(84.0), 1.0).play(0.1);
        assert_eq!(p.node.voice.held, [1.0; OPS]);
    }

    /// The level over 4 ms windows, in dB below the most a carrier has.
    fn levels(x: &[f32], rate: f32) -> Vec<f64> {
        let n = (0.004 * rate) as usize;
        let level = |w: &[f32]| db(rms(w) * std::f64::consts::SQRT_2 / LOUD as f64);
        x.chunks_exact(n).map(level).collect()
    }

    #[test]
    fn envelopes_run_at_the_dx7s_speeds() {
        for rate in [44_100.0, 96_000.0] {
            let run = |r: [u8; 4], l: [u8; 4], out: f32, held: f32, rest: f32| {
                let mut p = Player::plain(rate, 32);
                p.op(1, "level", out);
                p.envelope(1, r, l);
                let mut x = p.on(1_000.0, 1.0).play(held);
                x.extend(p.off().play(rest));
                levels(&x, rate)
            };
            let at = |x: &[f64], seconds: f64| x[(seconds / 0.004) as usize];
            // Rate 50 falls 65 dB a second, 25 sixteen times slower, 58 two and a
            // half times faster (rates count in 64 to the DX7).
            let x = run([99, 50, 25, 58], [99, 60, 0, 0], 99.0, 1.5, 0.2);
            let slope = |a: f64, b: f64| (at(&x, a) - at(&x, b)) / (b - a);
            let fast = slope(0.1, 0.3);
            assert!((fast - 64.8).abs() < 1.0, "{fast} dB a second");
            // Level 60 is 29.4 dB down, 0.75 dB a step and the odd one rounded.
            let slow = slope(0.6, 1.4);
            assert!((slow - 4.05).abs() < 0.1, "{slow} dB a second");
            let slow = slope(1.51, 1.59);
            assert!((slow - 162.0).abs() < 5.0, "{slow} dB a second");
            // A rise from silence with rate 40: 90 % after about 0.4 s, bent.
            let x = run([40, 99, 99, 99], [99, 99, 99, 0], 99.0, 1.0, 0.1);
            let ninety = x.iter().position(|v| *v > -0.9).unwrap() as f64 * 0.004;
            assert!((ninety - 0.48).abs() < 0.06, "{ninety} s");
            assert!(
                at(&x, 0.1) > -36.0 && at(&x, 0.1) < -26.0,
                "{}",
                at(&x, 0.1)
            );
            // A stage without a way to go waits: 0.15 s at rate 50. A first level
            // of nothing delays the note, twenty times shorter.
            let x = run([99, 50, 99, 99], [99, 99, 0, 0], 99.0, 0.5, 0.0);
            assert!(at(&x, 0.13) > -1.0 && at(&x, 0.19) < -60.0);
            let x = run([25, 99, 99, 99], [0, 99, 99, 0], 99.0, 0.5, 0.0);
            assert!(at(&x, 0.1) < -80.0 && at(&x, 0.15) > -1.0);
            // The operator's level: 8 steps are 6 dB, and the low end falls faster.
            for (level, want) in [(91.0, -6.02), (51.0, -36.1), (20.0, -59.7), (5.0, -83.9)] {
                let x = run([99; 4], [99, 99, 99, 0], level, 0.1, 0.0);
                assert!(
                    (at(&x, 0.08) - want).abs() < 0.4,
                    "{level}: {}",
                    at(&x, 0.08)
                );
            }
        }
    }

    #[test]
    fn keys_and_velocities_move_levels_as_on_a_dx7() {
        // Sensitivity 7, from the DX7's own table (254 is velocity 127).
        for (velocity, table) in [
            (1.0, 254.0),
            (0.79, 238.0),
            (0.5, 206.0),
            (0.25, 166.0),
            (0.11, 126.0),
        ] {
            let mut p = Player::plain(48_000.0, 32);
            p.op(1, "level", 99.0);
            p.op(1, "vel", 7.0);
            let x = p.on(1_000.0, velocity).play(0.1);
            let got = levels(&x, 48_000.0)[20];
            let want = 7.0 * (table - 254.0) * 6.02 / 128.0;
            assert!((got - want).abs() < 0.7, "{velocity}: {got} dB, not {want}");
        }
        // Key scaling at depth 50: 8 steps of 0.75 dB a group of three keys, or
        // the DX7's curve.
        let mut op = Op {
            key_break: 60.0,
            key_below: -50.0,
            key_above: 50.0,
            ..Op::default()
        };
        assert!((op.key_steps(72.0) - 16.0).abs() < 0.3);
        assert!((op.key_steps(36.0) + 32.0).abs() < 0.5);
        op.curved = [true, true];
        op.key_above = 99.0;
        for (groups, steps) in [
            (4.0, 4.0),
            (8.0, 8.0),
            (12.0, 16.0),
            (16.0, 33.0),
            (20.0, 66.0),
            (24.0, 126.0),
        ] {
            let got = op.key_steps(60.0 + 3.0 * groups);
            assert!(
                (got - steps).abs() < 1.5,
                "{groups} groups: {got}, not {steps}"
            );
        }
        // Key speed 7 makes the top of the keyboard about 38 times as fast.
        let up = envelope_speed(30.0, 7.0 * (96.0 / 3.0 - 7.0) / 8.0) / envelope_speed(30.0, 0.0);
        assert!((up - 44.0).abs() < 5.0, "{up}");
    }

    #[test]
    fn every_algorithm_is_as_loud_from_the_bottom_to_the_top() {
        for algorithm in 1..=ALGORITHMS.len() {
            for (same, depth) in [(true, 70.0), (false, 78.0)] {
                let mut p = Player::plain(48_000.0, algorithm);
                p.set("feedback", 3.0);
                for n in 1..=OPS {
                    let carrier = ALGORITHMS[algorithm - 1].carriers >> (n - 1) & 1 == 1;
                    p.op(n, "level", if carrier { 99.0 } else { depth });
                    p.op(n, "ratio", if same { 1.0 } else { n as f32 });
                }
                for note in [24.0, 57.0, 96.0] {
                    let x = p.on(hz(note), 1.0).play(0.25);
                    p.off().play(0.05);
                    let loudest = x.chunks_exact(4_800).map(rms).fold(0.0, f64::max);
                    assert!(
                        (0.2..0.425).contains(&loudest) && peak(&x) < 1.4,
                        "algorithm {algorithm}, note {note}: RMS {loudest}, peak {}",
                        peak(&x)
                    );
                }
            }
        }
    }

    /// The most in a stretch of 5 ms above 9 kHz: what a click has and these
    /// sounds do not.
    fn click(x: &[f32]) -> f64 {
        let mut most = 0.0f64;
        // Three differences are a steep high-pass, scaled to 1 at 12 kHz.
        for w in x.windows(5) {
            let d = w[0] - 4.0 * w[1] + 6.0 * w[2] - 4.0 * w[3] + w[4];
            most = most.max(d.abs() as f64 * 0.25);
        }
        db(most)
    }

    #[test]
    fn nothing_clicks_that_changes_while_it_sounds() {
        let sounding = || {
            let mut p = Player::plain(48_000.0, 5);
            for (n, level) in [
                (1, 99.0),
                (2, 62.0),
                (3, 90.0),
                (4, 55.0),
                (5, 80.0),
                (6, 60.0),
            ] {
                p.op(n, "level", level);
            }
            p.op(3, "ratio", 2.0);
            p.on(A3, 0.8).play(0.2);
            p
        };
        let still = click(&sounding().play(0.1));
        assert!(still < -70.0, "{still}");
        for (key, value) in [
            ("algorithm", 1.0),
            ("algorithm", 32.0),
            ("feedback", 4.0),
            ("mod_depth", 0.0),
            ("mod_shift", 7.0),
            ("eg_time", 4.0),
            ("width", 1.0),
            ("detune_semi", 2.0),
            ("gain", 0.1),
            ("op1_ratio", 0.5),
            ("op1_fixed", 1.0),
            ("op1_detune", 30.0),
            ("op1_level", 0.0),
            ("op2_level", 40.0),
            ("op5_level", 0.0),
            ("op1_l3", 60.0),
            ("op1_key_above", -50.0),
            ("op1_key_break", 20.0),
            ("op1_vel", 7.0),
        ] {
            let mut p = sounding();
            p.set(key, value);
            let changed = click(&p.play(0.1));
            // (An octave's jump is a bend in the wave, not a step.)
            let most = if key == "op1_fixed" { -44.0 } else { -52.0 };
            assert!(changed < most, "{key} = {value}: {changed} dB");
        }
        // Stolen for another note, at once and after two frames of rest.
        for rest in [0.0, 2.0 / 48_000.0] {
            for velocity in [0.2, 1.0] {
                let mut p = sounding();
                let mut x = p.play(0.05);
                x.extend(p.off().play(rest));
                x.extend(p.on(hz(64.0), velocity).play(0.1));
                assert!(click(&x) < -42.0, "a new note: {} dB", click(&x));
            }
        }
        // A bend, a frequency a block.
        let mut p = sounding();
        let mut x = Vec::new();
        for i in 0..100 {
            p.hz = A3 * (0.02 * (i as f32 * 0.3).sin()).exp2();
            x.extend(p.play(BLOCK as f32 / 48_000.0));
        }
        assert!(click(&x) < -65.0, "a bend: {} dB", click(&x));
    }

    #[test]
    fn a_note_ends_and_costs_nothing_then() {
        // Even one whose last level a DX7 would hold for ever.
        let mut p = Player::new(48_000.0);
        p.envelope(1, [99, 40, 40, 50], [99, 90, 90, 80]);
        p.on(A3, 1.0).play(0.3);
        let tail = p.off().play(4.0);
        assert!(rms(&tail[..4_800]) > 0.03, "it is released, not cut");
        assert!(tail[tail.len() - 4_800..].iter().all(|x| *x == 0.0));
        // The slowest release there is.
        let mut p = Player::new(48_000.0);
        p.op(1, "r4", 0.0);
        p.on(A3, 1.0).play(0.2);
        assert!(p.off().play(22.0).ends_with(&[0.0; 100]));
    }

    #[test]
    fn turning_up_an_operator_that_has_ended_does_not_wake_it() {
        let mut p = Player::plain(48_000.0, 32);
        p.op(1, "level", 50.0);
        p.op(1, "key_below", -99.0);
        p.op(1, "key_break", 127.0);
        p.envelope(1, [99, 80, 80, 80], [99, 0, 0, 0]);
        p.on(A3, 1.0).play(1.0);
        p.op(1, "level", 99.0);
        p.op(1, "key_below", 99.0);
        assert!(p.play(0.5).iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_tilted_modulator_leaves_no_dc() {
        // Detuned by a cycle in twenty seconds, 1:1, the mean would creep up and
        // down by half the amplitude.
        let mut p = Player::plain(48_000.0, 5);
        p.op(1, "level", 99.0);
        p.op(2, "level", 78.0);
        p.op(2, "detune", 0.33);
        let x = p.on(hz(60.0), 1.0).play(8.0);
        for part in x[48_000..].chunks_exact(24_000) {
            let mean = part.iter().map(|v| *v as f64).sum::<f64>() / part.len() as f64;
            assert!(mean.abs() < 0.01, "{mean}");
        }
    }

    #[test]
    fn width_spreads_the_carriers_and_no_width_is_one_side_twice() {
        let run = |width: f32| {
            let mut p = Player::plain(48_000.0, 5);
            for (n, detune) in [(1, 0.0), (3, -6.0), (5, 6.0)] {
                p.op(n, "level", 99.0);
                p.op(n, "detune", detune);
            }
            p.set("width", width);
            p.on(A3, 1.0).sides(1.0)
        };
        let (left, right) = run(0.0);
        assert_eq!(left, right);
        let (left, right) = run(1.0);
        let apart: Vec<f32> = left.iter().zip(&right).map(|(l, r)| l - r).collect();
        assert!(rms(&apart) > 0.3 * rms(&left), "{}", rms(&apart));
        assert!((db(rms(&left)) - db(rms(&right))).abs() < 1.5);
        let alone = rms(&left);
        assert!(alone > 0.17, "the left alone is all of it: {alone}");
    }

    // -----------------------------------------------------------------------
    // Sounds

    /// An operator of a [`Sound`]: its number, ratio (or fixed pitch), level,
    /// rates, levels, velocity and key speed.
    #[derive(Clone, Copy)]
    struct Part {
        n: usize,
        pitch: f32,
        level: f32,
        rates: [u8; 4],
        levels: [u8; 4],
        vel: f32,
        key_rate: f32,
        fixed: bool,
        detune: f32,
        key: (u8, f32, f32),
    }

    const fn op(
        n: usize,
        pitch: f32,
        level: f32,
        rates: [u8; 4],
        levels: [u8; 4],
        vel: f32,
        key_rate: f32,
    ) -> Part {
        Part {
            n,
            pitch,
            level,
            rates,
            levels,
            vel,
            key_rate,
            fixed: false,
            detune: 0.0,
            key: (60, 0.0, 0.0),
        }
    }

    impl Part {
        const fn fixed(mut self) -> Part {
            self.fixed = true;
            self
        }
        const fn detuned(mut self, cents: f32) -> Part {
            self.detune = cents;
            self
        }
        /// The break key and the depths below and above it.
        const fn keyed(mut self, key: u8, below: f32, above: f32) -> Part {
            self.key = (key, below, above);
            self
        }
    }

    struct Sound {
        name: &'static str,
        algorithm: usize,
        feedback: f32,
        width: f32,
        /// A key in the middle of its range.
        note: u8,
        /// It sounds for as long as the key is down.
        held: bool,
        ops: &'static [Part],
    }

    impl Sound {
        fn player(&self) -> Player {
            let mut p = Player::new(48_000.0);
            for n in 1..=OPS {
                p.op(n, "level", 0.0);
            }
            p.set("algorithm", self.algorithm as f32);
            p.set("feedback", self.feedback);
            p.set("width", self.width);
            for o in self.ops {
                p.op(o.n, if o.fixed { "hz" } else { "ratio" }, o.pitch);
                p.op(o.n, "fixed", o.fixed as u8 as f32);
                p.op(o.n, "level", o.level);
                p.op(o.n, "vel", o.vel);
                p.op(o.n, "key_rate", o.key_rate);
                p.op(o.n, "detune", o.detune);
                p.op(o.n, "key_break", o.key.0 as f32);
                p.op(o.n, "key_below", o.key.1);
                p.op(o.n, "key_above", o.key.2);
                p.envelope(o.n, o.rates, o.levels);
            }
            p
        }
    }

    /// Sounds to start from, written for this node.
    #[rustfmt::skip]
    const SOUNDS: &[Sound] = &[
        Sound {
            name: "electric piano",
            algorithm: 5,
            feedback: 3.0,
            width: 0.5,
            note: 60,
            held: false,
            ops: &[
                op(1, 1.0, 95.0, [96, 27, 24, 64], [99, 80, 0, 0], 2.0, 3.0),
                op(2, 14.0, 64.0, [97, 55, 36, 70], [99, 72, 0, 0], 6.0, 3.0).keyed(72, 0.0, -30.0),
                op(3, 1.0, 99.0, [95, 24, 22, 60], [99, 90, 0, 0], 1.0, 3.0).detuned(-2.0),
                op(4, 1.0, 78.0, [95, 32, 22, 60], [99, 85, 0, 0], 5.0, 3.0).keyed(60, 0.0, -12.0),
                op(5, 1.0, 95.0, [95, 24, 22, 60], [99, 90, 0, 0], 1.0, 3.0).detuned(3.0),
                op(6, 1.0, 70.0, [95, 32, 22, 60], [99, 85, 0, 0], 5.0, 3.0).keyed(48, 0.0, -12.0),
            ],
        },
        Sound {
            name: "tubular bells",
            algorithm: 5,
            feedback: 0.0,
            width: 0.4,
            note: 60,
            held: false,
            ops: &[
                op(1, 2.0, 99.0, [97, 28, 24, 34], [99, 85, 0, 0], 1.0, 2.0).detuned(2.0),
                op(2, 3.565, 70.0, [97, 40, 28, 40], [99, 75, 0, 0], 4.0, 2.0),
                op(3, 2.99, 94.0, [97, 33, 27, 38], [99, 82, 0, 0], 2.0, 2.0).detuned(-2.0),
                op(4, 4.11, 68.0, [97, 45, 30, 40], [99, 70, 0, 0], 4.0, 2.0),
                op(5, 4.17, 86.0, [97, 42, 32, 42], [99, 75, 0, 0], 4.0, 2.0),
                op(6, 5.93, 78.0, [98, 60, 40, 50], [99, 50, 0, 0], 5.0, 2.0),
            ],
        },
        Sound {
            name: "marimba",
            algorithm: 5,
            feedback: 3.0,
            width: 0.0,
            note: 60,
            held: false,
            ops: &[
                op(1, 1.0, 99.0, [97, 38, 35, 50], [99, 88, 0, 0], 2.0, 5.0),
                op(2, 0.5, 62.0, [99, 68, 60, 60], [99, 30, 0, 0], 5.0, 2.0),
                op(3, 4.0, 86.0, [98, 50, 46, 60], [99, 80, 0, 0], 4.0, 5.0).keyed(72, 0.0, -15.0),
                op(5, 9.9, 82.0, [98, 64, 60, 65], [99, 60, 0, 0], 6.0, 4.0).keyed(72, 0.0, -40.0),
                op(6, 6.7, 80.0, [99, 78, 70, 70], [99, 40, 0, 0], 5.0, 3.0),
            ],
        },
        Sound {
            name: "vibraphone",
            algorithm: 5,
            feedback: 0.0,
            width: 0.3,
            note: 60,
            held: false,
            ops: &[
                op(1, 1.0, 99.0, [90, 28, 25, 50], [99, 88, 0, 0], 2.0, 2.0),
                op(3, 4.0, 80.0, [92, 40, 33, 50], [99, 80, 0, 0], 4.0, 3.0).detuned(2.0),
                op(4, 1.0, 60.0, [92, 50, 30, 50], [99, 50, 0, 0], 4.0, 2.0),
                op(5, 9.95, 72.0, [95, 56, 45, 55], [99, 60, 0, 0], 6.0, 3.0).keyed(72, 0.0, -40.0),
            ],
        },
        Sound {
            name: "slap bass",
            algorithm: 16,
            feedback: 5.5,
            width: 0.0,
            note: 36,
            held: false,
            ops: &[
                op(1, 1.0, 99.0, [98, 34, 28, 62], [99, 90, 0, 0], 1.0, 3.0),
                op(2, 1.0, 73.0, [98, 44, 30, 62], [99, 82, 0, 0], 4.0, 3.0).keyed(48, 0.0, -12.0),
                op(3, 2.0, 78.0, [99, 54, 38, 62], [99, 66, 0, 0], 5.0, 2.0).keyed(48, 0.0, -15.0),
                op(4, 5.0, 86.0, [99, 62, 45, 62], [99, 50, 0, 0], 6.0, 2.0).keyed(48, 0.0, -25.0),
                op(5, 3.0, 70.0, [99, 66, 50, 62], [99, 40, 0, 0], 6.0, 2.0).keyed(48, 0.0, -20.0),
                op(6, 11.0, 92.0, [99, 70, 60, 62], [99, 20, 0, 0], 6.0, 2.0).keyed(48, 0.0, -30.0),
            ],
        },
        Sound {
            name: "solid bass",
            algorithm: 5,
            feedback: 5.0,
            width: 0.0,
            note: 36,
            held: false,
            ops: &[
                op(1, 1.0, 99.0, [96, 26, 24, 66], [99, 93, 0, 0], 1.0, 2.0),
                op(2, 1.0, 58.0, [96, 40, 28, 66], [99, 84, 60, 0], 3.0, 2.0),
                op(3, 1.0, 93.0, [97, 30, 27, 66], [99, 90, 0, 0], 2.0, 2.0),
                op(4, 1.0, 84.0, [98, 42, 28, 66], [99, 84, 55, 0], 4.0, 2.0).keyed(48, 0.0, -15.0),
                op(5, 2.0, 80.0, [97, 36, 30, 66], [99, 86, 0, 0], 3.0, 2.0).keyed(48, 0.0, -12.0),
                op(6, 1.0, 78.0, [98, 46, 32, 66], [99, 80, 40, 0], 5.0, 2.0).keyed(48, 0.0, -15.0),
            ],
        },
        Sound {
            name: "brass",
            algorithm: 22,
            feedback: 6.0,
            width: 0.5,
            note: 60,
            held: true,
            ops: &[
                op(1, 1.0, 94.0, [66, 60, 40, 68], [99, 96, 94, 0], 1.0, 1.0).detuned(-3.0),
                op(2, 1.0, 86.0, [50, 48, 40, 68], [99, 96, 95, 0], 3.0, 1.0).keyed(60, 0.0, -16.0),
                op(3, 1.0, 99.0, [67, 60, 40, 68], [99, 96, 94, 0], 1.0, 1.0).detuned(2.0),
                op(4, 1.0, 99.0, [66, 60, 40, 68], [99, 96, 94, 0], 1.0, 1.0).detuned(-1.0),
                op(5, 1.0, 95.0, [65, 60, 40, 68], [99, 96, 94, 0], 1.0, 1.0).detuned(4.0),
                op(6, 1.0, 87.0, [47, 50, 40, 66], [99, 95, 94, 0], 3.0, 2.0).keyed(60, 6.0, -18.0),
            ],
        },
        Sound {
            name: "clavinet",
            algorithm: 3,
            feedback: 5.0,
            width: 0.0,
            note: 48,
            held: false,
            ops: &[
                op(1, 1.0, 99.0, [98, 38, 30, 74], [99, 88, 0, 0], 2.0, 3.0),
                op(2, 3.0, 80.0, [98, 38, 30, 74], [99, 88, 0, 0], 4.0, 3.0).keyed(60, 0.0, -20.0),
                op(3, 1.0, 72.0, [98, 44, 30, 74], [99, 84, 0, 0], 4.0, 3.0),
                op(4, 1.0, 94.0, [98, 42, 32, 74], [99, 84, 0, 0], 3.0, 3.0),
                op(5, 6.0, 75.0, [98, 46, 34, 74], [99, 82, 0, 0], 5.0, 3.0).keyed(60, 0.0, -25.0),
                op(6, 1.0, 74.0, [98, 46, 34, 74], [99, 82, 0, 0], 5.0, 3.0),
            ],
        },
        Sound {
            name: "harmonica",
            algorithm: 3,
            feedback: 0.0,
            width: 0.0,
            note: 72,
            held: true,
            ops: &[
                op(1, 1.0, 97.0, [68, 60, 50, 66], [99, 97, 96, 0], 1.0, 1.0),
                op(2, 1.0, 80.0, [60, 50, 50, 66], [99, 97, 96, 0], 3.0, 1.0).keyed(67, 0.0, -15.0),
                op(3, 3.0, 64.0, [58, 50, 50, 66], [99, 97, 95, 0], 3.0, 1.0).keyed(67, 0.0, -20.0),
                op(4, 2.0, 97.0, [66, 60, 50, 66], [99, 97, 96, 0], 2.0, 1.0).detuned(3.0),
                op(5, 1.0, 78.0, [60, 50, 50, 66], [99, 96, 95, 0], 3.0, 1.0).keyed(67, 0.0, -20.0),
                op(6, 5.0, 58.0, [58, 50, 50, 66], [99, 96, 95, 0], 3.0, 1.0).keyed(67, 0.0, -25.0),
            ],
        },
        Sound {
            name: "flute",
            algorithm: 16,
            feedback: 7.0,
            width: 0.0,
            note: 72,
            held: true,
            ops: &[
                op(1, 1.0, 99.0, [56, 55, 50, 62], [96, 94, 95, 0], 1.0, 1.0),
                op(2, 1.0, 61.0, [60, 50, 50, 62], [99, 95, 95, 0], 4.0, 1.0).keyed(67, 0.0, -14.0),
                op(3, 2.0, 49.0, [58, 50, 50, 62], [99, 95, 95, 0], 4.0, 1.0).keyed(67, 0.0, -14.0),
                op(5, 2600.0, 45.0, [74, 60, 60, 62], [99, 78, 76, 0], 2.0, 1.0).fixed(),
                op(6, 1830.0, 99.0, [80, 60, 60, 62], [99, 99, 99, 0], 0.0, 0.0).fixed(),
            ],
        },
        Sound {
            name: "organ",
            algorithm: 32,
            feedback: 0.0,
            width: 0.0,
            note: 60,
            held: true,
            ops: &[
                op(1, 0.5, 93.0, [92, 80, 80, 86], [99, 99, 99, 0], 0.0, 0.0),
                op(2, 1.0, 96.0, [93, 80, 80, 86], [99, 99, 99, 0], 0.0, 0.0),
                op(3, 1.5, 92.0, [93, 80, 80, 86], [99, 99, 99, 0], 0.0, 0.0),
                op(4, 2.0, 86.0, [94, 80, 80, 86], [99, 99, 99, 0], 0.0, 0.0),
                op(5, 4.0, 80.0, [94, 80, 80, 86], [99, 99, 99, 0], 0.0, 0.0).keyed(84, 0.0, -30.0),
                op(6, 3.0, 94.0, [97, 50, 46, 86], [99, 0, 0, 0], 0.0, 0.0),
            ],
        },
        Sound {
            name: "log drum",
            algorithm: 5,
            feedback: 4.0,
            width: 0.0,
            note: 48,
            held: false,
            ops: &[
                op(1, 1.0, 99.0, [98, 44, 41, 52], [99, 86, 0, 0], 2.0, 4.0),
                op(2, 0.71, 70.0, [99, 72, 60, 60], [99, 20, 0, 0], 4.0, 2.0),
                op(3, 2.65, 88.0, [98, 56, 52, 60], [99, 75, 0, 0], 4.0, 4.0),
                op(4, 1.41, 70.0, [99, 70, 60, 60], [99, 20, 0, 0], 5.0, 2.0),
                op(5, 5.2, 80.0, [99, 72, 66, 65], [99, 40, 0, 0], 6.0, 2.0).keyed(72, 0.0, -30.0),
                op(6, 3.3, 86.0, [99, 78, 70, 65], [99, 0, 0, 0], 5.0, 2.0),
            ],
        },
        Sound {
            name: "music box",
            algorithm: 5,
            feedback: 0.0,
            width: 0.3,
            note: 84,
            held: false,
            ops: &[
                op(1, 1.0, 99.0, [98, 36, 32, 44], [99, 84, 0, 0], 2.0, 3.0),
                op(2, 6.27, 60.0, [99, 58, 45, 50], [99, 60, 0, 0], 4.0, 2.0).keyed(84, 0.0, -40.0),
                op(3, 6.27, 78.0, [98, 50, 42, 50], [99, 76, 0, 0], 4.0, 2.0).keyed(84, 0.0, -30.0),
                op(5, 17.5, 66.0, [99, 66, 60, 60], [99, 50, 0, 0], 5.0, 2.0).keyed(72, 0.0, -40.0),
            ],
        },
        Sound {
            name: "synth bass",
            algorithm: 1,
            feedback: 6.0,
            width: 0.0,
            note: 36,
            held: true,
            ops: &[
                op(1, 1.0, 99.0, [99, 40, 30, 68], [99, 94, 90, 0], 1.0, 2.0),
                op(2, 1.0, 84.0, [99, 48, 40, 68], [99, 78, 66, 0], 5.0, 2.0).keyed(48, 0.0, -15.0),
                op(3, 0.5, 88.0, [99, 40, 30, 68], [99, 94, 90, 0], 1.0, 2.0),
                op(4, 1.0, 78.0, [99, 52, 40, 68], [99, 76, 60, 0], 5.0, 2.0).keyed(48, 0.0, -15.0),
                op(5, 1.0, 70.0, [99, 55, 40, 68], [99, 70, 50, 0], 4.0, 2.0).keyed(48, 0.0, -15.0),
                op(6, 1.0, 78.0, [99, 50, 40, 68], [99, 80, 70, 0], 2.0, 2.0),
            ],
        },
        Sound {
            name: "coin",
            algorithm: 5,
            feedback: 0.0,
            width: 0.0,
            note: 83,
            held: false,
            ops: &[
                op(1, 1.0, 99.0, [99, 57, 92, 80], [99, 99, 0, 0], 0.0, 0.0),
                op(2, 3.0, 64.0, [99, 60, 90, 80], [99, 90, 0, 0], 2.0, 0.0),
                op(3, 1.335, 99.0, [30, 99, 40, 60], [0, 99, 0, 0], 0.0, 0.0),
                op(4, 4.005, 64.0, [30, 99, 46, 60], [0, 99, 0, 0], 2.0, 0.0),
            ],
        },
        Sound {
            name: "explosion",
            algorithm: 5,
            feedback: 7.0,
            width: 0.4,
            note: 36,
            held: false,
            ops: &[
                op(1, 0.5, 99.0, [95, 34, 30, 38], [99, 92, 0, 0], 1.0, 0.0),
                op(2, 1.37, 76.0, [97, 46, 38, 40], [99, 70, 0, 0], 2.0, 0.0),
                op(3, 1.0, 95.0, [96, 36, 30, 38], [99, 84, 0, 0], 2.0, 0.0),
                op(4, 733.0, 90.0, [99, 40, 32, 38], [99, 80, 50, 0], 3.0, 0.0).fixed(),
                op(5, 2.6, 95.0, [97, 38, 31, 38], [99, 80, 0, 0], 2.0, 0.0),
                op(6, 1730.0, 99.0, [99, 30, 20, 38], [99, 97, 88, 0], 0.0, 0.0).fixed(),
            ],
        },
    ];

    #[test]
    fn the_sounds_behave_like_their_instruments() {
        for sound in SOUNDS {
            let name = sound.name;
            let f = hz(sound.note as f32);
            let mut p = sound.player();
            let loud = p.on(f, 1.0).play(1.0);
            let after = p.off().play(3.0);
            let soft = sound.player().on(f, 0.3).play(1.0);
            let loudest = loud.chunks_exact(4_800).map(rms).fold(0.0, f64::max);
            assert!((0.19..0.42).contains(&loudest), "{name}: RMS {loudest}");
            assert!(peak(&loud) < 1.2, "{name}: peak {}", peak(&loud));
            assert!(rms(&soft) <= 1.001 * rms(&loud), "{name}: soft is louder");
            // Harder is brighter (an organ does not care).
            let onset = 480..480 + 4_096;
            let (bright, dull) = (
                centroid(&loud[onset.clone()], 48_000.0),
                centroid(&soft[onset], 48_000.0),
            );
            assert!(
                bright >= 0.999 * dull,
                "{name}: {bright} Hz hard, {dull} Hz soft"
            );
            let fades = db(rms(&loud[40_000..]) / loudest);
            assert!(
                (fades > -4.0) == sound.held || fades > -14.0,
                "{name}: {fades} dB after a second"
            );
            assert!(
                rms(&after[96_000..]) < 1e-3 || matches!(name, "tubular bells" | "explosion"),
                "{name}: it hangs on"
            );
            // Over the keyboard it keeps its level.
            for key in [36.0, 60.0, 84.0] {
                let x = sound.player().on(hz(key), 1.0).play(0.3);
                let level = x.chunks_exact(4_800).map(rms).fold(0.0, f64::max);
                assert!(
                    (0.12..0.45).contains(&level),
                    "{name} at {key}: RMS {level}"
                );
            }
        }
    }

    /// What makes each of them that instrument.
    #[test]
    fn the_sounds_have_the_spectra_they_are_after() {
        let play = |name: &str, velocity: f32| {
            let sound = SOUNDS.iter().find(|s| s.name == name).expect(name);
            let f = hz(sound.note as f32);
            (sound.player().on(f, velocity).play(2.0), f as f64)
        };
        // The level of a partial from `from` seconds on, in dB.
        let at = |(x, f): &(Vec<f32>, f64), ratio: f64, from: f64| {
            let start = (from * 48_000.0) as usize;
            let length = (8.0 * 48_000.0 / f).max(1_500.0) as usize;
            db(partial(&x[start..start + length], ratio * f, 48_000.0))
        };

        // An electric piano's tine is there when it is struck hard and gone soon;
        // the bark under it follows the velocity.
        let (hard, soft) = (play("electric piano", 1.0), play("electric piano", 0.3));
        let tine = at(&hard, 13.0, 0.0) - at(&hard, 1.0, 0.0);
        assert!((-24.0..-10.0).contains(&tine), "tine {tine} dB");
        assert!(at(&hard, 13.0, 0.0) - at(&hard, 13.0, 0.5) > 25.0);
        assert!(at(&hard, 3.0, 0.03) - at(&soft, 3.0, 0.03) > 20.0);

        // A tube's modes 4, 5 and 6 are 2, 2.99 and 4.17 of the note that is heard
        // and not there.
        let bell = play("tubular bells", 1.0);
        assert!(at(&bell, 2.0, 0.5) - at(&bell, 1.0, 0.5) > 30.0);
        assert!((-12.0..0.0).contains(&(at(&bell, 2.99, 0.05) - at(&bell, 2.0, 0.05))));
        assert!(at(&bell, 4.17, 0.05) - at(&bell, 2.0, 0.05) > -20.0);

        // Bars are cut so that the second mode is at 4, the third near 10; the
        // higher ones die first, and a marimba long before a vibraphone.
        let (wood, metal) = (play("marimba", 1.0), play("vibraphone", 1.0));
        for bar in [&wood, &metal] {
            let second = at(bar, 4.0, 0.0) - at(bar, 1.0, 0.0);
            assert!((-20.0..-5.0).contains(&second), "{second}");
            let fade = |ratio: f64| at(bar, ratio, 0.0) - at(bar, ratio, 0.3);
            assert!(fade(4.0) > 2.0 * fade(1.0), "{} {}", fade(4.0), fade(1.0));
        }
        assert!(at(&wood, 1.0, 1.0) < -50.0 && at(&metal, 1.0, 1.0) > -25.0);

        // Brass opens after it speaks, and more the harder it is blown.
        let (hard, soft) = (play("brass", 1.0), play("brass", 0.3));
        assert!(at(&hard, 8.0, 0.3) - at(&hard, 8.0, 0.0) > 25.0);
        assert!(at(&hard, 8.0, 0.3) - at(&hard, 1.0, 0.3) > -22.0);
        assert!(at(&hard, 8.0, 0.3) - at(&soft, 8.0, 0.3) > 12.0);

        // A flute is close to a sine with an octave, and has breath.
        let flute = play("flute", 1.0);
        let second = at(&flute, 2.0, 0.5) - at(&flute, 1.0, 0.5);
        assert!((-26.0..-12.0).contains(&second), "{second}");
        let breath = out_of_tune(&flute.0[24_000..], flute.1, 48_000.0);
        assert!((-52.0..-36.0).contains(&breath), "{breath}");

        // A clavinet's string is rich and without a third: the pickup sits there.
        let clav = play("clavinet", 1.0);
        for harmonic in [2.0, 4.0, 5.0, 7.0, 8.0] {
            let level = at(&clav, harmonic, 0.02) - at(&clav, 1.0, 0.02);
            assert!(level > -14.0, "harmonic {harmonic}: {level}");
        }
        assert!(at(&clav, 3.0, 0.02) - at(&clav, 1.0, 0.02) < -14.0);

        // The bass keeps its fundamental however hard it is played.
        for name in ["solid bass", "slap bass"] {
            for velocity in [0.3, 0.7, 1.0] {
                for from in [0.0, 0.1, 0.4] {
                    let level = at(&play(name, velocity), 1.0, from);
                    assert!(level > -19.0, "{name} {velocity} {from}: {level}");
                }
            }
        }

        // The coin is two notes a fourth apart, one after the other.
        let coin = play("coin", 1.0);
        assert!(at(&coin, 1.0, 0.01) - at(&coin, 1.335, 0.01) > 40.0);
        assert!(at(&coin, 1.335, 0.15) - at(&coin, 1.0, 0.15) > 40.0);

        // The explosion is noise that gets darker.
        let boom = play("explosion", 1.0).0;
        let (first, last) = (&boom[..8_192], &boom[48_000..48_000 + 8_192]);
        assert!(centroid(first, 48_000.0) > 3.0 * centroid(last, 48_000.0));
    }

    #[test]
    fn a_slow_host_hears_it_as_loud() {
        let level = |rate: f32| {
            let mut p = Player::plain(rate, 5);
            p.op(1, "level", 99.0);
            rms(&p.on(A3, 1.0).play(0.5)[(0.1 * rate) as usize..])
        };
        let want = level(48_000.0);
        for rate in [8_000.0, 11_025.0, 22_050.0, 192_000.0] {
            let off = db(level(rate) / want);
            assert!(off.abs() < 0.5, "at {rate}: {off:.1} dB");
        }
    }
}
