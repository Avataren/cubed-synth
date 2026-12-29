//! The room near the players: where each desk is heard, and the first echoes of the walls.

use cubed_simd::f32x4;

use super::body::{times, Stand, Voice, FIRSTS};
use super::players::{DESKS, MOST_TICK};
use super::strings::rows_to_columns;
use crate::modules::kit::{one_pole, sin_cycle};

/// The first partials of a note at either side, for each desk: real and imaginary part.
pub type Lean = [[[f32x4; 2]; FIRSTS]; 2];

/// The echoes of the walls, the floor and the ceiling, one for the left ear and one for the right
/// in turn: when, in ms, and how strong. After them it is the song's reverb that goes on.
const ECHOES: usize = 12;
const WHEN: [f32; ECHOES] = [
    3.1, 4.3, 7.9, 6.7, 11.9, 13.7, 19.3, 17.1, 27.1, 24.7, 39.8, 35.9,
];
const STRONG: [f32; ECHOES] = [
    0.62, 0.60, 0.54, 0.56, 0.48, 0.46, 0.39, 0.41, 0.31, 0.33, 0.22, 0.25,
];
const LONGEST: f32 = 0.0398 * 2.0;
/// What the walls swallow, in Hz.
const WALLS: f32 = 6000.0;

/// The half of a tick's frames that an echo has.
type Half = [f32; MOST_TICK / 2];
static NOTHING: Half = [0.0; MOST_TICK / 2];

pub struct Room {
    sample_rate: f32,
    /// What each desk played, for the echoes: every other frame.
    before: [Vec<f32>; DESKS],
    /// How much of that goes round, a power of two: no more than the last echo needs.
    span: usize,
    /// Half a tick: so much of the beginning of a line stands once more behind its end, so that
    /// nobody who reads on over it has to turn.
    again: usize,
    at: usize,
    /// How much of that is this note's.
    known: usize,
    late: [usize; ECHOES],
    /// How differently the walls send each desk back.
    walls_own: [[f32; DESKS]; ECHOES],
    walls: [f32x4; 2],
    wall: f32,
    heard: [f32; 2],
    /// How much of an ear's echoes it hears, and of the other's.
    across: [f32; 2],
    /// How much of the deepest in which the echoes of the two ears differ is let go in a frame
    /// (0: they may differ in all), and what the filter for that holds.
    around: f32,
    apart_low: [f32; 2],
    /// How loud each desk is at each side, straight and in each echo.
    sides: [[f32; DESKS]; 2],
    echoes: [[f32; DESKS]; ECHOES],
    /// Seconds after the last sound until the echoes are over.
    pub ring: f32,
    /// The first partials of the note as they are heard, walls and all.
    pub first: Lean,
    /// The desks by themselves, and what comes back to either side.
    apart: [Vec<f32>; DESKS],
    far: Box<[Half; 2]>,
    soft: Box<[f32x4; MOST_TICK / 2]>,
}

/// How loud each desk is at the left and at the right.
fn pans(width: f32) -> [[f32; DESKS]; 2] {
    const PLACE: [f32; DESKS] = [-0.85, 0.3, -0.3, 0.85];
    let side =
        |sign: f32| PLACE.map(|at| (0.25 * std::f32::consts::PI * (1.0 + sign * width * at)).sin());
    [side(-1.0), side(1.0)]
}

/// One side of what the desks play straight.
#[inline(never)]
fn straight(out: &mut [f32], desks: [&[f32]; DESKS], strong: &[f32; DESKS]) {
    let n = out.len();
    let ([a, b, c, d], [p, q, r, s]) = (desks.map(|desk| &desk[..n]), *strong);
    for i in 0..n {
        out[i] = (a[i] * p + b[i] * q) + (c[i] * r + d[i] * s);
    }
}

/// Adds all echoes of one desk for one ear to `out`.
#[inline(never)]
fn echo(out: &mut [f32], from: [&[f32]; ECHOES / 2], strong: [f32; ECHOES / 2]) {
    let n = out.len();
    let ([a, b, c, d, e, f], [p, q, r, s, t, u]) = (from.map(|from| &from[..n]), strong);
    for i in 0..n {
        let first = (a[i] * p + b[i] * q) + (c[i] * r + d[i] * s);
        out[i] += first + (e[i] * t + f[i] * u);
    }
}

