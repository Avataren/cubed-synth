//! A level that goes up and down, on the beat or at a rate of its own; with the sides apart
//! it pans.
//!
//! On the beat the place in the wave is worked out from the song's place and never counted,
//! so it stays where the beat is, whatever the tempo does: loudest on the beat. Where the
//! place jumps (a loop, another note value) the old level fades into the new one.
//!
//! The mean power stays what it was: the peaks come up by as much as the dips take away.

use super::{kit, Context, EffectModule};
use crate::beat::{beats_of, Beat, EIGHTH, NOTE_VALUES};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const TEMPO_SYNC: usize = 1;
const DIVISION: usize = 2;
const RATE: usize = 3;
const DEPTH: usize = 4;
const SHAPE: usize = 5;
const SPREAD: usize = 6;

/// Frames between two steps of the settings while they move.
const TICK: usize = 32;
/// How long a setting takes to cover 63 % of a step.
const GLIDE_SECONDS: f32 = 0.015;
/// The edge of a chopped sound, from one level to the other, at every rate: a shorter one
/// clicks.
const EDGE_SECONDS: f64 = 0.004;
/// How long a jump takes to fade, through two one-poles.
const JUMP_SECONDS: f32 = 0.004;
/// Places nearer than this, in parts of a wave, are the same.
const SAME_PLACE: f64 = 1e-4;

/// What the loop goes by.
#[derive(Clone, Copy, PartialEq)]
struct Numbers {
    depth: f32,
    /// How steep the wave is bent: 1 is a cosine, and without end it is a square.
    bend: f32,
    /// The right side's place against the left's, in parts of a wave.
    apart: f32,
    /// The gain that keeps the mean power.
    keep: f32,
}

impl Numbers {
    /// `steepest` is the bend of a shape of 1.
    fn new([depth, shape, apart]: [f32; 3], steepest: f32) -> Numbers {
        let bend = steepest.powf(shape);
        // Of the bent wave `s` the mean of `s^2` is `bend / (bend + 1)`: 1/2 for a cosine,
        // 1 for a square. The gain is `1 - depth (1 - s) / 2`.
        let square = bend / (bend + 1.0);
        let power = 1.0 - depth + 0.25 * depth * depth * (1.0 + square);
        Numbers {
            depth,
            bend,
            apart,
            keep: 1.0 / power.sqrt(),
        }
    }

    #[inline(always)]
    fn between(&self, to: &Numbers, part: f32) -> Numbers {
        let line = |a: f32, b: f32| a + part * (b - a);
        Numbers {
            depth: line(self.depth, to.depth),
            bend: line(self.bend, to.bend),
            apart: line(self.apart, to.apart),
            keep: line(self.keep, to.keep),
        }
    }

    /// The gain of a side (0 or 1) at a [`near`] place in the wave.
    #[inline(always)]
    fn gain(&self, near: f32, side: f32) -> f32 {
        let c = kit::sin_cycle(near + side * self.apart);
        let b = self.bend;
        let s = c * b / (1.0 + (b * b - 1.0) * c * c).sqrt();
        self.keep * (1.0 - 0.5 * self.depth * (1.0 - s))
    }
}

/// A place in the wave counted from where the wave goes up through its middle, -0.5 to 0.5: there
/// it is steepest, and there the number has the most digits.
fn near(place: f64) -> f32 {
    let from = place + 0.25;
    (from - from.round()) as f32
}

pub struct Tremolo {
    rate: f64,
    glide: f32,
    sync: bool,
    division: usize,
    hz: f64,
    beat: Beat,
    /// Where in the wave the next frame is if nothing turns, 0 to 1, and how much of a wave a
    /// frame is.
    place: f64,
    pace: f64,
    /// Whether the two are what was heard last: if not, there is nothing to fade from.
    known: bool,
    /// Depth, shape and the sides' distance: at the last step, at the next, and in the end.
    from: [f32; 3],
    to: [f32; 3],
    target: [f32; 3],
    /// The first two of these as numbers.
    numbers: [Numbers; 2],
    /// Frames to the next step while something moves, on a grid of its own so that the block
    /// size does not matter.
    left: usize,
    /// What is still to fade of a jump, per side, behind each of the one-poles.
    jump: [[f32; 2]; 2],
    jump_keep: f32,
    /// No sound has gone through yet: settings jump.
    fresh: bool,
}

