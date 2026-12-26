//! A virtual analog oscillator: saw, pulse, triangle and a sub-oscillator from
//! one phase, true hard sync, through-zero linear FM, up to eight voices in
//! unison across the stereo field, and the slow drift of an analog circuit.
//!
//! The waves are drawn as they are, with corners as sharp as in the maths, and
//! each corner is then rounded to what the sample rate can carry: a jump in the
//! value gets the difference between a band-limited step and a perfect one added
//! around it, a jump in the slope the same for a ramp (Brandt, "Hard sync without
//! aliasing", 2001). The corners are found at their exact place between two
//! samples, so whatever moves them (a pulse width at audio rate, a sync sweep,
//! FM through zero) stays free of aliasing, and the work is per corner, not per
//! sample.

use cubed_simd::fast::Bounded;
use std::sync::Arc;

use super::kit::{self, exp2, time_coef, Edge, Gate, Lane, Pitch, Rng, Shared};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const SAW: usize = 1;
const PULSE: usize = 2;
const TRIANGLE: usize = 3;
const SUB: usize = 4;
const SUB_SHAPE: usize = 5;
const PULSE_WIDTH: usize = 6;
const SYNC: usize = 7;
const FM: usize = 8;
const UNISON: usize = 9;
const DETUNE: usize = 10;
const BLEND: usize = 11;
const WIDTH: usize = 12;
const DRIFT: usize = 13;
const PHASE_RESET: usize = 14;
const VELOCITY: usize = 15;
const GAIN: usize = 16;
const DETUNE_OCT: usize = 17;
const DETUNE_SEMI: usize = 18;
const DETUNE_CENTS: usize = 19;

/// The most voices in unison.
const VOICES: usize = 8;

/// The amplitude of a saw or triangle, and of a square, with an RMS of 0.3.
const SAW_LEVEL: f32 = 0.519_6;
const SQUARE_LEVEL: f32 = 0.3;

/// The fastest a phase moves, in cycles a sample: at most one wrap a sample.
const MAX_STEP: f32 = 0.45;

/// Frames from one look at the slow controls to the next at 48 kHz.
const TICK_SECONDS: f32 = 32.0 / 48_000.0;
/// Ticks from one step of the drift to the next.
const DRIFT_TICKS: u32 = 8;
/// How far a voice wanders from its pitch at full drift, RMS, in cents.
const DRIFT_CENTS: f32 = 6.0;

/// How long the waves take to go over into their restarted selves.
const SEAM_SECONDS: f32 = 0.002;

/// The deviation at full depth, as a multiple of the note's pitch, for an FM
/// input of 1.
const FM_RANGE: f32 = 12.0;

/// Phase of every voice after a restart. The first is at zero; the others are
/// scattered so that for any number of voices no low harmonic starts cancelled
/// or piled up (evenly spread phases would cancel the fundamental).
const START: [f32; VOICES] = [0.0, 0.977, 0.323, 0.097, 0.518, 0.364, 0.073, 0.494];

/// What the sub-oscillator does in four cycles of the note, by shape: a square
/// one octave down, a square two down, a narrow pulse two down. Each has the RMS
/// of a square and no DC.
const SUBS: [[f32; 4]; 3] = [
    [1.0, -1.0, 1.0, -1.0],
    [1.0, 1.0, -1.0, -1.0],
    [1.732_051, -0.577_350, -0.577_350, -0.577_350],
];

// ---------------------------------------------------------------------------
// The band-limited step and ramp

/// Samples a rounded corner spans, half of them ahead of it: the oscillator runs
/// that half late, a quarter of a millisecond.
const TAPS: usize = 24;
const LEAD: usize = TAPS / 2;
/// Places between two samples the corner is tabulated for.
const PHASES: usize = 128;

struct Corners {
    /// `[place][tap]`: a band-limited unit step less a perfect one.
    step: Vec<[f32; TAPS]>,
    /// The same for a ramp of slope one a sample.
    ramp: Vec<[f32; TAPS]>,
}

static CORNERS: Shared<(), Corners> = Shared::new();

fn build_corners() -> Corners {
    // A windowed sinc: flat to 0.4 of the sample rate (19 kHz at 48), 83 dB down
    // from 0.583, which is what folds back to 20 kHz.
    const CUTOFF: f64 = 0.95;
    const BETA: f64 = 8.0;
    let bessel = |x: f64| {
        let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
        while term > 1e-14 * sum {
            term *= (x / (2.0 * k)).powi(2);
            sum += term;
            k += 1.0;
        }
        sum
    };
    // Finer than the table, for the integrals.
    const FINE: usize = 8;
    let n = TAPS * PHASES * FINE;
    let dx = 1.0 / (PHASES * FINE) as f64;
    let at = |i: usize| (i as f64 - (n / 2) as f64) * dx;
    let kernel: Vec<f64> = (0..=n)
        .map(|i| {
            let x = at(i);
            let arg = std::f64::consts::PI * CUTOFF * x;
            let sinc = if x == 0.0 { 1.0 } else { arg.sin() / arg };
            let r = x / LEAD as f64;
            sinc * bessel(BETA * (1.0 - r * r).at_least(0.0).sqrt())
        })
        .collect();
    let total: f64 = kernel.iter().sum::<f64>() * dx;
    let integral = |f: &[f64]| {
        let mut sum = 0.0;
        let mut out = vec![0.0; f.len()];
        for i in 1..f.len() {
            sum += 0.5 * (f[i - 1] + f[i]) * dx;
            out[i] = sum;
        }
        out
    };
    let step: Vec<f64> = integral(&kernel).iter().map(|s| s / total).collect();
    let ramp = integral(&step);
    // By symmetry the ramp ends at exactly `LEAD`; what rounding leaves is
    // spread over it.
    let excess = ramp[n] - LEAD as f64;
    let rows = |f: &dyn Fn(usize, usize) -> f64| {
        let row = |p: usize| std::array::from_fn(|t| f((t * PHASES + p) * FINE, t) as f32);
        (0..=PHASES).map(row).collect::<Vec<[f32; TAPS]>>()
    };
    Corners {
        // The perfect step is where the tap says, not where the sample is: the
        // last place of one tap and the first of the next are the same instant,
        // before the corner for one and after it for the other.
        step: rows(&|i, tap| step[i] - (tap >= LEAD) as u32 as f64),
        ramp: rows(&|i, _| ramp[i] - excess * i as f64 / n as f64 - at(i).at_least(0.0)),
    }
}

// ---------------------------------------------------------------------------
// The voices

/// What the slow controls make of the voices; it moves in a straight line from
/// tick to tick.
#[derive(Clone, Copy, Default)]
struct Mix {
    left: [f32; VOICES],
    right: [f32; VOICES],
    saw: f32,
    pulse: f32,
    triangle: f32,
    sub: f32,
}

impl Mix {
    /// `f` on every number with its fellows in `a` and `b`.
    fn zip(&mut self, a: &mut Mix, b: &Mix, mut f: impl FnMut(&mut f32, &mut f32, f32)) {
        for k in 0..VOICES {
            f(&mut self.left[k], &mut a.left[k], b.left[k]);
            f(&mut self.right[k], &mut a.right[k], b.right[k]);
        }
        f(&mut self.saw, &mut a.saw, b.saw);
        f(&mut self.pulse, &mut a.pulse, b.pulse);
        f(&mut self.triangle, &mut a.triangle, b.triangle);
        f(&mut self.sub, &mut a.sub, b.sub);
    }
}

/// Where a voice is in its cycle.
#[derive(Clone, Copy, Default)]
struct Place {
    phase: f32,
    /// The phase that resets the audible one, when synced.
    master: f32,
    /// 1 while the phase is below the pulse width.
    high: f32,
    /// 1 while the triangle falls (the middle half of the cycle).
    falling: f32,
}

struct Voices {
    corners: Arc<Corners>,
    places: [Place; VOICES],
    /// The pitch of each voice against the note's.
    ratio: [f32; VOICES],
    /// Which of its four cycles the sub-oscillator is in, and its value there.
    sub_cycle: u32,
    sub_value: f32,
    sub_shape: usize,
    mix: Mix,
    /// What `mix` moves by in one frame, and whether that is nothing.
    slope: Mix,
    still: bool,
    /// The output, `LEAD` frames of it still to be rounded off.
    left: Vec<f32>,
    right: Vec<f32>,
}

/// One frame of the block's inputs, as the corners need them.
#[derive(Clone, Copy)]
struct Frame {
    at: usize,
    /// Cycles this frame: the audible phase's and the resetting one's.
    step: f32,
    master_step: f32,
    /// How much those, and the pulse width's step, grow over the frame.
    growth: f32,
    master_growth: f32,
    width_growth: f32,
    /// The pulse width at the last frame and at this one.
    width: [f32; 2],
    /// The gain of the pulse that goes with it.
    pulse: [f32; 2],
}

