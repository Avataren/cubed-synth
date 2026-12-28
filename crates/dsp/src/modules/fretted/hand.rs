//! What the right hand does to the string, and the left.
//!
//! A string that is plucked is pulled aside into a tent and let go: how round its tip is and how
//! slowly the finger or the plectrum slips off make the tone. A thumb that slaps gives it a blow
//! instead. Between the two lies whatever is half of each.

use std::f32::consts::{FRAC_PI_2, TAU};

use super::line::{Two, TICK};
use super::neck::{Settings, BLOW};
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
    soft: bool,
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
    /// Whether it is flesh that pushes or lets go: that begins and ends without a corner.
    pub soft: bool,
}

impl Hand {
    pub fn start(&mut self, stroke: &Stroke, rate: f32) {
        self.clock = 0.0;
        self.slip = (stroke.slip * rate).max(1.0);
        self.wait = 0.0;
        self.hold = stroke.hold;
        self.soft = stroke.soft;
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
                let (held, bump) = if self.soft {
                    let round = sin_cycle(0.5 * t);
                    (1.0 - t + sin_cycle(t) / TAU, 2.0 * round * round)
                } else {
                    let half = sin_cycle(0.25 + 0.25 * t);
                    (half * half, FRAC_PI_2 * sin_cycle(0.5 * t))
                };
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

/// A wound string is a coil of wire. Where a slap throws it on the frets its turns rasp over the
/// metal: a rough burst that begins with the blow, runs along the string and dies with its highs.
/// The harder the string presses the louder it is, and only while the stroke is young.
#[derive(Clone, Copy, Debug)]
pub struct Rasp {
    level: f32,
    /// How hard the string pressed in the last [`TICK`] frames: what it does comes that much
    /// later, so it is the same in blocks of any size.
    pressed: [f32; TICK],
    at: usize,
    /// The same with its edges rounded.
    hard: f32,
    follow: f32,
    fresh: f32,
    ages: f32,
    /// What of the noise is low, to be left out.
    low: f32,
    low_coef: f32,
}

impl Default for Rasp {
    fn default() -> Rasp {
        Rasp {
            level: 0.0,
            pressed: [0.0; TICK],
            at: 0,
            hard: 0.0,
            follow: 1.0,
            fresh: 0.0,
            ages: 0.0,
            low: 0.0,
            low_coef: 1.0,
        }
    }
}

impl Rasp {
    /// How loud the noise is to the push it comes from, how fast it follows (in seconds), and
    /// where it begins, in Hz: found by measuring a slapped electric bass.
    const LOUD: f32 = 30.0;
    const FOLLOW: f32 = 0.001;
    const ABOVE: f32 = 4_500.0;
    /// No string presses harder: what comes back from the frets cannot build itself up.
    const MOST: f32 = 0.25;

    /// A stroke begins. Its rasp lasts for about `rasp_time` seconds.
    pub fn start(&mut self, set: &Settings, rate: f32) {
        if set.rasp == 0.0 {
            *self = Rasp::default();
            return;
        }
        let fades = |seconds: f32| (-1.0 / (seconds * rate)).exp();
        let low_coef = one_pole(Rasp::ABOVE, rate);
        // Subtracting the low pass *after* its update leaves a high pass whose gain
        // at Nyquist depends on the sample rate. Match the 48 kHz calibration for
        // impacts. Older patches keep the original pressure response at every rate.
        let mut level = Rasp::LOUD * set.rasp * (rate / 48_000.0).sqrt();
        if set.impact > 0.0 {
            let gain = |c: f32| (1.0 - c) / (1.0 - 0.5 * c);
            let reference = gain(one_pole(Rasp::ABOVE, 48_000.0));
            level *= reference / gain(low_coef).max(0.01);
        }
        *self = Rasp {
            level,
            follow: 1.0 - fades(Rasp::FOLLOW),
            fresh: 1.0,
            ages: fades(set.rasp_time),
            low_coef,
            ..Rasp::default()
        };
    }

    pub fn sounds(&self) -> bool {
        self.level > 0.0 && self.fresh > 1e-3
    }

    /// What the string pressed with in the frames that were just worked out.
    pub fn hear(&mut self, pressed: impl Iterator<Item = f32>) {
        if self.sounds() {
            for force in pressed {
                self.pressed[self.at] = force;
                self.at = (self.at + 1) % TICK;
            }
        }
    }

    /// Adds the noise that the pressure of a tick ago makes.
    pub fn add(&mut self, push: &mut [Two], rng: &mut Rng) {
        for (i, push) in push.iter_mut().enumerate() {
            let force = self.pressed[(self.at + i) % TICK].min(Rasp::MOST);
            self.hard += self.follow * (force - self.hard);
            self.fresh *= self.ages;
            let noise = rng.bipolar();
            self.low += self.low_coef * (noise - self.low);
            let x = self.level * self.fresh * self.hard * (noise - self.low);
            push[0] += x;
            push[1] += 0.5 * x;
        }
    }
}