impl Tremolo {
    fn design(&mut self) {
        let hz = (self.rate * self.pace).max(1e-3);
        let steepest = 1.0 / (std::f64::consts::PI * EDGE_SECONDS * hz);
        let steepest = steepest.max(1.0) as f32;
        self.numbers = [self.from, self.to].map(|knobs| Numbers::new(knobs, steepest));
    }

    /// Whether everything is let through as it came, now and until a setting changes.
    fn is_off(&self) -> bool {
        [self.from, self.to, self.target]
            .iter()
            .all(|k| k[0] == 0.0)
            && self.jump == [[0.0; 2]; 2]
    }

    fn is_moving(&self) -> bool {
        self.from != self.target || self.to != self.target
    }

    fn tick(&mut self) {
        self.from = self.to;
        for (to, target) in self.to.iter_mut().zip(self.target) {
            *to += self.glide * (target - *to);
            if (target - *to).abs() < 1e-4 {
                *to = target;
            }
        }
        self.design();
    }

    /// How far the next frame is between the last step and the next one.
    fn part(&self) -> f32 {
        (TICK - self.left) as i32 as f32 * (1.0 / TICK as f32)
    }

    /// The gains of the next frame.
    fn gains(&self) -> [f32; 2] {
        let now = self.numbers[0].between(&self.numbers[1], self.part());
        [0.0, 1.0].map(|side| now.gain(near(self.place), side))
    }

    /// Goes to where the beat (or the rate) is at a frame of the block.
    fn find(&mut self, frame: usize) {
        let (place, pace) = if self.sync {
            let wave = 1.0 / beats_of(self.division);
            let place = (self.beat.place(frame) * wave).rem_euclid(1.0);
            (place, self.beat.pace(frame) * wave)
        } else {
            (self.place, self.hz / self.rate)
        };
        let off = place - self.place;
        let same = (off - off.round()).abs() < SAME_PLACE && pace == self.pace;
        let old = self.gains();
        self.place = place;
        if !same {
            self.pace = pace;
            self.design();
        }
        if !same && self.known {
            let new = self.gains();
            for (side, jump) in self.jump.iter_mut().enumerate() {
                *jump = jump.map(|j| j + old[side] - new[side]);
            }
        }
        self.known = true;
    }

    /// Some frames of a side over which nothing turns, `skipped` after the next one: at most
    /// what is left to the next step while something moves.
    fn run(&self, which: usize, side: &mut [f32], skipped: usize, moving: bool) {
        let start = near(self.place + skipped as f64 * self.pace);
        let pace = self.pace as f32;
        let at = |i: usize| start + pace * i as i32 as f32;
        let across = which as f32;
        let [from, to] = self.numbers;
        if moving {
            let part = self.part() + skipped as f32 * (1.0 / TICK as f32);
            for (i, x) in side.iter_mut().enumerate() {
                let part = part + i as i32 as f32 * (1.0 / TICK as f32);
                *x *= from.between(&to, part).gain(at(i), across);
            }
        } else {
            for (i, x) in side.iter_mut().enumerate() {
                *x *= to.gain(at(i), across);
            }
        }
    }

