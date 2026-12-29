//! Four strings side by side, each under a bow of its own.
//!
//! A string is two delay lines that meet at the bow: waves of velocity run from it to the
//! bridge and to the finger and come back upside down, a little weaker and rounder. At the
//! bow the hair holds the string as long as the force this needs is less than rosin can bear.
//! Then it slips, until the wave from the finger brings the string back up to the bow's speed.
//! That makes the corner of Helmholtz's motion, and everything that is not yet that motion: the
//! scrape and the double slips of a note's first moments.
//!
//! What rosin bears depends on its warmth, not on its speed (Smith and Woodhouse, "The tribology
//! of rosin", 2000): a slip warms the contact, which softens it, and it is hard again a moment
//! after it sticks. A limit that is known before the motion is solved leaves one solution to
//! find, a clamp, and none of the ambiguity of a friction curve.
//!
//! The string also twists as the hair drags at its skin. Those waves die within a few turns
//! and are not followed: the string gives way to the hair by as much more (Woodhouse and Loach,
//! "The torsional behaviour of cello strings", 1999), which calms what rattles between bow and
//! bridge.
//!
//! Everything is in units of the string: its impedance is 1, and so is the speed of a bow at
//! its usual pace.

use cubed_simd::f32x4;

use crate::modules::kit::exp2;

/// Strings worked out together.
pub const FOUR: usize = 4;

/// The lowest string there is room for, in Hz.
pub const LOWEST_HZ: f32 = 24.0;
/// The shortest string, in samples: a turn needs a place for the bow and one for the filters.
pub const SHORTEST: f32 = 9.6;

/// How far the skin of the string gives way under a force, against a string that cannot twist:
/// the waves of twist meet 2.5 times the resistance.
const GIVE: f32 = 0.5 * (1.0 + 1.0 / 2.5);

/// What sliding rosin bears of what sticking rosin does, at its warmest.
const SOFT: f32 = 0.35;
/// How warm a slip makes the contact, and how fast that is gone, as a part of a turn. (On a
/// real string that is a tenth of a millisecond at any pitch. In turns, a high string
/// speaks as readily as a low one.)
const HEAT: f32 = 0.5;
const COOL: f32 = 0.02;

/// What is left of a wave at the finger and at the bridge.
const FINGER: f32 = 0.995;
const BRIDGE: f32 = 0.99;
/// Where they round it, in Hz, for a string at 262 Hz. A string an octave higher has twice as
/// many turns to lose its highs in, and loses them as fast by the clock.
const ROUND: [f32; 2] = [16_000.0, 13_000.0];

/// What the player does with one of the strings, from one look to the next.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bow {
    /// Turns a second.
    pub hz: [f32; FOUR],
    /// How strongly the arm works: what warms the rosin is seen against that, so that a string
    /// speaks as readily under a slow bow as under a quick one.
    pub pace: [f32; FOUR],
    /// Speed and force of the bow, and how rough its hair is.
    pub speed: [f32; FOUR],
    pub force: [f32; FOUR],
    pub hair: [f32; FOUR],
    /// How loud it is heard.
    pub level: [f32; FOUR],
    /// Where the bow of the first string is drawn to, as a part of the string from the bridge; 0
    /// if the bows stay where they are. (All four go along.)
    pub place: f32,
}

pub struct Four {
    /// The way to the finger and back, a line for each string, and to the bridge and back.
    finger: [Vec<f32>; FOUR],
    bridge: Vec<f32x4>,
    /// How much of the lines to the fingers and to the bridge goes round, a power of two: as
    /// little as the note needs, for a hundred voices are to find theirs near at hand.
    span: [usize; 2],
    /// How much of the fingers' lines is this note's: at first one turn, so that a string cannot
    /// grow by more than it has been played.
    known: usize,
    at: usize,
    /// The waves behind the filters at both ends.
    rounded: [f32x4; 2],
    warm: f32x4,
    /// Samples to the bridge and back, which is as far for all four, and to the finger and back.
    near: usize,
    /// The first of these to the part of a sample, for a bow that moves; else 0.
    reach: f32,
    far: [f32; FOUR],
    /// Where the bows were at the end of what has been played.
    speed: [f32; FOUR],
    force: [f32; FOUR],
    level: [f32; FOUR],
    round: [f32; 2],
    cool: f32,
    sample_rate: f32,
}

