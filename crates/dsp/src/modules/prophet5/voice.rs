//! One voice: two oscillators, the mixer, the filter, two envelopes and the volume, wired as in
//! the instrument, and what makes it a little different from its neighbours.

use super::super::kit::{self, Rng};
use super::circuit::*;
use super::envelope::{Envelope, Stages};
use super::filter::{Kind, Ladder};
use super::oscillators::{Corners, Course, First, Moves, Second, Shape, INNER, NEVER};
use super::rest;

/// Frames between two looks at the controls. In between they move in straight lines.
pub const SEGMENT: usize = INNER / 2;

/// What moves in straight lines through a segment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moving {
    /// Octaves over the note that is played.
    pub pitch_a: f32,
    pub pitch_b: f32,
    /// Cycles.
    pub width_a: f32,
    pub width_b: f32,
    /// Octaves over [`CUTOFF_AT_0`], without the envelope and the poly mod.
    pub cutoff: f32,
}

impl Moving {
    fn towards(&self, target: &Moving, part: f32) -> Moving {
        let step = |from: f32, to: f32| (to - from) * part;
        Moving {
            pitch_a: step(self.pitch_a, target.pitch_a),
            pitch_b: step(self.pitch_b, target.pitch_b),
            width_a: step(self.width_a, target.width_a),
            width_b: step(self.width_b, target.width_b),
            cutoff: step(self.cutoff, target.cutoff),
        }
    }

    fn along(&self, step: &Moving, frames: f32) -> Moving {
        Moving {
            pitch_a: self.pitch_a + step.pitch_a * frames,
            pitch_b: self.pitch_b + step.pitch_b * frames,
            width_a: self.width_a + step.width_a * frames,
            width_b: self.width_b + step.width_b * frames,
            cutoff: self.cutoff + step.cutoff * frames,
        }
    }
}

/// All that a voice is told at the start of a segment, the same for every voice of a stack.
#[derive(Clone, Copy, Debug, Default)]
pub struct Controls {
    pub moving: Moving,
    /// Waves on, in the measure of the mixer's amplifiers ([`SAW`] and so on).
    pub heard_a: Shape,
    pub heard_b: Shape,
    /// Oscillator B's waves as they reach the poly mod: there all of them add up.
    pub bus_b: Shape,
    pub sync: bool,
    /// B follows the keys.
    pub keyed: bool,
    /// The mixer, as parts of its full amounts.
    pub level_a: f32,
    pub level_b: f32,
    pub noise: f32,
    /// The loop gain of the filter.
    pub feedback: f32,
    pub kind: Kind,
    /// Octaves the envelope opens the filter at its peak.
    pub sweep: f32,
    /// Volts on the poly mod's bus: the envelope at its peak, and B.
    pub bus_env: f32,
    pub bus_osc: f32,
    /// What a volt there does; 0 where the switch is off.
    pub to_pitch: f32,
    pub to_width: f32,
    pub to_filter: f32,
    pub filter_env: Stages,
    pub volume_env: Stages,
    pub volume: f32,
    /// How different the voices are, 0 to 1.
    pub spread: f32,
    /// Octaves this voice of a stack is tuned off.
    pub detune: f32,
}

/// What the parts of a voice are off by, each -1 to 1, drawn once for its life.
#[derive(Clone, Copy, Debug)]
struct Traits {
    pitch: [f32; 2],
    width: [f32; 2],
    cutoff: f32,
    resonance: f32,
    times: [f32; 2],
    volume: f32,
}

/// What a trait of 1 is worth with the voices as different as they get. The chips' data sheets
/// give the kinds and their bounds (the envelopes' times 25 %, the filters' scale 4 %, the
/// resonance a mark and a half of the dial over an instrument); how much of that is left once
/// an instrument is trimmed is a guess.
const OFF_PITCH: f32 = 6.0 / 1200.0;
const OFF_WIDTH: f32 = 0.02;
const OFF_CUTOFF: f32 = 0.15;
const OFF_RESONANCE: f32 = 0.08;
const OFF_TIME: f32 = 0.25;
const OFF_VOLUME: f32 = 0.1;
/// The oscillators wander by this much, in octaves, over [`WANDER_SECONDS`].
const WANDER: f32 = 2.0 / 1200.0;
const WANDER_SECONDS: f32 = 4.0;

/// The coupling capacitor in front of the volume, in Hz. It is before the filter here, where
/// it does the same.
const COUPLING: f32 = 1.06;
/// Volts of noise that keep a filter singing which is just above the edge.
const BREATH: f32 = 1e-4;