impl Frame {
    /// When a phase that moves by `step` this frame got where a steady one would
    /// have been at `time`, both 0 to 1. The phases go from frame to frame in a
    /// straight line; under audio-rate modulation the truth is a curve, and a
    /// corner a hundredth of a frame off is a hum at -40 dB.
    #[inline(always)]
    fn bent(time: f32, step: f32, growth: f32) -> f32 {
        let speed = step + growth * (time - 0.5);
        let late = 0.5 * growth * time * (1.0 - time) / speed;
        // Around a phase that turns back there is no telling.
        time + if late.abs() < 0.25 { late } else { 0.0 }
    }

    /// The pulse's gain `ago` frames before the end of this one.
    #[inline(always)]
    fn pulse_at(&self, ago: f32) -> f32 {
        self.pulse[1] - (self.pulse[1] - self.pulse[0]) * ago
    }
}

impl Voices {
    /// Adds a jump of `step` in the value and `ramp` in the slope of voice `k`
    /// (the sub-oscillator: `None`), `ago` frames before frame `at`.
    #[inline(always)]
    fn corner(&mut self, at: usize, ago: f32, step: f32, ramp: f32, voice: Option<usize>) {
        let place = ago.at_least(0.0).at_most(1.0) * PHASES as f32;
        let row = (place as usize).min(PHASES - 1);
        let f = place - row as f32;
        let (l, r) = match voice {
            Some(k) => (self.mix.left[k], self.mix.right[k]),
            None => (1.0, 1.0),
        };
        // In fours, so that the compiler makes one instruction of each.
        const FOURS: usize = TAPS / 4;
        let left = self.left[at..at + TAPS].as_chunks_mut::<4>().0;
        let right = self.right[at..at + TAPS].as_chunks_mut::<4>().0;
        let corners = &*self.corners;
        let steps = [&corners.step[row], &corners.step[row + 1]].map(|x| x.as_chunks::<4>().0);
        let ramps = [&corners.ramp[row], &corners.ramp[row + 1]].map(|x| x.as_chunks::<4>().0);
        for t in 0..FOURS {
            let (a, b) = (&steps[0][t], &steps[1][t]);
            let mut c: [f32; 4] = std::array::from_fn(|j| step * (a[j] + f * (b[j] - a[j])));
            if ramp != 0.0 {
                let (a, b) = (&ramps[0][t], &ramps[1][t]);
                for j in 0..4 {
                    c[j] += ramp * (a[j] + f * (b[j] - a[j]));
                }
            }
            let (left, right) = (&mut left[t], &mut right[t]);
            for j in 0..4 {
                left[j] += l * c[j];
            }
            for j in 0..4 {
                right[j] += r * c[j];
            }
        }
    }

    /// The sub-oscillator goes one cycle of the note on (or back).
    fn next_sub(&mut self, at: usize, ago: f32, by: u32) {
        self.sub_cycle = self.sub_cycle.wrapping_add(by) & 3;
        let value = SUBS[self.sub_shape][self.sub_cycle as usize];
        let step = self.mix.sub * (value - self.sub_value);
        self.sub_value = value;
        if step != 0.0 {
            self.corner(at, ago, step, 0.0, None);
        }
    }

    /// Moves a voice from `place` to the phase `to` at once, `ago` frames before
    /// `frame.at`. Returns what that does to the value of its wave and the slope.
    fn jump(&self, place: &mut Place, frame: &Frame, ago: f32, width: f32, to: f32) -> [f32; 2] {
        let (high, falling) = ((to < width) as u32 as f32, is_falling(to));
        let from = place.phase;
        let rise = 2.0 * (high - place.high);
        let step = self.mix.saw * 2.0 * (from - to)
            + rise * frame.pulse_at(ago)
            + self.mix.triangle * (triangle(to) - triangle(from));
        let ramp = self.mix.triangle * 8.0 * frame.step * (place.falling - falling)
            + rise * (frame.pulse[1] - frame.pulse[0]);
        place.phase = to;
        place.high = high;
        place.falling = falling;
        [step, ramp]
    }

    /// One frame of voice `k` with at least one corner in it: from corner to
    /// corner, in the order they come.
    #[inline(never)]
    fn cross<const SYNC: bool>(&mut self, k: usize, place: &mut Place, frame: &Frame) {
        let step = frame.step;
        let width_step = frame.width[1] - frame.width[0];
        // The pulse gains on its width, or the width on the pulse.
        let closing = step - width_step;
        let mut now = 0.0f32;
        // More corners than one frame can have.
        for _ in 0..16 {
            let left = 1.0 - now;
            let phase = place.phase;
            let width = frame.width[0] + width_step * now;
            let (high, falling) = (place.high != 0.0, place.falling != 0.0);
            // Most frames have one corner: see first whether the rest is clear.
            let end = phase + step * left;
            let same = (end < frame.width[1]) == high && (is_falling(end) != 0.0) == falling;
            let resets = SYNC && place.master + frame.master_step * left >= 1.0;
            if same && !resets && (0.0..1.0).contains(&end) {
                break;
            }
            let (up, down) = (step > 0.0, step < 0.0);
            let until = |distance: f32, speed: f32| (distance / speed).at_least(0.0);
            let never = f32::INFINITY;

            let wrap = if up {
                until(1.0 - phase, step)
            } else if down {
                until(phase, -step)
            } else {
                never
            };
            let edge = if (high && closing > 0.0) || (!high && closing < 0.0) {
                until(width - phase, closing)
            } else {
                never
            };
            let second_half = phase >= 0.5;
            let bend = match (up, down, falling, second_half) {
                (true, _, false, false) => until(0.25 - phase, step),
                (true, _, true, _) => until(0.75 - phase, step),
                (_, true, false, true) => until(phase - 0.75, -step),
                (_, true, true, _) => until(phase - 0.25, -step),
                _ => never,
            };
            let reset = if SYNC {
                until(1.0 - place.master, frame.master_step)
            } else {
                never
            };

            let next = wrap.at_most(edge).at_most(bend).at_most(reset);
            if next.is_nan() || next > left {
                break;
            }
            now += next;
            let (speed, growth) = if SYNC && next == reset {
                (frame.master_step, frame.master_growth)
            } else if next == edge {
                (closing, frame.growth - frame.width_growth)
            } else {
                (step, frame.growth)
            };
            let ago = 1.0 - Frame::bent(now, speed, growth);
            let pulse_ramp = 2.0 * (frame.pulse[1] - frame.pulse[0]);
            if SYNC {
                place.master += frame.master_step * next;
            }
            if SYNC && next == reset {
                place.phase = phase + step * next;
                place.master = 0.0;
                let there = width + width_step * next;
                let [jump, ramp] = self.jump(place, frame, ago, there, 0.0);
                self.corner(frame.at, ago, jump, ramp, Some(k));
                if k == 0 {
                    self.next_sub(frame.at, ago, 1);
                }
            } else if next == wrap {
                let sign = if up { 1.0 } else { -1.0 };
                place.phase = if up { 0.0 } else { 1.0 };
                place.high = if up { 1.0 } else { 0.0 };
                place.falling = 0.0;
                let jump = 2.0 * sign * (self.mix.saw + frame.pulse_at(ago));
                self.corner(frame.at, ago, jump, sign * pulse_ramp, Some(k));
                if !SYNC && k == 0 {
                    self.next_sub(frame.at, ago, if up { 1 } else { 3 });
                }
            } else if next == edge {
                let sign = if high { -1.0 } else { 1.0 };
                place.phase = phase + step * next;
                place.high = 1.0 - place.high;
                let jump = 2.0 * sign * frame.pulse_at(ago);
                if jump != 0.0 {
                    self.corner(frame.at, ago, jump, sign * pulse_ramp, Some(k));
                }
            } else {
                place.phase = phase + step * next;
                place.falling = 1.0 - place.falling;
                let sign = if (place.falling != 0.0) == up {
                    -1.0
                } else {
                    1.0
                };
                // From up to down: four cycles' slope either way.
                let ramp = 8.0 * sign * step.abs() * self.mix.triangle;
                if ramp != 0.0 {
                    self.corner(frame.at, ago, 0.0, ramp, Some(k));
                }
            }
        }
        let left = 1.0 - now;
        // Just under one: a phase of one would read as the next cycle's.
        place.phase = (place.phase + step * left)
            .at_least(0.0)
            .at_most(0.999_999_9);
        if SYNC {
            place.master = (place.master + frame.master_step * left).at_most(0.999_999_9);
        }
    }
}

/// The triangle, in step with a sine of the same phase.
#[inline(always)]
fn triangle(phase: f32) -> f32 {
    let from_middle = 0.5 - phase;
    let height = 1.0 - 4.0 * (from_middle.abs() - 0.25).abs();
    height.copysign(from_middle)
}

