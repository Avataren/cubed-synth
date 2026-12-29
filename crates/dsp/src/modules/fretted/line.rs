//! One string as waves that run along it and back.
//!
//! A row of the line is the wave that left the finger so many frames ago, up and down and
//! sideways. It runs to the bridge (the middle of the line), turns over there and comes back;
//! at the finger it loses what a round trip costs, and leaves again. Everything that touches the
//! string or listens to it sits at a place `x` between the bridge (0) and the finger (1) and
//! meets every wave twice: on its way out, `a` frames after it left, and on its way back, `b`
//! frames after. The string's speed there is the difference of the two rows, how far it is from
//! rest the sum of all rows between them.
//!
//! A push gives both waves the same. What it does to the energy is exact (twice the push times
//! the speed), so a contact can be written that never gives back more than it was given: a spring
//! that is worked out with where the string will be at the end of the frame, in closed form
//! (after Chatziioannou and van Walstijn, "Energy conserving schemes for the simulation of
//! musical instrument contact dynamics", 2015, and Ducceschi, Bilbao, Willemsen and Serafin,
//! "Linearly-implicit schemes for collisions in musical acoustics", 2021). Losses and stiffness
//! only take or turn. So nothing here can run away, whatever the frets, the palm and the pick do.

use std::f32::consts::TAU;

use cubed_simd::cmp::SimdPartialOrd;
use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::frets::{Frets, LANES};
use super::pickup::{Coil, Late};

/// Frames between two looks at the controls; what moves goes in straight lines in between.
pub const TICK: usize = 32;
/// The most all-passes of the stiffness.
pub const STAGES: usize = 8;
/// The lowest pitch the line has room for, in Hz.
pub const LOWEST: f32 = 15.0;
/// The shortest line the reading fits into.
pub const SHORTEST: f32 = 9.0;
/// How much of the sideways motion is heard.
pub const SIDE: f32 = 0.3;

/// Up and down, and sideways.
pub type Two = [f32; 2];

/// Where something is on the string: the rows it meets, going and coming.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    pub a: usize,
    pub b: usize,
}

/// What a round trip costs and how it bends the pitch.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    /// What is left of each direction's wave.
    pub gain: Two,
    /// How much of what is above two corners is lost, of each direction, and the corners'
    /// coefficients. The first is where the air and the winding begin to brake, the second the metal itself.
    pub lost: [Two; 2],
    pub corner: Two,
    /// How far the two directions turn into each other in a round trip: sine and cosine.
    pub turn: Two,
    /// How much longer the way of the sideways motion is, in frames.
    pub apart: f32,
    /// How much of what a low-pass near the end of hearing leaves out is lost too, and its
    /// coefficient.
    pub top: Two,
}

impl Default for Way {
    fn default() -> Way {
        Way {
            gain: [1.0; 2],
            lost: [[0.0; 2]; 2],
            corner: [0.1, 0.5],
            turn: [0.0, 1.0],
            apart: 0.0,
            top: [0.0, 1.0],
        }
    }
}

pub struct Line {
    pub rate: f32,
    pub(super) wave: Vec<Two>,
    /// The next row to be written.
    pub(super) at: usize,
    /// The way of the wave from write to read, in frames.
    pub(super) way: f32,
    /// The whole round trip, with what the filters at the finger take of it.
    pub(super) period: f32,
    /// The whole rows of the way, for places.
    pub cells: usize,
    pub(super) whole: usize,
    pub(super) taps: [f32x4; 4],
    pub(super) taps_step: [f32x4; 4],
    /// How far apart the two directions were when the reading was last put somewhere to stay.
    pub(super) rest: Option<f32>,

    pub losses: Way,
    pub(super) losses_goal: Way,
    /// What is left of the motion up and down after a round trip beside that: the wood of the
    /// neck takes it while a note is young.
    pub kept: f32,
    slow: f32x4,
    /// The low-pass of [`Way::top`].
    dull: Two,

    pub(super) stages: usize,
    /// What makes the all-passes, for each direction: sideways the losses delay less, and
    /// the all-passes that much more.
    pub(super) bend: Two,
    pub(super) bend_goal: Two,
    pub stage_delay: f32,
    /// What each all-pass gave now, one and two frames ago; first the wave that enters them.
    pub(super) chain: [[f32; 2 * STAGES + 4]; 3],

