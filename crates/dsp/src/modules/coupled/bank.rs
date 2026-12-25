//! The modes of two bodies that hold on to each other, frame by frame.
//!
//! A mode is a point on a circle: `x` is its speed, `y` its place, and a frame turns it by
//! its pitch and shrinks it by its loss, which is exact and cannot grow. The joint is a turn
//! too: the speed of one body at the joint against the speed of the other. Whatever one loses
//! by it the other gains, to the last bit of energy, however strong it is and however it
//! moves; so two bodies and a joint can only die away. (It is the gyrator of a bar over a
//! tube: the bar's speed pushes the air, the air's pressure pushes the bar.) In the same way
//! the first swing of a pan or a gong turns the energy of its modes into one another.

use cubed_simd::f32x4;

use super::super::kit::{self, sin_cycle, Rng};
use super::bodies::MODES;

pub type Four = f32x4;
pub const FOURS: usize = MODES / 4;
/// The most frames between two looks at the controls.
pub const GRID: usize = 32;
/// Below this swing a body is still (some 100 dB under a full stroke).
const SILENT: f32 = 3e-6;

/// A number for each mode.
pub type Each = [f32; MODES];

fn fours(from: &Each) -> [Four; FOURS] {
    std::array::from_fn(|g| Four::from_slice(&from[4 * g..]))
}

#[inline(always)]
fn sum(x: Four) -> f32 {
    let [a, b, c, d] = x.to_array();
    (a + c) + (b + d)
}

/// The ringing modes of one body.
#[derive(Clone)]
pub struct Ringing {
    /// How many fours of modes are in use.
    pub used: usize,
    /// The fours that still ring.
    live: usize,
    cos: [Four; FOURS],
    sin: [Four; FOURS],
    x: [Four; FOURS],
    y: [Four; FOURS],
    /// What a blow moves of each, what a rubbing hand gets hold of, and the hold that the
    /// other body has, its length 1.
    hit: [Four; FOURS],
    touch: [Four; FOURS],
    joint: [Four; FOURS],
    left: [Four; FOURS],
    right: [Four; FOURS],
    step: [[Four; FOURS]; 2],
}

impl Ringing {
    pub fn new() -> Ringing {
        let none = [Four::splat(0.0); FOURS];
        Ringing {
            used: 0,
            live: 0,
            cos: none,
            sin: none,
            x: none,
            y: none,
            hit: none,
            touch: none,
            joint: none,
            left: none,
            right: none,
            step: [none; 2],
        }
    }

    pub fn silence(&mut self) {
        self.x = [Four::splat(0.0); FOURS];
        self.y = self.x;
    }

    /// Takes part of the ring away.
    pub fn quieten(&mut self, left: f32) {
        for state in self.x.iter_mut().chain(self.y.iter_mut()) {
            *state *= Four::splat(left);
        }
    }

    /// Sets the turns from the squared sine of half the angle and what a frame leaves.
    pub fn turn(&mut self, half2: &Each, keep: &Each) {
        let one = Four::splat(1.0);
        for (g, (half2, keep)) in fours(half2).into_iter().zip(fours(keep)).enumerate() {
            let square = half2 * (one - half2);
            let sin: [f32; 4] = square.to_array().map(|x| 2.0 * x.max(0.0).sqrt());
            self.cos[g] = keep * (one - half2 - half2);
            self.sin[g] = keep * Four::from_array(sin);
        }
    }

    /// What a blow moves of each mode.
    pub fn strike(&mut self, hit: &Each) {
        self.hit = fours(hit);
    }

    /// What a rubbing hand has hold of.
    pub fn touch(&mut self, touch: &Each) {
        self.touch = fours(touch);
    }

    /// The hold of the other body, and its length.
    pub fn join(&mut self, joint: &Each) -> f32 {
        let length = joint.iter().map(|x| x * x).sum::<f32>().sqrt();
        let scale = if length > 1e-6 { 1.0 / length } else { 0.0 };
        self.joint = fours(joint).map(|x| x * Four::splat(scale));
        length
    }

