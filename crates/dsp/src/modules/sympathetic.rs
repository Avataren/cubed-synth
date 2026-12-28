//! Strings that nobody plays: they ring with what is played beside them.
//!
//! The thirteen under a sitar's frets, a guitar's open strings, those of a harp, a dulcimer or
//! a piano with its pedal down. All of them stand on one bridge. What comes in moves it, it
//! moves every string a little, and each keeps what falls on its own partials and gives it
//! back while it dies away.
//!
//! Each string is a delay as long as its period with its losses behind it. At the bridge all
//! waves meet: the sound that comes in is one more of them, and what leaves is the same waves
//! turned round (a Householder reflection: Smith, "Physical Audio Signal Processing"), which
//! has as much energy as came. So nothing can build up, however many strings there are and
//! whatever the settings: no tone comes out stronger than it went in.
//!
//! The buzz is a string that lies on a flat bridge: its end wanders to and fro with the swing.
//! That is a rotation between the wave and a spring by an angle that follows the swing, which
//! moves energy up the partials and neither makes nor takes any (Pierce and Van Duyne, "A
//! passive nonlinear digital filter design which facilitates physics-based sound synthesis of
//! highly nonlinear musical instruments", JASA 1997).

use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::kit::{self, exp2, Rng};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const TUNING: usize = 1;
const ROOT: usize = 2;
const STRINGS: usize = 3;
const DETUNE: usize = 4;
const COUPLING: usize = 5;
const DECAY: usize = 6;
const DAMPING: usize = 7;
const BUZZ: usize = 8;
const HAND: usize = 9;
const WIDTH: usize = 10;
const LEVEL: usize = 11;
const DRY: usize = 12;
const DAMPER: usize = 13;
const PEDAL: usize = 14;
const STRAY: usize = 15;

const LANES: usize = 4;
const GROUPS: usize = 4;
const MOST: usize = LANES * GROUPS;
type Lanes = f32x4;

/// Semitones over the root, string by string: with fewer strings the later ones are missing.
const TUNINGS: [(&str, [i8; MOST]); 10] = [
    (
        "Fifths",
        [0, 7, 12, 19, 24, 31, 36, 5, -5, 17, 29, 12, 0, 24, 7, 19],
    ),
    (
        "Major chord",
        [0, 12, 7, 16, 19, 24, 28, 4, 31, 36, 40, 43, -12, 48, -5, 52],
    ),
    (
        "Minor chord",
        [0, 12, 7, 15, 19, 24, 27, 3, 31, 36, 39, 43, -12, 48, -5, 51],
    ),
    (
        "Major scale",
        [0, 2, 4, 5, 7, 9, 11, 12, 14, 16, 17, 19, 21, 23, 24, 26],
    ),
    (
        "Minor scale",
        [0, 2, 3, 5, 7, 8, 10, 12, 14, 15, 17, 19, 20, 22, 24, 26],
    ),
    (
        "Pentatonic",
        [0, 7, 2, 9, 4, 12, 14, 19, 16, 21, 24, 26, 28, 31, 33, 36],
    ),
    (
        "Taraf",
        [0, 7, 12, 4, 2, 11, 5, 9, 14, 16, 17, -1, 19, 21, 24, 0],
    ),
    (
        "Guitar",
        [0, 5, 10, 15, 19, 24, 12, 17, 22, 27, 31, 36, -12, 7, 26, 29],
    ),
    (
        "Harmonics",
        [
            0, 12, 19, 24, 28, 31, 34, 36, 38, 40, 42, 43, 44, 46, 47, 48,
        ],
    ),
    (
        "All keys",
        [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5, 12, 14, 16, 18],
    ),
];
const NAMES: [&str; TUNINGS.len()] = {
    let mut names = [""; TUNINGS.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = TUNINGS[i].0;
        i += 1;
    }
    names
};

/// The lowest string there is room for.
const LOWEST_HZ: f32 = 20.0;
/// Seconds the strings are held still in before they are tuned anew.
const HUSH: f32 = 0.012;
/// Seconds in which a setting that is turned gets there.
const GLIDE: f32 = 0.02;
/// The most frames between two looks at the settings.
const TICK: usize = 32;
/// How wide a swing opens the buzz fully.
const BUZZ_SWING: f32 = 0.012;