/// The most frames worked out at once.
const PIECE: usize = 128;

/// How much of the beginning of a finger's line stands once more behind its end, so that nobody
/// who reads on over it has to turn. (Pieces are of whole fours, and so is this.)
const AGAIN: usize = PIECE + 8;

/// Where a piece is worked out: what it needs for as long as that takes.
pub struct Scratch {
    coming: [f32x4; PIECE + 4],
    back: [f32x4; 2 * PIECE],
    to_finger: [f32x4; PIECE],
}

/// What moves evenly through a piece, a step after every four frames.
#[derive(Clone, Copy)]
struct Line {
    now: f32x4,
    step: f32x4,
}

impl Line {
    /// From one place at the first of `n` frames to another after the last.
    fn new(from: f32x4, to: f32x4, n: usize) -> Line {
        let step = (to - from) * f32x4::splat(4.0 / n as f32);
        // (What holds for four frames is what is right in the middle of them.)
        let now = from + step * f32x4::splat(0.375);
        Line { now, step }
    }
}

/// Four strings during a piece: how much each of four samples counts in what is between them,
/// speed, force and loudness of the bow, its hair and how it heats, and what `Four` calls the
/// same.
#[derive(Clone, Copy)]
struct Run {
    cubic: [Line; 4],
    /// The same on the way to the bridge, under a bow that moves.
    bridge: [Line; 4],
    speed: Line,
    force: Line,
    level: Line,
    hair: f32x4,
    heat: f32x4,
    rounded: [f32x4; 2],
    warm: f32x4,
    near: usize,
}

/// The cubic through four samples that lies `t` of a sample before the third.
fn cubic(t: f32x4) -> [f32x4; 4] {
    let v = f32x4::splat;
    let bend = v(0.5) * t * (v(1.0) + t);
    let twist = v(1.0 / 3.0) * bend * (v(1.0) - t);
    [
        v(0.0) - twist,
        bend + v(3.0) * twist,
        v(1.0) + t - v(2.0) * bend - v(3.0) * twist,
        bend + twist - t,
    ]
}

/// How far it is to the fingers and, for a bow that moves, to the bridge at the end of what is
/// played next.
struct Plan {
    far: [f32; FOUR],
    reach: f32,
}

/// What the ends of the strings leave of a wave, and what the hair keeps of its heat.
#[derive(Clone, Copy)]
struct Keep {
    round: [f32x4; 2],
    cool: f32x4,
}

impl Run {
    /// One frame of the string and the bow: the force on the bridge.
    #[inline(always)]
    fn frame<const MOVES: bool>(
        &mut self,
        i: usize,
        keep: &Keep,
        grain: f32x4,
        desk: &mut Scratch,
    ) -> f32x4 {
        let v = f32x4::splat;
        let coming = &desk.coming;
        // The wave from the finger, between the samples.
        let [a, b, c, d] = self.cubic.map(|line| line.now);
        let from_finger =
            (coming[i] * a + coming[i + 1] * b) + (coming[i + 2] * c + coming[i + 3] * d);
        let from_bridge = if MOVES {
            let back = |after: usize| desk.back[(i + after) & (2 * PIECE - 1)];
            let [a, b, c, d] = self.bridge.map(|line| line.now);
            (back(2 * PIECE - 2) * a + back(2 * PIECE - 1) * b) + (back(0) * c + back(1) * d)
        } else {
            desk.back[i]
        };
        let [round_a, round_b] = &mut self.rounded;
        *round_a += keep.round[0] * (from_finger - *round_a);
        *round_b += keep.round[1] * (from_bridge - *round_b);
        let down = v(-FINGER) * *round_a;
        let up = v(-BRIDGE) * *round_b;

        // The hair bears so much, and takes what it needs of it.
        let bears = v(SOFT) + v(1.0 - SOFT) / (v(1.0) + self.warm * self.warm);
        let limit = (self.force.now * (v(1.0) + grain * self.hair)) * bears;
        let need = self.speed.now - down - up;
        let pull = least(most(need * v(1.0 / GIVE), v(0.0) - limit), limit);
        let slip = need - pull * v(GIVE);
        self.warm = self.warm * keep.cool + self.heat * size(pull * slip);

        let pull = v(0.5) * pull;
        desk.to_finger[i] = up + pull;
        desk.back[(i + self.near) & (2 * PIECE - 1)] = down + pull;
        (from_bridge - up) * self.level.now
    }