    /// Goes to these gains over `frames`, at once for 0.
    pub fn hear(&mut self, left: &Each, right: &Each, frames: usize) {
        let to = [fours(left), fours(right)];
        for (side, to) in to.into_iter().enumerate() {
            let now = [&mut self.left, &mut self.right][side].iter_mut();
            for ((now, to), step) in now.zip(to).zip(&mut self.step[side]) {
                if frames == 0 {
                    *now = to;
                    *step = Four::splat(0.0);
                } else {
                    *step = (to - *now) * Four::splat(1.0 / frames as f32);
                }
            }
        }
    }

    /// The square of each mode's swing.
    pub fn swings(&self) -> Each {
        let mut out = [0.0; MODES];
        for g in 0..FOURS {
            let swing = self.x[g] * self.x[g] + self.y[g] * self.y[g];
            out[4 * g..4 * g + 4].copy_from_slice(&swing.to_array());
        }
        out
    }

    /// Where the hand feels mode `k` and its twin to be in their swing: speed and place.
    pub fn felt(&self, k: usize, twin: usize) -> [f32; 2] {
        let of = |all: &[Four; FOURS], k: usize| all[k / 4].to_array()[k % 4];
        let modes = [k, twin];
        // (A mode without a twin is not to count twice.)
        let modes = &modes[..if twin == k { 1 } else { 2 }];
        let at = |all| {
            modes
                .iter()
                .map(|k| of(&self.touch, *k) * of(all, *k))
                .sum()
        };
        [at(&self.x), at(&self.y)]
    }

    /// Whether anything rings; puts the body to rest if not, or if it is no number. The last
    /// modes are soonest over: unless something still `pushes` them, those that nobody could
    /// hear beside the others are put to rest for good.
    pub fn awake(&mut self, pushes: bool) -> bool {
        let mut any = 0.0f32;
        let mut each = [0.0f32; FOURS];
        for (g, each) in each.iter_mut().enumerate().take(self.used.min(FOURS)) {
            *each = sum(self.x[g] * self.x[g] + self.y[g] * self.y[g]);
            any += *each;
        }
        let awake = any > SILENT * SILENT && any < 1e12;
        if !awake {
            self.silence();
        }
        if pushes || !awake {
            self.live = self.used;
        } else {
            while self.live > 1 && each[(self.live - 1).min(FOURS - 1)] < 1e-9 * any {
                self.live -= 1;
                self.x[self.live] = Four::splat(0.0);
                self.y[self.live] = Four::splat(0.0);
            }
        }
        awake
    }

    /// One frame: takes a blow that moves it, one that sets it aside, the joint's push and a
    /// rubbing hand's, turns, and is heard. Gives the speed at the joint and under the hand.
    #[inline(always)]
    fn frame<const GLIDE: bool, const TOUCH: bool>(
        &mut self,
        [blow, aside, joint, hand]: [f32; 4],
        ears: &mut [Four; 2],
    ) -> [f32; 2] {
        let (blow, aside) = (Four::splat(blow), Four::splat(aside));
        let (joint, hand) = (Four::splat(joint), Four::splat(hand));
        let (mut at_joint, mut at_hand) = (Four::splat(0.0), Four::splat(0.0));
        for g in 0..self.live.min(FOURS) {
            let mut x = self.x[g] + self.hit[g] * blow + self.joint[g] * joint;
            if TOUCH {
                x += self.touch[g] * hand;
            }
            let y = self.y[g] + self.hit[g] * aside;
            let (cos, sin) = (self.cos[g], self.sin[g]);
            let nx = cos * x - sin * y;
            let ny = sin * x + cos * y;
            self.x[g] = nx;
            self.y[g] = ny;
            at_joint += self.joint[g] * nx;
            if TOUCH {
                at_hand += self.touch[g] * nx;
            }
            if GLIDE {
                self.left[g] += self.step[0][g];
                self.right[g] += self.step[1][g];
            }
            ears[0] += self.left[g] * ny;
            ears[1] += self.right[g] * ny;
        }
        [sum(at_joint), if TOUCH { sum(at_hand) } else { 0.0 }]
    }