/// Four strings.
#[derive(Clone)]
struct Four {
    /// Their waves, side by side, a power of two of frames.
    line: Vec<[f32; LANES]>,
    /// Whole frames of delay, and the all-pass for the rest.
    whole: [usize; LANES],
    part: Lanes,
    last: [Lanes; 2],
    /// What is left after a turn, how fast the highs go, and the low-pass's state.
    keep: Lanes,
    dull: Lanes,
    low: Lanes,
    /// The spring at the end.
    spring: Lanes,
    /// How each pulls at the bridge, and where it stands.
    pull: Lanes,
    left: Lanes,
    right: Lanes,
}

impl Four {
    fn silence(&mut self) {
        self.line.fill([0.0; LANES]);
        let zero = Lanes::splat(0.0);
        (self.last, self.low, self.spring) = ([zero; 2], zero, zero);
    }
}

/// The settings, each on its way to what it was set to.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Moving {
    coupling: f32,
    buzz: f32,
    hand: f32,
    damper: f32,
    pedal: f32,
    width: f32,
    level: f32,
    dry: f32,
}

impl Moving {
    fn towards(&mut self, to: &Moving, part: f32) {
        let step = |at: &mut f32, to: f32| *at += part * (to - *at);
        step(&mut self.coupling, to.coupling);
        step(&mut self.buzz, to.buzz);
        step(&mut self.hand, to.hand);
        step(&mut self.damper, to.damper);
        step(&mut self.pedal, to.pedal);
        step(&mut self.width, to.width);
        step(&mut self.level, to.level);
        step(&mut self.dry, to.dry);
    }
}

pub struct Sympathetic {
    rate: f32,
    seed: u64,
    tuning: usize,
    root: f32,
    strings: usize,
    detune: f32,
    /// How much of `detune` every string is out of tune by at least.
    stray: f32,
    decay: f32,
    damping: f32,
    now: Moving,
    goal: Moving,
    /// How far the pedal is down by the patch's own setting, and by the player's foot. The
    /// one that is further down lifts the dampers.
    held: f32,
    foot: f32,
    fours: Vec<Four>,
    mask: usize,
    at: usize,
    /// The strings that are strung, in fours.
    used: usize,
    /// Whether the strings are to be tuned anew, and how much of them is still heard until
    /// then and what goes of that in a frame.
    stale: bool,
    fade: f32,
    fades: f32,
    /// Whether anything rings, frames since anything was heard, and until the next look.
    rings: bool,
    quiet: usize,
    left: usize,
    fresh: bool,
}

impl Sympathetic {
    /// Tunes the strings, which are silent.
    fn string_up(&mut self) {
        self.stale = false;
        let mut rng = Rng::new(self.seed);
        let count = self.strings;
        self.used = count.div_ceil(LANES);
        for (g, four) in self.fours.iter_mut().enumerate() {
            four.silence();
            let mut part = [0.0; LANES];
            let [mut keep, mut dull, mut pull, mut stands] = [part; 4];
            for lane in 0..LANES {
                let j = g * LANES + lane;
                let off = f32::from(TUNINGS[self.tuning].1[j]);
                // (One that is in tune by chance rings on far longer than its neighbours.)
                let by = rng.bipolar();
                let by = by + self.stray * (1.0 - by.abs()).copysign(by);
                let off = off + 0.01 * self.detune * by;
                let hz = 440.0 * exp2((self.root + off - 69.0) / 12.0);
                let hz = hz.max(LOWEST_HZ).min(0.1 * self.rate);
                // Higher strings are shorter and brighter.
                let corner = 16_000.0 * exp2(-5.0 * self.damping) * (hz / 220.0).powf(0.6);
                let open = kit::one_pole(corner.min(0.4 * self.rate), self.rate);
                let period = self.rate / hz;
                // The low-pass, the spring and the bridge hold the wave back too.
                let delay = (period - (1.0 - open) / open - 2.0).max(1.0);
                let whole = (delay - 0.5).floor();
                let rest = delay - whole;
                four.whole[lane] = whole as usize;
                part[lane] = (1.0 - rest) / (1.0 + rest);
                let strung = j < count;
                let lasts = self.decay * (220.0 / hz).powf(0.35);
                keep[lane] = if strung {
                    exp2(-9.966 * period / (lasts * self.rate))
                } else {
                    0.0
                };
                dull[lane] = open;
                pull[lane] = if strung {
                    1.0 / (count as f32).sqrt()
                } else {
                    0.0
                };
                // By turns to either side, the lowest near the middle.
                let side = if j % 2 == 1 { -1.0 } else { 1.0 };
                stands[lane] = side * (0.25 + 0.75 * ((j / 2 * 5) % 8) as f32 / 7.0);
            }
            four.part = Lanes::from_array(part);
            four.keep = Lanes::from_array(keep);
            four.dull = Lanes::from_array(dull);
            four.pull = Lanes::from_array(pull);
            four.left = Lanes::from_array(stands.map(|s| -s));
            four.right = Lanes::from_array(stands);
        }
        self.rings = false;
        (self.fade, self.fades) = (1.0, 0.0);
    }