#[inline(always)]
fn is_falling(phase: f32) -> f32 {
    ((phase - 0.5).abs() < 0.25) as u32 as f32
}

/// Frames of the last block that a [`Track`] keeps.
const PAST: usize = 3;

/// An input over a block, with the end of the last one in front. The oscillator
/// runs one frame behind it, to see where it is going.
struct Track(Vec<f32>);

impl Track {
    fn new(ctx: &Context) -> Track {
        Track(vec![0.0; ctx.block_size + PAST])
    }

    /// Room for the next block, once the last one's end (of `was` frames) is in
    /// front.
    fn next(&mut self, was: usize, frames: usize) -> &mut [f32] {
        self.0.copy_within(was..was + PAST, 0);
        &mut self.0[PAST..PAST + frames]
    }

    /// The past as if it had been like the block's first frame.
    fn settle(&mut self) {
        let first = self.0[PAST];
        self.0[..PAST].fill(first);
    }

    /// At the frame that sounds at frame `i`, `back` frames before it.
    #[inline(always)]
    fn at(&self, i: usize, back: usize) -> f32 {
        self.0[i + PAST - 1 - back]
    }

    /// How much the step from frame to frame changes over frame `i`.
    #[inline(always)]
    fn growth(&self, i: usize) -> f32 {
        let x = &self.0[i..i + PAST + 1];
        0.5 * ((x[3] - x[2]) - (x[1] - x[0]))
    }

    /// How much it changes itself.
    #[inline(always)]
    fn slope(&self, i: usize) -> f32 {
        0.5 * (self.0[i + PAST] - self.0[i + PAST - 2])
    }
}

/// Hides a jump of the output: takes it out and lets it in along half a cosine.
struct Seam {
    jump: [f32; 2],
    /// How far in it is, 0 to 1, and what that grows by in a frame.
    part: f32,
    part_step: f32,
}

impl Seam {
    /// What is still taken out of the jump.
    fn rest(&self) -> f32 {
        if self.part < 1.0 {
            0.5 + 0.5 * kit::sin_cycle(0.25 + 0.5 * self.part)
        } else {
            0.0
        }
    }

    /// The output jumps at the next frame. (It may still be busy with the last
    /// jump.)
    fn start(&mut self, jump: [f32; 2]) {
        let rest = self.rest();
        // Restarts closer together than the way in would add up without end.
        self.jump = [0, 1].map(|side| {
            (jump[side] + rest * self.jump[side])
                .at_least(-4.0)
                .at_most(4.0)
        });
        self.part = 0.0;
    }

    fn hide(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right) {
            if self.part >= 1.0 {
                return;
            }
            let rest = self.rest();
            *l -= self.jump[0] * rest;
            *r -= self.jump[1] * rest;
            self.part += self.part_step;
        }
    }
}

/// The inputs of a block, per frame.
struct Tracks {
    /// Cycles a frame of the note.
    step: Track,
    /// Cycles a frame of the audible phase, after sync and FM.
    speed: Track,
    /// What sync multiplies the note's pitch by.
    multiple: Track,
    width: Track,
    pulse_gain: Track,
}

/// The constant part of a synced wave: over one cycle of the note the audible
/// phase runs `multiple` cycles, the last of them cut short. Taken out, or a sync
/// sweep would thump.
#[inline(always)]
fn sync_offset(multiple: f32, width: f32, saw: f32, pulse: f32, tri: f32) -> f32 {
    let part = multiple - multiple as i32 as f32;
    let rest = 1.0 - part;
    let of_saw = part * rest;
    let of_pulse = 2.0 * (part.at_most(width) - width * part);
    let of_triangle = if part < 0.25 {
        2.0 * part * part
    } else if part < 0.75 {
        2.0 * part * rest - 0.25
    } else {
        2.0 * rest * rest
    };
    (saw * of_saw + pulse * of_pulse + tri * of_triangle) / multiple
}

impl Voices {
    /// Adds the frames `from..to` of the first `N` voices to the output.
    fn run<const N: usize, const SYNC: bool>(&mut self, block: &Tracks, from: usize, to: usize) {
        let slope = self.slope;
        // Corners of a wave that is not heard are not looked for.
        let pulses = self.mix.pulse != 0.0 || slope.pulse != 0.0;
        let triangles = self.mix.triangle != 0.0 || slope.triangle != 0.0;
        let ratio: [f32; N] = std::array::from_fn(|k| self.ratio[k]);
        // Side by side, for the compiler to take four at a time.
        let mut phase: [f32; N] = std::array::from_fn(|k| self.places[k].phase);
        let mut master: [f32; N] = std::array::from_fn(|k| self.places[k].master);
        let mut high: [f32; N] = std::array::from_fn(|k| self.places[k].high);
        let mut falling: [f32; N] = std::array::from_fn(|k| self.places[k].falling);
        for i in from..to {
            if !self.still {
                let mix = &mut self.mix;
                for k in 0..VOICES {
                    mix.left[k] += slope.left[k];
                    mix.right[k] += slope.right[k];
                }
                mix.saw += slope.saw;
                mix.pulse += slope.pulse;
                mix.triangle += slope.triangle;
                mix.sub += slope.sub;
            }
            let (step, speed, width) = (
                block.step.at(i, 0),
                block.speed.at(i, 0),
                block.width.at(i, 0),
            );
            let pulse = self.mix.pulse * block.pulse_gain.at(i, 0);

            let mut steps = [0.0f32; N];
            let mut master_steps = [0.0f32; N];
            let mut next = [0.0f32; N];
            let mut next_master = [0.0f32; N];
            let mut hits = [0u32; N];
            for k in 0..N {
                steps[k] = (speed * ratio[k]).at_least(-MAX_STEP).at_most(MAX_STEP);
                next[k] = phase[k] + steps[k];
                let above = (next[k] < width) as u32 as f32;
                let mut hit = (next[k] < 0.0) as u32 | (next[k] >= 1.0) as u32;
                hit |= (above != high[k]) as u32 & pulses as u32;
                hit |= (is_falling(next[k]) != falling[k]) as u32 & triangles as u32;
                if SYNC {
                    master_steps[k] = (step * ratio[k]).at_most(MAX_STEP);
                    next_master[k] = master[k] + master_steps[k];
                    hit |= (next_master[k] >= 1.0) as u32;
                }
                hits[k] = hit;
            }
            if hits.iter().fold(0, |any, hit| any | hit) != 0 {
                let last_pulse = self.mix.pulse * block.pulse_gain.at(i, 1);
                for k in 0..N {
                    if hits[k] == 0 {
                        continue;
                    }
                    let frame = Frame {
                        at: i,
                        step: steps[k],
                        master_step: master_steps[k],
                        growth: block.speed.slope(i) * ratio[k],
                        master_growth: block.step.slope(i) * ratio[k],
                        width_growth: block.width.growth(i),
                        width: [block.width.at(i, 1), width],
                        pulse: [last_pulse, pulse],
                    };
                    let mut place = Place {
                        phase: phase[k],
                        master: master[k],
                        high: high[k],
                        falling: falling[k],
                    };
                    self.cross::<SYNC>(k, &mut place, &frame);
                    next[k] = place.phase;
                    next_master[k] = place.master;
                    high[k] = place.high;
                    falling[k] = place.falling;
                }
            }
            phase = next;
            if SYNC {
                master = next_master;
            }

            let mix = &self.mix;
            let mut base = mix.saw - 2.0 * pulse * width;
            if SYNC {
                let multiple = block.multiple.at(i, 0).at_most(MAX_STEP / step);
                base -= sync_offset(multiple, width, mix.saw, pulse, mix.triangle);
            }
            let (saw, pulse) = (2.0 * mix.saw, 2.0 * pulse);
            let (mut l, mut r) = ([0.0f32; N], [0.0f32; N]);
            for k in 0..N {
                let wave =
                    base - saw * phase[k] + pulse * high[k] + mix.triangle * triangle(phase[k]);
                l[k] = wave * mix.left[k];
                r[k] = wave * mix.right[k];
            }
            let sub = mix.sub * self.sub_value;
            self.left[i + LEAD] += sub + sum(&l);
            self.right[i + LEAD] += sub + sum(&r);
        }
        for k in 0..N {
            self.places[k] = Place {
                phase: phase[k],
                master: master[k],
                high: high[k],
                falling: falling[k],
            };
        }
    }

    fn render(&mut self, block: &Tracks, from: usize, to: usize, voices: usize, sync: bool) {
        match (voices, sync) {
            (0 | 1, false) => self.run::<1, false>(block, from, to),
            (0 | 1, true) => self.run::<1, true>(block, from, to),
            (2..=4, false) => self.run::<4, false>(block, from, to),
            (2..=4, true) => self.run::<4, true>(block, from, to),
            (_, false) => self.run::<8, false>(block, from, to),
            (_, true) => self.run::<8, true>(block, from, to),
        }
    }
}

