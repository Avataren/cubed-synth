//! The two heads of a drum as their lowest modes, struck by something that touches them
//! for a while.
//!
//! A round skin has modes `(m, n)`: `m` lines and `n` circles where it stands still. Each
//! with lines comes twice, turned by half a line's angle, and a drum is never tuned evenly,
//! so the two lie a little apart. The other head has the same modes at its own tension.
//! The air inside is a spring between them: what moves one moves the other, and the lowest
//! mode becomes two, one where the heads go the same way and a higher one where they
//! breathe against each other. That is why a drum is a cluster of tones close together,
//! loud while they agree and soft some 20 ms later, and not one that fades.
//!
//! A kettledrum has one head and a closed bowl. The air around it pulls the modes with
//! lines towards 2 : 3 : 4 : 5, which makes it the drum that has a note, and the round
//! ones are choked by the air in the bowl.
//!
//! A mode is a point that turns on a shrinking circle, so it may be retuned while it rings
//! and cannot blow up.

use std::sync::OnceLock;

use cubed_simd::f32x4;

use super::super::kit::{self, exp2, sin_cycle};
use super::super::modal::bessel;

/// Modes, in fours.
pub const FOURS: usize = 6;
pub const MODES: usize = 4 * FOURS;
/// Points of the tables of mode shapes, from the middle to the edge.
const PLACES: usize = 25;

/// Which skin a mode belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Head {
    Struck,
    Other,
}

/// `(m, n)`, the zero of the Bessel function (its pitch), which half of the pair and the
/// head. From low to high: the last ones end first and are not run for long.
const TABLE: [(usize, f64, bool, Head); MODES] = {
    use Head::*;
    [
        (0, 2.4048, false, Struck),
        (0, 2.4048, false, Other),
        (1, 3.8317, false, Struck),
        (1, 3.8317, true, Struck),
        (1, 3.8317, false, Other),
        (1, 3.8317, true, Other),
        (2, 5.1356, false, Struck),
        (2, 5.1356, true, Struck),
        (0, 5.5201, false, Struck),
        (0, 5.5201, false, Other),
        (2, 5.1356, false, Other),
        (3, 6.3802, false, Struck),
        (3, 6.3802, true, Struck),
        (1, 7.0156, false, Struck),
        (1, 7.0156, true, Struck),
        (4, 7.5883, false, Struck),
        (2, 8.4172, false, Struck),
        (2, 8.4172, true, Struck),
        (0, 8.6537, false, Struck),
        (5, 8.7715, false, Struck),
        (3, 9.7610, false, Struck),
        (1, 10.1735, false, Struck),
        (2, 11.6198, false, Struck),
        (0, 11.7915, false, Struck),
    ]
};

/// The same of a kettledrum: `(m, n)`, the zero, the second half of a pair, its pitch by
/// the note's, how loud it is and how long it rings by the note. The halves of a pair ring
/// for different times: the note drops quickly at first and then hangs on. No other mode
/// rings longer than the note's own, or the ear takes the fifth above it for the melody.
const KETTLE: [(usize, f64, bool, f32, f32, f32); MODES] = [
    (1, 3.8317, false, 1.0, 1.0, 1.2),
    (1, 3.8317, true, 1.0, 1.0, 0.7),
    (2, 5.1356, false, 1.504, 0.42, 1.0),
    (2, 5.1356, true, 1.504, 0.42, 0.6),
    (3, 6.3802, false, 1.983, 0.16, 0.9),
    (3, 6.3802, true, 1.983, 0.16, 0.6),
    (4, 7.5883, false, 2.44, 0.2, 0.8),
    (4, 7.5883, true, 2.44, 0.2, 0.6),
    (5, 8.7715, false, 2.894, 0.22, 0.6),
    (6, 9.9361, false, 3.35, 0.24, 0.6),
    (7, 11.0864, false, 3.79, 0.27, 0.6),
    (8, 12.2251, false, 4.23, 0.27, 0.6),
    (0, 2.4048, false, 0.85, 0.7, 0.07),
    (0, 5.5201, false, 1.742, 0.6, 0.1),
    (0, 8.6537, false, 2.98, 0.4, 0.14),
    (1, 7.0156, false, 2.245, 0.4, 0.22),
    (2, 8.4172, false, 2.8, 0.36, 0.26),
    (3, 9.7610, false, 3.46, 0.34, 0.3),
    (4, 11.0647, false, 4.09, 0.32, 0.32),
    (5, 12.3386, false, 4.7, 0.3, 0.32),
    (3, 13.0152, false, 5.13, 0.28, 0.3),
    (6, 13.5893, false, 5.36, 0.28, 0.32),
    (4, 14.3725, false, 5.85, 0.26, 0.3),
    (5, 15.7002, false, 6.6, 0.25, 0.3),
];