    pub frets: Frets,
    /// A palm and a finger that lie on the string: where, and how much they take.
    pub touch: [(Place, f32); 2],
    /// Where the string is pushed.
    pub hand: Place,
    /// Two pickups of two coils, or of one.
    pub(super) coils: [[Coil; 2]; 2],
    pub twin: bool,
    /// How far the string is from rest over each pickup.
    pub swing: Two,
    pub(super) leak: f32,
    /// How near the magnets are: what a swing changes of what they hear.
    pub near: f32,
    pub blend: Two,
    /// What holds the string in motion: a resonator on one partial, and how hard it pushes.
    pub feed: Feed,
    /// What the string was pushed with lately.
    pub(super) late: Late,
    /// Whether the string's end at the finger still is where the finger is: what the rows are
    /// on average over some round trips, the weights so far and how many of how many frames.
    drift: Two,
    drift_frames: (usize, usize),
    /// The mean power of a row.
    pub power: f32,
    pub(super) power_coef: f32,
    pub loudest: f32,
}

/// The loudspeaker, or an electric bow: it pushes the string in step with one partial of it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Feed {
    pub(super) hz: f32,
    pub push: f32,
    step: f32,
    pub goal: f32,
    pub(super) g: f32,
    pub(super) r: f32,
    s: Two,
    /// The partial's power.
    pub power: f32,
}

impl Feed {
    fn pushes(&self) -> bool {
        self.push != 0.0 || self.goal != 0.0
    }
}

impl Line {
    pub fn new(rate: f32) -> Line {
        let longest = (rate / LOWEST) as usize + 32;
        let still = f32x4::splat(0.0);
        Line {
            rate,
            wave: vec![[0.0; 2]; longest + longest.max(1024)],
            at: longest,
            way: 100.0,
            period: 100.0,
            cells: 100,
            whole: 100,
            taps: [still; 4],
            taps_step: [still; 4],
            rest: None,
            losses: Way::default(),
            losses_goal: Way::default(),
            kept: 1.0,
            slow: still,
            dull: [0.0; 2],
            stages: 0,
            bend: [0.0; 2],
            bend_goal: [0.0; 2],
            stage_delay: 1.0,
            chain: [[0.0; 2 * STAGES + 4]; 3],
            frets: Frets::new(),
            touch: [(Place { a: 4, b: 5 }, 0.0); 2],
            hand: Place { a: 4, b: 5 },
            coils: [[Coil::default(); 2]; 2],
            twin: false,
            swing: [0.0; 2],
            leak: 1.0 - 12.0 / rate,
            near: 0.0,
            blend: [1.0, 0.0],
            feed: Feed::default(),
            late: Late::default(),
            drift: [0.0; 2],
            drift_frames: (0, 0),
            power: 0.0,
            power_coef: 0.0,
            loudest: 0.0,
        }
    }

    /// Takes all motion out of the string.
    pub fn still(&mut self) {
        self.at = self.keep();
        let begin = self.at - (self.cells + 24).min(self.at);
        self.wave[begin..self.at].fill([0.0; 2]);
        self.chain = [[0.0; 2 * STAGES + 4]; 3];
        self.slow = f32x4::splat(0.0);
        self.dull = [0.0; 2];
        self.frets.height = [f32x4::splat(0.0); LANES];
        self.watch();
        self.swing = [0.0; 2];
        self.feed.s = [0.0; 2];
        (self.feed.power, self.feed.push, self.feed.goal) = (0.0, 0.0, 0.0);
        (self.power, self.loudest) = (0.0, 0.0);
        (self.drift, self.drift_frames.0) = ([0.0; 2], 0);
    }

    pub(super) fn row(&self, age: usize) -> Two {
        self.wave[self.at.wrapping_sub(age).min(self.wave.len() - 1)]
    }

    /// The place `x` of the way from the bridge to the finger.
    pub fn place(&self, x: f32) -> Place {
        let n = self.cells;
        // The reading at the end of the line takes four rows: what sits there would touch a
        // wave that is half gone.
        let most = (n / 2).saturating_sub(1).max(4);
        let a = (0.5 * (n as f32 - x * self.period) + 0.5).max(0.0) as usize;
        let a = a.max(4).min(most);
        Place { a, b: n - a.min(n) }
    }