    /// What a frame makes of each mode's speed and place at the joint.
    fn felt_next(&self) -> Felt {
        let mut felt = Felt::default();
        let mut all = [Four::splat(0.0); 3];
        for g in 0..self.live.min(FOURS) {
            felt.cos[g] = self.joint[g] * self.cos[g];
            felt.sin[g] = self.joint[g] * self.sin[g];
            all[0] += felt.cos[g] * self.hit[g];
            all[1] += felt.sin[g] * self.hit[g];
            all[2] += felt.cos[g] * self.joint[g];
        }
        felt.pushes = all.map(sum);
        felt
    }

    /// One frame for [`Pair::ring_out`]; gives the speed at the joint.
    #[inline(always)]
    fn step<const GLIDE: bool, const STRUCK: bool>(
        &mut self,
        felt: &Felt,
        [blow, aside, joint]: [f32; 3],
        ears: &mut [Four; 2],
    ) -> f32 {
        let mut at_joint = Four::splat(0.0);
        let push = Four::splat(joint);
        for g in 0..self.live.min(FOURS) {
            let (mut x, mut y) = (self.x[g], self.y[g]);
            at_joint += felt.cos[g] * x - felt.sin[g] * y;
            x += self.joint[g] * push;
            if STRUCK {
                x += self.hit[g] * Four::splat(blow);
                y += self.hit[g] * Four::splat(aside);
            }
            let (cos, sin) = (self.cos[g], self.sin[g]);
            self.x[g] = cos * x - sin * y;
            let place = sin * x + cos * y;
            self.y[g] = place;
            if GLIDE {
                self.left[g] += self.step[0][g];
                self.right[g] += self.step[1][g];
            }
            ears[0] += self.left[g] * place;
            ears[1] += self.right[g] * place;
        }
        let [by_blow, by_aside, by_joint] = felt.pushes;
        let mut speed = sum(at_joint) + by_joint * joint;
        if STRUCK {
            speed += by_blow * blow - by_aside * aside;
        }
        speed
    }

    /// The speeds at the joint and under the hand, as they are now.
    fn speeds(&self) -> [f32; 2] {
        let (mut joint, mut hand) = (Four::splat(0.0), Four::splat(0.0));
        for g in 0..self.live.min(FOURS) {
            joint += self.joint[g] * self.x[g];
            hand += self.touch[g] * self.x[g];
        }
        [sum(joint), sum(hand)]
    }

    /// Turns the energy of the modes four apart into one another by `angle` (its sine). The
    /// twins, the second half from `half` on, among themselves.
    #[inline(always)]
    fn trade(&mut self, sin: f32, half: usize) {
        let sin = sin.max(-0.25).min(0.25);
        let (cos, sin) = (Four::splat((1.0 - sin * sin).sqrt()), Four::splat(sin));
        for g in 1..self.live.min(FOURS) {
            if g == half {
                continue;
            }
            let (low, high) = (self.x[g - 1], self.x[g]);
            self.x[g - 1] = cos * low - sin * high;
            self.x[g] = sin * low + cos * high;
        }
    }
}

/// What the joint feels of a body's modes a frame on, and of a blow, of one that sets aside
/// and of the joint's own push.
#[derive(Default)]
struct Felt {
    cos: [Four; FOURS],
    sin: [Four; FOURS],
    pushes: [f32; 3],
}