pub struct Voice {
    corners: &'static Corners,
    /// The rate the voice runs at, and how much of a frame of the host a sample is.
    rate: f32,
    over: usize,
    rng: Rng,
    traits: Traits,
    wander: [f32; 2],
    a: First,
    b: Second,
    filter: Ladder,
    filter_env: Envelope,
    volume_env: Envelope,
    controls: Controls,
    now: Moving,
    step: Moving,
    /// The gain of the volume at the frame before.
    gain: f32,
    /// What stands still in the mix.
    mean: f32,
    settle: f32,
    /// The slow amplifier on the poly mod's way to the filter.
    lag: f32,
    lag_part: f32,
    /// The poly mod on its way to the pitch of A.
    bend: f32,
    bend_part: f32,
    /// How many of its time constants a sample is.
    bend_pace: f32,
    /// The poly mod's bus at the sample before, in volts.
    bus: f32,
    breath: f32,
    asleep: bool,
}

impl Voice {
    pub fn new(sample_rate: f32, over: usize, seed: u64) -> Voice {
        let rate = sample_rate * over as f32;
        let mut rng = Rng::new(seed);
        let mut off = || 0.5 * (rng.bipolar() + rng.bipolar());
        let traits = Traits {
            pitch: [off(), off()],
            width: [off(), off()],
            cutoff: off(),
            resonance: off(),
            times: [off(), off()],
            volume: off(),
        };
        Voice {
            corners: Corners::shared(),
            rate,
            over,
            rng,
            traits,
            wander: [0.0; 2],
            a: First::new(),
            b: Second::new(),
            filter: Ladder::default(),
            filter_env: Envelope::IDLE,
            volume_env: Envelope::IDLE,
            controls: Controls::default(),
            now: Moving::default(),
            step: Moving::default(),
            gain: 0.0,
            mean: 0.0,
            settle: kit::one_pole(COUPLING, rate),
            lag: 0.0,
            lag_part: kit::one_pole(BUS_LAG, rate),
            bend: 0.0,
            bend_part: kit::one_pole(BUS_SLOW, rate),
            bend_pace: std::f32::consts::TAU * BUS_SLOW / rate,
            bus: 0.0,
            breath: 0.0,
            asleep: true,
        }
    }

    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    /// Whether its volume is open, to -60 dB: then it may be heard again though its filter or
    /// its pulse width is shut just now.
    pub fn is_open(&self) -> bool {
        !self.asleep && self.gain > 3e-4
    }

    pub fn reset(&mut self) {
        self.filter_env = Envelope::IDLE;
        self.volume_env = Envelope::IDLE;
        self.gain = 0.0;
        self.asleep = true;
    }

    /// Both envelopes set off. [`begin`](Voice::begin) comes next.
    pub fn note_on(&mut self) {
        self.filter_env.note_on();
        self.volume_env.note_on();
    }

    pub fn note_off(&mut self) {
        self.filter_env.note_off();
        self.volume_env.note_off();
    }

    /// The controls for the next [`SEGMENT`] frames, and what the key plays.
    pub fn begin(&mut self, controls: &Controls, hz: f32) {
        let spread = controls.spread;
        let mut target = controls.moving;
        let part = SEGMENT as f32 * self.over as f32 / (self.rate * WANDER_SECONDS);
        let push = (2.0 * part).sqrt() * WANDER * 1.7;
        for (i, wander) in self.wander.iter_mut().enumerate() {
            *wander += push * self.rng.bipolar() - part * *wander;
            let off = (*wander + self.traits.pitch[i] * OFF_PITCH) * spread + controls.detune;
            let (pitch, width) = if i == 0 {
                (&mut target.pitch_a, &mut target.width_a)
            } else {
                (&mut target.pitch_b, &mut target.width_b)
            };
            *pitch += off;
            *width += self.traits.width[i] * OFF_WIDTH * spread;
        }
        target.cutoff += self.traits.cutoff * OFF_CUTOFF * spread;
        self.controls = *controls;
        self.controls.feedback *= 1.0 + self.traits.resonance * OFF_RESONANCE * spread;
        self.controls.volume *= 1.0 + self.traits.volume * OFF_VOLUME * spread;
        let slower = |i: usize| kit::exp2(self.traits.times[i] * OFF_TIME * spread * 1.4);
        let host = self.rate / self.over as f32;
        let flat = controls.kind == Kind::Second;
        let (filter, volume) = (&controls.filter_env, &controls.volume_env);
        self.filter_env
            .set(filter, slower(0) * FILTER_SLOWER, flat, host);
        self.volume_env.set(volume, slower(1), false, host);
        if self.asleep {
            self.now = target;
            self.wake(hz);
        }
        self.step = self.now.towards(&target, 1.0 / SEGMENT as f32);
        self.breath = BREATH * self.rng.bipolar();
    }