    /// A piece of a row by itself.
    fn piece<const MOVES: bool>(
        &mut self,
        keep: &Keep,
        grains: &[f32x4],
        desk: &mut Scratch,
        out: &mut [f32x4],
    ) {
        let mut a = *self;
        let grains = grains.as_chunks::<4>().0;
        for ((four, out), x) in (out.as_chunks_mut::<4>().0.iter_mut().enumerate()).zip(grains) {
            for i in 0..4 {
                out[i] += a.frame::<MOVES>(4 * four + i, keep, x[i], desk);
            }
            a.step::<MOVES>();
        }
        *self = a;
    }

    /// On to the next four frames.
    #[inline(always)]
    fn step<const MOVES: bool>(&mut self) {
        // (Not as a loop: it would not be taken apart.)
        let [a, b, c, d] = &mut self.cubic;
        a.now += a.step;
        b.now += b.step;
        c.now += c.step;
        d.now += d.step;
        if MOVES {
            for line in &mut self.bridge {
                line.now += line.step;
            }
        }
        self.speed.now += self.speed.step;
        self.force.now += self.force.step;
        self.level.now += self.level.step;
    }
}

/// Adds `out.len()` frames of the force on the bridges to `out`, for strings of a middle pitch
/// `hz`. `bows`: where every string and bow will be at the end of them; `grains`: noise for each
/// row's hair, as many frames, between -1 and 1.
///
/// Two rows go side by side: a string waits most of the time for its own last frame, and that is
/// time for another one.
pub fn play<const ROWS: usize>(
    mut rows: [&mut Four; ROWS],
    hz: f32,
    sags: [f32; ROWS],
    bows: [&Bow; ROWS],
    fresh: bool,
    grains: [&[f32x4]; ROWS],
    desks: &mut [Scratch; 2],
    out: &mut [f32x4],
) {
    let frames = out.len();
    let plans: [_; ROWS] =
        std::array::from_fn(|r| rows[r].plan(hz, sags[r], bows[r], fresh, frames));
    let size = plans.iter().map(|(_, size)| *size).min().unwrap_or(1);
    let Some(first) = rows.first() else {
        return;
    };
    let keep = Keep {
        round: first.round.map(f32x4::splat),
        cool: f32x4::splat(1.0 - first.cool),
    };
    for (piece, out) in out.chunks_mut(size).enumerate() {
        let done = piece * size;
        let n = out.len().min(PIECE);
        let part = [done, done + n].map(|at| at as f32 / frames as f32);
        let mut runs: [Run; ROWS] =
            std::array::from_fn(|r| rows[r].fetch(&plans[r].0, bows[r], part, n, &mut desks[r]));
        let own = |r: usize| &grains[r][done..done + n];
        let [desk, other] = &mut *desks;
        // (Written out, for a loop over the two would not be taken apart.)
        match &mut runs[..] {
            [one, two] => {
                let (mut a, mut b) = (*one, *two);
                let grains = own(0)
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(own(1).as_chunks::<4>().0);
                for ((four, out), (x, y)) in out[..n]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .enumerate()
                    .zip(grains)
                {
                    for i in 0..4 {
                        let force = a.frame::<false>(4 * four + i, &keep, x[i], desk);
                        let other = b.frame::<false>(4 * four + i, &keep, y[i], other);
                        out[i] = (out[i] + force) + other;
                    }
                    a.step::<false>();
                    b.step::<false>();
                }
                (*one, *two) = (a, b);
            }
            [one] if bows[0].place > 0.0 => one.piece::<true>(&keep, own(0), desk, &mut out[..n]),
            [one] => one.piece::<false>(&keep, own(0), desk, &mut out[..n]),
            _ => {}
        }
        for (r, run) in runs.iter().enumerate() {
            rows[r].store(run, n, &mut desks[r]);
        }
    }
    for (r, row) in rows.iter_mut().enumerate() {
        row.far = plans[r].0.far;
        row.reach = plans[r].0.reach;
        (row.speed, row.force, row.level) = (bows[r].speed, bows[r].force, bows[r].level);
    }
}

