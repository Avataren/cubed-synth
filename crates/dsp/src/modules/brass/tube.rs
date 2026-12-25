//! Lips, a mouthpiece and a tube, sample by sample, for one player or four beside each other.
//!
//! **The lips** swing nearly as a sine at any loudness, the note's pitch their own (Bromage,
//! Campbell and Gilbert, "Open areas of vibrating lips in trombone playing", 2010). Air goes
//! through the slit between them by Bernoulli: as fast as the root of the pressure across it.
//! While they are wide open the cup is nearly at the pressure of the mouth and no more can
//! come in, and as they shut it falls far below: that is where the overtones are born, more
//! of them the harder one blows (Backus and Hundley, "Harmonic generation in the trumpet",
//! 1971).
//!
//! **The cup** is a volume of air that springs and its throat a plug of air that has mass:
//! together a resonance, which lifts what is near it and lets little through above.
//!
//! **The tube** is a delay there and back, as many periods of the note long as the number of
//! the partial that is played: a horn waits eight periods for the first echo from its bell, a
//! trumpet three, and the note grows with every round. That is the attack of brass, and it
//! is why a horn is hard to hit.
//!
//! **The wave steepens** on its way: where the pressure is high sound is faster, so crests
//! overtake troughs, until a shock wave leaves the bell of a loud trombone (Hirschberg,
//! Gilbert, Msallam and Wijnands, 1996). Here the wave is read out of the tube earlier the
//! higher it is (Cooper and Abel, "Digital simulation of brassiness and amplitude-dependent
//! propagation speed in wind instruments", 2010).
//!
//! All of it is passive: a slit takes energy whatever its width, cup and throat are solved
//! together with the flow through the lips (the drop across them is the root of a quadratic),
//! and the bell gives back less than it gets. So it cannot run away, and as the lips keep
//! their own time it cannot be out of tune.

use std::ops::{Add, Div, Mul, Sub};

use cubed_simd::num::SimdFloat;
use cubed_simd::{f32x4, StdFloat};

use super::super::kit::{self, exp2, sin_cycle};

pub const PLAYERS: usize = 4;
/// Something for each player.
pub type Each = [f32; PLAYERS];
pub const NONE: Each = [0.0; PLAYERS];

/// Doublings per neper times two pi: a one-pole keeps `exp2(-POLE * hz / rate)`.
const POLE: f32 = 9.064_72;
/// What the bell turns back of the lows, and how much the throat and the bore resist, by the
/// bore's own impedance.
const BACK: f32 = 0.75;
const RESIST: f32 = 1.15;

/// One player's number or four of them.
trait Wide:
    Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self>
{
    const MANY: usize;
    fn of(x: Each) -> Self;
    fn all(x: f32) -> Self;
    fn each(self) -> Each;
    fn root(self) -> Self;
    fn size(self) -> Self;
    fn signed(self, sign: Self) -> Self;
    fn above(self, least: Self) -> Self;
    /// The sum over the players of what each has by `left` and by `right`.
    fn mix(self, left: Self, right: Self) -> [f32; 2];
    /// Four numbers of each player turned into four of these.
    fn columns(rows: [Each; PLAYERS]) -> [Self; 4];
}

impl Wide for f32 {
    const MANY: usize = 1;
    #[inline(always)]
    fn of(x: Each) -> f32 {
        x[0]
    }
    #[inline(always)]
    fn all(x: f32) -> f32 {
        x
    }
    #[inline(always)]
    fn each(self) -> Each {
        [self, 0.0, 0.0, 0.0]
    }
    #[inline(always)]
    fn root(self) -> f32 {
        self.sqrt()
    }
    #[inline(always)]
    fn size(self) -> f32 {
        self.abs()
    }
    #[inline(always)]
    fn signed(self, sign: f32) -> f32 {
        self.copysign(sign)
    }
    #[inline(always)]
    fn above(self, least: f32) -> f32 {
        self.max(least)
    }
    #[inline(always)]
    fn mix(self, left: f32, right: f32) -> [f32; 2] {
        [self * left, self * right]
    }
    #[inline(always)]
    fn columns(rows: [Each; PLAYERS]) -> [f32; 4] {
        rows[0]
    }
}

