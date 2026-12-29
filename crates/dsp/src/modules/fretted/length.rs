//! The string's length: what the finger's filters take of a round trip, and the reading between
//! the rows that gives the rest.

use std::f32::consts::{PI, TAU};

use cubed_simd::f32x4;

use super::line::{Line, Way, SHORTEST, STAGES, TICK};

impl Line {
    /// Strings the line for a new note: a round trip of `period` frames in all.
    pub fn string_up(
        &mut self,
        period: f32,
        tight: f32,
        stages: usize,
        stage_delay: f32,
        losses: Way,
    ) {
        self.restage(stages, stage_delay);
        (self.losses, self.losses_goal) = (losses, losses);
        let way = period * (1.0 - tight.min(0.3)) - self.filters(period);
        self.way = way.max(SHORTEST);
        self.cells = (self.way + 0.5) as usize;
        self.bend = self.bend_goal;
        self.still();
        self.power_coef = 1.0 - (-(TICK as f32) / (1.5 * period)).exp();
        self.aim(self.way, self.way, TICK);
    }

    /// As [`Line::stop_at`], by the soft end of a finger. The string is a ring: what leaves the
    /// finger is what came to it, `filters` frames before. What was cut off, or is new, is under
    /// the finger, and there the wave goes smoothly from the one end to the other. What makes the
    /// losses and the stiffness is put into that ring as if it had always been as long: it would
    /// still give what was cut off otherwise, and then break off, which is heard as a hiss.
    pub fn press_at(&mut self, way: f32, filters: f32) {
        /// Frames in which the filters forget what was before.
        const AGAIN: usize = 4 * TICK;
        let was = self.cells;
        self.stop_at(way);
        let cells = self.cells;
        let need = cells + AGAIN + 16;
        if self.at < need {
            let more = need - self.at;
            self.wave.copy_within(0..self.at, more);
            self.at = need;
        }
        let at = self.at;
        // What is left of the string as it was, and how many rows are between its two ends.
        let new = cells.saturating_sub(was);
        let (begin, end) = (at - cells + (new - new / 2), at - new / 2);
        let gap = filters.max(0.0) + new as f32;
        let (from, to) = (self.wave[end - 1], self.wave[begin]);
        let between = |x: f32| {
            let x = (x / (gap + 1.0)).max(0.0).min(1.0);
            let x = x * x * (3.0 - 2.0 * x);
            [
                from[0] + x * (to[0] - from[0]),
                from[1] + x * (to[1] - from[1]),
            ]
        };
        for k in end..at {
            self.wave[k] = between((k - end + 1) as f32);
        }
        let whole = gap as usize;
        for k in 1..=(new - new / 2) + AGAIN + 12 {
            self.wave[begin - k] = if k <= whole {
                between(gap + 1.0 - k as f32)
            } else {
                self.wave[end - 1 - (k - whole - 1).min(end - begin - 1)]
            };
        }
        // (In pieces, for none may read what it wrote itself: the rows stay as they are.)
        let feed = std::mem::take(&mut self.feed);
        self.bend = self.bend_goal;
        self.at -= AGAIN;
        while self.at < at {
            let from = self.at;
            let n = TICK.min(at - from).min(self.whole.max(5) - 4);
            let mut rows = [[0.0; 2]; TICK];
            rows[..n].copy_from_slice(&self.wave[from..from + n]);
            self.travel::<0, false>(n, None);
            self.wave[from..from + n].copy_from_slice(&rows[..n]);
        }
        self.feed = feed;
    }

    /// Another stiffness: all-passes that come in begin where the last one is.
    pub fn restage(&mut self, stages: usize, stage_delay: f32) {
        let stages = stages.min(STAGES);
        for row in &mut self.chain {
            for j in self.stages + 1..=stages {
                row[2 * j] = row[2 * self.stages];
                row[2 * j + 1] = row[2 * self.stages + 1];
            }
        }
        self.stages = stages;
        self.stage_delay = stage_delay;
    }