impl Scratch {
    pub fn new() -> Box<[Scratch; 2]> {
        let zero = f32x4::splat(0.0);
        Box::new([(); 2].map(|_| Scratch {
            coming: [zero; PIECE + 4],
            back: [zero; 2 * PIECE],
            to_finger: [zero; PIECE],
        }))
    }
}

impl Four {
    pub fn new(sample_rate: f32) -> Four {
        let room =
            |seconds: f32| ((seconds * sample_rate) as usize + PIECE + 8).next_power_of_two();
        let zero = f32x4::splat(0.0);
        let [finger, bridge] = [1.0, 0.26].map(|part| room(part / LOWEST_HZ));
        Four {
            finger: std::array::from_fn(|_| vec![0.0; finger + AGAIN]),
            bridge: vec![zero; bridge],
            span: [finger, bridge],
            known: 0,
            at: 0,
            rounded: [zero; 2],
            warm: zero,
            near: 8,
            reach: 0.0,
            far: [100.0; FOUR],
            speed: [0.0; FOUR],
            force: [0.0; FOUR],
            level: [0.0; FOUR],
            round: [0.5; 2],
            cool: 0.5,
            sample_rate,
        }
    }

    /// (What is on the lines stays there: the next note writes over as much of it as it reads.)
    pub fn stop(&mut self) {
        let zero = f32x4::splat(0.0);
        self.at = 0;
        self.known = 0;
        self.rounded = [zero; 2];
        self.warm = zero;
        (self.speed, self.force) = ([0.0; FOUR], [0.0; FOUR]);
    }

    /// The coefficients of the ends for strings around `hz`, and how late the filters are at
    /// that pitch, in samples.
    fn ends(&mut self, hz: f32) -> f32 {
        let up = (hz * (1.0 / 262.0)).sqrt();
        let turn = std::f32::consts::TAU / self.sample_rate;
        let w = hz * turn;
        let (sin, cos) = w.sin_cos();
        let mut late = 0.0;
        let ends = [ROUND[0], ROUND[1]];
        for (round, at) in self.round.iter_mut().zip(ends) {
            let keep = exp2(-(at * up * turn).min(9.0) * std::f32::consts::LOG2_E);
            *round = 1.0 - keep;
            late += (keep * sin).atan2(1.0 - keep * cos) / w;
        }
        self.cool = (1.0 / (COOL * self.sample_rate / hz).max(1.0)).min(0.63);
        late
    }

    /// Strings are laid under the bows: `hz` of the note, `place` of the bows as a part of the
    /// string from the bridge. `going`: how much of Helmholtz's motion is in them already, as
    /// a part of what a bow of speed 1 would settle on, for each string where in its turn it is.
    /// `moves`: the bow will not stay at its place.
    pub fn string(&mut self, hz: f32, place: f32, going: f32, begin: [f32; FOUR], moves: bool) {
        let turn = (self.sample_rate / hz).max(SHORTEST);
        self.near = ((turn * place).round() as usize).clamp(1, self.bridge.len() - 2);
        self.stop();
        self.reach = 0.0;
        let line = ((1.25 * turn) as usize + PIECE + 8).next_power_of_two();
        let line = line.min(self.finger[0].len() - AGAIN);
        // (A bow that moves goes farther out, and reads between the samples.)
        let far = self.near + moves as usize * (self.near / 2 + 4);
        let first = (far + PIECE).next_power_of_two();
        self.span = [line, first.min(self.bridge.len())];
        self.known = (turn as usize + 8).min(line);
        // Both waves are one sawtooth, seen from either side of the bow. (The lines begin
        // at their first place, so what was before is at their ends.)
        let near = self.near as f32 / turn;
        let high = going / near;
        for (finger, begin) in self.finger.iter_mut().zip(begin) {
            let last = &mut finger[line - self.known..line];
            sawtooth(last, high, turn, begin - 0.5 * near);
        }
        // (A number this large leaves no room for what is behind the point: that rounds.)
        let round = f32x4::splat(12_582_912.0);
        let (high, step) = (f32x4::splat(high), 1.0 / turn);
        let begin = f32x4::from_array(begin) + f32x4::splat(0.5 * near - 0.5);
        let end = self.span[1];
        let last = &mut self.bridge[end - far.min(end)..end];
        for (i, wave) in last.iter_mut().rev().enumerate() {
            let at = begin - f32x4::splat((i + 1) as f32 * step);
            *wave = high * (at - ((at + round) - round));
        }
    }