    /// How far the string is from rest there.
    pub(super) fn height(&self, place: Place) -> f32 {
        (place.a..place.b).map(|age| self.row(age + 1)[0]).sum()
    }

    // -----------------------------------------------------------------------
    // Setting it up

    /// Pulls the string aside at `x` by a jump of `jump` in the wave: it stands still, bent like
    /// a tent, held by a push of `jump` that has yet to let go. (What it does already goes on.)
    pub fn pull(&mut self, place: Place, jump: Two, round: f32) {
        let span = (place.b - place.a) as f32;
        let inside = 1.0 - span / round.max(span + 1.0);
        let low = [-(1.0 - inside) * jump[0], -(1.0 - inside) * jump[1]];
        let high = [inside * jump[0], inside * jump[1]];
        // (The rows as the next frame finds them, one older.)
        self.shift(low);
        for row in &mut self.wave[self.at - place.b..self.at - place.a] {
            *row = [row[0] + jump[0], row[1] + jump[1]];
        }
        let e = |x: Two| x[0] * x[0] + x[1] * x[1];
        self.power += inside * e(low) + (1.0 - inside) * e(high);
    }

    /// Adds the same to every wave in the line: nothing moves by it, the string only leans over,
    /// most at the finger and not at all at the bridge.
    fn shift(&mut self, low: Two) {
        let begin = self.at - (self.cells + 12).min(self.at);
        for row in &mut self.wave[begin..self.at] {
            *row = [row[0] + low[0], row[1] + low[1]];
        }
        for row in &mut self.chain {
            for (x, low) in row.iter_mut().zip(low.iter().cycle()) {
                *x += low;
            }
        }
        self.slow += f32x4::from_array([low[0], low[1], low[0], low[1]]);
        self.dull = [self.dull[0] + low[0], self.dull[1] + low[1]];
    }

    /// The finger holds its end of the string where it is: what adds up there is let out.
    fn straighten(&mut self, mean: Two) {
        self.shift([-mean[0], -mean[1]]);
        for k in 0..self.frets.in_use() {
            // (A string too short to have a place for a fret has its two ends the wrong way round.)
            let Place { a, b } = self.frets.place[k];
            let span = b as f32 - a as f32;
            self.lay(k, self.frets.height[k / 4][k % 4] - span * mean[0], false);
        }
    }

    /// Looks after the finger's end, with what the last `n` rows add up to.
    fn settle(&mut self, sum: Two, n: usize) {
        if self.drift_frames.0 == 0 {
            // (Six round trips of the string as it is now: the partials cancel in that window. In
            // a shorter one they do not, and the string would be moved nearer to the frets.)
            self.drift_frames.1 = (6 * self.cells).max(12 * TICK);
        }
        let (at, all) = self.drift_frames;
        // (Seen through a window that the partials cancel in.)
        let much = 1.0 - (TAU * (at as f32 + 0.5 * n as f32) / all as f32).cos();
        let much = much / all as f32;
        self.drift = [self.drift[0] + much * sum[0], self.drift[1] + much * sum[1]];
        self.drift_frames.0 += n;
        if at + n >= all {
            let mean = std::mem::take(&mut self.drift);
            if mean[0] * mean[0] + mean[1] * mean[1] > 1e-5 * self.power {
                self.straighten(mean);
            }
            self.drift_frames.0 = 0;
        }
    }

    /// The string's length changes at once: a finger comes down on it, or leaves it. What swings
    /// between the bridge and the nearer of the two places goes on.
    pub fn stop_at(&mut self, way: f32) {
        let was = self.cells;
        let cells = (way.max(SHORTEST) + 0.5) as usize;
        let at = self.at;
        if cells < was {
            // The part that is cut off is around the ends of the line.
            let cut = was - cells;
            let first = cut / 2;
            // The wave on its way out begins `first` rows later; that is all.
            self.at = at - first;
            // The rows that wait to be read are the ones beyond.
        } else {
            let more = (cells - was).min(self.wave.len());
            let first = more / 2;
            self.room(first + 8);
            let at = self.at;
            for k in 0..first {
                self.wave[at + k] = [0.0; 2];
            }
            self.at = at + first;
            // What lies behind the old end is stale.
            let end = self.at.saturating_sub(was + first);
            let begin = end.saturating_sub(more - first + 8);
            self.wave[begin..end].fill([0.0; 2]);
        }
        self.cells = cells;
        self.way = way.max(SHORTEST);
        let mut mean = [0.0f32; 2];
        for row in &self.wave[self.at - cells..self.at] {
            mean = [mean[0] + row[0], mean[1] + row[1]];
        }
        self.straighten(mean.map(|m| m / cells as f32));
        (self.drift, self.drift_frames.0) = ([0.0; 2], 0);
        self.aim(self.way, self.way, TICK);
    }