impl Wide for f32x4 {
    const MANY: usize = 4;
    #[inline(always)]
    fn of(x: Each) -> f32x4 {
        f32x4::from_array(x)
    }
    #[inline(always)]
    fn all(x: f32) -> f32x4 {
        f32x4::splat(x)
    }
    #[inline(always)]
    fn each(self) -> Each {
        self.to_array()
    }
    #[inline(always)]
    fn root(self) -> f32x4 {
        self.sqrt()
    }
    #[inline(always)]
    fn size(self) -> f32x4 {
        self.abs()
    }
    #[inline(always)]
    fn signed(self, sign: f32x4) -> f32x4 {
        self.copysign(sign)
    }
    #[inline(always)]
    fn above(self, least: f32x4) -> f32x4 {
        self.simd_max(least)
    }
    #[inline(always)]
    fn mix(self, left: f32x4, right: f32x4) -> [f32; 2] {
        let (a, b) = (self * left).interleave(self * right);
        let [l, r, m, s] = (a + b).to_array();
        [l + m, r + s]
    }
    #[inline(always)]
    fn columns(rows: [Each; PLAYERS]) -> [f32x4; 4] {
        let [a, b, c, d] = rows.map(f32x4::from_array);
        let ((ac0, ac1), (bd0, bd1)) = (a.interleave(c), b.interleave(d));
        let ((x0, x1), (x2, x3)) = (ac0.interleave(bd0), ac1.interleave(bd1));
        [x0, x1, x2, x3]
    }
}

/// Frames that stand at both ends of a line, so that four in a row can always be read.
const OVERLAP: usize = 4;

/// The waves that left the mouthpieces, a line for each player.
struct Waves {
    wave: Vec<f32>,
    mask: usize,
    at: usize,
}

impl Waves {
    fn new(longest: usize) -> Waves {
        let size = (longest + 8).next_power_of_two();
        Waves {
            wave: vec![0.0; PLAYERS * (size + OVERLAP)],
            mask: size - 1,
            at: 0,
        }
    }

    #[inline(always)]
    fn line(&mut self, player: usize) -> &mut [f32] {
        let long = self.mask + 1 + OVERLAP;
        &mut self.wave[player * long..(player + 1) * long]
    }

    #[inline(always)]
    fn put<V: Wide>(&mut self, wave: V) {
        self.at = (self.at + 1) & self.mask;
        let (at, size, wave) = (self.at, self.mask + 1, wave.each());
        for (k, wave) in wave.into_iter().enumerate().take(V::MANY) {
            let line = self.line(k);
            line[at] = wave;
            if at < OVERLAP {
                line[size + at] = wave;
            }
        }
    }

    /// The four frames around `back` before the last one, the latest last, and where between
    /// the two in the middle that is. `back` is a number from 0 to the line's length.
    #[inline(always)]
    fn around<V: Wide>(&self, back: V) -> ([V; 4], V) {
        // Rounded by a number so large that it has no room for a part.
        let large = V::all(8_388_608.0);
        let whole = (back - V::all(0.5) + large) - large;
        let part = back - whole;
        let whole = whole.each();
        let mut rows = [NONE; PLAYERS];
        let long = self.mask + 1 + OVERLAP;
        for (k, row) in rows.iter_mut().enumerate().take(V::MANY) {
            // SAFETY: whoever calls this keeps to what an i32 holds.
            let whole = unsafe { whole[k].to_int_unchecked::<i32>() };
            let from = k * long + (self.at.wrapping_sub(whole as usize + 2) & self.mask);
            row.copy_from_slice(&self.wave[from..from + 4]);
        }
        (V::columns(rows), part)
    }

    /// What was written `back` frames before the last, on a line between two frames: the
    /// bell takes away more of the highs than this does.
    #[inline(always)]
    fn far<V: Wide>(&self, back: V) -> V {
        let ([_, b, a, _], f) = self.around(back);
        a + f * (b - a)
    }

    /// The same on a curve through four frames, for what is heard. `back` is at least 1.
    #[inline(always)]
    fn near<V: Wide>(&self, back: V) -> V {
        let ([y2, y1, y0, ym], f) = self.around(back);
        let half = V::all(0.5);
        let c1 = half * (y1 - ym);
        let c2 = (ym - V::all(2.5) * y0) + (V::all(2.0) * y1 - half * y2);
        let c3 = half * (y2 - ym) + V::all(1.5) * (y0 - y1);
        (y0 + f * c1) + (f * f) * (c2 + f * c3)
    }
}

/// What a player does, which moves in a straight line over a tick.
#[derive(Clone, Copy, Default)]
pub struct Doing {
    /// How the pointer turns that is his lips.
    pub cos: Each,
    pub sin: Each,
    /// How far they swing, by how far they would, and how wide the slit is at most.
    pub swing: Each,
    pub open: Each,
    /// The pressure in the mouth.
    pub mouth: Each,
    /// There and back, in frames, and how much earlier a pressure of 1 arrives.
    pub delay: Each,
    pub early: Each,
}