    /// More of the lines goes round if a string has slid down to where `hz` needs it. (What went
    /// round so far then stands there twice, and either is found where it is looked for.)
    fn widen(&mut self, hz: f32) {
        let need = (self.sample_rate / hz) as usize + PIECE + 8;
        while self.span[0] < need && self.span[0] < self.finger[0].len() - AGAIN {
            let line = self.span[0];
            for finger in &mut self.finger {
                finger.copy_within(..line, line);
                finger.copy_within(..AGAIN, 2 * line);
            }
            self.known = self.known.min(line);
            self.span[0] = 2 * line;
        }
    }

    /// The lengths the strings are to have after the next `n` frames, for a middle pitch `hz`,
    /// and in how short pieces they get there. `sag`: by how many samples friction makes a turn
    /// longer. A `fresh` string begins at its length, others glide there.
    fn plan(&mut self, hz: f32, sag: f32, bow: &Bow, fresh: bool, n: usize) -> (Plan, usize) {
        let late = self.ends(hz) + sag;
        self.widen(bow.hz.iter().fold(f32::MAX, |low, hz| low.min(*hz)));
        // (A bow stands where it is, but on a string that is stopped far higher it would soon
        // stand at the finger.)
        let shortest = self.sample_rate / bow.hz.iter().fold(1.0, |high: f32, hz| high.max(*hz));
        self.near = self.near.min((0.3 * shortest) as usize).max(1);
        let reach = if bow.place > 0.0 {
            // (Two samples at least: one more is read than the bow has got to.)
            let most = (0.3 * shortest).min(self.span[1] as f32 - PIECE as f32 - 4.0);
            (bow.place * shortest).min(most).max(2.0)
        } else {
            0.0
        };
        // (A leap here as well, if the note is another one.)
        if fresh || self.reach == 0.0 || (reach - self.reach).abs() > 0.125 * n as f32 {
            self.reach = reach;
        }
        let near = if reach > 0.0 { reach } else { self.near as f32 };
        let long = (self.span[0] - PIECE).min(self.known) as f32 - 4.0;
        self.known += n;
        let goal: [f32; FOUR] = std::array::from_fn(|k| {
            let turn = self.sample_rate / bow.hz[k];
            (turn - late - near).max(5.0).min(long)
        });
        for (far, goal) in self.far.iter_mut().zip(goal) {
            // (A leap is another place for the finger, and no slide there.)
            if fresh || (goal - *far).abs() > 0.125 * n as f32 {
                *far = goal;
            }
        }
        // The waves from the fingers are fetched a piece at a time: one short enough that its
        // end is on the way already, and that neither a string's length nor the bow
        // moves by more than half a sample during it.
        let way = (0..FOUR).map(|k| (goal[k] - self.far[k]).abs());
        let way = way.fold((reach - self.reach).abs(), f32::max);
        let pieces = (way * 2.0) as usize + 1;
        let short = (0..FOUR).map(|k| goal[k].min(self.far[k]));
        let short = (short.fold(f32::MAX, f32::min) as usize).saturating_sub(1) & !3;
        // (A string that was at rest has nothing on its way yet: a piece misses only silence.)
        let short = if short == 0 { PIECE } else { short };
        let size = n.div_ceil(pieces).max(1);
        let most = if reach > 0.0 { PIECE - 8 } else { PIECE };
        let size = size.next_multiple_of(4).min(short).min(most);
        (Plan { far: goal, reach }, size)
    }