/// Makes the echoes of the two ears alike in the deep: a high-pass of the second order, of which
/// each pole takes the part `around` a frame, on what they differ in. An echo that comes back out
/// of step at one ear only takes a deep note away on that side, and with one player there is
/// nobody else to fill the hole.
fn alike([left, right]: [&mut [f32]; 2], around: f32, held: &mut [f32; 2]) {
    let [mut one, mut two] = *held;
    for (left, right) in left.iter_mut().zip(right) {
        let (both, apart) = (0.5 * (*left + *right), 0.5 * (*left - *right));
        one += around * (apart - one);
        two += around * (one - two);
        let apart = apart - 2.0 * one + two;
        (*left, *right) = (both + apart, both - apart);
    }
    *held = [one, two];
}

/// Adds the echoes to `out`, of which there is one for every two frames: between two of them
/// lies their mean. An ear hears so much of its `own` and of the `other`'s; `last` is the one
/// before.
#[inline(never)]
fn join(out: &mut [f32], [own, other]: [&[f32]; 2], [near, far]: [f32; 2], last: &mut f32) {
    let n = out.len() / 2;
    let (own, other) = (&own[..n], &other[..n]);
    let now = |i: usize| own[i] * near + other[i] * far;
    if n == 0 {
        return;
    }
    out[0] += 0.5 * (*last + now(0));
    out[1] += now(0);
    for (i, out) in out[2..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
        out[0] += 0.5 * (now(i) + now(i + 1));
        out[1] += now(i + 1);
    }
    *last = now(n - 1);
}

impl Room {
    /// `tick`: how many frames are worked out at once.
    pub fn new(sample_rate: f32, tick: usize) -> Room {
        let again = tick / 2;
        let zero = f32x4::splat(0.0);
        let room = (0.5 * LONGEST * sample_rate) as usize + again;
        let span = room.next_power_of_two();
        Room {
            sample_rate,
            before: std::array::from_fn(|_| vec![0.0; span + again]),
            span,
            again,
            at: 0,
            known: 0,
            late: [1; ECHOES],
            walls_own: std::array::from_fn(|e| {
                let dice = |desk: usize| ((e * 11 + desk * 7) as f32 * 0.618_034).fract();
                std::array::from_fn(|desk| {
                    let turned = if dice(desk) > 0.5 { -1.0 } else { 1.0 };
                    turned * (0.6 + 0.8 * (dice(desk) * 7.0).fract())
                })
            }),
            walls: [zero; 2],
            wall: one_pole(WALLS, 0.5 * sample_rate),
            heard: [0.0; 2],
            across: [1.0, 0.0],
            around: 0.0,
            apart_low: [0.0; 2],
            sides: [[0.0; DESKS]; 2],
            echoes: [[0.0; DESKS]; ECHOES],
            ring: 0.0,
            first: [[[zero; 2]; FIRSTS]; 2],
            apart: std::array::from_fn(|_| vec![0.0; tick]),
            far: Box::new([[0.0; MOST_TICK / 2]; 2]),
            soft: Box::new([zero; MOST_TICK / 2]),
        }
    }

    pub fn stop(&mut self) {
        self.walls = [f32x4::splat(0.0); 2];
        self.heard = [0.0; 2];
        self.apart_low = [0.0; 2];
        (self.at, self.known) = (0, 0);
        self.empty();
    }

    /// Silence before the first frame. (What else is on the lines stays there: nobody reads
    /// farther back than one tick before the note.)
    fn empty(&mut self) {
        for line in &mut self.before {
            line[self.span - self.again..self.span].fill(0.0);
        }
    }