impl Doing {
    fn lanes(&mut self) -> [&mut Each; 7] {
        [
            &mut self.cos,
            &mut self.sin,
            &mut self.swing,
            &mut self.open,
            &mut self.mouth,
            &mut self.delay,
            &mut self.early,
        ]
    }
}

/// What holds for a tick.
#[derive(Clone, Copy, Default)]
struct Held {
    /// The rest of the lips, by their swing, and one over it and one.
    rest: Each,
    widest: Each,
    /// What the bell's filters let through, and what they keep.
    low: [Each; 2],
    keep: [Each; 2],
    still: Each,
    lows: [Each; 2],
    /// What comes back from the bell.
    back: Each,
    /// The cup's pressure with the lips shut, by the spring, the throat and the wave that
    /// comes back; and what the flow through the lips adds to all three.
    shut: [Each; 3],
    adds: Each,
    /// The throat's flow, by its own, the cup's pressure and the wave.
    out: [Each; 3],
    ahead: Each,
}

/// What moves sample by sample.
#[derive(Clone, Copy, Default)]
struct State {
    cos: Each,
    sin: Each,
    /// The spring of the cup and the mass in its throat.
    cup: Each,
    throat: Each,
    /// The bell's part that is turned back: two filters and what takes out the steady wind.
    low: [Each; 2],
    still: Each,
    /// The wave that leaves the mouthpiece, as it was, and the steepest it has been.
    before: Each,
    steepest: Each,
    /// The wave in the bell, its lows, and those of what gets out.
    bell: Each,
    lows: [Each; 2],
}

pub struct Tubes {
    rate: f32,
    waves: Waves,
    now: Doing,
    step: Doing,
    held: Held,
    state: State,
}

/// `atan(x)` for a filter's phase, within 1e-3.
fn atan(x: f32) -> f32 {
    let (y, turned) = if x > 1.0 { (1.0 / x, true) } else { (x, false) };
    let y2 = y * y;
    let a = y * (15.0 + 4.0 * y2) / (15.0 + 9.0 * y2);
    if turned {
        std::f32::consts::FRAC_PI_2 - a
    } else {
        a
    }
}

/// So many frames are fewer than a wave takes to the bell.
const FEW: usize = 4;

/// How far a wave may steepen, by what would make one of its crests stand upright.
pub const STEEPEST: f32 = 0.92;

/// `tan(pi * turn)`, for a filter at `turn` of the sample rate.
pub fn warp(turn: f32) -> f32 {
    let half = (0.5 * turn).max(0.0).min(0.22);
    sin_cycle(half) / sin_cycle(half + 0.25)
}

impl Tubes {
    /// Tubes in which a wave may travel for `longest` frames.
    pub fn new(rate: f32, longest: usize) -> Tubes {
        Tubes {
            rate,
            waves: Waves::new(longest),
            now: Doing::default(),
            step: Doing::default(),
            held: Held::default(),
            state: State::default(),
        }
    }

    /// Nothing sounds, and nothing has for the last `frames` frames.
    pub fn silence(&mut self, frames: usize) {
        let (at, size) = (self.waves.at, self.waves.mask + 1);
        // Back from the last frame, over the end of the line if it has to be.
        let frames = frames.min(size);
        let (early, late) = (at + 1 - frames.min(at + 1), frames.saturating_sub(at + 1));
        for player in 0..PLAYERS {
            let line = self.waves.line(player);
            line[early..=at].fill(0.0);
            line[size - late..].fill(0.0);
        }
        self.state = State::default();
        self.now = Doing::default();
    }

    /// Where the lips of player `k` are in their cycle, as a part of it: 0 is wide open.
    pub fn begin(&mut self, k: usize, at: f32) {
        self.state.cos[k] = sin_cycle(at + 0.25);
        self.state.sin[k] = sin_cycle(at);
    }

