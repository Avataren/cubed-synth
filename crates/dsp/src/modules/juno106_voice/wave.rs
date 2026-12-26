//! The wave generator of one voice, at twice the host's rate: saw, pulse, sub and
//! noise.
//!
//! In the instrument one counter, driven by a crystal, empties the capacitor whose
//! charging is the saw. A comparator makes the pulse of the saw, and a flip-flop that
//! the counter turns over makes the sub. So all three have an edge at the same
//! instant, and there is one pitch, which does not drift.
//!
//! The waves are drawn with sharp edges, and every edge is then rounded by the
//! difference between a band-limited step and a perfect one. At twice the rate
//! that takes eight samples: everything from 20 kHz to where images would fold
//! back under it is free for the filter's slope.

use std::sync::Arc;

use super::super::kit::Shared;
use super::super::lines::{kaiser, sinc};
use super::INNER;

/// Samples an edge is spread over, half of them ahead of it.
const TAPS: usize = 8;
const LEAD: usize = TAPS / 2;
/// Places between two samples there are weights for.
const PLACES: usize = 64;

type Edges = Vec<[f32; TAPS]>;
static EDGES: Shared<(), Edges> = Shared::new();

/// `[place][tap]`: a band-limited unit step less a perfect one.
fn build_edges() -> Edges {
    const FINE: usize = 32;
    let count = TAPS * PLACES * FINE;
    let step = 1.0 / (PLACES * FINE) as f64;
    let kernel = |i: usize| {
        let x = (i as f64 - (count / 2) as f64) * step;
        sinc(x) * kaiser(x / LEAD as f64, 7.0)
    };
    let mut sums = vec![0.0; count + 1];
    for i in 1..=count {
        sums[i] = sums[i - 1] + 0.5 * step * (kernel(i - 1) + kernel(i));
    }
    let all = sums[count];
    let row = |place: usize| {
        std::array::from_fn(|tap| {
            let smooth = sums[(tap * PLACES + place) * FINE] / all;
            (smooth - (tap >= LEAD) as u32 as f64) as f32
        })
    };
    (0..=PLACES).map(row).collect()
}

/// The level of each source; they move in a straight line through a segment.
#[derive(Clone, Copy, Default)]
pub struct Mix {
    pub saw: f32,
    pub pulse: f32,
    pub sub: f32,
    pub noise: f32,
}

pub struct Wave {
    edges: Arc<Edges>,
    /// Where the cycle is, 0 to 1, and whether the pulse and the sub are up.
    phase: f32,
    pulse_up: bool,
    sub_up: bool,
    /// The part of the cycle the pulse is up, at the end of the last segment.
    width: f32,
    mix: Mix,
    /// The noise behind its low-pass, and what the high-pass takes off.
    hiss: f32,
    rumble: f32,
    soft: f32,
    slow: f32,
    /// The output, the last few samples still to be rounded.
    out: [f32; INNER + TAPS],
}

impl Wave {
    /// `phase` is where the cycle is found when the first note comes.
    pub fn new(sample_rate: f32, phase: f32) -> Wave {
        let inner = 2.0 * sample_rate;
        let pole = |hz: f32| super::super::kit::one_pole(hz, inner);
        Wave {
            edges: EDGES.get((), build_edges),
            phase: phase.max(0.0).min(0.999),
            pulse_up: false,
            sub_up: false,
            width: 0.5,
            mix: Mix::default(),
            hiss: 0.0,
            rumble: 0.0,
            // 330 kilohms and 100 picofarads; 1 microfarad and 4.7 kilohms.
            soft: pole(4823.0),
            slow: pole(33.9),
            out: [0.0; INNER + TAPS],
        }
    }

    /// Goes on by a time in which nothing was heard.
    pub fn skip(&mut self, cycles: f64) {
        let to = self.phase as f64 + cycles;
        let turns = to.floor();
        self.phase = ((to - turns) as f32).min(0.999_999_9);
        self.sub_up ^= (turns as i64) & 1 == 1;
        self.pulse_up = self.phase >= 1.0 - self.width;
    }

    /// Forgets what was still to come, for a wave that starts out of silence.
    pub fn start(&mut self, width: f32, mix: Mix) {
        self.out = [0.0; INNER + TAPS];
        self.width = width;
        self.mix = mix;
        self.pulse_up = self.phase >= 1.0 - width;
    }