/// A sum in pairs, which the compiler can do side by side.
#[inline(always)]
fn sum<const N: usize>(x: &[f32; N]) -> f32 {
    if N == 8 {
        let half = |i: usize| x[i] + x[i + 4];
        (half(0) + half(2)) + (half(1) + half(3))
    } else {
        x.iter().sum()
    }
}

// ---------------------------------------------------------------------------
// The module

pub struct VaOscillator {
    rng: Rng,
    seconds_per_frame: f32,
    voices: Voices,
    pitch: Pitch,
    gate: Gate,

    pulse_width: Lane,
    sync: Lane,
    fm: Lane,
    detune: Lane,
    gain: Lane,

    levels: [f32; 4],
    unison: usize,
    blend: f32,
    width: f32,
    drift: f32,
    phase_reset: bool,
    velocity_depth: f32,
    tuning: [f32; 3],

    /// The gain the note's velocity gives, and the way to it.
    velocity: f32,
    velocity_target: f32,
    velocity_coef: f32,

    /// Frames in a tick, and until the next.
    tick: usize,
    until_tick: usize,
    /// Ticks until the drift's next step.
    until_drift: u32,
    /// Part of the way to its target the mix goes in a tick.
    glide: f32,
    /// The drift: noise through two one-pole low-passes, for each voice.
    wander: [[f32; 2]; VOICES],
    wander_coef: f32,
    wander_rms: f32,
    /// Each voice's part of the detune, and the detune it was last tuned with.
    spots: [f32; VOICES],
    last_detune: f32,
    /// A setting of the mix, the unison or the drift is new.
    changed: bool,
    /// Nothing has sounded yet: everything starts at its target.
    fresh: bool,

    /// The block's inputs, per frame.
    tracks: Tracks,
    detunes: Vec<f32>,
    modulator: Vec<f32>,
    velocities: Vec<f32>,
    /// How many frames the last block had.
    was: usize,
    seam: Seam,
    synced: bool,
    /// The constant part that modulation in step with the wave gives it, found
    /// by a slow low-pass and taken out.
    offset: [f32; 2],
    offset_coef: f32,
}

/// Where voice `k` of `n` stands: its detune, -1 to 1, and its side, -1 to 1.
///
/// Voice 0 is the middle one. The others come in pairs, a little uneven so that
/// their beats against the middle do not fall together, and denser near the
/// middle (as in the JP-8000's super saw). The outer pair is placed against the
/// inner ones, so neither side of the image is the sharp one.
fn place(k: usize, n: usize) -> (f32, f32) {
    if n < 2 {
        return (0.0, 0.0);
    }
    let pairs = n / 2;
    let odd = n % 2 == 1;
    if odd && k == 0 {
        return (0.0, 0.0);
    }
    // Pair 0 is the innermost; the flat one of a pair comes first.
    let pair = if odd { (k - 1) / 2 } else { k / 2 };
    let sharp = (k % 2 == 1) != odd;
    let detune = |pair: usize| {
        let x = if odd {
            (pair + 1) as f32 / pairs as f32
        } else {
            (2 * pair + 1) as f32 / (2 * pairs - 1) as f32
        };
        x.powf(1.45)
    };
    let inner: f32 = (0..pairs - 1).map(detune).sum();
    let side = if pair + 1 < pairs {
        -0.9
    } else if pairs > 1 {
        0.9 * inner.at_least(0.6).at_most(1.0)
    } else {
        0.9
    };
    if sharp {
        (0.97 * detune(pair), side)
    } else {
        (-detune(pair), -side)
    }
}

impl VaOscillator {
    /// The mix the settings ask for.
    fn target(&self) -> Mix {
        let [saw, pulse, triangle, sub] = self.levels;
        // The three waves are in step and add up; the sub-oscillator is an octave
        // off and adds its power. A mix is no louder than one wave alone.
        let wave = saw + pulse + triangle;
        let norm = 1.0 / (wave * wave + sub * sub).sqrt().at_least(1.0);
        let mut mix = Mix {
            saw: norm * saw * SAW_LEVEL,
            pulse: norm * pulse * SQUARE_LEVEL,
            triangle: norm * triangle * SAW_LEVEL,
            sub: norm * sub * SQUARE_LEVEL,
            ..Mix::default()
        };
        // The one or two in the middle are at full level.
        let middle = 2 - self.unison % 2;
        let weight = |k: usize| if k < middle { 1.0 } else { self.blend };
        let power: f32 = (0..self.unison).map(|k| weight(k) * weight(k)).sum();
        // Now and then the beats of many voices fall together and are louder than
        // their mean; some of that is taken back.
        let level = (0.75 + 0.25 / power) / power.sqrt();
        for k in 0..self.unison {
            let level = weight(k) * level;
            let side = self.width * place(k, self.unison).1;
            mix.left[k] = level * (1.0 - side).sqrt();
            mix.right[k] = level * (1.0 + side).sqrt();
        }
        mix
    }

    /// The slow controls, every [`TICK_SECONDS`].
    fn control(&mut self, detune: f32, width: f32) {
        let changed = std::mem::take(&mut self.changed);
        if changed || !self.voices.still {
            self.move_mix(width);
        }

        self.until_drift = self.until_drift.wrapping_sub(1);
        let drifts = self.until_drift >= DRIFT_TICKS;
        if drifts {
            self.until_drift = DRIFT_TICKS - 1;
            for [first, second] in &mut self.wander {
                *first += self.wander_coef * (self.rng.bipolar() - *first);
                *second += self.wander_coef * (*first - *second);
            }
        }
        if drifts || changed || detune != self.last_detune {
            self.last_detune = detune;
            let drift = self.drift * DRIFT_CENTS / self.wander_rms;
            for k in 0..VOICES {
                let cents = detune * self.spots[k] + drift * self.wander[k][1];
                self.voices.ratio[k] = exp2(cents * (1.0 / 1200.0));
            }
        }
    }

    /// The next tick's part of the way of the mix to what the settings ask for.
    fn move_mix(&mut self, width: f32) {
        let target = self.target();
        for (k, spot) in self.spots.iter_mut().enumerate() {
            // A voice that fades out stays about where it was.
            *spot = place(k, self.unison.max(k + 1)).0;
        }
        let Voices {
            places,
            mix,
            slope,
            still,
            sub_shape,
            sub_cycle,
            sub_value,
            ..
        } = &mut self.voices;
        // Waves that are about to be heard: find out where they are.
        for place in places {
            if mix.pulse == 0.0 {
                place.high = (place.phase < width) as u32 as f32;
            }
            if mix.triangle == 0.0 {
                place.falling = is_falling(place.phase);
            }
        }
        if self.fresh {
            self.fresh = false;
            *mix = target;
            *sub_value = SUBS[*sub_shape][*sub_cycle as usize];
        }
        *still = true;
        let (glide, per_frame) = (self.glide, 1.0 / self.tick as f32);
        mix.zip(slope, &target, |now, slope, target| {
            let way = target - *now;
            // The last of the way in one go, so that it ends.
            if way.abs() < 1e-6 {
                *now = target;
                *slope = 0.0;
            } else {
                *slope = way * per_frame * if way.abs() < 1e-4 { 1.0 } else { glide };
                *still = false;
            }
        });
    }

    /// Free-running phases and a drift of their own for a fresh start.
    fn scatter(&mut self) {
        for k in 0..VOICES {
            self.voices.places[k].phase = self.rng.unit();
            let noise = self.rng.bipolar() + self.rng.bipolar() + self.rng.bipolar();
            self.wander[k] = [self.wander_rms * noise; 2];
        }
        self.voices.sub_cycle = self.rng.next_u32() & 3;
        self.voices.sub_value = SUBS[self.voices.sub_shape][self.voices.sub_cycle as usize];
    }

