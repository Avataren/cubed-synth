//! Phase distortion itself: a cosine that is read at a bent speed.
//!
//! A line counts through its cycle at an even pace. What reads the cosine goes fast through one
//! part of it and slowly through the other, or runs through early and waits: from the same cosine
//! come a saw, a square, a pulse. How far it is bent, the depth, is what a filter is elsewhere: at
//! 0 the wave is the cosine, at 1 it has all its edges. A resonance runs through the cosine
//! several times a cycle and begins anew with each, and a window that falls to nothing where the
//! cycle ends hides the jump.
//!
//! The waves, the windows and their arithmetic are those of the chip, NEC's µPD933, as Devin Acker
//! found them out for MAME, checked against recordings of a CZ-1 (Michael Rickard's, on
//! kasploosh.com): the partials up to 13 kHz are 0.06 to 0.18 dB apart in the mean, those of the
//! pulse up to 0.29 (three of its windows could not be told from the recording).
//! One thing differs from MAME: where the depth is as far up as the key allows, the resonance goes
//! through the cosine `depth / 64` times and not once more, 15.3 times on the A at 221 Hz. Below
//! that it is `(depth + 8) / 64` times; what that rests on is said where the voice does it.

use crate::modules::kit;
use cubed_simd::fast;

/// The samples of a line that are worked out together.
pub const SPAN: usize = 16;
pub type Span = [f32; SPAN];

pub const WAVES: &[&str] = &[
    "Saw",
    "Square",
    "Pulse",
    "Double sine",
    "Saw pulse",
    "Resonance",
    "Double pulse",
    "Silent",
];
pub const WINDOWS: &[&str] = &[
    "None",
    "Saw",
    "Triangle",
    "Trapezoid",
    "Pulse",
    "Double saw",
];
/// The wave that begins anew with each cycle.
pub const RESONANCE: usize = 5;

/// A wave as two ways through the cosine, added up. With `at` the place in the cycle, 0 to 1,
/// and `p` the pivot, 1 for no bend down to nearly 0, the first is `at * speed` as far as `to`,
/// and the second begins at `after`:
///
/// - `speed = by_pivot / p + even + turns`
/// - `after = pivot * p / 2 + later`
/// - the second's speed is `second_by_pivot / p + second_by_rest / (1 - p / 2)`
#[derive(Clone, Copy)]
struct Way {
    by_pivot: f32,
    even: f32,
    turns: f32,
    to: f32,
    pivot: f32,
    later: f32,
    second_by_pivot: f32,
    second_by_rest: f32,
    second_to: f32,
}

const NONE: Way = Way {
    by_pivot: 0.0,
    even: 0.0,
    turns: 0.0,
    to: 0.0,
    pivot: 0.0,
    later: 0.0,
    second_by_pivot: 0.0,
    second_by_rest: 0.0,
    second_to: 0.0,
};

/// In the order of [`WAVES`].
const WAYS: [Way; 8] = [
    // Up until the pivot, down for the rest.
    Way {
        by_pivot: 1.0,
        to: 0.5,
        pivot: 1.0,
        second_by_rest: 0.5,
        second_to: 0.5,
        ..NONE
    },
    // Up and wait, down and wait.
    Way {
        by_pivot: 1.0,
        to: 0.5,
        later: 0.5,
        second_by_pivot: 1.0,
        second_to: 0.5,
        ..NONE
    },
    // Up and down, then wait.
    Way {
        by_pivot: 1.0,
        to: 1.0,
        ..NONE
    },
    // All of it until the pivot, and all of it again in the rest.
    Way {
        by_pivot: 2.0,
        to: 1.0,
        pivot: 1.0,
        second_by_rest: 1.0,
        second_to: 1.0,
        ..NONE
    },
    // Up in half the cycle, down fast, and wait.
    Way {
        even: 1.0,
        to: 0.5,
        later: 0.5,
        second_by_pivot: 1.0,
        second_to: 0.5,
        ..NONE
    },
    Way {
        turns: 1.0,
        to: 32.0,
        ..NONE
    },
    // The double pulse is made in `twice`.
    NONE,
    NONE,
];
/// Twice a cycle a rise and a fall at once. No button of the instrument has it.
const DOUBLE_PULSE: usize = 6;

/// What a window leaves of the wave: `level + slope * at + fold * |2 at - 1|`, and `step` more
/// in the second half.
#[derive(Clone, Copy)]
struct Window {
    level: f32,
    slope: f32,
    fold: f32,
    step: f32,
}

const fn window(level: f32, slope: f32, fold: f32, step: f32) -> Window {
    Window {
        level,
        slope,
        fold,
        step,
    }
}

/// In the order of [`WINDOWS`].
const SHAPES: [Window; 6] = [
    window(1.0, 0.0, 0.0, 0.0),
    window(1.0, -1.0, 0.0, 0.0),
    window(1.0, 0.0, -1.0, 0.0),
    window(1.5, -1.0, -0.5, 0.0),
    window(0.5, -1.0, 0.5, 0.0),
    window(0.0, 2.0, 0.0, -1.0),
];

/// What a line plays: one wave a cycle, or two in turn, and the window over both.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tone {
    pub first: usize,
    pub second: usize,
    pub window: usize,
}

/// How far the wave is bent at each sample.
#[derive(Clone, Copy)]
pub struct Bend {
    /// The pivot, 1 to nearly 0.
    pub pivot: Span,
    /// How often a resonance goes through the cosine.
    pub turns: Span,
}