    /// The instrument of player `k`, and of the next but one, who has the same, while it is
    /// played at `hz`: a bell that lets out what is above `bell` and a cup that resonates at
    /// `cup`. Returns what the bell holds the pitch back by, in frames.
    pub fn build(&mut self, k: usize, hz: f32, bell: f32, cup: f32) -> f32 {
        let rate = self.rate;
        let pole = |hz: f32| exp2(-POLE * (hz / rate).min(0.45));
        let h = &mut self.held;
        let both = |to: &mut Each, x: f32| (to[k], to[k + 2]) = (x, x);
        let keeps = [pole(1.1 * bell), pole(1.8 * bell)];
        for (i, keep) in keeps.into_iter().enumerate() {
            both(&mut h.keep[i], keep);
            both(&mut h.low[i], 1.0 - keep);
        }
        // (A bell this side of an open field does not send out the wind that is let into it.)
        both(&mut h.lows[0], 1.0 - pole(bell));
        both(&mut h.lows[1], 1.0 - pole(0.5 * hz));
        let still = pole(0.3 * hz);
        both(&mut h.still, still);
        both(&mut h.ahead, 0.18 * rate / hz + 0.001 * rate);
        // The cup's spring and the throat's mass, both by the trapezoidal rule and by the
        // bore's impedance.
        let g = warp(cup / rate);
        let (spring, mass) = (2.0 * g, 0.5 * g);
        let share = 1.0 / (1.0 + RESIST * mass);
        let meets = 1.0 / (1.0 + spring * mass * share);
        let way = spring * share * meets;
        both(&mut h.adds, spring * meets);
        for (to, x) in h.shut.iter_mut().zip([meets, way, 2.0 * mass * way]) {
            both(to, x);
        }
        let out = [share, mass * share, 2.0 * mass * share];
        for (to, x) in h.out.iter_mut().zip(out) {
            both(to, x);
        }
        // The phase of the filters at the pitch.
        let w = hz / rate;
        let (sin, cos) = (sin_cycle(w), sin_cycle(w + 0.25));
        let late = |keep: f32| atan(keep * sin / (1.0 - keep * cos));
        let lead = atan(sin / (1.0 - cos).max(1e-9)) - late(still);
        (late(keeps[0]) + late(keeps[1]) - lead) / (std::f32::consts::TAU * w)
    }

    /// The lips of player `k`: they part by `rest` of their swing. `sealed` falls from 1 to
    /// 0 as they leave the mouthpiece and the tube dies away.
    pub fn hold(&mut self, k: usize, rest: f32, sealed: f32) {
        let h = &mut self.held;
        (h.rest[k], h.widest[k]) = (rest, 1.0 / (1.0 + rest));
        h.back[k] = BACK * (0.5 + 0.5 * sealed);
    }

    /// Where the players will be in `1 / each` frames; at once if they are to `jump` (but the
    /// pressure always starts from what it was).
    pub fn aim(&mut self, mut to: Doing, each: f32, jump: bool) {
        // (`max` first: a NaN becomes 1.)
        let most = self.waves.mask as f32 - 8.0;
        to.delay = to.delay.map(|x| x.max(1.0).min(most));
        for (i, ((to, now), step)) in to
            .lanes()
            .into_iter()
            .zip(self.now.lanes())
            .zip(self.step.lanes())
            .enumerate()
        {
            for k in 0..PLAYERS {
                // (The pointer turns evenly between two looks.)
                if i < 2 || jump && i != 4 {
                    now[k] = to[k];
                }
                step[k] = (to[k] - now[k]) * each;
            }
        }
        // The pointer keeps its length.
        let s = &mut self.state;
        for k in 0..PLAYERS {
            let fix = 1.5 - 0.5 * (s.cos[k] * s.cos[k] + s.sin[k] * s.sin[k]);
            (s.cos[k], s.sin[k]) = (s.cos[k] * fix, s.sin[k] * fix);
        }
    }

    /// The steepest the wave of player `k` has been in a frame, which it forgets by `less`.
    pub fn steepest(&mut self, k: usize, less: f32) -> f32 {
        self.state.steepest[k] *= less;
        self.state.steepest[k]
    }

    /// The next frames of the first `many` players, whose breath is `air`: what leaves their
    /// bells, by `gains` to each side.
    pub fn run(
        &mut self,
        many: usize,
        air: &[f32],
        gains: [Each; 2],
        left: &mut [f32],
        right: &mut [f32],
    ) {
        if many == 1 {
            self.go::<f32>(air, gains, left, right);
        } else {
            self.go::<f32x4>(air, gains, left, right);
        }
    }