    /// The same frames as [`run`](Self::run), with what is left of a jump on their gains.
    fn run_after_jump(&mut self, which: usize, side: &mut [f32], moving: bool) {
        let mut gains = [1.0f32; TICK];
        for (turn, part) in side.chunks_mut(TICK).enumerate() {
            let gains = &mut gains[..part.len()];
            gains.fill(1.0);
            self.run(which, gains, turn * TICK, moving);
            let [mut first, mut second] = self.jump[which];
            for (x, gain) in part.iter_mut().zip(gains) {
                first *= self.jump_keep;
                second = first + self.jump_keep * (second - first);
                *x *= *gain + second;
            }
            let gone = first.abs() < 1e-6 && second.abs() < 1e-6;
            self.jump[which] = if gone { [0.0; 2] } else { [first, second] };
        }
    }
}

impl EffectModule for Tremolo {
    const SPEC: NodeSpec = NodeSpec::module(
        "tremolo",
        "Tremolo",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::boolean("tempo_sync", "Sync to the tempo", true).glides(),
            ParamSpec::enumeration("division", "Note", NOTE_VALUES, EIGHTH).glides(),
            ParamSpec::float("rate", "Rate", 0.1, 20.0, 5.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("depth", "Depth", 0.0, 1.0, 0.5).glides(),
            // From a wave to a chop.
            ParamSpec::float("shape", "Shape", 0.0, 1.0, 0.0).glides(),
            ParamSpec::float("spread", "Left and right", 0.0, 180.0, 0.0)
                .unit("deg")
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate;
        let mut tremolo = Tremolo {
            rate: rate as f64,
            glide: kit::time_coef(GLIDE_SECONDS, rate / TICK as f32),
            sync: true,
            division: EIGHTH,
            hz: 5.0,
            beat: Beat::untold(rate),
            place: 0.0,
            pace: 0.0,
            known: false,
            from: [0.0; 3],
            to: [0.0; 3],
            target: [0.0; 3],
            numbers: [Numbers::new([0.0; 3], 1.0); 2],
            left: 0,
            jump: [[0.0; 2]; 2],
            jump_keep: 1.0 - kit::time_coef(JUMP_SECONDS, rate),
            fresh: true,
        };
        tremolo.design();
        tremolo
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            TEMPO_SYNC => self.sync = value != 0.0,
            DIVISION => self.division = value as usize,
            RATE => self.hz = value as f64,
            DEPTH => self.target[0] = value,
            SHAPE => self.target[1] = value,
            SPREAD => self.target[2] = value / 360.0,
            _ => return,
        }
        if self.fresh {
            (self.from, self.to) = (self.target, self.target);
            self.design();
        }
    }

    fn beat(&mut self, beat: &Beat) {
        self.beat = *beat;
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.fresh = false;
        let frames = left.len();
        let mut at = 0;
        while at < frames {
            // Up to the turn of the beat, if there is one in this block.
            let turn = self.beat.next_turn(at).filter(|_| self.sync);
            let end = turn.unwrap_or(frames).min(frames);
            self.find(at);
            while at < end {
                let mut n = end - at;
                let moving = self.is_moving();
                if moving {
                    if self.left == 0 {
                        self.left = TICK;
                        self.tick();
                    }
                    n = n.min(self.left);
                }
                if !self.is_off() {
                    for (which, side) in [&mut *left, &mut *right].into_iter().enumerate() {
                        let side = &mut side[at..at + n];
                        if self.jump[which] == [0.0; 2] {
                            self.run(which, side, 0, moving);
                        } else {
                            self.run_after_jump(which, side, moving);
                        }
                    }
                }
                self.left = self.left.saturating_sub(n);
                self.place = (self.place + n as f64 * self.pace).fract();
                at += n;
            }
        }
        self.beat = self.beat.after(frames);
    }

    fn reset(&mut self) {
        (self.from, self.to) = (self.target, self.target);
        self.design();
        self.left = 0;
        self.jump = [[0.0; 2]; 2];
        self.place = 0.0;
        self.known = false;
        self.fresh = true;
    }

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }

    fn skip(&mut self, samples: usize) {
        self.place = (self.place + samples as f64 * self.pace).fract();
        self.beat = self.beat.after(samples);
        self.known = false;
        self.jump = [[0.0; 2]; 2];
    }
}

#[cfg(test)]
mod tests;