/// How something rubs on a body: a bow, a wet finger, a stick, a hinge.
///
/// It sticks to the body as long as the push that takes is less than it can hold, and slips
/// when it is more; and slipping it holds the less the faster it slides. That is solved
/// exactly in each frame, the body's answer to the push in it (Friedlander's construction:
/// where the friction's curve meets the body's line), so it can only push the body toward its
/// own speed, never past it.
#[derive(Clone, Copy, Default)]
pub struct Rub {
    /// What pulls it, and what it moves at itself: they differ for one on a spring.
    pub speed: f32,
    pub own: f32,
    /// The most it can hold, in the body's speed a frame, and what is left of that at speed.
    pub grip: f32,
    pub sliding: f32,
    /// The speed over which the hold falls off.
    pub falls: f32,
    /// The body's answer to a push, and the rubbing thing's own.
    pub gives: f32,
    pub light: f32,
    /// The pull of the spring for a frame's way, and what it has come to.
    pub spring: f32,
    pub pull: f32,
    pub slips: bool,
}

impl Rub {
    /// The push for this frame, with the body moving at `speed` where it is touched.
    #[inline(always)]
    pub fn push(&mut self, speed: f32) -> f32 {
        if self.spring > 0.0 {
            self.pull += self.spring * (self.speed - self.own);
            self.own += self.light * self.pull;
        } else {
            self.own = self.speed;
        }
        let gives = self.gives + self.light;
        if self.grip <= 0.0 || gives <= 1e-12 {
            return 0.0;
        }
        let apart = speed - self.own;
        let fast = apart.abs();
        let holds = gives * self.grip;
        // Where the falling curve meets the body's line, if it does.
        let c = fast - holds * self.sliding;
        let b = self.falls - c;
        let under = b * b - 4.0 * self.falls * (holds - c - holds * self.sliding);
        let slide = 0.5 * (under.max(0.0).sqrt() - b);
        let may_slide = under >= 0.0 && slide > 0.0;
        self.slips = may_slide && (self.slips || fast > holds);
        let push = if self.slips {
            -apart.signum() * (fast - slide) / gives
        } else {
            // It sticks (or holds all it can).
            -apart.max(-holds).min(holds) / gives
        };
        self.own -= self.light * push;
        push
    }
}

/// Something light that lies loose on a body: a cap on a tongue's board, the paper over a
/// gourd's hole. A swing that falls away faster than it can throws it off, and it lands again.
#[derive(Clone, Copy, Default)]
pub struct Loose {
    /// What pulls it down, in speed a frame; how light it is against the body.
    pub falls: f32,
    pub light: f32,
    gap: f32,
    speed: f32,
    /// Its own voice: a resonance that each landing rings.
    pub cos: f32,
    pub sin: f32,
    pub loud: f32,
    /// The hardest landing that is heard as what it is.
    pub most: f32,
    re: f32,
    im: f32,
}

impl Loose {
    pub fn rest(&mut self) {
        (self.gap, self.speed, self.re, self.im) = (0.0, 0.0, 0.0, 0.0);
    }

    /// What it does to the body, which moves at `speed` there, and what is heard of it.
    #[inline(always)]
    fn frame(&mut self, speed: f32) -> [f32; 2] {
        self.speed -= self.falls;
        self.gap += self.speed - speed;
        let mut push = 0.0;
        if self.gap <= 0.0 {
            self.gap = 0.0;
            // How fast they meet; it bounces a little, and both share the blow.
            let meet = speed - self.speed;
            if meet > 0.0 {
                let bounce = if meet > 4.0 * self.falls { 1.35 } else { 1.0 };
                push = -bounce * meet / (1.0 + self.light);
                self.speed -= self.light * push;
            }
        }
        let tick = -push - self.falls;
        let tick = tick.max(0.0).min(self.most);
        // (Its weight at rest is part of the body.)
        push += self.falls / (1.0 + self.light);
        let re = self.cos * self.re - self.sin * self.im + tick;
        self.im = self.sin * self.re + self.cos * self.im;
        self.re = re;
        [push, self.loud * self.im]
    }
}

/// Two bodies and their joint.
#[derive(Clone)]
pub struct Pair {
    pub near: Ringing,
    pub far: Ringing,
    /// The turn of the joint: sine, and cosine less 1.
    pub sin: f32,
    pub versin: f32,
    /// How much a blow and a hand's push move the joint, and a blow the place under the hand.
    across: [f32; 3],
    /// How far a swing of the first mode turns the modes into one another, and where that
    /// body's twins begin.
    pub trades: f32,
    pub twins: usize,
}

