//! What the right hand does to the string, and the left.
//!
//! A string that is plucked is pulled aside into a tent and let go: how round its tip is and how
//! slowly the finger or the plectrum slips off make the tone. A thumb that slaps gives it a blow
//! instead. Between the two lies whatever is half of each.

use std::f32::consts::FRAC_PI_2;

use super::line::{Two, TICK};
use super::neck::BLOW;
use crate::modules::kit::{one_pole, sin_cycle, Rng};

/// A stroke, as pushes on the string.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hand {
    /// Frames since the stroke began, and until it lets go.
    clock: f32,
    wait: f32,
    /// How long it takes to let go.
    slip: f32,
    /// What it holds, which lets go, and the blow it gives, up and down and sideways.
    hold: Two,
    blow: Two,
    scratch: Scratch,
}

/// A stroke as the player means it.
#[derive(Clone, Copy, Debug)]
pub struct Stroke {
    pub hold: Two,
    /// The blow, as a part of a round trip of `period` frames.
    pub blow: Two,
    pub period: f32,
    /// Seconds.
    pub slip: f32,
    /// How loud the plectrum scrapes over the winding before it lets go, and how fast the turns
    /// go by.
    pub scratch: f32,
    pub turns: f32,
}

impl Hand {
    pub fn start(&mut self, stroke: &Stroke, rate: f32) {
        self.clock = 0.0;
        self.slip = (stroke.slip * rate).max(1.0);
        self.wait = 0.0;
        self.hold = stroke.hold;
        // All of the blow over the time it lasts.
        let blow = BLOW * stroke.period / self.slip;
        self.blow = stroke.blow.map(|b| b * blow);
        self.scratch = Scratch::default();
        if stroke.scratch > 0.0 {
            // Longer on slow, heavy strokes.
            let seconds = 0.0025;
            self.wait = seconds * rate;
            self.scratch
                .start(stroke.scratch, 2.0 * seconds, stroke.turns, rate);
        }
    }

    pub fn stop(&mut self) {
        self.clock = 0.0;
        (self.wait, self.slip) = (0.0, 0.0);
        self.scratch.left = 0.0;
    }

    pub fn busy(&self) -> bool {
        self.clock < self.wait + self.slip || self.scratch.left > 0.0
    }

    /// Something small beside the stroke: the winding under a finger that slides or leaves.
    pub fn scrape(&mut self, level: f32, seconds: f32, turns: f32, rate: f32) {
        self.scratch.start(level, seconds, turns, rate);
    }

    /// The pushes of the next `n` frames.
    pub fn fill(&mut self, n: usize, push: &mut [Two; TICK], rng: &mut Rng) {
        *push = [[0.0; 2]; TICK];
        let end = self.wait + self.slip;
        if self.clock < end {
            for (i, push) in push[..n].iter_mut().enumerate() {
                let t = ((self.clock + i as f32 - self.wait) / self.slip)
                    .max(0.0)
                    .min(1.0);
                // From one to nothing, softly at both ends; the blow is its slope.
                let half = sin_cycle(0.25 + 0.25 * t);
                let held = half * half;
                let bump = FRAC_PI_2 * sin_cycle(0.5 * t);
                for lane in 0..2 {
                    push[lane] = self.hold[lane] * held + self.blow[lane] * bump;
                }
            }
            self.clock += n as f32;
        }
        if self.scratch.left > 0.0 {
            self.scratch.add(&mut push[..n], rng);
        }
    }
}

/// The turns of a winding under something that slides over them: a rough note, in a burst.
#[derive(Clone, Copy, Debug, Default)]
struct Scratch {
    level: f32,
    left: f32,
    length: f32,
    phase: f32,
    step: f32,
    low: f32,
    floor: f32,
    y: Two,
}

impl Scratch {
    fn start(&mut self, level: f32, seconds: f32, turns: f32, rate: f32) {
        self.level = level;
        self.length = (seconds * rate).max(1.0);
        self.left = self.length;
        self.step = (turns / rate).min(0.4);
        self.phase = 0.0;
        self.low = one_pole((2.5 * turns).min(0.3 * rate), rate);
        self.floor = one_pole(0.4 * turns, rate);
        self.y = [0.0; 2];
        // As loud at any rate.
        self.level *= (rate / 48_000.0).sqrt() * (0.3 / self.low).sqrt();
    }

    fn add(&mut self, push: &mut [Two], rng: &mut Rng) {
        for push in push {
            let t = 1.0 - self.left / self.length;
            if t >= 1.0 {
                self.left = 0.0;
                return;
            }
            let shape = 6.75 * t * (1.0 - t) * (1.0 - t);
            self.phase += self.step * (0.8 + 0.5 * t);
            self.phase -= self.phase.floor();
            let rough = rng.bipolar() * (0.5 + 0.5 * sin_cycle(self.phase));
            self.y[0] += self.low * (rough - self.y[0]);
            self.y[1] += self.floor * (self.y[0] - self.y[1]);
            let x = self.level * shape * (self.y[0] - self.y[1]);
            push[0] += x;
            push[1] += 0.5 * x;
            self.left -= 1.0;
        }
    }
}