    /// Adds an edge of `height` that lay `ago` samples before sample `at`.
    #[inline(always)]
    fn edge(&mut self, at: usize, ago: f32, height: f32) {
        let place = ago.max(0.0).min(1.0) * PLACES as f32;
        let row = (place as usize).min(PLACES - 1);
        let part = place - row as f32;
        let (a, b) = (&self.edges[row], &self.edges[row + 1]);
        let Some(out) = self.out[at..].first_chunk_mut::<TAPS>() else {
            return;
        };
        for k in 0..TAPS {
            out[k] += height * (a[k] + part * (b[k] - a[k]));
        }
    }

    /// The next segment: `step` cycles a sample, the pulse's width and the levels gliding
    /// to `width` and `mix`. `clock` counts the frames since the instrument was switched
    /// on: every voice's noise is the same one.
    pub fn render(&mut self, step: f32, width: f32, mix: Mix, clock: u64) -> [f32; INNER] {
        // What the last segment left to be rounded comes first in this one.
        self.out.copy_within(INNER.., 0);
        self.out[TAPS..].fill(0.0);
        let from = self.mix;
        let slope = |a: f32, b: f32| (b - a) * (1.0 / INNER as f32);
        let steps = Mix {
            saw: slope(from.saw, mix.saw),
            pulse: slope(from.pulse, mix.pulse),
            sub: slope(from.sub, mix.sub),
            noise: slope(from.noise, mix.noise),
        };
        // Never two cycles in one sample.
        let step = step.max(0.0).min(0.45);
        let a_cycle = 1.0 / step.max(1e-9);
        let width_step = slope(self.width, width);
        let mut phase = self.phase;
        let mut low = 1.0 - self.width;
        let mut pulse = self.pulse_up as u32 as f32 * 2.0 - 1.0;
        let mut sub = self.sub_up as u32 as f32 * 2.0 - 1.0;
        for i in 0..INNER {
            let at = i as f32;
            let levels = [
                from.saw + steps.saw * at,
                from.pulse + steps.pulse * at,
                from.sub + steps.sub * at,
            ];
            phase += step;
            low -= width_step;
            if pulse < 0.0 && phase >= low {
                pulse = 1.0;
                self.edge(i, (phase - low) * a_cycle, 2.0 * levels[1]);
            }
            if phase >= 1.0 {
                phase -= 1.0;
                // The saw falls, the pulse falls with it, and the sub turns over.
                sub = -sub;
                let fall = -2.0 * (levels[0] + levels[1]) + 2.0 * sub * levels[2];
                pulse = -1.0;
                self.edge(i, phase * a_cycle, fall);
                if phase >= low {
                    pulse = 1.0;
                    self.edge(i, (phase - low) * a_cycle, 2.0 * levels[1]);
                }
            }
            // What the pulse has on average does not pass the capacitor behind it.
            let still = 1.0 - 2.0 * low;
            self.out[i + LEAD] +=
                levels[0] * (2.0 * phase - 1.0) + levels[1] * (pulse - still) + levels[2] * sub;
        }
        self.phase = phase;
        self.pulse_up = pulse > 0.0;
        self.sub_up = sub > 0.0;
        self.width = width;
        self.mix = mix;
        if from.noise > 0.0 || mix.noise > 0.0 {
            self.noise(from.noise, steps.noise, clock);
        }
        std::array::from_fn(|i| self.out[i])
    }

    /// Adds the noise. It is a hash of the time, so that all voices have the same without
    /// knowing of each other, as from the instrument's one transistor.
    fn noise(&mut self, from: f32, step: f32, clock: u64) {
        // White of this RMS has an RMS of 1 behind the low-pass.
        let loud = ((2.0 - self.soft) / self.soft).sqrt() * 3f32.sqrt();
        let first = (clock as u32).wrapping_mul(2);
        let mut white = [0.0f32; INNER];
        for (i, x) in white.iter_mut().enumerate() {
            let mut h = first.wrapping_add(i as u32).wrapping_mul(0x9E37_79B9);
            h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
            h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
            h ^= h >> 15;
            *x = (h as i32) as f32 * (loud / 2_147_483_648.0);
        }
        for (i, x) in white.iter().enumerate() {
            self.hiss += self.soft * (x - self.hiss);
            self.rumble += self.slow * (self.hiss - self.rumble);
            self.out[i + LEAD] += (from + step * i as f32) * (self.hiss - self.rumble);
        }
    }

    pub fn phase(&self) -> f32 {
        self.phase
    }
}