    /// Fills the block's inputs. True if one moves so that the wave may get a
    /// constant part.
    fn controls(&mut self, inputs: &Inputs<'_>, frames: usize) -> bool {
        let tracks = &mut self.tracks;
        let was = std::mem::replace(&mut self.was, frames);
        let steps = tracks.step.next(was, frames);
        let hz = self.pitch.fill(inputs, frames);
        for (step, hz) in steps.iter_mut().zip(hz) {
            *step = hz * self.seconds_per_frame;
        }

        let multiples = tracks.multiple.next(was, frames);
        multiples.copy_from_slice(self.sync.fill(inputs, frames));
        let semitones = self.sync.constant();
        match semitones {
            Some(st) => multiples.fill(exp2(st * (1.0 / 12.0))),
            None => {
                for multiple in multiples.iter_mut() {
                    *multiple = exp2(*multiple * (1.0 / 12.0));
                }
            }
        }
        let synced = semitones != Some(0.0);
        if synced && !self.synced {
            // The audible phase has been its own master so far.
            for place in &mut self.voices.places {
                place.master = place.phase;
            }
        }
        self.synced = synced;

        let speeds = tracks.speed.next(was, frames);
        for i in 0..frames {
            speeds[i] = steps[i] * multiples[i];
        }
        let depth = self.fm.fill(inputs, frames);
        let fm = depth.iter().fold(0, |any, d| any | d.to_bits()) != 0
            && kit::connected(inputs, PortId::AudioInput0);
        if fm {
            let modulator = &mut self.modulator[..frames];
            kit::mix_input(inputs, PortId::AudioInput0, modulator);
            for i in 0..frames {
                let x = modulator[i].at_least(-8.0).at_most(8.0);
                speeds[i] *= 1.0 + FM_RANGE * depth[i] * depth[i] * x;
            }
        }

        let widths = tracks.width.next(was, frames);
        widths.copy_from_slice(self.pulse_width.fill(inputs, frames));
        let gains = tracks.pulse_gain.next(was, frames);
        match self.pulse_width.constant() {
            Some(width) => gains.fill(pulse_gain(width)),
            None => {
                for (gain, width) in gains.iter_mut().zip(widths) {
                    *gain = pulse_gain(*width);
                }
            }
        }
        if self.fresh {
            for track in [
                &mut tracks.step,
                &mut tracks.speed,
                &mut tracks.multiple,
                &mut tracks.width,
                &mut tracks.pulse_gain,
            ] {
                track.settle();
            }
        }
        let detunes = self.detune.fill(inputs, frames);
        self.detunes[..frames].copy_from_slice(detunes);
        fm || semitones.is_none() || self.pulse_width.constant().is_none()
    }

    /// A note starts at frame `at`.
    fn strike(&mut self, inputs: &Inputs<'_>, at: usize) {
        let velocity = kit::velocity(inputs, at);
        self.velocity_target = 1.0 + self.velocity_depth * (velocity * velocity - 1.0);
        if self.fresh {
            self.velocity = self.velocity_target;
        }
        if !self.phase_reset {
            return;
        }
        // The slope turns at once, but the value goes on from where it was: a jump
        // would be a click in a wave as soft as the triangle.
        let mut moved = [0.0; 2];
        let width = self.tracks.width.at(at, 1);
        let pulse = self.voices.mix.pulse * self.tracks.pulse_gain.at(at, 1);
        for (k, start) in START.into_iter().enumerate() {
            let frame = Frame {
                at,
                step: self.tracks.speed.at(at, 0) * self.voices.ratio[k],
                master_step: 0.0,
                growth: 0.0,
                master_growth: 0.0,
                width_growth: 0.0,
                width: [width; 2],
                pulse: [pulse; 2],
            };
            let mut place = self.voices.places[k];
            let [step, ramp] = self.voices.jump(&mut place, &frame, 1.0, width, start);
            self.voices.corner(at, 1.0, 0.0, ramp, Some(k));
            moved[0] += step * self.voices.mix.left[k];
            moved[1] += step * self.voices.mix.right[k];
            place.master = start;
            self.voices.places[k] = place;
        }
        let sub = SUBS[self.voices.sub_shape][0];
        let step = self.voices.mix.sub * (sub - self.voices.sub_value);
        self.voices.sub_cycle = 0;
        self.voices.sub_value = sub;
        self.seam.start(moved.map(|side| side + step));
    }

    /// How many voices are heard, the ones that fade out included.
    fn sounding(&self) -> usize {
        let mix = &self.voices.mix;
        let heard = |k: &usize| mix.left[*k] != 0.0 || mix.right[*k] != 0.0;
        let fading = (0..VOICES).rev().find(heard).map_or(0, |k| k + 1);
        fading.max(self.unison)
    }
}

fn wander_rms(coef: f32) -> f32 {
    // Uniform noise has an RMS of 0.577; of its power the first low-pass leaves
    // `c / (2 - c)`, the second half of that.
    0.577 * (coef / (2.0 - coef) * 0.5).sqrt()
}

/// The gain of a pulse of this width against a square's, so that a narrow pulse
/// is thinner but not quieter. (Its power is `4 w (1 - w)`; nearly all of it is
/// given back, but not so much that the narrowest is a needle.)
#[inline(always)]
fn pulse_gain(width: f32) -> f32 {
    let power = 4.0 * width * (1.0 - width);
    1.0 / (0.05 + 0.95 * power).sqrt()
}