impl Pair {
    pub fn new() -> Pair {
        Pair {
            near: Ringing::new(),
            far: Ringing::new(),
            sin: 0.0,
            versin: 0.0,
            across: [0.0; 3],
            trades: 0.0,
            twins: 0,
        }
    }

    pub fn silence(&mut self) {
        self.near.silence();
        self.far.silence();
    }

    pub fn awake(&mut self, pushes: bool) -> bool {
        let near = self.near.awake(pushes);
        // What the first body has not woken in the second by now stays asleep.
        self.far.awake(pushes) || near
    }

    /// Sets the joint's turn (in radians a frame).
    pub fn join(&mut self, turn: f32) {
        let cycle = turn / std::f32::consts::TAU;
        self.sin = sin_cycle(cycle);
        let half = sin_cycle(0.5 * cycle);
        self.versin = -2.0 * half * half;
        let near = &self.near;
        let dot = |a: &[Four; FOURS], b: &[Four; FOURS]| -> f32 {
            a.iter().zip(b).map(|(a, b)| sum(*a * *b)).sum()
        };
        self.across = [
            dot(&near.hit, &near.joint),
            dot(&near.touch, &near.joint),
            dot(&near.hit, &near.touch),
        ];
    }

    /// Runs the bodies for `ears.len()` frames.
    fn run<const GLIDE: bool, const TOUCH: bool, const LOOSE: bool>(
        &mut self,
        [blow, aside]: [&[f32]; 2],
        rub: &mut Rub,
        loose: &mut Loose,
        rubbed: &mut [f32],
        ears: &mut [[f32; GRID]; 2],
    ) {
        let [mut a, mut v] = self.near.speeds();
        let [mut b, _] = self.far.speeds();
        let frames = rubbed.len().min(blow.len()).min(aside.len()).min(GRID);
        let joined = self.far.used > 0;
        for i in 0..frames {
            let blow = blow[i];
            let mut hand = 0.0;
            // The pushes have moved the joint by the time it turns.
            a += self.across[0] * blow;
            if TOUCH {
                hand = rub.push(v + self.across[2] * blow);
                rubbed[i] = hand;
                a += self.across[1] * hand;
            }
            let mut to_near = self.versin * a - self.sin * b;
            let mut to_far = self.sin * a + self.versin * b;
            let mut buzz = 0.0;
            if LOOSE {
                let at = if joined { b + to_far } else { a };
                let [push, heard] = loose.frame(at);
                buzz = heard;
                if joined {
                    to_far += push;
                } else {
                    to_near += push;
                }
            }
            let mut sums = [Four::splat(0.0); 2];
            [a, v] = self
                .near
                .frame::<GLIDE, TOUCH>([blow, aside[i], to_near, hand], &mut sums);
            if joined {
                [b, _] = self
                    .far
                    .frame::<GLIDE, false>([0.0, 0.0, to_far, 0.0], &mut sums);
            }
            if self.trades != 0.0 {
                let swing = self.near.y[0].to_array()[0];
                self.near.trade(self.trades * swing, self.twins);
                [a, v] = self.near.speeds();
            }
            ears[0][i] += sum(sums[0]) + buzz;
            ears[1][i] += sum(sums[1]) + buzz;
        }
    }