    /// Where the desks are heard, and the walls around them.
    pub fn spread(&mut self, stand: &Stand, voice: &Voice) {
        // (One player is heard from all four at once.)
        let all = if stand.alone { 0.5 } else { 1.0 };
        let level = voice.level.map(|level| level * stand.gain * all);
        // As loud with the walls as without them.
        let far = STRONG.iter().map(|s| s * s).sum::<f32>() * stand.room * stand.room;
        let near = 1.0 / (1.0 + 0.5 * far).sqrt();
        for (side, pan) in self.sides.iter_mut().zip(pans(stand.width)) {
            *side = std::array::from_fn(|desk| pan[desk] * near * level[desk]);
        }
        let late = WHEN.map(|when| when * 0.0005 * stand.room_size * self.sample_rate);
        if self.known == 0 {
            let last = late.iter().fold(0.0f32, |last, late| last.max(*late));
            let full = self.before[0].len() - self.again;
            self.span = (last as usize + self.again).next_power_of_two().min(full);
            self.empty();
        }
        for (e, echo) in self.echoes.iter_mut().enumerate() {
            let strong = 1.4 * STRONG[e] * stand.room * near;
            self.late[e] = (late[e] as usize).max(1).min(self.span - self.again);
            // The walls send every desk back in another strength, now and then upside down.
            let own = self.walls_own[e];
            *echo = std::array::from_fn(|desk| strong * own[desk] * level[desk]);
        }
        let turn = 0.125 * std::f32::consts::PI * (1.0 - stand.width);
        self.across = [turn.cos(), turn.sin()];
        self.around = one_pole(voice.around, 0.5 * self.sample_rate);
        self.hear_first(stand, voice, 1.0 + 0.5 * far);
        self.ring = if stand.room > 0.0 {
            0.5 * LONGEST * stand.room_size
        } else {
            0.0
        };
    }

    /// What the first partials of the note are at either side: the walls send them back in step
    /// with themselves at one pitch and out of step at the next, and every note is to be as loud
    /// all the same. `whole`: the power of all echoes against that of the desks themselves.
    fn hear_first(&mut self, stand: &Stand, voice: &Voice, whole: f32) {
        let v = f32x4::splat;
        let sum = |x: f32x4| x.to_array().iter().sum::<f32>();
        let sides = self.sides.map(f32x4::from_array);
        // The parts of one body are in step with each other, players are not.
        let together = |[re, im]: [f32x4; 2]| {
            if stand.alone {
                sum(re).powi(2) + sum(im).powi(2)
            } else {
                sum(re * re + im * im)
            }
        };
        // What the filter of the walls and the means of two frames add to the way, in frames.
        let more = 0.5 + 4.0 * (1.0 - self.wall) / self.wall;
        let turns = self
            .late
            .map(|late| (2.0 * late as f32 + more) / self.sample_rate);
        let (mut straight, mut both) = (0.0, 0.0);
        for (partial, own) in voice.first.iter().enumerate() {
            let hz = stand.hz * (partial + 1) as f32;
            let swallowed = 1.0 / (1.0 + (hz / WALLS).powi(2));
            let mut ears = sides.map(|side| [side, v(0.0)]);
            // Cosine and sine of the way of every echo.
            let mut turned = [[0.0f32; ECHOES]; 2];
            for (turned, more) in turned.iter_mut().zip([0.25, 0.0]) {
                for (turned, turns) in turned.iter_mut().zip(&turns) {
                    *turned = sin_cycle(more - hz * turns);
                }
            }
            // What an echo gives the ear it is for, and the other: of what they differ in, the
            // high-pass of [`alike`] leaves so much, real and imaginary part.
            let x = hz / voice.around.max(1e-3);
            let left = (x / (1.0 + x * x)).powi(2);
            let left = [left * (x * x - 1.0), left * 2.0 * x];
            let [near, far] = self.across;
            let (same, apart) = (0.5 * (near + far), 0.5 * (near - far));
            let parts = if voice.around > 0.0 {
                [1.0, -1.0].map(|side| [same + side * apart * left[0], side * apart * left[1]])
            } else {
                [[near, 0.0], [far, 0.0]]
            };
            for (e, strong) in self.echoes.iter().enumerate() {
                let (re, im) = (turned[0][e], turned[1][e]);
                let strong = f32x4::from_array(*strong) * v(swallowed);
                for (ear, part) in [(e % 2, parts[0]), (1 - e % 2, parts[1])] {
                    let wave = [re * part[0] - im * part[1], re * part[1] + im * part[0]];
                    for (to, wave) in ears[ear].iter_mut().zip(wave) {
                        *to += strong * v(wave);
                    }
                }
            }
            for (ear, side) in sides.into_iter().enumerate() {
                self.first[ear][partial] = times(*own, ears[ear]);
                straight += together(own.map(|x| x * side)) * whole;
                both += together(self.first[ear][partial]);
            }
        }
        let power = f32x4::from_array(voice.power.map(f32::sqrt));
        let all = sides.map(|side| together([side * power, v(0.0)]));
        let all = (all[0] + all[1]) * whole;
        let even = (all / (all - straight + both).max(0.1 * all + 1e-12)).sqrt();
        let even = even.max(0.6).min(1.6);
        for gain in self.sides.iter_mut().chain(&mut self.echoes) {
            *gain = gain.map(|gain| gain * even);
        }
    }