/// How far a mode lies from where an even skin would have it, times the unevenness: what
/// each lug does is chance, but it stays with the drum.
const ODD: [f32; MODES] = [
    0.0, 0.0, -0.55, 0.62, -0.4, 0.75, -0.7, 0.45, 0.2, -0.3, 0.6, -0.5, 0.8, -0.65, 0.35, 0.7,
    -0.8, 0.5, -0.2, 0.65, -0.6, 0.4, -0.45, 0.3,
];
/// Which side it is heard on.
const SIDE: [f32; MODES] = [
    0.0, 0.0, 0.5, -0.5, -0.4, 0.4, 0.6, -0.6, 0.0, 0.1, -0.5, 0.7, -0.7, -0.6, 0.6, 0.8, -0.8,
    0.7, 0.1, -0.8, 0.8, -0.7, 0.7, -0.2,
];

/// What a drum is, as its settings have it.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Build {
    pub kettle: bool,
    /// The other head's tension by the struck one's, as a ratio of pitches.
    pub other: f32,
    pub air: f32,
    pub uneven: f32,
    pub overtones: f32,
    pub damping: f32,
    pub punch: f32,
}

/// The shapes of a drum's modes by place.
struct Shapes {
    at: [[f32; MODES]; PLACES],
    zero: [f32; MODES],
    lines: [f32; MODES],
    turned: [bool; MODES],
}

fn shapes(kettle: bool) -> &'static Shapes {
    static SHAPES: OnceLock<[Shapes; 2]> = OnceLock::new();
    let shapes = SHAPES.get_or_init(|| {
        [
            Shapes::new(TABLE.map(|(m, zero, turned, _)| (m, zero, turned))),
            Shapes::new(KETTLE.map(|(m, zero, turned, ..)| (m, zero, turned))),
        ]
    });
    &shapes[kettle as usize]
}

impl Shapes {
    fn new(modes: [(usize, f64, bool); MODES]) -> Shapes {
        let edge = modes.map(|(m, zero, _)| {
            let half = if m == 0 { 1.0 } else { 0.5f64.sqrt() };
            bessel(m + 1, zero).abs() * half
        });
        let mut at = [[0.0; MODES]; PLACES];
        for (place, row) in at.iter_mut().enumerate() {
            let r = 0.96 * place as f64 / (PLACES - 1) as f64;
            for ((at, (m, zero, _)), edge) in row.iter_mut().zip(modes).zip(edge) {
                *at = (bessel(m, zero * r) / edge) as f32;
            }
        }
        Shapes {
            at,
            zero: modes.map(|(_, zero, _)| zero as f32),
            lines: modes.map(|(m, ..)| m as f32),
            turned: modes.map(|(.., turned)| turned),
        }
    }
}

pub struct Heads {
    rate: f32,
    build: Build,
    /// Of the drum's pitch.
    ratio: [f32; MODES],
    /// How long it rings by the first one's time, and how loud the ear has it.
    ring: [f32; MODES],
    heard: [f32; MODES],
    re: [f32x4; FOURS],
    im: [f32x4; FOURS],
    cos: [f32x4; FOURS],
    sin: [f32x4; FOURS],
    /// How much of the force each takes, of this blow.
    takes: [f32x4; FOURS],
    side: [f32x4; FOURS],
    /// What the rotations were worked out for.
    tuned: [f32; 2],
    /// The fours that still sound.
    fours: usize,
    /// The force: frames left, a frame's step along it, where it is, its height, and how
    /// much of it is chance.
    left: usize,
    step: f32,
    at: f32,
    push: f32,
    rough: f32,
    noise: u32,
    /// The motion of the heads now (the root of what energy they hold).
    pub motion: f32,
}

/// The spectrum at `x = f T` of a push in the shape of a raised cosine `T` long, 1 at 0.
fn dull(x: f32) -> f32 {
    let off = 1.0 - x * x;
    if off.abs() < 0.02 {
        0.5
    } else if x < 1e-3 {
        1.0
    } else {
        (sin_cycle(0.5 * x) / (std::f32::consts::PI * x * off)).abs()
    }
}