    /// What [`Pair::run`] does with nothing on the bodies but a blow, for less: what the joint
    /// feels in the next frame is worked out from the modes before its push reaches them, and
    /// the push added after, so that a frame need not wait for the whole of the last one.
    fn ring_out<const GLIDE: bool>(
        &mut self,
        [blow, aside]: [&[f32]; 2],
        ears: &mut [[f32; GRID]; 2],
    ) {
        let joined = self.far.used > 0 && self.sin != 0.0;
        let struck = blow.iter().chain(aside).any(|x| *x != 0.0);
        let ([mut a, _], [mut b, _]) = (self.near.speeds(), self.far.speeds());
        let (near, far) = (self.near.felt_next(), self.far.felt_next());
        for (i, (blow, aside)) in blow.iter().zip(aside).enumerate().take(GRID) {
            let mut sums = [Four::splat(0.0); 2];
            a += self.across[0] * blow;
            let to_near = self.versin * a - self.sin * b;
            let to_far = self.sin * a + self.versin * b;
            if struck {
                let blows = [*blow, *aside, to_near];
                a = self.near.step::<GLIDE, true>(&near, blows, &mut sums);
            } else {
                a = self
                    .near
                    .step::<GLIDE, false>(&near, [0.0, 0.0, to_near], &mut sums);
            }
            if joined {
                b = self
                    .far
                    .step::<GLIDE, false>(&far, [0.0, 0.0, to_far], &mut sums);
            }
            ears[0][i] += sum(sums[0]);
            ears[1][i] += sum(sums[1]);
        }
    }

    /// Runs the bodies for `rubbed.len()` frames, the first pushed by a blow and set aside by
    /// another, and adds what is heard to `ears`. `rubbed` gets the friction's push.
    pub fn ring(
        &mut self,
        glide: bool,
        blows: [&[f32]; 2],
        rub: Option<&mut Rub>,
        loose: Option<&mut Loose>,
        rubbed: &mut [f32],
        ears: &mut [[f32; GRID]; 2],
    ) {
        let (mut no_rub, mut no_loose) = (Rub::default(), Loose::default());
        let (touch, buzz) = (rub.is_some(), loose.is_some());
        let rub = rub.unwrap_or(&mut no_rub);
        let loose = loose.unwrap_or(&mut no_loose);
        match (glide, touch, buzz) {
            (false, false, false) if self.trades == 0.0 => self.ring_out::<false>(blows, ears),
            (true, false, false) if self.trades == 0.0 => self.ring_out::<true>(blows, ears),
            (_, false, false) => self.run::<true, false, false>(blows, rub, loose, rubbed, ears),
            (_, true, false) => self.run::<true, true, false>(blows, rub, loose, rubbed, ears),
            (_, false, true) => self.run::<true, false, true>(blows, rub, loose, rubbed, ears),
            (_, true, true) => self.run::<true, true, true>(blows, rub, loose, rubbed, ears),
        }
    }
}

/// A mallet's push: it swells and dies away over the time of the contact, without the holes
/// that a push with corners has in its spectrum. Its soft outside is pressed first; the harder
/// it comes, the more of its core gets through, for a quarter of the time.
#[derive(Clone, Copy, Default)]
pub struct Push {
    stages: [[f32; 4]; 2],
    /// What a frame leaves of the stages, for the outside and the core.
    keep: [f32; 2],
    share: [f32; 2],
}

impl Push {
    /// Sets one off: `seconds` on the body, `core` of it by the hard inside.
    pub fn start(&mut self, seconds: f32, core: f32, sample_rate: f32) {
        let keep = [1.0, 0.25].map(|part| {
            let time = (seconds * part / 6.0 * sample_rate).max(0.05);
            1.0 - 1.0 / (1.0 + time)
        });
        self.keep = keep;
        self.share = [1.0 - core, core];
        for (stages, (share, keep)) in self.stages.iter_mut().zip(self.share.iter().zip(keep)) {
            stages[0] += share * (1.0 - keep).powi(4);
        }
    }

    /// How much of a mode it leaves, from the squared sine of its half angle a frame.
    pub fn reach(&self, half2: f32) -> f32 {
        let (cos, sin) = (
            1.0 - 2.0 * half2,
            2.0 * (half2 * (1.0 - half2)).max(0.0).sqrt(),
        );
        // Outside and core arrive at different times: a mode gets the sum of two arrows.
        let (mut re, mut im) = (0.0, 0.0);
        for (keep, share) in self.keep.iter().zip(self.share) {
            let (a, b) = (1.0 - keep * cos, keep * sin);
            let gone = (1.0 - keep) / (a * a + b * b);
            let (mut a, mut b) = (a * gone, -b * gone);
            for _ in 0..2 {
                (a, b) = (a * a - b * b, 2.0 * a * b);
            }
            re += share * a;
            im += share * b;
        }
        (re * re + im * im).sqrt()
    }