impl VoiceModule for VaOscillator {
    const SPEC: NodeSpec = NodeSpec::module(
        "va_oscillator",
        "Analog oscillator",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune mod"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Pulse width"),
            modulated(PortId::ParamMod2, "Sync"),
            modulated(PortId::ParamMod3, "Unison detune"),
            modulated(PortId::ParamMod4, "FM depth"),
            audio_in(PortId::AudioInput0, "FM"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("saw", "Saw", 0.0, 1.0, 1.0),
            ParamSpec::float("pulse", "Pulse", 0.0, 1.0, 0.0),
            ParamSpec::float("triangle", "Triangle", 0.0, 1.0, 0.0),
            ParamSpec::float("sub", "Sub", 0.0, 1.0, 0.0),
            ParamSpec::enumeration(
                "sub_shape",
                "Sub shape",
                &["Square -1 oct", "Square -2 oct", "Pulse -2 oct"],
                0,
            ),
            ParamSpec::float("pulse_width", "Pulse width", 0.04, 0.96, 0.5)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("sync", "Sync", 0.0, 48.0, 0.0)
                .unit("st")
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("fm", "FM depth", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod4),
            ParamSpec::int("unison", "Unison", 1.0, VOICES as f64, 1.0),
            ParamSpec::float("detune", "Unison detune", 1.0, 100.0, 18.0)
                .unit("cents")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("blend", "Side voices", 0.0, 1.0, 0.7),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.8),
            ParamSpec::float("drift", "Drift", 0.0, 1.0, 0.15),
            ParamSpec::boolean("phase_reset", "Restart phase", false),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 0.5),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0).unit("cents"),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let zeros = || vec![0.0; ctx.block_size];
        let tick = ((TICK_SECONDS * ctx.sample_rate).round() as usize).max(1);
        let tick_rate = ctx.sample_rate / tick as f32;
        let wander_coef = time_coef(1.5, tick_rate / DRIFT_TICKS as f32);
        let mut module = VaOscillator {
            rng: Rng::new(ctx.seed),
            seconds_per_frame: 1.0 / ctx.sample_rate,
            voices: Voices {
                corners: CORNERS.get((), build_corners),
                places: [Place::default(); VOICES],
                ratio: [1.0; VOICES],
                sub_cycle: 0,
                sub_value: SUBS[0][0],
                sub_shape: 0,
                mix: Mix::default(),
                slope: Mix::default(),
                still: true,
                left: vec![0.0; ctx.block_size + TAPS],
                right: vec![0.0; ctx.block_size + TAPS],
            },
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            pulse_width: lane(PULSE_WIDTH),
            sync: lane(SYNC),
            fm: lane(FM),
            detune: lane(DETUNE),
            gain: lane(GAIN),
            levels: [1.0, 0.0, 0.0, 0.0],
            unison: 1,
            blend: 0.7,
            width: 0.8,
            drift: 0.0,
            phase_reset: false,
            velocity_depth: 0.5,
            velocity: 1.0,
            velocity_target: 1.0,
            velocity_coef: time_coef(0.002, ctx.sample_rate),
            tuning: [0.0; 3],
            tick,
            until_tick: 0,
            until_drift: 0,
            glide: time_coef(0.004, tick_rate),
            wander: [[0.0; 2]; VOICES],
            wander_coef,
            wander_rms: wander_rms(wander_coef),
            spots: [0.0; VOICES],
            last_detune: 0.0,
            changed: true,
            fresh: true,
            tracks: Tracks {
                step: Track::new(ctx),
                speed: Track::new(ctx),
                multiple: Track::new(ctx),
                width: Track::new(ctx),
                pulse_gain: Track::new(ctx),
            },
            detunes: zeros(),
            modulator: zeros(),
            velocities: zeros(),
            was: 0,
            seam: Seam {
                jump: [0.0; 2],
                part: 1.0,
                part_step: 1.0 / (SEAM_SECONDS * ctx.sample_rate),
            },
            synced: false,
            offset: [0.0; 2],
            offset_coef: kit::one_pole(5.0, ctx.sample_rate),
        };
        module.scatter();
        module
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.changed = true;
        match index {
            SAW | PULSE | TRIANGLE | SUB => self.levels[index - SAW] = value,
            SUB_SHAPE => self.voices.sub_shape = (value as usize).min(SUBS.len() - 1),
            PULSE_WIDTH => self.pulse_width.set(value),
            SYNC => self.sync.set(value),
            FM => self.fm.set(value),
            UNISON => self.unison = (value as usize).max(1).min(VOICES),
            DETUNE => self.detune.set(value),
            BLEND => self.blend = value,
            WIDTH => self.width = value,
            DRIFT => self.drift = value,
            PHASE_RESET => self.phase_reset = value != 0.0,
            VELOCITY => self.velocity_depth = value,
            GAIN => self.gain.set(value),
            DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS => {
                self.tuning[index - DETUNE_OCT] = value;
                let [octaves, semitones, cents] = self.tuning;
                self.pitch.tune(12.0 * octaves + semitones + 0.01 * cents);
            }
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
        let gate = PortId::CombinedGate;
        let mut edge = self.gate.next(inputs, gate, 0, frames);
        let mut at = 0;
        if self.fresh && kit::connected(inputs, gate) {
            // Silent until the first note.
            at = edge.map_or(frames, |(i, _)| i);
            left[..at].fill(0.0);
            right[..at].fill(0.0);
        }
        if at == frames {
            return;
        }

        let start = at;
        let moving = self.controls(inputs, frames);
        while at < frames {
            if let Some((i, kind)) = edge.filter(|(i, _)| *i == at) {
                if kind == Edge::On {
                    self.strike(inputs, i);
                }
                edge = self.gate.next(inputs, gate, i + 1, frames);
            }
            if self.until_tick == 0 {
                self.until_tick = self.tick;
                self.control(self.detunes[at], self.tracks.width.at(at, 1));
            }
            let end = (at + self.until_tick).min(edge.map_or(frames, |(i, _)| i));
            self.until_tick -= end - at;
            let voices = self.sounding();
            self.voices
                .render(&self.tracks, at, end, voices, self.synced);
            let (l, r) = (&mut self.voices.left, &mut self.voices.right);
            let written = at + LEAD..end + LEAD;
            self.seam.hide(&mut l[written.clone()], &mut r[written]);
            let velocities = &mut self.velocities[at..end];
            if (self.velocity_target - self.velocity).abs() < 1e-5 {
                velocities.fill(self.velocity);
            } else {
                for velocity in velocities {
                    self.velocity += self.velocity_coef * (self.velocity_target - self.velocity);
                    *velocity = self.velocity;
                }
            }
            at = end;
        }

        let gain = &self.gain.fill(inputs, frames)[start..];
        let velocities = &self.velocities[start..frames];
        let voices = &mut self.voices;
        let sides = [
            (&mut left[start..], &mut voices.left),
            (&mut right[start..], &mut voices.right),
        ];
        for (offset, (out, wave)) in self.offset.iter_mut().zip(sides) {
            for (((out, wave), gain), velocity) in
                out.iter_mut().zip(&wave[start..]).zip(gain).zip(velocities)
            {
                *out = *wave * *gain * *velocity;
            }
            wave.copy_within(frames..frames + TAPS, 0);
            wave[TAPS..].fill(0.0);
            if moving || *offset != 0.0 {
                let c = self.offset_coef;
                for out in out.iter_mut() {
                    let target = if moving { *out } else { 0.0 };
                    *offset += c * (target - *offset);
                    *out -= *offset;
                }
                if !moving && offset.abs() < 1e-6 {
                    *offset = 0.0;
                }
            }
        }
    }

    fn is_endless(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.scatter();
        self.voices.mix = Mix::default();
        self.voices.left.fill(0.0);
        self.voices.right.fill(0.0);
        self.gate.reset();
        self.until_tick = 0;
        self.until_drift = 0;
        self.fresh = true;
        self.changed = true;
        self.offset = [0.0; 2];
        self.synced = false;
        self.seam.part = 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use rustfft::{num_complex::Complex, FftPlanner};
    use std::f64::consts::PI;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;
    /// Frames of a spectrum.
    const N: usize = 1 << 15;

    /// An oscillator and what goes into it, by the frame.
    struct Rig {
        module: VaOscillator,
        rate: f32,
        clock: usize,
        hz: f32,
        gate: fn(f32) -> f32,
        velocity: f32,
        /// Control and audio inputs: the port, the amplitude and the pitch of a
        /// sine into it.
        sines: Vec<(PortId, f32, f64)>,
    }

    impl Rig {
        fn new(rate: f32, hz: f32, settings: &[(&str, f32)]) -> Rig {
            let ctx = Context {
                sample_rate: rate,
                block_size: BLOCK,
                seed: 5,
            };
            let mut rig = Rig {
                module: VaOscillator::new(&ctx),
                rate,
                clock: 0,
                hz,
                gate: |_| 1.0,
                velocity: 1.0,
                sines: vec![],
            };
            for (index, p) in VaOscillator::SPEC.params.iter().enumerate().skip(1) {
                rig.module.set_param(index, p.default as f32);
            }
            for setting in [("velocity", 0.0), ("gain", 1.0), ("drift", 0.0)] {
                rig.set(setting);
            }
            settings.iter().for_each(|s| rig.set(*s));
            rig
        }

        fn set(&mut self, (key, value): (&str, f32)) {
            let index = VaOscillator::SPEC.param_index(key).expect("a setting");
            self.module.set_param(index, value);
        }

        fn play(&mut self, frames: usize) -> [Vec<f32>; 2] {
            let mut out = [vec![], vec![]];
            for _ in 0..frames.div_ceil(BLOCK) {
                let start = self.clock;
                self.clock += BLOCK;
                let track = |f: &dyn Fn(f64) -> f32| -> Vec<f32> {
                    let time = |i: usize| (start + i) as f64 / self.rate as f64;
                    (0..BLOCK).map(|i| f(time(i))).collect()
                };
                let mut tracks = vec![
                    (PortId::GlobalFrequency, track(&|_| self.hz)),
                    (PortId::CombinedGate, track(&|t| (self.gate)(t as f32))),
                    (PortId::GlobalVelocity, track(&|_| self.velocity)),
                ];
                for (port, amount, hz) in &self.sines {
                    let sine = |t: f64| amount * (2.0 * PI * hz * t).sin() as f32;
                    tracks.push((*port, track(&sine)));
                }
                let source = |buffer| {
                    [ModulationSource {
                        buffer,
                        amount: 1.0,
                        mod_type: ModulationType::Additive,
                        transformation: ModulationTransformation::None,
                    }]
                };
                let sources: Vec<_> = tracks.iter().map(|(p, x)| (*p, source(x))).collect();
                let mut inputs = Inputs::new();
                for (port, source) in &sources {
                    inputs.insert(*port, source);
                }
                let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut l);
                outputs.insert(PortId::AudioOutput1, &mut r);
                self.module.render(&inputs, &mut outputs, BLOCK);
                out[0].extend(l);
                out[1].extend(r);
            }
            out
        }

        /// The left side once it has settled.
        fn settled(&mut self, frames: usize) -> Vec<f32> {
            self.play(4096);
            let [mut left, _] = self.play(frames);
            left.truncate(frames);
            left
        }
    }

    /// The pitch that has `bin` cycles in a spectrum's length.
    fn on_bin(bin: usize, rate: f32) -> f32 {
        bin as f32 * rate / N as f32
    }

    /// The amplitude of each bin, through a window with side lobes under
    /// -130 dB, a peak nine bins to either side.
    fn spectrum(x: &[f32]) -> Vec<f64> {
        let bessel = |x: f64| {
            let (mut sum, mut term) = (1.0, 1.0);
            for k in 1..60 {
                term *= (x / (2.0 * k as f64)).powi(2);
                sum += term;
            }
            sum
        };
        let window = |i: usize| {
            let r = 2.0 * i as f64 / x.len() as f64 - 1.0;
            bessel(18.0 * (1.0 - r * r).sqrt())
        };
        let window: Vec<f64> = (0..x.len()).map(window).collect();
        let sum: f64 = window.iter().sum();
        let windowed = x.iter().zip(&window).map(|(x, w)| *x as f64 * w);
        let mut bins: Vec<_> = windowed.map(|x| Complex::new(x, 0.0)).collect();
        FftPlanner::new()
            .plan_fft_forward(bins.len())
            .process(&mut bins);
        let half = &bins[..x.len() / 2];
        half.iter().map(|c| 2.0 * c.norm() / sum).collect()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-12).log10()
    }

    /// The strongest line up to 20 kHz (at a rate of 44.1 kHz up to 18.4) that is
    /// not on a multiple of `bin`, in dB against the strongest of all.
    fn stray(x: &[f32], bin: usize, rate: f32) -> f64 {
        let lines = spectrum(x);
        let top = ((20_000.0 / rate).min(5.0 / 12.0) * x.len() as f32) as usize;
        let all = lines.iter().fold(0.0f64, |m, x| m.max(*x));
        let off = |i: usize| (i + bin / 2) % bin;
        let between = (10..top).filter(|i| off(*i).abs_diff(bin / 2) > 9);
        db(between.fold(0.0f64, |m, i| m.max(lines[i])) / all)
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    #[test]
    fn the_pitch_is_the_notes_at_every_rate() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for hz in [32.7, 220.0, 1_760.0, 4_186.0] {
                let x = Rig::new(rate, hz, &[]).settled(48_000);
                // The turn of the fundamental against a perfect one, from one
                // half second to the next.
                let angle = |part: &[f32], from: usize| {
                    let mut sum = Complex::new(0.0, 0.0);
                    for (i, x) in part.iter().enumerate() {
                        let window = 1.0 - (2.0 * PI * i as f64 / part.len() as f64).cos();
                        let turn = hz as f64 / rate as f64 * (from + i) as f64;
                        sum += Complex::from_polar(window * *x as f64, -2.0 * PI * turn);
                    }
                    sum.arg()
                };
                let (a, b) = x.split_at(24_000);
                let turn = (angle(b, 24_000) - angle(a, 0)) / (2.0 * PI);
                let off = (turn - turn.round()) * rate as f64 / 24_000.0;
                let cents = 1200.0 * (off / hz as f64 + 1.0).log2();
                assert!(cents.abs() < 0.08, "{hz} Hz at {rate}: {cents} cents");
            }
        }
    }

    /// The amplitude of partial `n` of a wave given over its cycle.
    fn partial(wave: &dyn Fn(f64) -> f64, n: usize) -> f64 {
        let steps = 1 << 15;
        let mut sum = Complex::new(0.0, 0.0);
        for i in 0..steps {
            let at = (i as f64 + 0.5) / steps as f64;
            sum += Complex::from_polar(wave(at), -2.0 * PI * n as f64 * at);
        }
        2.0 * sum.norm() / steps as f64
    }

    #[test]
    fn the_partials_are_those_of_the_drawn_waves() {
        let bin = 151;
        let saw = |at: f64| SAW_LEVEL as f64 * (1.0 - 2.0 * at);
        let pulse = |width: f64, at: f64| {
            let level = (SQUARE_LEVEL * pulse_gain(width as f32)) as f64;
            level * ((at < width) as u32 as f64 * 2.0 - 1.0)
        };
        let tri = |at: f64| SAW_LEVEL as f64 * triangle(at as f32) as f64;
        // Hard sync: as much of the wave as fits into the note's cycle.
        let multiple = (17.3f64 / 12.0).exp2();
        let synced = |at: f64| saw((at * multiple).fract());
        type Case<'a> = (&'a [(&'a str, f32)], &'a dyn Fn(f64) -> f64);
        let cases: [Case; 5] = [
            (&[], &saw),
            (
                &[("saw", 0.0), ("pulse", 1.0), ("pulse_width", 0.2)],
                &|at| pulse(0.2, at),
            ),
            (&[("saw", 0.0), ("triangle", 1.0)], &tri),
            (&[("pulse", 1.0), ("triangle", 1.0)], &|at| {
                (saw(at) + pulse(0.5, at) + tri(at)) / 3.0
            }),
            (&[("sync", 17.3)], &synced),
        ];
        for (settings, wave) in cases {
            let x = Rig::new(RATE, on_bin(bin, RATE), settings).settled(N);
            let lines = spectrum(&x);
            // To 18 kHz.
            for n in (1..12).chain([20, 33, 47, 61, 80]) {
                let expected = partial(wave, n);
                let error = (lines[n * bin] - expected).abs();
                assert!(
                    error < 5e-4 && error < 0.02 * expected.max(2e-3),
                    "{settings:?} partial {n}: {} for {expected}",
                    lines[n * bin]
                );
            }
        }
    }

    #[test]
    fn no_mixture_folds_back() {
        let mix = [
            ("pulse", 1.0),
            ("triangle", 0.6),
            ("sub", 0.5),
            ("pulse_width", 0.23),
        ];
        for (sync, limit) in [(0.0, -98.0), (17.3, -92.0), (43.0, -88.0)] {
            // The sub-oscillator's partials are at quarters of the note.
            for quarter in [73, 301, 713] {
                for rate in [44_100.0, 48_000.0, 96_000.0] {
                    let hz = on_bin(4 * quarter, rate);
                    let mut rig = Rig::new(rate, hz, &mix);
                    rig.set(("sync", sync));
                    let stray = stray(&rig.settled(N), quarter, rate);
                    assert!(
                        stray < limit,
                        "{hz} Hz at {rate}, sync {sync}: {stray:.1} dB"
                    );
                }
            }
        }
    }

    /// Everything that moves goes round in step, so that all there may be are
    /// multiples of one pitch: the sidebands, however wide they reach.
    #[test]
    fn nothing_that_moves_folds_back() {
        let bin = 41;
        let hz = |multiple: usize| on_bin(multiple * bin, RATE) as f64;
        type Case<'a> = (&'a [(&'a str, f32)], (PortId, f32, usize), f64);
        let cases: [Case; 7] = [
            // Pulse width at 180 and 480 Hz.
            (
                &[("saw", 0.0), ("pulse", 1.0)],
                (PortId::ParamMod1, 0.4, 3),
                -95.0,
            ),
            (
                &[("saw", 0.0), ("pulse", 1.0)],
                (PortId::ParamMod1, 0.4, 8),
                -95.0,
            ),
            // The sync swept through 19 semitones and back sixty times a second.
            (
                &[("sync", 20.0), ("pulse", 1.0), ("triangle", 1.0)],
                (PortId::ParamMod2, 0.2, 1),
                -90.0,
            ),
            // The pitch, through an octave.
            (
                &[("pulse", 1.0), ("triangle", 1.0)],
                (PortId::FrequencyMod, 0.4, 1),
                -90.0,
            ),
            // Linear FM, the second one through zero.
            (&[("fm", 0.3)], (PortId::AudioInput0, 0.42, 9), -90.0),
            (
                &[("fm", 0.6), ("pulse", 1.0), ("triangle", 1.0)],
                (PortId::AudioInput0, 0.42, 9),
                -88.0,
            ),
            (
                &[("fm", 0.3), ("sync", 12.7)],
                (PortId::AudioInput0, 0.42, 9),
                -85.0,
            ),
        ];
        for (settings, (port, amount, multiple), limit) in cases {
            let mut rig = Rig::new(RATE, hz(9) as f32, settings);
            rig.sines = vec![(port, amount, hz(multiple))];
            let x = rig.settled(N);
            let stray = stray(&x, bin, RATE);
            assert!(stray < limit, "{settings:?}, {port:?}: {stray:.1} dB");
            let mean = x.iter().sum::<f32>() / x.len() as f32;
            assert!(mean.abs() < 1e-3, "{settings:?}, {port:?}: {mean} of DC");
        }
    }

    #[test]
    fn linear_fm_has_the_sidebands_of_the_theory_and_keeps_the_pitch() {
        let (note, modulator) = (300, 660);
        let settings = [("saw", 0.0), ("triangle", 1.0), ("fm", 0.4)];
        let mut rig = Rig::new(RATE, on_bin(note, RATE), &settings);
        rig.sines = vec![(PortId::AudioInput0, 0.8, on_bin(modulator, RATE) as f64)];
        let lines = spectrum(&rig.settled(N));
        // 12 * 0.4^2 * 0.8 times the note's pitch, over the modulator's.
        let index = 1.536 * note as f64 / modulator as f64;
        let bessel = |order: i32| {
            let steps = 1000;
            let at = |i: usize| (i as f64 + 0.5) * PI / steps as f64;
            let f = |t: f64| (order as f64 * t - index * t.sin()).cos();
            (0..steps).map(|i| f(at(i))).sum::<f64>() / steps as f64
        };
        let level = SAW_LEVEL as f64 * 8.0 / (PI * PI);
        for (order, line) in [(0, note), (1, note + modulator), (1, modulator - note)] {
            let expected = level * bessel(order);
            let error = lines[line] / expected - 1.0;
            assert!(error.abs() < 0.02, "order {order} at bin {line}: {error}");
        }
    }

    #[test]
    fn the_level_is_even_at_every_setting_and_pitch() {
        let settings: [&[(&str, f32)]; 14] = [
            &[],
            &[("saw", 0.0), ("pulse", 1.0)],
            &[("saw", 0.0), ("pulse", 1.0), ("pulse_width", 0.04)],
            &[("saw", 0.0), ("pulse", 1.0), ("pulse_width", 0.9)],
            &[("saw", 0.0), ("triangle", 1.0)],
            &[("saw", 0.0), ("sub", 1.0), ("sub_shape", 2.0)],
            &[("sub", 1.0), ("sub_shape", 1.0)],
            &[("pulse", 1.0), ("triangle", 1.0), ("sub", 1.0)],
            &[("sync", 7.0)],
            &[("sync", 31.0), ("saw", 0.0), ("pulse", 1.0)],
            &[("unison", 2.0)],
            &[("unison", 3.0), ("detune", 8.0)],
            &[("unison", 7.0), ("width", 1.0)],
            &[("unison", 8.0), ("blend", 1.0), ("detune", 60.0)],
        ];
        for settings in settings {
            for hz in [32.7, 110.0, 440.0, 2_093.0] {
                let [left, right] = Rig::new(RATE, hz, settings).play(48_000);
                for side in [left, right] {
                    let loudest = side.chunks_exact(4800).map(rms).fold(0.0, f32::max);
                    let level = 20.0 * (loudest / 0.3).log10();
                    let peak = peak(&side);
                    assert!(
                        level.abs() < 3.6 && peak < 1.6,
                        "{settings:?} at {hz} Hz: {level:.1} dB, peak {peak}"
                    );
                }
            }
        }
    }

    /// The sharpest turn of a wave: a click in a triangle is one that its corners
    /// do not have.
    fn sharpest(x: &[f32]) -> f32 {
        let turns = x.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs());
        turns.fold(0.0, f32::max)
    }

    #[test]
    fn a_new_note_does_not_click() {
        for reset in [0.0, 1.0] {
            let settings = [("saw", 0.0), ("triangle", 1.0), ("phase_reset", reset)];
            let mut rig = Rig::new(RATE, 220.0, &settings);
            // A key every 97 ms, some two so close that the first is still
            // going over.
            rig.gate = |t| {
                let at = (t / 0.097).fract() * 0.097;
                ((0.0005..0.001).contains(&at) || at > 0.0015) as u32 as f32
            };
            let x = rig.play(48_000);
            let steady = sharpest(&Rig::new(RATE, 220.0, &settings).settled(4_800));
            let struck = sharpest(&x[0][2_000..]);
            // Half a cosine of 2 ms over a step of up to twice the amplitude.
            assert!(
                struck < 1.6 * steady + 0.002,
                "reset {reset}: {struck} for {steady}"
            );
        }
        // And restarted waves are the same every time, the first note's too.
        let mut rig = Rig::new(RATE, 220.0, &[("unison", 5.0), ("phase_reset", 1.0)]);
        rig.gate = |t| (t.fract() > 0.01) as u32 as f32;
        let x = rig.play(2 * 48_000 + 24_000);
        let (first, second) = (&x[0][9_600..14_400], &x[0][57_600..62_400]);
        let apart: Vec<f32> = first.iter().zip(second).map(|(a, b)| a - b).collect();
        let apart = rms(&apart) / rms(first);
        assert!(apart < 0.03, "a restart is not the same: {apart}");
    }

    #[test]
    fn no_setting_clicks_when_it_changes() {
        let settings = [("saw", 0.0), ("triangle", 1.0), ("detune", 5.0)];
        let steady = sharpest(&Rig::new(RATE, 110.0, &settings).settled(9_600));
        for (key, value) in [
            ("unison", 7.0),
            ("gain", 0.1),
            ("triangle", 0.2),
            ("detune_semi", -5.0),
            ("detune", 90.0),
        ] {
            let mut rig = Rig::new(RATE, 110.0, &settings);
            rig.play(9_600);
            let before = rig.play(2_400);
            rig.set((key, value));
            let after = rig.play(2_400);
            rig.set(settings[1]);
            let joined = [&before[0][..], &after[0]].concat();
            let turn = sharpest(&joined);
            assert!(turn < 2.0 * steady, "{key}: {turn} for {steady}");
        }
    }

    #[test]
    fn the_sub_oscillator_is_one_and_two_octaves_down() {
        for (shape, lowest) in [(0.0, 2), (1.0, 1), (2.0, 1)] {
            let settings = [("saw", 0.0), ("sub", 1.0), ("sub_shape", shape)];
            let x = Rig::new(RATE, on_bin(400, RATE), &settings).settled(N);
            let lines = spectrum(&x);
            for quarter in 1..lowest {
                assert!(db(lines[quarter * 100]) < -100.0, "shape {shape}");
            }
            let first = db(lines[lowest * 100]);
            assert!(first > -13.0, "shape {shape}: {first} dB");
        }
    }

    #[test]
    fn unison_voices_stand_where_they_should() {
        // Narrow enough a window for lines 5 cents apart at 3 kHz.
        let hz = 3_000.0;
        for unison in [2, 5, 8] {
            let settings = [
                ("saw", 0.0),
                ("triangle", 1.0),
                ("unison", unison as f32),
                ("detune", 60.0),
                ("blend", 1.0),
                ("width", 1.0),
            ];
            let mut rig = Rig::new(RATE, hz, &settings);
            rig.play(4_096);
            let [left, right] = rig.play(4 * N).map(|x| spectrum(&x[..4 * N]));
            let mut centre = [0.0; 2];
            for k in 0..unison {
                let (spot, side) = place(k, unison);
                let hz = hz as f64 * (spot as f64 * 60.0 / 1200.0).exp2();
                let bin = (hz * (4 * N) as f64 / RATE as f64).round() as usize;
                let at = |lines: &[f64]| {
                    let near = lines[bin - 2..bin + 3].iter();
                    near.fold(0.0f64, |m, x| m.max(*x))
                };
                let (l, r) = (at(&left), at(&right));
                let found = (r * r - l * l) / (r * r + l * l);
                assert!(
                    (found - side as f64).abs() < 0.12,
                    "voice {k} of {unison}: {found:.2} for {side:.2}"
                );
                centre[0] += side * spot;
                centre[1] += side;
            }
            // Neither side of the image is the loud one.
            assert!(centre[1].abs() < 0.01, "{unison}: {centre:?}");
            // Mirrored voices: what a side has in tune, the other has too.
            if unison > 2 {
                assert!(centre[0].abs() < 0.5, "{unison}: {centre:?}");
            }
        }
        let [l, r] = Rig::new(RATE, 220.0, &[("unison", 7.0), ("width", 0.0)]).play(9_600);
        assert_eq!(l, r, "no width is mono");
    }

    #[test]
    fn the_drift_is_as_wide_as_it_says_at_every_rate() {
        for rate in [44_100.0, 96_000.0] {
            let mut module = Rig::new(rate, 220.0, &[("drift", 1.0)]).module;
            // Ten minutes of ticks.
            let (mut sum, mut fastest, mut n) = (0.0, 0.0f32, 0);
            let ticks = (600.0 * rate) as usize / module.tick;
            let mut last = 0.0;
            for i in 0..ticks {
                module.control(1.0, 0.5);
                let cents = 1200.0 * module.voices.ratio[0].log2();
                if i > 0 {
                    fastest = fastest.max((cents - last).abs());
                }
                last = cents;
                sum += (cents * cents) as f64;
                n += 1;
            }
            let rms = (sum / n as f64).sqrt();
            assert!((4.8..7.2).contains(&rms), "{rms} cents at {rate}");
            assert!(fastest < 0.5, "it wanders, it does not jump: {fastest}");
        }
    }

    #[test]
    fn velocity_and_gain_do_what_they_say() {
        let level = |velocity: f32, depth: f32, gain: f32| {
            let mut rig = Rig::new(RATE, 220.0, &[("velocity", depth), ("gain", gain)]);
            rig.velocity = velocity;
            rms(&rig.settled(9_600))
        };
        let full = level(1.0, 1.0, 1.0);
        assert!((level(0.5, 1.0, 1.0) / full - 0.25).abs() < 0.01);
        assert!((level(0.5, 0.0, 1.0) / full - 1.0).abs() < 0.01);
        assert!((level(1.0, 0.5, 0.5) / full - 0.5).abs() < 0.01);
    }

    #[test]
    fn a_reset_oscillator_is_a_new_one() {
        let settings = [
            ("sync", 7.0),
            ("unison", 3.0),
            ("sub", 0.5),
            ("sub_shape", 1.0),
        ];
        let mut rig = Rig::new(RATE, 330.0, &settings);
        let new = rig.play(4_800);
        rig.module.reset();
        // But for its luck, which goes on.
        rig.module.rng = Rng::new(5);
        rig.module.scatter();
        rig.clock = 0;
        assert!(new == rig.play(4_800));
    }

    #[test]
    fn restarts_do_not_pile_up() {
        // A key every other frame.
        for hz in [55.0, 1_000.0] {
            let settings = [("phase_reset", 1.0), ("triangle", 1.0), ("unison", 8.0)];
            let mut rig = Rig::new(RATE, hz, &settings);
            rig.gate = |t| ((t * 0.5 * RATE + 0.25).fract() > 0.5) as u32 as f32;
            let [x, _] = rig.play(4_800);
            let top = x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(top < 8.0, "{hz}: {top}");
        }
    }
}