    /// Gets a piece ready: `part` of the way, at its first frame and after its last, from where
    /// strings and bow were to where they will be.
    fn fetch(&self, goal: &Plan, bow: &Bow, part: [f32; 2], n: usize, desk: &mut Scratch) -> Run {
        let between = |a: &[f32; FOUR], b: &[f32; FOUR], t: f32| -> [f32; FOUR] {
            std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
        };
        let line = |a: &[f32; FOUR], b: &[f32; FOUR]| {
            let [from, to] = part.map(|t| f32x4::from_array(between(a, b, t)));
            Line::new(from, to, n)
        };
        let far = part.map(|t| between(&self.far, &goal.far, t));
        // The four samples are the ones around the shorter length's.
        let whole: [usize; FOUR] = std::array::from_fn(|k| far[0][k].min(far[1][k]) as usize);
        let rest = far.map(|far| std::array::from_fn(|k| far[k] - whole[k] as f32));
        // What comes from the fingers, each string's from its own place on.
        let lanes = std::array::from_fn(|k| {
            let from = self.at.wrapping_sub(whole[k] + 2) & (self.span[0] - 1);
            &self.finger[k][from..from + PIECE + 4]
        });
        weave(lanes, &mut desk.coming, n + 3);
        // What comes from the bridge: some of it is not yet played.
        let bridge = &self.bridge[..self.span[1]];
        let reach = part.map(|t| self.reach + (goal.reach - self.reach) * t);
        let near = if goal.reach > 0.0 {
            // (And from the two samples before.)
            let near = reach[0].min(reach[1]) as usize;
            let last = &mut desk.back[2 * PIECE - 2..];
            fetch(bridge, self.at.wrapping_sub(near + 2), last);
            near
        } else {
            self.near
        };
        let old = (n + (goal.reach > 0.0) as usize).min(near);
        fetch(bridge, self.at.wrapping_sub(near), &mut desk.back[..old]);
        let heat = bow
            .pace
            .map(|pace| HEAT * self.cool / pace.max(0.01).powi(2));
        // (As even steps from the first cubic to the last they are late by what they should be all
        // the way, for that is a sum of theirs.)
        let [from, to] = rest.map(|rest| cubic(f32x4::from_array(rest)));
        let [nearer, later] = reach.map(|reach| cubic(f32x4::splat(reach - near as f32)));
        Run {
            cubic: std::array::from_fn(|i| Line::new(from[i], to[i], n)),
            bridge: std::array::from_fn(|i| Line::new(nearer[i], later[i], n)),
            speed: line(&self.speed, &bow.speed),
            force: line(&self.force, &bow.force),
            level: line(&self.level, &bow.level),
            hair: f32x4::from_array(bow.hair),
            heat: f32x4::from_array(heat),
            rounded: self.rounded,
            warm: self.warm,
            near: near.min(PIECE),
        }
    }

    /// Writes down what a piece has made of it.
    fn store(&mut self, run: &Run, n: usize, desk: &mut Scratch) {
        store(
            &mut self.bridge[..self.span[1]],
            self.at,
            &desk.back[run.near..run.near + n],
        );
        for (i, four) in desk.to_finger[..n].as_chunks::<4>().0.iter().enumerate() {
            let at = (self.at + 4 * i) & (self.span[0] - 1);
            let four = rows_to_columns(*four);
            for (line, x) in self.finger.iter_mut().zip(four) {
                x.copy_to_slice(&mut line[at..at + 4]);
                if at < AGAIN {
                    x.copy_to_slice(&mut line[at + self.span[0]..][..4]);
                }
            }
        }
        self.at = self.at.wrapping_add(n);
        self.rounded = run.rounded;
        self.warm = run.warm;
    }

    #[cfg(test)]
    pub fn under_the_bow(&self, frames: usize) -> Vec<f32> {
        let back = |i: usize| self.at.wrapping_sub(frames - i);
        let line = |i: usize| self.finger[0][back(i) & (self.span[0] - 1)];
        let bridge = |i: usize| self.bridge[back(i) & (self.span[1] - 1)].to_array()[0];
        let speed = self.speed[0].max(1e-3);
        (0..frames).map(|i| (line(i) + bridge(i)) / speed).collect()
    }