    pub fn lasts(&self) -> bool {
        self.stages.iter().flatten().any(|s| *s != 0.0)
    }

    /// Adds its next frames to `out`.
    pub fn add(&mut self, out: &mut [f32], size: f32) {
        for (stages, keep) in self.stages.iter_mut().zip(self.keep) {
            for out in out.iter_mut() {
                let [a, b, c, d] = *stages;
                let d = keep * d + c;
                let c = keep * c + b;
                let b = keep * b + a;
                *out += size * d;
                *stages = [keep * a, b, c, d];
            }
        }
    }

    pub fn settle(&mut self) {
        for stages in &mut self.stages {
            if stages.iter().sum::<f32>() < 1e-9 {
                *stages = [0.0; 4];
            }
        }
    }
}

/// Noise that is dull above a pitch: the wool or the wood of a mallet, breath, rosin.
#[derive(Clone, Copy, Default)]
pub struct Hiss {
    low: [f32; 2],
    cut: f32,
    level: f32,
}

impl Hiss {
    /// Dull above `hz`, its level the same wherever that is.
    pub fn tune(&mut self, hz: f32, sample_rate: f32) {
        let cut = kit::one_pole(hz.min(0.4 * sample_rate), sample_rate);
        let pole = 1.0 - cut;
        let power = cut.powi(4) * (1.0 + pole * pole) / (1.0 - pole * pole).powi(3);
        self.cut = cut;
        self.level = 1.0 / power.max(1e-9).sqrt();
    }

    #[inline(always)]
    pub fn next(&mut self, rng: &mut Rng) -> f32 {
        self.low[0] += self.cut * (rng.bipolar() - self.low[0]);
        self.low[1] += self.cut * (self.low[0] - self.low[1]);
        self.low[1] * self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_ways_through_a_frame_give_the_same() {
        let each = |f: fn(f32) -> f32| -> Each { std::array::from_fn(|k| f(k as f32)) };
        let mut pair = Pair::new();
        (pair.near.used, pair.far.used) = (3, 2);
        for (body, first) in [(&mut pair.near, 1e-4f32), (&mut pair.far, 1.1e-4)] {
            let half2 = std::array::from_fn(|k| first * (1.0 + k as f32).powi(2));
            body.turn(&half2, &each(|k| 0.9999 - 0.0002 * k));
            body.strike(&each(|k| 1.0 / (1.0 + k)));
            body.join(&each(|k| (1.0 + 2.0 * k).cos()));
            body.hear(&each(|k| 1.0 - 0.03 * k), &each(|k| 1.0 + 0.01 * k), 0);
        }
        pair.join(0.02);
        pair.awake(true);
        let mut other = pair.clone();
        for turn in 0..40 {
            let blow: [f32; GRID] = std::array::from_fn(|i| if turn == 0 { i as f32 } else { 0.0 });
            let aside = blow.map(|x| 0.3 * x);
            let (mut one, mut two) = ([[0.0; GRID]; 2], [[0.0; GRID]; 2]);
            let mut rub = Rub::default();
            pair.ring(
                false,
                [&blow, &aside],
                None,
                None,
                &mut [0.0; GRID],
                &mut one,
            );
            let rubbed = &mut [0.0; GRID];
            other.ring(
                false,
                [&blow, &aside],
                Some(&mut rub),
                None,
                rubbed,
                &mut two,
            );
            for (x, y) in one.iter().flatten().zip(two.iter().flatten()) {
                assert!(
                    (x - y).abs() < 2e-3 * (1.0 + x.abs()),
                    "{x} {y} in turn {turn}"
                );
            }
        }
        assert!(pair.awake(false));
    }
}