    // (Inside its caller the compiler breaks the four lanes up into pairs.)
    #[inline(never)]
    fn go<V: Wide>(&mut self, air: &[f32], gains: [Each; 2], left: &mut [f32], right: &mut [f32]) {
        let n = V::of;
        let (h, s) = (self.held, self.state);
        let [turn_cos, turn_sin, mut swing, mut open, mut mouth, mut delay, mut early] =
            self.now.lanes().map(|x| n(*x));
        let step = self.step.lanes().map(|x| n(*x));
        let (rest, widest, ahead) = (n(h.rest), n(h.widest), n(h.ahead));
        let ([low0, low1], [keep0, keep1]) = (h.low.map(n), h.keep.map(n));
        let (keeps, [lets0, lets1]) = (n(h.still), h.lows.map(n));
        let ([shut0, shut1, shut2], adds) = (h.shut.map(n), n(h.adds));
        let [out0, out1, out2] = h.out.map(n);
        let (mut cos, mut sin) = (n(s.cos), n(s.sin));
        let (mut cup, mut throat) = (n(s.cup), n(s.throat));
        let ([mut a, mut b], mut still) = (s.low.map(n), n(s.still));
        let (mut before, mut steepest) = (n(s.before), n(s.steepest));
        let (mut bell, [mut lows0, mut lows1]) = (n(s.bell), s.lows.map(n));
        let [to_left, to_right] = gains.map(n);
        let (one, two, half) = (V::all(1.0), V::all(2.0), V::all(0.5));
        let (none, back_part) = (V::all(0.0), n(h.back));
        let furthest = ahead + ahead;
        let (most, soon) = (V::all(0.95), V::all(0.2));
        let few = left.chunks_mut(FEW).zip(right.chunks_mut(FEW));
        for ((left, right), air) in few.zip(air.chunks(FEW)) {
            // In a hard attack a crest may come that is steeper than all before it: it must
            // not run into the one in front of it before the next look.
            // (Not at once: what is on its way would jump.)
            let back_off = step[6] - (early - most / steepest).above(none) * soon;
            for ((l, r), air) in left.iter_mut().zip(right).zip(air) {
                swing = swing + step[2];
                open = open + step[3];
                mouth = mouth + step[4];
                delay = delay + step[5];
                early = early + back_off;
                // The lips.
                let c = turn_cos * cos - turn_sin * sin;
                sin = turn_sin * cos + turn_cos * sin;
                cos = c;
                let slit = (rest + swing * cos).above(none) * (widest * open);
                // What comes back from the bell.
                let far = self.waves.far::<V>(delay);
                a = keep0 * a + low0 * far;
                let was = b;
                b = keep1 * b + low1 * a;
                still = keeps * still + (b - was);
                let back = back_part * still;
                // The cup's pressure if no air came through the lips, the drop from the mouth to
                // it, and the flow that goes with what is left of the drop once it has come.
                let empty = shut0 * cup + (shut2 * back - shut1 * throat);
                let drop = mouth * V::all(*air) - empty;
                let width = half * adds * slit;
                let flow = slit * ((width * width + drop.size()).root() - width).signed(drop);
                let more = adds * flow;
                // (The same for the throat, whose flow follows the cup's pressure.)
                let out = (out0 * throat + (out1 * empty - out2 * back)) + out1 * more;
                cup = (two * empty - cup) + two * more;
                throat = two * out - throat;
                let wave = out + back;
                self.waves.put(wave);
                steepest = steepest + ((wave - before).size() - steepest).above(none);
                before = wave;
                // On its way to the bell the wave steepens, and the bell keeps the lows.
                let from = (ahead - early * bell).above(one);
                let from = furthest - (furthest - from).above(none);
                bell = self.waves.near::<V>(from);
                lows0 = lows0 + lets0 * (bell - lows0);
                let heard = bell - lows0;
                lows1 = lows1 + lets1 * (heard - lows1);
                let heard = heard - lows1;
                [*l, *r] = heard.mix(to_left, to_right);
            }
        }
        for (to, x) in self
            .now
            .lanes()
            .into_iter()
            .zip([turn_cos, turn_sin, swing, open, mouth, delay, early])
        {
            *to = x.each();
        }
        self.state = State {
            cos: cos.each(),
            sin: sin.each(),
            cup: cup.each(),
            throat: throat.each(),
            low: [a.each(), b.each()],
            still: still.each(),
            before: before.each(),
            steepest: steepest.each(),
            bell: bell.each(),
            lows: [lows0.each(), lows1.each()],
        };
    }

    /// Keeps what fades away out of the denormals, and what is no number out of the tube.
    pub fn flush(&mut self) {
        let s = &mut self.state;
        let states = [
            &mut s.cup,
            &mut s.throat,
            &mut s.still,
            &mut s.before,
            &mut s.steepest,
            &mut s.bell,
        ];
        for x in states.into_iter().chain(&mut s.low).chain(&mut s.lows) {
            kit::flush(x);
        }
    }
}