/// The share of its first power a mode that falls 60 dB in `seconds` has over 100 ms.
fn first_tenth(seconds: f32) -> f32 {
    let x = seconds.max(1e-3) * (10.0 / 13.815_51);
    x * (1.0 - (-1.0 / x).exp())
}

/// A blow: where, at which angle, how long it touches (seconds), how much of it is many
/// small ones, and how hard.
pub struct Blow {
    pub place: f32,
    /// In turns, 0 to 1.
    pub angle: f32,
    pub contact: f32,
    pub rough: f32,
    pub force: f32,
    pub seed: u32,
}

impl Heads {
    pub fn new(rate: f32) -> Heads {
        let zero = [f32x4::splat(0.0); FOURS];
        // (So that no voice has to wait for the tables.)
        shapes(false);
        Heads {
            rate,
            build: Build::default(),
            ratio: [1.0; MODES],
            ring: [1.0; MODES],
            heard: [1.0; MODES],
            re: zero,
            im: zero,
            cos: zero,
            sin: zero,
            takes: zero,
            side: std::array::from_fn(|i| {
                f32x4::from_array(std::array::from_fn(|k| SIDE[4 * i + k]))
            }),
            tuned: [0.0; 2],
            fours: 0,
            left: 0,
            step: 0.0,
            at: 0.0,
            push: 0.0,
            rough: 0.0,
            noise: 1,
            motion: 0.0,
        }
    }

    pub fn silence(&mut self) {
        let zero = [f32x4::splat(0.0); FOURS];
        (self.re, self.im) = (zero, zero);
        self.fours = 0;
        self.left = 0;
        self.motion = 0.0;
        self.tuned = [0.0; 2];
    }

    pub fn flush(&mut self) {
        for four in self.re.iter_mut().chain(&mut self.im) {
            kit::flush(four.as_mut_array());
        }
    }

    pub fn sounds(&self) -> bool {
        self.fours > 0
    }

    /// Works out the modes of a drum built like this.
    fn assemble(&mut self, build: Build) {
        if build == self.build {
            return;
        }
        self.build = build;
        if build.kettle {
            for (i, (m, _, turned, ratio, level, ring)) in KETTLE.into_iter().enumerate() {
                // The two halves of a pair beat, slowly in a well tuned drum.
                let apart = if turned { 1.0 } else { -1.0 } * (1.0 + 0.4 * ODD[i]);
                self.ratio[i] = ratio * (1.0 + 0.004 * build.uneven * apart);
                let up = ratio.log2();
                let level = level * exp2(2.4 * (build.overtones - 0.5) * up);
                self.heard[i] = level;
                // (The round ones and those with circles are the thump, not the note.)
                let quick = if m == 0 || ring < 0.3 { 0.0 } else { up };
                self.ring[i] = ring * exp2(-2.2 * (build.damping - 0.4) * quick);
            }
            self.tuned = [0.0; 2];
            return;
        }
        let zero = &shapes(false).zero;
        let other = build.other * build.other;
        // The lowest two hang on the air most; what has lines only pushes it from side to
        // side, and circles push it to and fro between themselves.
        let coupled = |own: f32, spring: f32| -> [(f32, f32, f32); 2] {
            let (a, b) = (own + spring, own * other + spring);
            let (mean, d) = (0.5 * (a + b), 0.5 * (a - b));
            let r = (d * d + spring * spring).sqrt().max(1e-6);
            let (low, high) = (0.5 * (1.0 - d / r), 0.5 * (1.0 + d / r));
            // Square of the pitch, how much of it is in the struck head and in the other.
            [
                (
                    (mean - r).max(1e-3),
                    low.max(0.0).sqrt(),
                    high.max(0.0).sqrt(),
                ),
                (mean + r, high.max(0.0).sqrt(), -low.max(0.0).sqrt()),
            ]
        };
        let spring = 1.6 * build.air * build.air;
        let mut lowest = 1.0;
        for i in 0..MODES {
            let (m, _, turned, head) = TABLE[i];
            let own = (zero[i] / zero[0]) * (zero[i] / zero[0]);
            let share = match m {
                0 => (zero[0] / zero[i]) * (zero[0] / zero[i]),
                1 => 0.35,
                2 => 0.12,
                _ => 0.0,
            };
            let pair = coupled(own, spring * share);
            // The mode that is mostly the struck head's, or the other's. Of the lowest, the
            // lower and the higher.
            let own_first = if i < 2 { true } else { build.other >= 1.0 };
            let which = (head == Head::Other) == own_first;
            let (square, struck, far) = pair[which as usize];
            self.ratio[i] = square.sqrt() * (1.0 + 0.11 * build.uneven * ODD[i]);
            if i == 0 {
                lowest = self.ratio[0];
            }
            // Near the struck head one hears it, and what comes around from the other:
            // against it, when both go the same way.
            let mut heard = struck * (struck - 0.45 * far);
            if head == Head::Other && share == 0.0 {
                heard = 0.0;
            }
            if turned {
                heard *= 0.9;
            }
            self.heard[i] = heard;
        }
        for i in 0..MODES {
            self.ratio[i] /= lowest;
            let up = self.ratio[i].max(1.0).log2();
            self.heard[i] *= exp2(-3.0 * (1.0 - build.overtones) * up);
            self.ring[i] = exp2(-2.2 * build.damping * up);
        }
        // What moves all of the skin one way pushes the most air: it is the loudest and the
        // first to be over, and the modes with lines ring on, softer.
        for i in 0..MODES {
            let quick = match TABLE[i].0 {
                0 => 1.0,
                1 => 0.35,
                _ => 0.0,
            };
            self.ring[i] *= exp2(-2.3 * build.punch * quick);
            self.heard[i] *= exp2(1.2 * build.punch * quick);
        }
        self.ring[1] *= 1.0 - 0.4 * build.air;
        self.tuned = [0.0; 2];
    }