    /// Looks at the settings. A string that is to be another is stopped first.
    fn look(&mut self, part: f32) {
        self.now.towards(&self.goal, part);
        if !self.stale {
            return;
        }
        if self.rings && self.fade > 0.0 {
            self.fades = -1.0 / (HUSH * self.rate);
        } else {
            self.string_up();
        }
    }

    fn run<const BUZZES: bool>(&mut self, left: &mut [f32], right: &mut [f32]) {
        let now = self.now;
        // How much of the bridge is the strings' and how much the sound that comes in. (The
        // heavier the bridge, the longer they ring and the less they take.)
        let share = 0.0008 * exp2(8.0 * now.coupling);
        let (theirs, own) = (share.sqrt(), (1.0 - share).sqrt());
        // A hand on them takes so much a turn, of all alike.
        // A sustain pedal lifts the dampers, leaving any hand damping in place.
        let pressure = now.hand.max(now.damper * (1.0 - now.pedal));
        let hand = Lanes::splat(1.0 - 0.5 * pressure * pressure);
        // (With more than this it hardly answers at all.)
        let bend = Lanes::splat(0.24 * now.buzz);
        let opens = Lanes::splat(1.0 / BUZZ_SWING);
        let one = Lanes::splat(1.0);
        let wide = Lanes::splat(now.width);
        // A string that buzzes falls out of step with what drives it, and answers less.
        let wet = own * theirs * now.level * (1.0 + 0.7 * now.buzz);
        let (half, fifth) = (Lanes::splat(0.5), Lanes::splat(0.2));
        let keep: [Lanes; GROUPS] =
            std::array::from_fn(|g| self.fours.get(g).map_or(hand, |four| four.keep * hand));
        let (mut fade, fades) = (self.fade, self.fades);
        let two = 2.0 * theirs;
        let mask = self.mask;
        let mut at = self.at;
        let fours = &mut self.fours[..self.used];
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            let x = 0.5 * (*left + *right);
            let mut waves = [Lanes::splat(0.0); GROUPS];
            let (mut sum, mut lefts, mut rights) = (waves[0], waves[0], waves[0]);
            for ((four, wave), keep) in fours.iter_mut().zip(&mut waves).zip(&keep) {
                let line = &four.line[..mask + 1];
                let back = |lane: usize| line[at.wrapping_sub(four.whole[lane]) & mask][lane];
                let came = Lanes::from_array([back(0), back(1), back(2), back(3)]);
                let here = four.part * (came - four.last[1]) + four.last[0];
                four.last = [came, here];
                four.low += four.dull * (here - four.low);
                let end = *keep * four.low;
                // The spring: a turn by an angle that follows the swing. (The root of
                // `1 - lean^2`, or a hair less.)
                if BUZZES {
                    let lean = bend * (four.spring * opens).simd_max(-one).simd_min(one);
                    let square = lean * lean;
                    let up = one - square * (half + fifth * square);
                    *wave = lean * end + up * four.spring;
                    four.spring = up * end - lean * four.spring;
                } else {
                    *wave = four.spring;
                    four.spring = end;
                }
                let pulls = four.pull * *wave;
                sum += pulls;
                lefts += pulls * (one + four.left * wide);
                rights += pulls * (one + four.right * wide);
            }
            let moves = own * x + theirs * sum.reduce_sum();
            at = at.wrapping_add(1) & mask;
            for (four, wave) in fours.iter_mut().zip(&waves) {
                four.line[at & mask] = (*wave - four.pull * Lanes::splat(two * moves)).to_array();
            }
            fade = (fade + fades).max(0.0);
            *left = now.dry * *left + wet * fade * lefts.reduce_sum();
            *right = now.dry * *right + wet * fade * rights.reduce_sum();
        }
        (self.at, self.fade) = (at, fade);
    }
}