    /// The desks and their echoes to both sides.
    pub fn play(&mut self, sum: &[f32x4], left: &mut [f32], right: &mut [f32]) {
        let n = sum.len();
        for (i, four) in sum.as_chunks::<4>().0.iter().enumerate() {
            let four = rows_to_columns(*four);
            for (desk, x) in self.apart.iter_mut().zip(four) {
                x.copy_to_slice(&mut desk[4 * i..4 * i + 4]);
            }
        }
        self.keep(sum);
        for far in self.far.iter_mut() {
            far[..n / 2].fill(0.0);
        }
        let known = self.known + n / 2;
        self.known = known;
        let heard = self.late.iter().any(|late| *late < known);
        for (desk, line) in self.before.iter().enumerate().filter(|_| heard) {
            let mask = self.span - 1;
            for (ear, far) in self.far.iter_mut().enumerate() {
                let of = |e: usize| 2 * e + ear;
                let from = std::array::from_fn(|e| {
                    if self.late[of(e)] >= known {
                        return &NOTHING[..n / 2];
                    }
                    let from = self.at.wrapping_sub(self.late[of(e)]) & mask;
                    &line[from..from + n / 2]
                });
                let strong = std::array::from_fn(|e| self.echoes[of(e)][desk]);
                echo(&mut far[..n / 2], from, strong);
            }
        }
        self.at = self.at.wrapping_add(n / 2);
        if self.around > 0.0 {
            let far = self.far.each_mut().map(|far| &mut far[..n / 2]);
            alike(far, self.around, &mut self.apart_low);
        }
        let desks = self.apart.each_ref().map(Vec::as_slice);
        let [far_l, far_r] = &*self.far;
        let [last_l, last_r] = &mut self.heard;
        let (left, right) = (&mut left[..n], &mut right[..n]);
        straight(left, desks, &self.sides[0]);
        join(left, [far_l, far_r], self.across, last_l);
        straight(right, desks, &self.sides[1]);
        join(right, [far_r, far_l], self.across, last_r);
    }

    /// Writes the next frames down for the echoes. The walls swallow the highs, so every other
    /// frame will do.
    fn keep(&mut self, sum: &[f32x4]) {
        let half = f32x4::splat(0.5);
        let wall = f32x4::splat(self.wall);
        let [mut one, mut two] = self.walls;
        for (soft, x) in self.soft.iter_mut().zip(sum.as_chunks::<2>().0) {
            one += wall * (half * (x[0] + x[1]) - one);
            two += wall * (one - two);
            *soft = two;
        }
        self.walls = [one, two];
        let n = sum.len() / 2;
        for (i, four) in self.soft[..n].as_chunks::<4>().0.iter().enumerate() {
            let four = rows_to_columns(*four);
            for (line, x) in self.before.iter_mut().zip(four) {
                let mask = self.span - 1;
                let at = (self.at + 4 * i) & mask;
                x.copy_to_slice(&mut line[at..at + 4]);
                if at < self.again {
                    x.copy_to_slice(&mut line[at + mask + 1..at + mask + 5]);
                }
            }
        }
    }

    pub fn flush(&mut self) {
        for lane in &mut self.walls {
            crate::modules::kit::flush(lane.as_mut_array());
        }
        crate::modules::kit::flush(&mut self.heard);
        crate::modules::kit::flush(&mut self.apart_low);
    }
}