    /// Strikes the drum, tuned to `hz` and ringing for `decay` seconds: a blow of force 1 is
    /// `level` loud over its first 100 ms, whatever the drum. `usual` is the place and the
    /// contact that is measured by.
    pub fn strike(
        &mut self,
        build: Build,
        hz: f32,
        decay: f32,
        level: f32,
        usual: (f32, f32),
        blow: &Blow,
    ) {
        self.assemble(build);
        let shapes = shapes(build.kettle);
        let shape = |place: f32, out: &mut [f32; MODES]| {
            let at = place.max(0.0).min(1.0) * (PLACES - 1) as f32;
            let i = (at as usize).min(PLACES - 2);
            let f = at - i as f32;
            let (a, b) = (&shapes.at[i], &shapes.at[i + 1]);
            for k in 0..MODES {
                out[k] = a[k] + f * (b[k] - a[k]);
            }
        };
        let (mut here, mut there) = ([0.0; MODES], [0.0; MODES]);
        shape(blow.place, &mut here);
        shape(usual.0, &mut there);
        let mut takes = [0.0f32; MODES];
        let (mut power, mut peak) = (0.0, 0.0);
        for i in 0..MODES {
            let (lines, turned) = (shapes.lines[i], shapes.turned[i]);
            let f = hz * self.ratio[i];
            let fits = ((0.46 - f / self.rate) * 20.0).max(0.0).min(1.0);
            let level = self.heard[i] * fits;
            let usual = level * there[i] * dull(f * usual.1);
            // (Half of the pair's power each, over all angles.)
            let half = if lines == 0.0 { 1.0 } else { 0.5 };
            power += 0.5 * half * usual * usual * first_tenth(decay * self.ring[i]);
            peak += (half * usual).abs();
            let turn = lines * blow.angle + if turned { 0.25 } else { 0.0 };
            takes[i] = level * here[i] * sin_cycle(turn + 0.25);
        }
        let norm = (level / power.max(1e-9).sqrt()).min(1.4 / peak.max(1e-6));
        for (i, four) in self.takes.iter_mut().enumerate() {
            *four = f32x4::from_array(std::array::from_fn(|k| norm * takes[4 * i + k]));
        }
        // The push has the area of one frame at 1, however long it takes.
        let frames = (blow.contact * self.rate).max(2.0);
        self.left = frames as usize;
        self.step = 1.0 / self.left as f32;
        self.at = 0.5 * self.step;
        self.push = blow.force * self.step;
        // (Many blows by chance add up as the root of their number.)
        self.rough = blow.rough * 1.4 * frames.sqrt();
        self.push *= 1.0 - 0.6 * blow.rough;
        self.noise = blow.seed | 1;
        self.fours = FOURS;
        self.tuned = [0.0; 2];
    }