impl EffectModule for Sympathetic {
    const SPEC: NodeSpec = NodeSpec::module(
        "sympathetic",
        "Sympathetic strings",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration("tuning", "Tuning", &NAMES, 0),
            ParamSpec::int("root", "Root", 24.0, 84.0, 50.0).unit("key"),
            ParamSpec::int("strings", "Strings", 1.0, 16.0, 12.0),
            ParamSpec::float("detune", "Out of tune", 0.0, 50.0, 3.0).unit("cents"),
            ParamSpec::float("coupling", "Coupling", 0.0, 1.0, 0.5).glides(),
            ParamSpec::float("decay", "Ring", 0.1, 30.0, 6.0)
                .unit("s")
                .log(),
            ParamSpec::float("damping", "Damping of highs", 0.0, 1.0, 0.3),
            ParamSpec::float("buzz", "Buzz", 0.0, 1.0, 0.0).glides(),
            ParamSpec::float("hand", "Hand on them", 0.0, 1.0, 0.0).glides(),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.7).glides(),
            ParamSpec::float("level", "Level", -36.0, 24.0, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("dry", "Played", 0.0, 1.0, 1.0).glides(),
            ParamSpec::float("damper", "Damper pressure", 0.0, 1.0, 0.0).glides(),
            ParamSpec::float("pedal", "Sustain pedal", 0.0, 1.0, 0.0).glides(),
            ParamSpec::float("stray", "None in tune", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let longest = (ctx.sample_rate / LOWEST_HZ) as usize + 8;
        let size = longest.next_power_of_two();
        let zero = Lanes::splat(0.0);
        let four = Four {
            line: vec![[0.0; LANES]; size],
            whole: [2; LANES],
            part: zero,
            last: [zero; 2],
            keep: zero,
            dull: zero,
            low: zero,
            spring: zero,
            pull: zero,
            left: zero,
            right: zero,
        };
        let now = Moving {
            coupling: 0.5,
            buzz: 0.0,
            hand: 0.0,
            damper: 0.0,
            pedal: 0.0,
            width: 0.7,
            level: 1.0,
            dry: 1.0,
        };
        Sympathetic {
            rate: ctx.sample_rate,
            seed: ctx.seed,
            tuning: 0,
            root: 50.0,
            strings: 12,
            detune: 3.0,
            stray: 0.0,
            decay: 6.0,
            damping: 0.3,
            now,
            goal: now,
            held: 0.0,
            foot: 0.0,
            fours: vec![four; GROUPS],
            mask: size - 1,
            at: 0,
            used: GROUPS,
            stale: true,
            fade: 1.0,
            fades: 0.0,
            rings: false,
            quiet: 0,
            left: 0,
            fresh: true,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            COUPLING => self.goal.coupling = value,
            BUZZ => self.goal.buzz = value,
            HAND => self.goal.hand = value,
            DAMPER => self.goal.damper = value,
            PEDAL => {
                self.held = value;
                self.goal.pedal = self.held.max(self.foot);
            }
            WIDTH => self.goal.width = value,
            LEVEL => self.goal.level = kit::db_gain(value),
            DRY => self.goal.dry = value,
            TUNING => self.tuning = (value as usize).min(TUNINGS.len() - 1),
            ROOT => self.root = value,
            STRINGS => self.strings = (value as usize).max(1).min(MOST),
            DETUNE => self.detune = value,
            STRAY => self.stray = value,
            DECAY => self.decay = value,
            DAMPING => self.damping = value,
            _ => {}
        }
        self.stale |= matches!(index, TUNING..=DETUNE | DECAY | DAMPING | STRAY);
        if self.fresh {
            self.now = self.goal;
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.fresh = false;
        let mut loudest = 0.0f32;
        for x in left.iter_mut().chain(right.iter_mut()) {
            *x = kit::sound(*x);
            loudest = loudest.max(x.abs());
        }
        let part = kit::time_coef(GLIDE, self.rate / TICK as f32);
        let mut from = 0;
        while from < left.len() {
            if self.left == 0 {
                self.look(part);
                self.left = TICK;
            }
            let n = self.left.min(left.len() - from);
            let (left, right) = (&mut left[from..from + n], &mut right[from..from + n]);
            if self.now.buzz.max(self.goal.buzz) > 1e-4 {
                self.run::<true>(left, right);
            } else {
                self.run::<false>(left, right);
            }
            self.rings |= loudest > 0.0;
            self.left -= n;
            from += n;
        }
        for x in left.iter().chain(right.iter()) {
            loudest = loudest.max(x.abs());
        }
        // Nothing for two turns of the lowest string: nothing is left.
        let silent = loudest < 1e-8;
        self.quiet = if silent { self.quiet + left.len() } else { 0 };
        if self.rings && self.quiet > (2.0 * self.rate / LOWEST_HZ) as usize {
            self.fours.iter_mut().for_each(Four::silence);
            self.rings = false;
        }
    }

    fn reset(&mut self) {
        self.fours.iter_mut().for_each(Four::silence);
        self.now = self.goal;
        self.stale = true;
        (self.fade, self.fades) = (1.0, 0.0);
        self.rings = false;
        self.quiet = 0;
        self.left = 0;
        self.fresh = true;
    }

    fn pedal(&mut self, down: f32) {
        self.foot = down.clamp(0.0, 1.0);
        self.goal.pedal = self.held.max(self.foot);
        if self.fresh {
            self.now.pedal = self.goal.pedal;
        }
    }

    fn memory_samples(&self) -> Option<usize> {
        // Between two turns of its lowest string it may be silent; not for longer.
        Some((2.0 * self.rate / LOWEST_HZ) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{EffectNode, ModuleNode};
    use crate::traits::StereoEffect;

    const RATE: f32 = 48_000.0;

    fn node(rate: f32, settings: &[(usize, f32)]) -> EffectNode<Sympathetic> {
        let mut node = EffectNode::new(&Context {
            sample_rate: rate,
            block_size: 128,
            seed: 1,
        });
        for (index, value) in settings {
            node.set_param(*index, *value);
        }
        node
    }

    fn run(node: &mut EffectNode<Sympathetic>, x: &[f32]) -> [Vec<f32>; 2] {
        let (mut left, mut right) = (x.to_vec(), x.to_vec());
        for (l, r) in left.chunks_mut(128).zip(right.chunks_mut(128)) {
            node.process_stereo(l, r);
        }
        [left, right]
    }

    fn sine(hz: f32, level: f32, seconds: f32) -> Vec<f32> {
        let angle = |i: usize| std::f64::consts::TAU * hz as f64 * i as f64 / RATE as f64;
        (0..(seconds * RATE) as usize)
            .map(|i| level * angle(i).sin() as f32)
            .collect()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn at(x: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let w = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let angle = std::f64::consts::TAU * hz as f64 * i as f64 / RATE as f64;
            re += w * *v as f64 * angle.cos();
            im += w * *v as f64 * angle.sin();
        }
        ((re * re + im * im).sqrt() * 2.0 / x.len() as f64) as f32
    }

    /// A click and then nothing.
    fn click(seconds: f32) -> Vec<f32> {
        let mut x = vec![0.0; (seconds * RATE) as usize];
        x[..24].fill(0.5);
        x
    }

    #[test]
    fn a_string_rings_at_its_pitch() {
        for key in [30.0, 40.0, 50.0, 62.0, 74.0, 84.0] {
            for damping in [0.0, 0.5] {
                let alone = [
                    (ROOT, key),
                    (STRINGS, 1.0),
                    (DETUNE, 0.0),
                    (DAMPING, damping),
                ];
                let [x, _] = run(&mut node(RATE, &alone), &click(1.2));
                let hz = 440.0 * exp2((key - 69.0) / 12.0);
                let cents = (-40..=40).map(|c| c as f32 * 0.5);
                let loud = |c: &f32| at(&x[4800..], hz * exp2(c / 1200.0));
                let off = cents.max_by(|a, b| loud(a).total_cmp(&loud(b))).unwrap();
                assert!(off.abs() <= 3.0, "{key}, {damping}: {off} cents");
            }
        }
    }

    #[test]
    fn it_answers_its_own_pitches_and_hardly_any_others() {
        let settings = [(DRY, 0.0), (ROOT, 45.0), (STRINGS, 3.0), (DETUNE, 0.0)];
        let after = |hz: f32| {
            let mut x = sine(hz, 0.3, 0.5);
            x.resize(RATE as usize, 0.0);
            rms(&run(&mut node(RATE, &settings), &x)[0][30_000..])
        };
        let (own, other) = (after(110.0), after(117.5));
        assert!(own > 0.01, "{own}");
        assert!(own > 8.0 * other, "{own} {other}");
    }

    /// Whatever the dice say, with `stray` no string is nearer to its pitch than that.
    #[test]
    fn no_string_is_in_tune_by_chance() {
        let nearest = |stray: f32| {
            let cents = (0..20).flat_map(|seed| {
                let mut node = Sympathetic::new(&Context {
                    sample_rate: RATE,
                    block_size: 128,
                    seed,
                });
                for (index, value) in [(ROOT, 45.0), (DETUNE, 50.0), (STRAY, stray)] {
                    node.set_param(index, value);
                }
                node.string_up();
                let tuned = |j: usize| {
                    let four = &node.fours[j / LANES];
                    let part = four.part.to_array()[j % LANES];
                    let open = four.dull.to_array()[j % LANES];
                    let rest = (1.0 - part) / (1.0 + part);
                    let period = four.whole[j % LANES] as f32 + rest + (1.0 - open) / open + 2.0;
                    let off = f32::from(TUNINGS[0].1[j]);
                    1200.0 * (RATE / period / 440.0).log2() - 100.0 * (45.0 + off - 69.0)
                };
                (0..12).map(|j| tuned(j).abs()).collect::<Vec<f32>>()
            });
            cents.fold(f32::MAX, f32::min)
        };
        assert!(nearest(0.0) < 5.0, "{}", nearest(0.0));
        assert!(nearest(0.6) > 29.0, "{}", nearest(0.6));
    }

    #[test]
    fn it_is_silent_until_something_is_played_and_again_afterwards() {
        let mut node = node(RATE, &[(DECAY, 0.5), (BUZZ, 1.0)]);
        assert_eq!(peak(&run(&mut node, &vec![0.0; 48_000])[0]), 0.0);
        assert!(peak(&run(&mut node, &click(0.5))[1][4800..]) > 1e-4);
        run(&mut node, &vec![0.0; 240_000]);
        assert_eq!(peak(&run(&mut node, &vec![0.0; 4800])[0]), 0.0);
    }

    /// Whatever tone, however long and whatever the strings, less comes out than went in.
    #[test]
    fn nothing_builds_up() {
        let mut rng = Rng::new(4);
        for round in 0..40 {
            let (tuning, root) = (
                (round % TUNINGS.len()) as f32,
                30.0 + 40.0 * rng.unit().floor(),
            );
            let coupling = [0.0, 0.4, 1.0][round % 3];
            let settings = [
                (TUNING, tuning),
                (ROOT, root),
                (STRINGS, 16.0),
                (DETUNE, 0.0),
                (COUPLING, coupling),
                (DECAY, 30.0),
                (DAMPING, 0.0),
                (BUZZ, [0.0, 1.0][round % 2]),
                (WIDTH, 0.0),
                (DRY, 0.0),
            ];
            let own = f32::from(TUNINGS[round % TUNINGS.len()].1[round % 5]);
            let hz = 440.0 * exp2((root + own - 69.0) / 12.0);
            let [x, _] = run(&mut node(RATE, &settings), &sine(hz, 0.5, 4.0));
            assert!(peak(&x) < 0.75, "round {round}: {}", peak(&x));
        }
        // ... and nor does noise, with every setting changing.
        let mut node = node(44_100.0, &[]);
        for round in 0..200 {
            let spec = &Sympathetic::SPEC.params[1 + round % 9];
            let value = spec.min + (spec.max - spec.min) * rng.unit() as f64;
            node.set_param(1 + round % 9, value as f32);
            let x: Vec<f32> = (0..1024).map(|_| rng.bipolar()).collect();
            let most = peak(&run(&mut node, &x)[0]);
            assert!(most < 4.0, "{round}: {most}");
        }
    }

    #[test]
    fn the_buzz_lifts_the_highs_and_the_hand_stops_them() {
        let ring = |settings: &[(usize, f32)]| {
            let mut all = vec![(DRY, 0.0), (ROOT, 50.0), (DAMPING, 0.1), (DETUNE, 0.0)];
            all.extend(settings);
            let mut x = sine(146.83, 0.4, 0.5);
            x.resize(RATE as usize, 0.0);
            run(&mut node(RATE, &all), &x)[0][26_000..].to_vec()
        };
        let clean = ring(&[]);
        let high = |x: &[f32]| (3..20).map(|n| at(x, 146.83 * n as f32)).sum::<f32>();
        assert!(high(&ring(&[(BUZZ, 1.0)])) > 4.0 * high(&clean));
        assert!(rms(&ring(&[(HAND, 1.0)])) < 0.02 * rms(&clean));
    }

    /// The dampers go by the patch's pedal or by the foot, whichever is further down.
    #[test]
    fn the_foot_and_the_patch_lift_the_dampers_and_neither_undoes_the_other() {
        let ring = |set: f32, feet: &[f32]| {
            let settings = [(DRY, 0.0), (ROOT, 50.0), (DAMPER, 0.6), (PEDAL, set)];
            let mut node = node(RATE, &settings);
            for foot in feet {
                node.pedal(*foot);
                run(&mut node, &[0.0; 4800]);
            }
            let mut x = sine(146.83, 0.4, 0.5);
            x.resize(RATE as usize, 0.0);
            rms(&run(&mut node, &x)[0][26_000..])
        };
        let (up, half, down) = (ring(0.0, &[]), ring(0.5, &[]), ring(1.0, &[]));
        assert!(2.0 * up < half && 1.2 * half < down, "{up} {half} {down}");
        let same = |x: f32, y: f32| assert!((x / y - 1.0).abs() < 0.01, "{x} {y}");
        same(ring(0.0, &[0.5]), half);
        same(ring(0.0, &[1.0]), down);
        same(ring(0.5, &[1.0]), down);
        // The foot comes up again: what the patch says is still there.
        same(ring(0.5, &[1.0, 0.0]), half);
        same(ring(0.0, &[1.0, 0.0]), up);
        same(ring(1.0, &[0.5]), down);
    }

    #[test]
    fn a_new_tuning_does_not_click() {
        let mut node = node(RATE, &[(DRY, 0.0)]);
        let x = sine(146.83, 0.4, 60.0 / 146.83);
        let step = |x: &[f32]| {
            x.windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max)
        };
        let before = step(&run(&mut node, &x)[0]);
        node.set_param(ROOT, 57.0);
        let after = step(&run(&mut node, &vec![0.0; 9600])[0]);
        assert!(after < 1.5 * before, "{after} {before}");
    }
}