    /// Makes room for `n` rows more.
    fn room(&mut self, n: usize) {
        let len = self.wave.len();
        if self.at + n <= len {
            return;
        }
        let keep = self.keep();
        let from = self.at.saturating_sub(keep);
        self.wave.copy_within(from..self.at, 0);
        self.at -= from;
    }

    /// The rows behind the pen that may still be read.
    fn keep(&self) -> usize {
        (self.rate / LOWEST) as usize + TICK + 24
    }

    /// How far back the next frames look.
    fn reach(&self) -> usize {
        let frets = self.frets.place[..self.frets.in_use()].iter().map(|p| p.b);
        let far = frets.chain(self.touch.iter().map(|t| t.0.b)).max();
        let coils = self.coils[0][0].now[1] as usize;
        let far = far.unwrap_or(0).max(self.hand.b).max(coils);
        (far.max(self.cells).max(self.whole) + 12).min(self.keep())
    }

    // -----------------------------------------------------------------------
    // Letting it run

    /// `n` frames from frame `at` of the buffers on (up to [`TICK`]): `push` is the hand's, `heard`
    /// the pickups', `bridge` what the string pulls at the bridge.
    pub fn run(
        &mut self,
        at: usize,
        n: usize,
        push: Option<&[Two; TICK]>,
        heard: &mut [f32; TICK],
        bridge: Option<&mut [f32; TICK]>,
    ) {
        let at = at.min(TICK);
        let n = n.min(TICK - at);
        if n == 0 {
            return;
        }
        let push = push.map(|push| &push[at..at + n]);
        let heard = &mut heard[at..at + n];
        self.room(n);
        let need = self.reach() + TICK + 4;
        if self.at < need {
            // Fingers came down on it many times in a row.
            let more = need - self.at;
            self.wave.copy_within(0..self.at, more);
            self.wave[..more].fill([0.0; 2]);
            self.at = need;
        }
        let hits = self.hits(n, push.is_some());
        let touched = self.touch.iter().any(|t| t.1 > 0.0);
        self.late.begin(push, hits, touched, self.feed.pushes());
        match (hits, touched) {
            (0, false) => self.travel::<0, false>(n, push),
            (1, false) => self.travel::<1, false>(n, push),
            (_, false) => self.travel::<LANES, false>(n, push),
            (0, true) => self.travel::<0, true>(n, push),
            (1, true) => self.travel::<1, true>(n, push),
            (_, true) => self.travel::<LANES, true>(n, push),
        }
        if hits == LANES {
            let hit = self.pressed(n).position(|force| force > 0.0);
            self.frets.pass(n, hit, self.period);
        }
        self.listen(n, heard);
        let new = &self.wave[self.at - n..self.at];
        let (mut power, mut sum) = (0.0, [0.0f32; 2]);
        for row in new {
            power += row[0] * row[0] + row[1] * row[1];
            sum = [sum[0] + row[0], sum[1] + row[1]];
        }
        let power = power / n as f32;
        self.loudest = power;
        let coef = self.power_coef * n as f32 / TICK as f32;
        self.power += coef * (power - self.power);
        self.settle(sum, n);
        if let Some(bridge) = bridge {
            let half = self.cells / 2;
            let mut rows = [[0.0; 2]; TICK + 1];
            self.met(half, n, &mut rows);
            for (out, row) in bridge[at..at + n].iter_mut().zip(&rows[1..]) {
                *out = row[0] + SIDE * row[1];
            }
        }
    }