    /// Whether the strings have come to rest, and their state cleaned of what is none.
    pub fn flush(&mut self) -> f32 {
        use crate::modules::kit::flush;
        for state in self.rounded.iter_mut().chain([&mut self.warm]) {
            flush(state.as_mut_array());
        }
        let most = |x: f32x4| x.to_array().iter().fold(0.0f32, |m, x| m.max(x.abs()));
        most(self.rounded[0]).max(most(self.rounded[1]))
    }
}

/// Fills `out` with a wave that falls from half of `high` to minus that in each `turn`, and is
/// `end` of a turn on its way a sample after the last.
fn sawtooth(out: &mut [f32], high: f32, turn: f32, end: f32) {
    let on = end - out.len() as f32 / turn;
    let mut on = on - on.floor();
    let mut rest = out;
    while !rest.is_empty() {
        let run = ((1.0 - on) * turn).ceil().max(1.0);
        let (now, later) = rest.split_at_mut((run as usize).min(rest.len()));
        let (from, step) = (high * (0.5 - on), high / turn);
        let mut four = f32x4::from_array([0.0, 1.0, 2.0, 3.0]) * f32x4::splat(-step);
        four += f32x4::splat(from);
        let (fours, last) = now.as_chunks_mut::<4>();
        for x in fours {
            *x = four.to_array();
            four -= f32x4::splat(4.0 * step);
        }
        for (x, value) in last.iter_mut().zip(four.to_array()) {
            *x = value;
        }
        on = (on + run / turn - 1.0).max(0.0);
        rest = later;
    }
}

/// The samples of a line from `from` on, around its end.
#[inline(always)]
fn fetch<T: Copy>(line: &[T], from: usize, out: &mut [T]) {
    let from = from & (line.len() - 1);
    if let Some(all) = line.get(from..from + out.len()) {
        out.copy_from_slice(all);
        return;
    }
    let first = line.len() - from;
    let (a, b) = out.split_at_mut(first);
    a.copy_from_slice(&line[from..from + first]);
    b.copy_from_slice(&line[..b.len()]);
}

/// Puts samples into a line from `at` on, around its end.
#[inline(always)]
fn store<T: Copy>(line: &mut [T], at: usize, x: &[T]) {
    let at = at & (line.len() - 1);
    if let Some(all) = line.get_mut(at..at + x.len()) {
        all.copy_from_slice(x);
        return;
    }
    let first = line.len() - at;
    line[at..at + first].copy_from_slice(&x[..first]);
    line[..x.len() - first].copy_from_slice(&x[first..]);
}

/// A sample of each lane in every vector, for the first `n` (and up to three more).
#[inline(always)]
fn weave(lanes: [&[f32]; FOUR], out: &mut [f32x4; PIECE + 4], n: usize) {
    let lanes = lanes.map(|lane| &lane[..PIECE + 4]);
    for i in (0..n.min(PIECE + 1)).step_by(4) {
        let four = rows_to_columns(lanes.map(|lane| f32x4::from_slice(&lane[i..i + 4])));
        out[i..i + 4].copy_from_slice(&four);
    }
}

#[inline(always)]
fn most(a: f32x4, b: f32x4) -> f32x4 {
    let (a, b) = (a.to_array(), b.to_array());
    f32x4::from_array(std::array::from_fn(
        |k| if a[k] > b[k] { a[k] } else { b[k] },
    ))
}

#[inline(always)]
fn least(a: f32x4, b: f32x4) -> f32x4 {
    let (a, b) = (a.to_array(), b.to_array());
    f32x4::from_array(std::array::from_fn(
        |k| if a[k] < b[k] { a[k] } else { b[k] },
    ))
}

#[inline(always)]
fn size(a: f32x4) -> f32x4 {
    f32x4::from_array(a.to_array().map(f32::abs))
}

/// Rows to columns.
#[inline(always)]
pub fn rows_to_columns(rows: [f32x4; 4]) -> [f32x4; 4] {
    let [a, b, c, d] = rows;
    let (ac_low, ac_high) = a.interleave(c);
    let (bd_low, bd_high) = b.interleave(d);
    let (first, second) = ac_low.interleave(bd_low);
    let (third, fourth) = ac_high.interleave(bd_high);
    [first, second, third, fourth]
}