    /// The oscillators and a filter that sings run on behind a closed volume, so a note finds
    /// them anywhere, and a capacitor that has got used to them.
    fn wake(&mut self, hz: f32) {
        self.asleep = false;
        let (a, b) = (self.rng.unit(), self.rng.unit());
        let c = &self.controls;
        let low = if c.keyed { hz } else { MIDDLE_C } * kit::exp2(self.now.pitch_b);
        let high = hz * kit::exp2(self.now.pitch_a);
        let ratio = low / (std::f32::consts::TAU * COUPLING);
        let volts = |b: f32| (c.bus_osc * b).max(-BUS_MOST).min(BUS_MOST);
        let (mean, found) = rest::stands(c, &self.now, b, ratio, high / low.max(1e-3), volts);
        self.mean = mean;
        self.a.start(found.unwrap_or(a), self.now.width_a);
        self.b.start(b, self.now.width_b);
        let (feedback, kind) = (self.controls.feedback, self.controls.kind);
        self.filter.start(feedback, kind, self.rng.unit());
        (self.lag, self.bus) = (0.0, 0.0);
    }

    /// Adds `hz.len()` frames, [`SEGMENT`] at most since [`begin`](Voice::begin), to `out`,
    /// which has as many samples for each as the voice makes. `hz` is what the keys play.
    pub fn render(&mut self, hz: &[f32], out: &mut [f32]) {
        let (over, frames) = (self.over, hz.len().min(SEGMENT));
        let n = frames * over;
        let c = self.controls;

        // The envelopes, and what the volume makes of them.
        let (mut sweep, mut gains) = ([0.0; INNER], [0.0; INNER]);
        for (f, env) in sweep.iter_mut().enumerate().take(frames) {
            *env = self.filter_env.next() * (1.0 / PEAK);
            let gain = conducts(self.volume_env.next()) * FULL_SWING * c.volume;
            if over == 2 {
                gains[2 * f] = 0.5 * (self.gain + gain);
                gains[2 * f + 1] = gain;
            } else {
                gains[f] = gain;
            }
            self.gain = gain;
        }
        if over == 2 {
            for i in (0..n).rev() {
                sweep[i] = sweep[i / 2];
            }
        }

        // Per sample from here: the note, and how far into the segment it is.
        let per = 1.0 / over as f32;
        let (from, step) = (self.now, self.step);
        let mut note = [440.0; INNER];
        for (i, note) in note.iter_mut().enumerate().take(n) {
            *note = hz[i / over];
        }
        let cycles = 1.0 / self.rate;
        let along = |i: usize| (i + 1) as f32 * per;

        // Oscillator B, for its sound, for the poly mod and for the sync.
        let modulates = c.bus_osc > 0.0 && (c.to_pitch + c.to_filter - c.to_width) > 0.0;
        let mut heard_b = [0.0; INNER];
        let mut moves = Moves::NONE;
        let mut fast = [0.0; INNER];
        if c.level_b > 0.0 || modulates || c.sync {
            let (mut steps, mut widths) = ([0.0; INNER], [0.0; INNER]);
            for i in 0..INNER {
                let base = if c.keyed { note[i] } else { MIDDLE_C };
                let octaves = from.pitch_b + step.pitch_b * along(i);
                steps[i] = (base * kit::exp2(octaves) * cycles).min(FASTEST);
                widths[i] = from.width_b + step.width_b * along(i);
            }
            let (corners, shapes) = (self.corners, (c.heard_b, c.bus_b));
            let course = (&steps, &widths);
            let filter = (modulates && c.to_filter > 0.0).then_some(&mut fast);
            self.b
                .render(corners, shapes, course, n, &mut heard_b, &mut moves, filter);
        }

        // The bus of the poly mod, in volts: at the end of each sample.
        let osc = if modulates { c.bus_osc } else { 0.0 };
        let volts = |b: f32, env: f32| {
            let v = osc * b + c.bus_env * env;
            v.max(-BUS_MOST).min(BUS_MOST)
        };
        let mut bus = [0.0; INNER];
        for i in 0..INNER {
            bus[i] = volts(moves.ends[i], sweep[i]);
        }
        let first = self.bus;
        self.bus = bus[n.max(1) - 1];

        // Oscillator A.
        let mut heard_a = [0.0; INNER];
        if c.level_a > 0.0 {
            let mut slow = [0.0; INNER];
            // What the bend is before a jump of B's in a sample, and after it.
            let mut bends = [(0.0, 0.0); INNER];
            if c.to_pitch > 0.0 {
                let mut last = first;
                for i in 0..n {
                    let at = moves.jumps[i];
                    if at <= 1.0 {
                        let (before, after) = moves.sides[i];
                        let (before, after) = (volts(before, sweep[i]), volts(after, sweep[i]));
                        let mut follow = |to: f32, long: f32| {
                            let far = self.bend - to;
                            let left = (-self.bend_pace * long).exp();
                            self.bend = to + far * left;
                            to + far * (1.0 - left) / (self.bend_pace * long.max(1e-3))
                        };
                        bends[i] = (
                            follow(0.5 * (last + before), at),
                            follow(0.5 * (after + bus[i]), 1.0 - at),
                        );
                        slow[i] = at * bends[i].0 + (1.0 - at) * bends[i].1;
                    } else {
                        let to = 0.5 * (last + bus[i]);
                        let far = self.bend - to;
                        self.bend = to + far * (1.0 - self.bend_part);
                        slow[i] = to + far * self.bend_part * (1.0 / self.bend_pace);
                    }
                    last = bus[i];
                }
            }
            let width =
                |i: usize, volts: f32| from.width_a + step.width_a * along(i) + volts * c.to_width;
            let pace = |i: usize, bend: f32| {
                let octaves = from.pitch_a + step.pitch_a * along(i) + bend * c.to_pitch;
                (note[i] * kit::exp2(octaves) * cycles).min(FASTEST)
            };
            let mut course = Course {
                steps: std::array::from_fn(|i| pace(i, slow[i])),
                widths: std::array::from_fn(|i| width(i, bus[i])),
                sides: [(0.0, 0.0); INNER],
                paces: [(0.0, 0.0); INNER],
            };
            // Where B jumps, A may start anew, and its pitch and pulse width may jump with it.
            let split = c.sync || (modulates && c.to_width - c.to_pitch != 0.0);
            for i in 0..n {
                if moves.jumps[i] <= 1.0 {
                    if !split {
                        moves.jumps[i] = NEVER;
                        continue;
                    }
                    let before = volts(moves.sides[i].0, sweep[i]);
                    let after = volts(moves.sides[i].1, sweep[i]);
                    course.sides[i] = (width(i, before), width(i, after));
                    course.paces[i] = (pace(i, bends[i].0), pace(i, bends[i].1));
                    moves.wraps[i] &= c.sync;
                }
            }
            let (corners, shape) = (self.corners, c.heard_a);
            let splits = (&moves.jumps, &moves.wraps);
            self.a
                .render(corners, shape, &course, splits, n, &mut heard_a);
        }

        // The mixer.
        let (loud_a, loud_b) = (MIXED * c.level_a, MIXED * c.level_b);
        let mut mix = [0.0; INNER];
        for i in 0..INNER {
            mix[i] = loud_a * heard_a[i] + loud_b * heard_b[i];
        }
        if c.noise > 0.0 {
            // Flat up to half the rate; the level is that of what can be heard of it.
            let peak = c.noise * NOISE * (self.rate * (3.0 / 48_000.0)).sqrt();
            for x in &mut mix[..n] {
                *x += peak * self.rng.bipolar();
            }
        }
        for x in &mut mix[..n] {
            self.mean += self.settle * (*x - self.mean);
            *x -= self.mean;
        }
        mix[0] += self.breath;
        self.breath = 0.0;

        // The filter. What the poly mod brings it is as late as the waves are.
        if c.to_filter > 0.0 {
            for i in 0..n {
                let volts = volts(fast[i], sweep[i]);
                self.lag += self.lag_part * (volts - self.lag);
                fast[i] = self.lag * c.to_filter;
            }
        }
        let mut omega = [0.0; INNER];
        let turn = std::f32::consts::PI * cycles;
        let top = CUTOFF_TOP.min(0.35 * self.rate);
        for i in 0..INNER {
            let octaves = from.cutoff + step.cutoff * along(i) + c.sweep * sweep[i] + fast[i];
            let octaves = octaves.max(CUTOFF_RANGE.0).min(CUTOFF_RANGE.1);
            omega[i] = (CUTOFF_AT_0 * kit::exp2(octaves)).min(top) * turn;
        }
        self.filter.run(c.kind, &mut mix, &omega, c.feedback, n);

        for ((out, x), gain) in out.iter_mut().zip(&mix).zip(&gains).take(n) {
            *out += x * gain;
        }
        self.now = from.along(&step, frames as f32);
        if self.volume_env.is_done() && self.gain < 1e-6 {
            self.asleep = true;
        }
    }
}

/// What oscillator B plays without the keyboard, with its tuning at 0.
const MIDDLE_C: f32 = 261.625_58;
/// Cycles a sample that an oscillator gets to: 43 kHz at 96.
const FASTEST: f32 = 0.45;