    /// `HITS`: how many vectors of frets count.
    #[inline(never)]
    pub(super) fn travel<const HITS: usize, const TOUCHED: bool>(
        &mut self,
        n: usize,
        push: Option<&[Two]>,
    ) {
        let reach = self.reach();
        let from = self.at.saturating_sub(reach);
        let now = self.at - from;
        let driven = self.driven();
        let rows = &mut self.wave[from..self.at + n];
        let part = f32x4::splat(1.0 / TICK as f32);
        let (is, goal) = (self.losses, self.losses_goal);
        let four = |a: Two| f32x4::from_array([a[0], a[1], a[0], a[1]]);
        let pairs = |a: Two| f32x4::from_array([a[0], a[0], a[1], a[1]]);
        let all = |a: [Two; 2]| f32x4::from_array([a[0][0], a[0][1], a[1][0], a[1][1]]);
        let (mut gain, mut lost) = (four(is.gain), all(is.lost));
        let corner = pairs(goal.corner);
        let gain_step = (four([goal.gain[0] * self.kept, goal.gain[1]]) - gain) * part;
        let lost_step = (all(goal.lost) - lost) * part;
        let [sin, cos] = is.turn;
        let mut bend = four(self.bend);
        let bend_step = (four(self.bend_goal) - bend) * part;
        let stages = self.stages;
        let [c0, c1, c2] = &mut self.chain;
        let (mut new, mut last, mut before) = (c0, c1, c2);
        let (mut taps, taps_step) = (self.taps, self.taps_step);
        let mut slow = self.slow;
        let frets = &mut self.frets;
        let count = frets.left(n);
        let lanes = |all: &[f32x4; LANES]| -> [f32x4; HITS] { std::array::from_fn(|k| all[k]) };
        let (floor, hold, impact) = (
            lanes(&frets.floor),
            lanes(&frets.hold),
            lanes(&frets.impact),
        );
        let (mut height, mut close, gives) = (lanes(&frets.height), frets.close, frets.back);
        let place: [[Place; 4]; HITS] =
            std::array::from_fn(|lane| std::array::from_fn(|k| frets.place[4 * lane + k]));
        let mut dull = self.dull;
        let mut top = is.top[0];
        let top_step = (goal.top[0] - top) / TICK as f32;
        let dulls = top > 0.0 || goal.top[0] > 0.0;
        let mut feed = self.feed;
        let feeds = feed.pushes();
        feed.step = (feed.goal - feed.push) / TICK as f32;
        let (g, r) = (feed.g, feed.r);
        let share = 1.0 / (1.0 + g * (r + g));
        let first = now - self.whole.min(now - 4) - 4;
        for i in 0..n {
            // The wave of a round trip ago, between the rows.
            let eight: &[f32] = rows[first + i..first + i + 8].as_flattened();
            let mut sum = f32x4::splat(0.0);
            for (j, tap) in taps.iter_mut().enumerate() {
                sum += *tap * f32x4::from_slice(&eight[4 * j..]);
                *tap += taps_step[j];
            }
            // The two directions next to each other, twice.
            let (v, h) = (sum[0] + sum[2], sum[1] + sum[3]);
            let x = f32x4::from_array([v, h, v, h]);
            // Losses.
            slow += corner * (x - slow);
            let gone = lost * (x - slow);
            let kept = gain * x;
            gain += gain_step;
            lost += lost_step;
            let (mut v, mut h) = (kept[0] - gone[0] - gone[2], kept[1] - gone[1] - gone[3]);
            if dulls {
                for (x, low) in [&mut v, &mut h].into_iter().zip(&mut dull) {
                    *low += goal.top[1] * (*x - *low);
                    *x -= top * (*x - *low);
                }
                top += top_step;
            }
            // Stiffness: high partials go round sooner. Every all-pass reads what the one
            // before it gave a frame ago, so they all run at once.
            new[0] = v;
            new[1] = h;
            let mut j = 0;
            while j < stages {
                let at = 2 * j;
                let input = f32x4::from_slice(&last[at..]);
                let own = f32x4::from_slice(&last[at + 2..]);
                let older = f32x4::from_slice(&before[at..]);
                (bend * (input - own) + older).copy_to_slice(&mut new[at + 2..]);
                j += 2;
            }
            bend += bend_step;
            let (v, h) = (new[2 * stages], new[2 * stages + 1]);
            (new, last, before) = (before, new, last);
            // The two directions turn into each other.
            let here = now + i;
            rows[here] = [cos * v - sin * h, sin * v + cos * h];

            if let Some(push) = push {
                let [v, h] = push[i];
                let (a, b) = (here - self.hand.a, here - self.hand.b);
                rows[a][0] += v;
                rows[a][1] += h;
                rows[b][0] -= v;
                rows[b][1] -= h;
            }
            if HITS > 0 && i < count {
                // (No two frets have a row in common: each is worked out as if it were alone.)
                for lane in 0..HITS {
                    let a: [usize; 4] = std::array::from_fn(|k| here - place[lane][k].a);
                    let b: [usize; 4] = std::array::from_fn(|k| here - place[lane][k].b);
                    let out = f32x4::from_array(std::array::from_fn(|k| rows[a[k]][0]));
                    let back = f32x4::from_array(std::array::from_fn(|k| rows[b[k]][0]));
                    let speed = out - back;
                    let none = f32x4::splat(0.0);
                    // How deep the string is in the fret, and would be if it did not push.
                    let deep = floor[lane] - height[lane];
                    if HITS == 1 {
                        close = close.simd_max(deep);
                    }
                    let free = deep - speed;
                    let force = hold[lane] * (deep.simd_max(none) + free);
                    let force = force.simd_min(free.simd_max(none)).simd_max(none);
                    // It gives back less than it takes.
                    let leaving = (speed + force).simd_gt(none);
                    let force = leaving.select(force * f32x4::splat(gives), force);
                    // A dashpot in parallel with the spring, only on the way in. Count the
                    // part of the step inside the fret, after the spring's push. Even at full
                    // damping this can only stop the string, never reverse its velocity.
                    let entering = (free.simd_min(-speed) - force).simd_max(none);
                    let force = force + impact[lane] * entering;
                    height[lane] += speed + force;
                    self.late.frets[i][lane] = force;
                    if force.reduce_sum() > 0.0 {
                        for k in 0..4 {
                            rows[a[k]][0] += force[k];
                            rows[b[k]][0] -= force[k];
                        }
                    }
                }
            } else if HITS > 0 {
                self.late.frets[i] = [f32x4::splat(0.0); LANES];
            }
            if TOUCHED {
                for (k, (place, takes)) in self.touch.into_iter().enumerate() {
                    if takes > 0.0 {
                        let (a, b) = (here - place.a, here - place.b);
                        for lane in 0..2 {
                            let brake = takes * (rows[a][lane] - rows[b][lane]);
                            rows[a][lane] -= brake;
                            rows[b][lane] += brake;
                            self.late.touch[k][i][lane] = -brake;
                        }
                    }
                }
            }
            if feeds {
                let (a, b) = (here - driven.a, here - driven.b);
                let x = rows[a][0] - rows[b][0];
                let high = (x - (r + g) * feed.s[0] - feed.s[1]) * share;
                let band = g * high + feed.s[0];
                let low = g * band + feed.s[1];
                feed.s = [g * high + band, g * band + low];
                let y = r * band;
                feed.power += 0.0015 * (y * y - feed.power);
                feed.push += feed.step;
                let y = feed.push * y;
                rows[a][0] += y;
                rows[b][0] -= y;
                self.late.feed[i] = y;
            }
        }
        self.at += n;
        self.taps = taps;
        self.slow = slow;
        self.dull = dull;
        self.bend = [bend[0], bend[1]];
        frets.height[..HITS].copy_from_slice(&height);
        frets.close = close;
        self.feed = feed;
        self.losses.gain = [gain[0], gain[1]];
        self.losses.lost = [[lost[0], lost[1]], [lost[2], lost[3]]];
        self.losses.corner = goal.corner;
        self.losses.turn = goal.turn;
        self.losses.apart = goal.apart;
        let there = (top - goal.top[0]).abs() < 1e-6;
        self.losses.top = if there { goal.top } else { [top, goal.top[1]] };
        // The rows in the order the next call takes them.
        self.chain.rotate_right(n % 3);
    }

    /// Whether everything in here is a number of a size that sounds have.
    pub fn sane(&self) -> bool {
        self.power.is_finite() && self.power < 1e6 && self.feed.power.is_finite()
    }
}