    /// Turns the modes to a drum of `hz` that rings for `decay` seconds.
    pub fn tune(&mut self, hz: f32, decay: f32) {
        if self.tuned == [hz, decay] {
            return;
        }
        self.tuned = [hz, decay];
        let turn = hz / self.rate;
        let quarter = f32x4::splat(0.25);
        let lost = -9.965_784 / (decay * self.rate);
        for i in 0..self.fours {
            let four = |x: &[f32; MODES]| f32x4::from_array(std::array::from_fn(|k| x[4 * i + k]));
            let turns = four(&self.ratio) * f32x4::splat(turn);
            let ring = four(&self.ring);
            let (mut kept, mut cos, mut sin) = ([0.0; 4], [0.0; 4], [0.0; 4]);
            let ahead = turns + quarter;
            for k in 0..4 {
                kept[k] = exp2(lost / ring[k]);
                cos[k] = sin_cycle(ahead[k].min(0.71));
                sin[k] = sin_cycle(turns[k].min(0.46));
            }
            let kept = f32x4::from_array(kept);
            self.cos[i] = f32x4::from_array(cos) * kept;
            self.sin[i] = f32x4::from_array(sin) * kept;
        }
    }

    /// Adds the heads to both sums, and writes what is heard of them to `wave`.
    pub fn run(&mut self, mid: &mut [f32], side: &mut [f32], wave: &mut [f32]) {
        match (self.fours, self.left > 0) {
            (0, _) => {}
            (_, true) => self.ring::<FOURS, true>(mid, side, wave),
            (1, _) => self.ring::<1, false>(mid, side, wave),
            (2, _) => self.ring::<2, false>(mid, side, wave),
            (3 | 4, _) => self.ring::<4, false>(mid, side, wave),
            _ => self.ring::<FOURS, false>(mid, side, wave),
        }
        // The highest are over first.
        let mut all = 0.0;
        let mut last = 0;
        for i in 0..self.fours {
            let energy = self.re[i] * self.re[i] + self.im[i] * self.im[i];
            let energy = four(energy);
            all += energy;
            if energy > 1e-11 || self.left > 0 {
                last = i + 1;
            }
        }
        self.motion = all.sqrt();
        self.fours = last;
    }

    #[inline(always)]
    fn ring<const N: usize, const PUSHED: bool>(
        &mut self,
        mid: &mut [f32],
        side: &mut [f32],
        wave: &mut [f32],
    ) {
        let nothing = f32x4::splat(0.0);
        let (mut re, mut im) = ([nothing; N], [nothing; N]);
        let (mut cos, mut sin, mut takes, mut far) =
            ([nothing; N], [nothing; N], [nothing; N], [nothing; N]);
        re.copy_from_slice(&self.re[..N]);
        im.copy_from_slice(&self.im[..N]);
        cos.copy_from_slice(&self.cos[..N]);
        sin.copy_from_slice(&self.sin[..N]);
        takes.copy_from_slice(&self.takes[..N]);
        far.copy_from_slice(&self.side[..N]);
        for ((mid, side), wave) in mid.iter_mut().zip(side).zip(wave) {
            let push = f32x4::splat(if PUSHED { self.force() } else { 0.0 });
            let (mut m, mut s) = (nothing, nothing);
            for i in 0..N {
                let mut y = re[i] * cos[i] - im[i] * sin[i];
                if PUSHED {
                    y += push * takes[i];
                }
                im[i] = re[i] * sin[i] + im[i] * cos[i];
                re[i] = y;
                m += y;
                s += y * far[i];
            }
            let (m, s) = both(m, s);
            *wave = m;
            *mid += m;
            *side += s;
        }
        self.re[..N].copy_from_slice(&re);
        self.im[..N].copy_from_slice(&im);
    }

    /// The next frame of the push.
    #[inline(always)]
    fn force(&mut self) -> f32 {
        if self.left == 0 {
            return 0.0;
        }
        self.left -= 1;
        // A raised cosine whose mean is 1.
        let rise = 1.0 - sin_cycle(self.at + 0.25);
        self.at += self.step;
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        let chance = self.noise as i32 as f32 * (1.0 / 2_147_483_648.0);
        self.push * rise * (1.0 + self.rough * chance)
    }
}

/// The sum of the lanes.
#[inline(always)]
pub fn four(x: f32x4) -> f32 {
    (x[0] + x[2]) + (x[1] + x[3])
}

/// The sums of the lanes of two at once.
#[inline(always)]
pub fn both(x: f32x4, y: f32x4) -> (f32, f32) {
    let (low, high) = x.interleave(y);
    let sum = low + high;
    (sum[0] + sum[2], sum[1] + sum[3])
}