/// The oscillator of a line.
#[derive(Clone, Copy, Default)]
pub struct Line {
    /// Half its range is a cycle: the top bit tells the second of two waves.
    phase: u32,
    tone: Tone,
}

const CYCLE: u32 = 1 << 31;

impl Line {
    /// To the start of a cycle of the first wave.
    pub fn restart(&mut self, tone: Tone) {
        *self = Line { phase: 0, tone };
    }

    /// The next `n` samples of the wave, -0.5 to 0.5, at `step` of a cycle each. Another `tone`
    /// than before takes over where a cycle begins: all of them begin at the bottom. With
    /// `grain` it is worked out in the chip's 2048 steps a cycle and 4096 steps of level.
    pub fn render(&mut self, tone: Tone, step: f32, bend: &Bend, n: usize, grain: bool) -> Span {
        let step = (step * CYCLE as f32) as u32;
        let mut at = [0.0f32; SPAN];
        let mut turn = [0u32; SPAN];
        for i in 0..SPAN {
            let phase = self.phase.wrapping_add(step.wrapping_mul(i as u32));
            turn[i] = phase >> 31;
            at[i] = (phase & (CYCLE - 1)) as i32 as f32 * (1.0 / CYCLE as f32);
        }
        let start = turn[0];
        let next = self.phase.wrapping_add(step.wrapping_mul(n as u32));
        // More than a cycle in so few samples is above all hearing.
        let turns = turn[..n].iter().any(|t| *t != start);
        let mut out = self.tone.play(&at, &turn, turns, bend, grain);
        if tone != self.tone && (turns || next >> 31 != start) {
            let new = tone.play(&at, &turn, turns, bend, grain);
            let from = turn[..n].iter().position(|t| *t != start).unwrap_or(n);
            out[from..].copy_from_slice(&new[from..]);
            self.tone = tone;
        }
        self.phase = next;
        out
    }
}

impl Tone {
    /// The waves over a stretch in which the cycle ends or not (`turns`).
    fn play(&self, at: &Span, turn: &[u32; SPAN], turns: bool, bend: &Bend, grain: bool) -> Span {
        let waves = [self.first, self.second];
        let of = |turn: u32| wave(waves[turn as usize & 1], self.window, at, bend, grain);
        let mut out = of(turn[0]);
        if turns && self.first != self.second {
            let other = of(turn[0] ^ 1);
            for i in 0..SPAN {
                if turn[i] != turn[0] {
                    out[i] = other[i];
                }
            }
        }
        out
    }
}

fn wave(wave: usize, shape: usize, at: &Span, bend: &Bend, grain: bool) -> Span {
    let shape = &SHAPES[shape.min(SHAPES.len() - 1)];
    let turned = |at: &Span| {
        if wave == DOUBLE_PULSE {
            twice(at, bend)
        } else {
            turned(wave, at, bend)
        }
    };
    if !grain {
        return heard(&turned(at), shape, at);
    }
    let at = at.map(|x| (x * 2048.0) as i32 as f32 * (1.0 / 2048.0));
    // The table's last step is the cosine's end.
    let turned = turned(&at).map(|x| ((x * 2048.0) as i32 & 2047) as f32 * (1.0 / 2047.0));
    heard(&turned, shape, &at).map(|x| ((x + 0.5) * 4095.0) as i32 as f32 * (1.0 / 4095.0) - 0.5)
}

/// Where in the cosine the wave is, in cycles of it.
#[inline(always)]
fn turned(wave: usize, at: &Span, bend: &Bend) -> Span {
    let way = &WAYS[wave.min(WAYS.len() - 1)];
    let mut out = [0.0; SPAN];
    for i in 0..SPAN {
        let (p, half) = (bend.pivot[i], 0.5 * bend.pivot[i]);
        let (steep, rest) = (1.0 / p, 1.0 / (1.0 - half));
        let speed = way.by_pivot * steep + way.even + way.turns * bend.turns[i];
        let first = fast::min(at[i] * speed, way.to);
        let later = fast::max(at[i] - (way.pivot * half + way.later), 0.0);
        let speed = way.second_by_pivot * steep + way.second_by_rest * rest;
        out[i] = first + fast::min(later * speed, way.second_to);
    }
    out
}

/// The double pulse: up the cosine in each half of the cycle, and down at once.
fn twice(at: &Span, bend: &Bend) -> Span {
    let mut out = [0.0; SPAN];
    for i in 0..SPAN {
        let half = at[i] - if at[i] >= 0.5 { 0.5 } else { 0.0 };
        let up = half / bend.pivot[i];
        out[i] = if up < 0.5 { up } else { 0.0 };
    }
    out
}

/// The cosine there, under the window, with its middle at 0.
#[inline(always)]
fn heard(turned: &Span, window: &Window, at: &Span) -> Span {
    let mut out = [0.0; SPAN];
    for i in 0..SPAN {
        let up = 0.5 - 0.5 * kit::sin_cycle(turned[i] + 0.25);
        let fold = (2.0 * at[i] - 1.0).abs();
        let second = if at[i] >= 0.5 { window.step } else { 0.0 };
        let left = window.level + window.slope * at[i] + window.fold * fold + second;
        out[i] = up * left - 0.5;
    }
    out
}