    /// What the losses and the all-passes delay the fundamental, in frames.
    pub fn filters(&mut self, period: f32) -> f32 {
        let w = TAU as f64 / period as f64;
        let way = &self.losses_goal;
        let (sin, cos) = w.sin_cos();
        // Each loss is what a low-pass leaves out.
        let (mut re, mut im) = (1.0, 0.0);
        for k in 0..2 {
            let (lost, c) = (way.lost[k][0] as f64, way.corner[k] as f64);
            let (dr, di) = (1.0 - (1.0 - c) * cos, (1.0 - c) * sin);
            let size = dr * dr + di * di;
            re -= lost * (1.0 - c * dr / size);
            im -= lost * (c * di / size);
        }
        let lost = -im.atan2(re) / w;
        let mut top = 0.0;
        if way.top[0] > 0.0 {
            // (Alike in both directions.)
            let (much, c) = (way.top[0] as f64, way.top[1] as f64);
            let (dr, di) = (1.0 - (1.0 - c) * cos, (1.0 - c) * sin);
            let size = dr * dr + di * di;
            let (re, im) = (1.0 - much * (1.0 - c * dr / size), -much * c * di / size);
            top = -im.atan2(re) / w;
        }
        self.period = period;
        let less = 1.0 - way.lost[0][1] / way.lost[0][0].max(1e-9);
        let more = (less * lost as f32 + way.apart) / self.stages.max(1) as f32;
        let bend = |delay: f32| (1.0 - delay) / (1.0 + delay);
        self.bend_goal = [bend(self.stage_delay), bend(self.stage_delay + more)];
        let tan = (0.5 * w).tan();
        let stage = 2.0 * (self.stage_delay as f64 * tan).atan() / w;
        // (Every all-pass reads the one before it a frame late.)
        (lost + top + self.stages as f64 * (1.0 + stage)) as f32
    }

    /// Where the string goes in the next `n` frames.
    pub fn aim(&mut self, from: f32, to: f32, n: usize) {
        let middle = (0.5 * (from + to)).floor().max(4.0);
        self.whole = middle as usize;
        let apart = if self.stages > 0 {
            0.0
        } else {
            self.losses.apart
        };
        let one = |way: f32| {
            let part = way - middle;
            let up = weights(part);
            // (The all-passes hold the two directions apart. Without them the reading does, on
            // whichever side it is still between the middle rows: beyond them it would amplify.)
            let between = |x: &f32| (0.0..=1.0).contains(x);
            let side = [part + apart, part - apart].into_iter().find(between);
            let side = match side {
                _ if apart == 0.0 => up,
                Some(side) => weights(side),
                None => weights((part + apart).max(0.0).min(1.0)),
            };
            std::array::from_fn(|j| {
                // The oldest row comes first.
                let (k, l) = (7 - 2 * j, 6 - 2 * j);
                f32x4::from_array([up[k], side[k], up[l], side[l]])
            })
        };
        // A wave read faster than it was written is as strong as it was, only shorter: without
        // this a string whose tension beats would feed on it.
        let kept = f32x4::splat((1.0 - (to - from) / n as f32).max(0.1).sqrt());
        self.taps = one(from).map(|taps| taps * kept);
        if from == to {
            self.taps_step = [f32x4::splat(0.0); 4];
        } else {
            let goal: [f32x4; 4] = one(to).map(|taps| taps * kept);
            let part = f32x4::splat(1.0 / n as f32);
            for ((step, goal), taps) in self.taps_step.iter_mut().zip(goal).zip(self.taps) {
                *step = (goal - taps) * part;
            }
        }
        self.way = to;
        self.rest = (from == to).then_some(self.losses.apart);
    }

    /// Whether the reading stands where it was put.
    pub fn rests(&self) -> bool {
        self.rest == Some(self.losses.apart)
    }

    pub fn way(&self) -> f32 {
        self.way
    }

    /// The places follow the string as it is stretched or shortened.
    pub fn follow(&mut self) -> bool {
        let cells = (self.way + 0.5) as usize;
        std::mem::replace(&mut self.cells, cells) != cells
    }

    pub fn set_losses(&mut self, goal: Way, now: bool) {
        self.losses_goal = goal;
        if now {
            self.losses = goal;
        }
    }

    /// The resonator of what holds the string, on `hz`.
    pub fn tune_feed(&mut self, hz: f32) {
        if self.feed.hz == hz {
            return;
        }
        self.feed.hz = hz;
        self.feed.g = (PI * (hz / self.rate).min(0.4)).tan();
        self.feed.r = 0.12;
    }
}

/// Lagrange's weights of eight rows for a point `part` of the way from the fourth to the fifth.
/// In that middle they never add to what they read, at any frequency.
fn weights(part: f32) -> [f32; 8] {
    const UNDER: [f32; 8] = [
        -1.0 / 5040.0,
        1.0 / 720.0,
        -1.0 / 240.0,
        1.0 / 144.0,
        -1.0 / 144.0,
        1.0 / 240.0,
        -1.0 / 720.0,
        1.0 / 5040.0,
    ];
    let d = part + 3.0;
    let mut below = [1.0f32; 8];
    let mut above = 1.0;
    for k in 1..8 {
        below[k] = below[k - 1] * (d - (k - 1) as f32);
    }
    let mut out = [0.0; 8];
    for k in (0..8).rev() {
        out[k] = below[k] * above * UNDER[k];
        above *= d - k as f32;
    }
    out
}
