//! What a string is made of, and what a stroke makes of it.
//!
//! A string that is fixed at both ends has partials; everything else here is why they are not
//! all alike. Stiffness makes the high ones sharp. Air and the inside of the material take
//! more of them the higher they are. The bridge gives way, at some pitches more than at
//! others: what it takes is what one hears, so a partial near a resonance of the body is loud,
//! soon over, and a little out of tune (Woodhouse, "On the synthesis of guitar plucks", Acta
//! Acustica 2004). It gives way mostly up and down: a string that swings along the top rings
//! on after the other motion has gone. Two strings on one bridge give it twice as much while
//! they agree and nothing while they do not (Weinreich 1977).

use std::f32::consts::{PI, TAU};

use super::super::kit::{exp2, sin_cycle, Rng};
use super::super::wood::ear;
use super::bank::{Chunk, TOUCHED, WIDE};
use super::bodies::{Body, MODES};
use super::hands::{Hammer, Release};

/// Partials of the first string and of what swings beside it (its sideways motion, or the
/// other strings of the course).
pub const PARTIALS: usize = 8 * WIDE;
pub const BESIDE: usize = 4 * WIDE;
/// The partials of one string whose swing along the top is heard beside that into it.
const ALONG: usize = 2 * WIDE;
/// The chunks of a note: the string, what is beside it, the third and the fourth string, the
/// body.
pub const FIRST: usize = PARTIALS / WIDE;
pub const SECOND: usize = BESIDE / WIDE;
pub const OTHERS: usize = 3;
pub const BODY: usize = FIRST + SECOND + OTHERS;
pub const CHUNKS: usize = BODY + MODES / WIDE;

/// How loud a note is, over its first tenth of a second.
const LEVEL: f32 = 0.29;
/// How much of the difference between the body's hills and valleys is evened out.
const EVEN: f32 = 0.82;
/// How much of what one hears is evened out partial by partial, towards what is usual.
const LEAN: f32 = 0.4;
const USUAL: f32 = 0.4;
/// From a loss of 60 dB in a second to one of amplitude in 1/s.
pub const T60: f32 = 6.907_755;

/// The string, its bridge and its body, as the settings have them for one pitch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Make {
    pub hz: f32,
    pub decay: f32,
    pub decay_key: f32,
    pub damping: f32,
    pub stiffness: f32,
    pub strings: usize,
    pub spread: f32,
    /// The other strings of the course are an octave higher under this pitch.
    pub octave_below: f32,
    pub harmonic: usize,
    pub release: f32,
    pub body: usize,
    pub size: f32,
    pub amount: f32,
    pub load: f32,
    pub knock: f32,
    pub edge_at: f32,
    pub edge: bool,
    pub variation: f32,
    /// How much the wood gives way at every pitch, beside its modes.
    pub prompt: f32,
    /// Hz below which the body is too small to move much air, 0 for one that is not.
    pub low_cut: f32,
    /// How much more the low strings lose of their highs than the others.
    pub wound: f32,
    /// How much more readily the bridge gives way to the highs than to the lows.
    pub quick: f32,
    pub rate: f32,
}

/// One stroke of the hand.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stroke {
    pub hammer: bool,
    pub position: f32,
    pub hardness: f32,
    /// Into the top (1) or along it (0).
    pub angle: f32,
    /// Seconds from the first string of a course to the second.
    pub apart: f32,
}

/// What of the partials one hears and what they lose, before anybody has struck them.
struct Partials {
    count: usize,
    turn: [f32; PARTIALS],
    loss: [f32; PARTIALS],
    /// The body's answer, as a complex number.
    re: [f32; PARTIALS],
    im: [f32; PARTIALS],
    /// How a pair of strings shares the bridge: what of each string's push is in the fast
    /// mode; the slow one has the rest.
    pair: [[f32; 2]; BESIDE],
    pair_im: [[f32; 2]; BESIDE],
}

pub struct Strings {
    make: Option<Make>,
    partials: Partials,
    pub body: Body,
    /// How much of the sound goes through the body.
    amount: f32,
    /// The chunks of the first string that the edge reaches.
    pub touched: usize,
    /// The level the last stroke was given.
    pub level: f32,
    /// How loud the last stroke comes out against the usual one, at the same force.
    pub evens: f32,
    pair: bool,
}

/// How damping falls on the partials: what it adds at 1 kHz to one over the time to -60 dB,
/// and how it grows from there. Steel loses evenly, gut and nylon more and more.
pub fn damping(setting: f32) -> (f32, f32) {
    (0.03 * exp2(7.0 * setting), 0.75 + 0.75 * setting)
}

/// The inharmonicity of the string at `hz`: guitars and lutes have 1e-5 to 1e-4 in the
/// middle, more on high short strings.
fn inharmonicity(hz: f32, stiffness: f32) -> f32 {
    if stiffness <= 0.0 {
        return 0.0;
    }
    let at_a3 = 10f32.powf(-5.6 + 3.2 * stiffness);
    let key = (hz / 220.0).powf(1.2) + 0.25 * (80.0 / hz).powf(1.5);
    (at_a3 * key).min(0.02)
}

/// `-ln((1 - y) / (1 + y))` of a complex `y`: what a bridge that gives way by `y` takes of a
/// wave, and how much later it comes back.
fn given(re: f32, im: f32) -> (f32, f32) {
    let up = ((1.0 - re) * (1.0 - re) + im * im).max(1e-9);
    let down = (1.0 + re) * (1.0 + re) + im * im;
    let late = im.atan2(1.0 + re) + im.atan2((1.0 - re).max(1e-6));
    (0.5 * (down / up).ln().max(0.0), late)
}

/// What a string loses in 1/s because all of the wood gives way a little, also between its
/// modes: a part of each round trip, so the same for all partials of a string, and more for a
/// thick low one than its pitch would have it. Under the lowest modes the body stands still.
/// (Measured on guitars: 20 to 60 dB a second at the start of a note, while the swing along the
/// top, which the bridge resists, hardly feels it: Woodhouse 2004.)
fn everywhere(string: f32, hz: f32) -> f32 {
    16.0 * (string / 220.0).max(0.05).min(20.0).powf(0.25) * hz * hz / (hz * hz + 8_100.0)
}

/// How many times as fast the highs of a low string die as those of one from A3 up: it is thick,
/// or wound, and its turns rub on each other and on the core at every bend.
fn rubs(hz: f32, wound: f32) -> f32 {
    (220.0 / hz).max(1.0).powf(2.5 * wound)
}

/// How much of a sine at `hz` a body gives to the air that is weak below `low_cut`: under its
/// lowest resonances what the top pushes out the hole or the back takes in again, and next to
/// nothing is left (6 dB less at that pitch than far above it, then 12 dB an octave).
fn radiates(hz: f32, low_cut: f32) -> f32 {
    if low_cut <= 0.0 {
        return 1.0;
    }
    let up = (hz / low_cut).powi(2);
    up / (1.0 + up)
}

/// The square root of a complex number.
fn root(re: f32, im: f32) -> (f32, f32) {
    let size = (re * re + im * im).sqrt();
    let a = (0.5 * (size + re)).max(0.0).sqrt();
    let b = (0.5 * (size - re)).max(0.0).sqrt();
    (a, if im < 0.0 { -b } else { b })
}

impl Strings {
    pub fn new() -> Strings {
        Strings {
            make: None,
            partials: Partials {
                count: 0,
                turn: [1.0; PARTIALS],
                loss: [1.0; PARTIALS],
                re: [0.0; PARTIALS],
                im: [0.0; PARTIALS],
                pair: [[0.0; 2]; BESIDE],
                pair_im: [[0.0; 2]; BESIDE],
            },
            body: Body::new(),
            amount: 0.0,
            touched: 0,
            level: 1.0,
            evens: 1.0,
            pair: false,
        }
    }

    /// Whether the strings are these already, their damping aside.
    pub fn like(&self, make: &Make) -> bool {
        let damping = self.make.map_or(0.0, |m| m.damping);
        self.make == Some(Make { damping, ..*make })
    }

    /// Puts the strings on: sets the modes of all chunks. They are silent.
    pub fn string_up(&mut self, chunks: &mut [Chunk; CHUNKS], make: &Make, rng: &mut Rng) {
        self.make = Some(*make);
        self.body.build(make.body, make.size);
        self.amount = if self.body.sounds { make.amount } else { 0.0 };
        for chunk in chunks.iter_mut() {
            *chunk = Chunk::EMPTY;
        }
        self.pair = make.strings > 1;
        let b = inharmonicity(make.hz, make.stiffness);
        let sharp = |n: f32| n * ((1.0 + b * n * n) / (1.0 + b)).sqrt();
        // Thick low strings pull harder at the bridge than thin high ones.
        let pull = 0.034 * make.load * (220.0 / make.hz).powf(0.75).max(0.2).min(5.0);
        let low = T60 * (make.hz / 220.0).powf(make.decay_key) / make.decay;
        let (_, power) = damping(make.damping);
        let rubs = rubs(make.hz, make.wound);
        let felt = T60 / (make.release * (220.0 / make.hz).max(0.2).min(5.0).powf(0.4));
        let top = (0.42 * make.rate).min(16_000.0);
        let most = if make.edge { TOUCHED * WIDE } else { PARTIALS };
        let bare = 1.0 - self.amount;
        // The other string of the course may be an octave string.
        let octaves = make.hz < make.octave_below;
        let mut count = 0;
        // What the bridge does to the pitch of the lowest partials is tuned out.
        let mut off = [0.0f32; 3];
        for n in 0..most {
            let hz = make.hz * sharp((n + 1) as f32);
            if hz > top && n > 0 {
                break;
            }
            count = n + 1;
            let turn = TAU * hz;
            let loss = low + T60 * 0.4 * (hz * 0.001).powf(power);
            let [move_re, move_im, heard_re, heard_im] = self.body.at(turn, loss);
            let (takes, late) = given(pull * move_re.max(0.0), pull * move_im);
            let part = &mut self.partials;
            (part.turn[n], part.loss[n]) = (turn - make.hz * late, low);
            let (re, im) = (bare + self.amount * heard_re, self.amount * heard_im);
            // A player leans on the notes that the body does not help, and spares the others.
            let evened = ((re * re + im * im).max(1e-6) / (USUAL * USUAL)).powf(-0.5 * LEAN);
            let evened = if self.body.sounds { evened } else { 1.0 };
            let evened = evened * radiates(hz, make.low_cut);
            (part.re[n], part.im[n]) = (re * evened, im * evened);
            if n < 3 {
                // (Strings that swing together move the bridge as many times as far.)
                let together = if octaves { 1 } else { make.strings.min(2) };
                off[n] = together as f32 * make.hz * late / turn;
            }
            // The partials that a finger on a node of the harmonic lets through.
            let stopped = if (n + 1) % make.harmonic == 0 {
                0.0
            } else {
                40.0 * sin_cycle(0.5 * (n + 1) as f32 / make.harmonic as f32).powi(2)
            };
            let high = T60 * rubs * (hz * 0.001).powf(power);
            let of_felt = felt * (1.0 + 1.5 * hz * 0.001);
            let of_palm = 45.0 + 60.0 * (hz * 0.001).min(6.0);
            let first =
                make.prompt * everywhere(make.hz, hz) + make.quick * 12.0 * (hz * 0.001).min(6.0);
            let dies = make.hz * takes + first;
            let mut mode = |at: usize, turn: f32, loss: f32| {
                let (chunk, i) = (&mut chunks[at / WIDE], at % WIDE);
                chunk.hz[i] = turn / TAU;
                chunk.loss[i] = loss + stopped;
                chunk.high[i] = high;
                chunk.felt[i] = of_felt;
                chunk.palm[i] = of_palm;
            };
            if make.strings == 1 {
                mode(n, part.turn[n], low + dies);
                if n < ALONG {
                    // Along the top: a little apart, as no string is perfectly round.
                    let apart = 1.0 + 0.000_35 * (1.0 + 0.4 * rng.bipolar());
                    let dies = 0.1 * make.hz * takes + 0.04 * first;
                    mode(PARTIALS + n, turn * apart, low + dies);
                }
            } else if n < BESIDE {
                // Two strings, as far apart as they were tuned, on one bridge.
                let apart = 0.5 * turn * (make.spread / 1200.0 * std::f32::consts::LN_2);
                let (gr, gi) = (dies, make.hz * late);
                let (re, im) = root(gr * gr - gi * gi - apart * apart, 2.0 * gr * gi);
                let (re, im) = if octaves { (0.0, apart) } else { (re, im) };
                let size = (re * re + im * im).max(1e-3 * (gr * gr + gi * gi) + 1e-4);
                mode(n, turn - gi + im, low + (gr - re).max(0.0));
                if octaves {
                    // An octave string has every second partial's pitch, and those only.
                    mode(PARTIALS + n, 2.0 * (turn + apart), low + dies);
                } else {
                    mode(PARTIALS + n, turn - gi - im, low + gr + re);
                }
                for (hand, sign) in [1.0f32, -1.0].into_iter().enumerate() {
                    // (+-i apart - g) / q.
                    let (a, b) = (-gr, sign * apart - gi);
                    part.pair[n][hand] = 0.5 * (a * re + b * im) / size;
                    part.pair_im[n][hand] = 0.5 * (b * re - a * im) / size;
                    if octaves {
                        part.pair[n][hand] = 0.5 * sign;
                        part.pair_im[n][hand] = 0.0;
                    }
                }
            } else {
                // Beyond, the strings are heard as one.
                mode(n, part.turn[n], low + dies);
            }
            if make.strings > 2 && n < OTHERS * WIDE {
                // A third and a fourth, by turns from partial to partial.
                let side = if make.strings > 3 && n % 2 == 1 {
                    -0.83
                } else {
                    0.21
                };
                let cents = side * make.spread;
                mode(
                    (FIRST + SECOND) * WIDE + n,
                    turn * exp2(cents / 1200.0),
                    low + 0.6 * dies,
                );
            }
        }
        self.partials.count = count;
        for n in 0..count {
            let swing = 1.0 / (LEVEL * self.heard(n).max(0.12)).powi(2);
            chunks[n / WIDE].stretch[n % WIDE] = swing;
            if n < BESIDE {
                chunks[FIRST + n / WIDE].stretch[n % WIDE] = swing;
            }
            if n < OTHERS * WIDE {
                chunks[FIRST + SECOND + n / WIDE].stretch[n % WIDE] = swing;
            }
        }
        // In tune is where the first partials are, the lowest above all.
        let shift = (off[0] * 0.6 + off[1] * 0.25 + off[2] * 0.15)
            .max(-0.02)
            .min(0.02);
        for chunk in chunks[..BODY].iter_mut() {
            for hz in &mut chunk.hz {
                *hz *= 1.0 + shift;
            }
        }
        for (m, chunk) in chunks[BODY..].iter_mut().enumerate() {
            for i in 0..WIDE {
                let at = m * WIDE + i;
                chunk.hz[i] = self.body.turn[at] / TAU;
                chunk.loss[i] = self.body.loss[at];
            }
        }
        // Where the edge touches it.
        self.touched = 0;
        if make.edge {
            for (c, chunk) in chunks[..TOUCHED].iter_mut().enumerate() {
                for i in 0..WIDE {
                    let n = c * WIDE + i;
                    let angle = PI * (n + 1) as f32 * make.edge_at;
                    let there = sin_cycle(0.5 * (n + 1) as f32 * make.edge_at) / angle;
                    let heard = self.heard(n).max(0.2);
                    let felt = chunk.hz[i] < 9_500.0f32.min(0.22 * make.rate);
                    let there = if n < count && felt { there } else { 0.0 };
                    if there != 0.0 {
                        self.touched = c + 1;
                    }
                    chunk.read[i] = there / heard;
                    chunk.kick[i] = there * angle * angle * heard;
                }
            }
        }
    }

    /// How loud a partial of the bridge's pull is heard.
    fn heard(&self, n: usize) -> f32 {
        let part = &self.partials;
        (part.re[n] * part.re[n] + part.im[n] * part.im[n]).sqrt()
    }

    /// Works out what a stroke starts in every mode, for one that is as loud as it may be.
    pub fn stroke(
        &mut self,
        chunks: &mut [Chunk; CHUNKS],
        make: &Make,
        stroke: &Stroke,
        release: &Release,
        hammer: &Hammer,
        damping_now: f32,
    ) {
        let part = &self.partials;
        let count = part.count;
        // The swing of the bridge's pull in each partial: `a` one that starts at its widest (a
        // string let go), `b` one that starts at rest (a string struck).
        let (mut a, mut b) = ([0.0f32; PARTIALS], [0.0f32; PARTIALS]);
        // A fingertip is a centimetre wide, a pick is not.
        let blunt = if stroke.hammer {
            0.004
        } else {
            0.012 * (1.0 - stroke.hardness)
        };
        // Under a finger for a harmonic one plucks in its first belly, not on its next node.
        let every = make.harmonic.max(1) as f32;
        let position = if every > 1.0 {
            stroke.position.min(0.55 / every)
        } else {
            stroke.position
        };
        let mut still = 0.0;
        for n in 0..count {
            let k = (n + 1) as f32;
            let shape = sin_cycle(0.5 * k * position);
            let soft = 1.0 / (1.0 + (k * blunt * 2.2).powi(2));
            let through = if (n + 1) % make.harmonic == 0 {
                1.0
            } else {
                0.25
            };
            if stroke.hammer {
                b[n] = 2.0 * shape * soft * through;
            } else {
                a[n] = 2.0 / (PI * k) * shape * soft * through;
                still += a[n];
            }
        }
        let upright = 0.25 + 0.75 * stroke.angle;
        let along = (1.0 - upright * upright).max(0.0).sqrt() * 0.55;
        // How loud that will be.
        let mut power = 0.0;
        for n in 0..count.min(64) {
            let hz = part.turn[n] / TAU;
            let push = if stroke.hammer {
                hammer.response(hz)
            } else {
                release.response(hz)
            };
            let (chunk, i) = (&chunks[n / WIDE], n % WIDE);
            let swing = (a[n] + b[n]) * push * self.heard(n);
            let octaves = make.hz < make.octave_below;
            let lasts = if self.pair && n < BESIDE && !octaves {
                self.together(chunks, make, n, stroke.apart, damping_now)
            } else {
                let fades = 0.2 * (chunk.loss[i] + damping_now * chunk.high[i]);
                (1.0 - (-fades).exp()) / fades
            };
            let heard = if self.pair && octaves {
                shares(make.strings).0.powi(2) * (ear(hz) + ear(2.0 * hz))
            } else {
                ear(hz)
            };
            power += 0.5 * swing * swing * heard * lasts;
        }
        let usual: f32 = if stroke.hammer { 0.5 } else { 0.27 };
        // (There is an end to how hard a silent note can be leaned on.)
        let is = power.sqrt() / usual;
        let power = is.max(0.12 / every);
        // Short strings are over sooner, and are played a little harder for it.
        let short = (make.hz / 220.0).max(0.1).min(10.0).powf(0.15);
        let level = LEVEL * short / usual * power.powf(-EVEN);
        self.level = level;
        self.evens = is * power.powf(-EVEN);
        let edge = make.edge;
        for n in 0..count {
            // (A swing whose height at the edge is to be known starts in step with it.)
            let (re, im) = if edge {
                (self.heard(n), 0.0)
            } else {
                (part.re[n], part.im[n])
            };
            // `a cos + b sin`, turned by the body's answer.
            let (re, im) = (
                level * (a[n] * re + b[n] * im),
                level * (a[n] * im - b[n] * re),
            );
            let k = (n + 1) as f32 * PI;
            let stretch = |by: f32| {
                let own = by * self.heard(n).max(0.12) * level;
                if k > 0.0 {
                    1.0 / (own * own)
                } else {
                    0.0
                }
            };
            let mut set = |at: usize, hand: usize, re: f32, im: f32, by: f32| {
                let (chunk, i) = (&mut chunks[at / WIDE], at % WIDE);
                (chunk.push[hand][0][i], chunk.push[hand][1][i]) = (re, im);
                chunk.stretch[i] = by;
            };
            if !self.pair {
                set(n, 0, upright * re, upright * im, stretch(1.0));
                if n < ALONG {
                    set(PARTIALS + n, 0, along * re, along * im, stretch(0.55));
                }
                continue;
            }
            let (each, one) = shares(make.strings);
            if n < BESIDE {
                for hand in 0..2 {
                    let (cr, ci) = (part.pair[n][hand], part.pair_im[n][hand]);
                    let of = |r: f32, i: f32| (each * (re * r - im * i), each * (re * i + im * r));
                    let slow = of(0.5 + cr, ci);
                    let fast = of(0.5 - cr, -ci);
                    set(n, hand, slow.0, slow.1, stretch(1.0));
                    set(PARTIALS + n, hand, fast.0, fast.1, stretch(1.0));
                }
            } else {
                set(n, 0, each * re, each * im, stretch(1.0));
                set(n, 1, each * re, each * im, stretch(1.0));
            }
            if make.strings > 2 && n < OTHERS * WIDE {
                set(
                    (FIRST + SECOND) * WIDE + n,
                    1,
                    one * re,
                    one * im,
                    stretch(1.0),
                );
            }
        }
        self.knock(chunks, make, (&a, &b), still, level * upright);
    }

    /// The power of a partial of a course over the first tenth of a second and the beats that
    /// follow, where 1 is that of one string which does not die: the sum over its modes, each
    /// with each, of what they are together.
    fn together(
        &self,
        chunks: &[Chunk; CHUNKS],
        make: &Make,
        n: usize,
        late: f32,
        damping: f32,
    ) -> f32 {
        let part = &self.partials;
        let (each, one) = shares(make.strings);
        // The second string is a little behind: that turns what it gives.
        let (sin, cos) = (part.turn[n] * late).sin_cos();
        let both = |of: [f32; 2], im: [f32; 2]| {
            (
                of[0] + of[1] * cos + im[1] * sin,
                im[0] + im[1] * cos - of[1] * sin,
            )
        };
        let (slow, fast) = (
            both(part.pair[n].map(|c| 0.5 + c), part.pair_im[n]),
            both(part.pair[n].map(|c| 0.5 - c), part.pair_im[n].map(|c| -c)),
        );
        let third = make.strings > 2 && n < OTHERS * WIDE;
        let modes = [
            (n, each * slow.0, each * slow.1),
            (FIRST * WIDE + n, each * fast.0, each * fast.1),
            ((FIRST + SECOND) * WIDE + n, one * cos, -one * sin),
        ];
        let modes = &modes[..if third { 3 } else { 2 }];
        let mut power = 0.0;
        for (at, re, im) in modes {
            let (c, i) = (&chunks[at / WIDE], at % WIDE);
            for (with, re2, im2) in modes {
                let (d, j) = (&chunks[with / WIDE], with % WIDE);
                let fades = 0.25 * (c.loss[i] + d.loss[j] + damping * (c.high[i] + d.high[j]));
                let apart = 0.08 * TAU * (c.hz[i] - d.hz[j]);
                // (1 - exp(-z)) / z, z = fades - i apart.
                let size = (-fades).exp();
                let (up, side) = (1.0 - size * apart.cos(), -size * apart.sin());
                let of = 1.0 / (fades * fades + apart * apart).max(1e-9);
                let (kr, ki) = (
                    (up * fades - side * apart) * of,
                    (up * apart + side * fades) * of,
                );
                // Re(a_i conj(a_j) k).
                let (ar, ai) = (re * re2 + im * im2, im * re2 - re * im2);
                power += ar * kr - ai * ki;
            }
        }
        // (A course is heard as a little more than one string of its power.)
        1.2 * power.max(0.0)
    }

    /// What of the stroke rings in the body itself, at its own pitches: the knock at the start
    /// of a note. The string pulls at the bridge before it is let go; that this pull changes to
    /// a swing is a blow. (The sum over all partials of what each leaves in each mode, which
    /// makes the whole start from rest.)
    fn knock(
        &self,
        chunks: &mut [Chunk; CHUNKS],
        make: &Make,
        (a, b): (&[f32; PARTIALS], &[f32; PARTIALS]),
        still: f32,
        level: f32,
    ) {
        if self.amount <= 0.0 {
            return;
        }
        let part = &self.partials;
        let fours = part.count.div_ceil(4);
        for (m, chunk) in chunks[BODY..].iter_mut().enumerate() {
            for i in 0..WIDE {
                let at = m * WIDE + i;
                let (turn, loss) = (self.body.turn[at], self.body.loss[at]);
                let heard = self.body.heard[at] * radiates(turn / TAU, make.low_cut);
                let gain = heard * 2.0 * loss * self.amount * level;
                let (mut re, mut im) = (0.0, 0.0);
                if gain != 0.0 {
                    (re, im) = left_behind(part, a, b, fours, turn, loss);
                    // Less what the string pulled while it was held: over s.
                    let size = turn * turn + loss * loss;
                    re += still * loss / size;
                    im += still * turn / size;
                }
                let gain = gain * make.knock;
                (chunk.push[0][0][i], chunk.push[0][1][i]) = (gain * re, gain * im);
                // A click on the bridge or the wood wakes them all, the slow ones least.
                let quick = (turn / (TAU * 900.0)).min(1.0);
                chunk.shake[i] = 240.0 / make.rate * quick * heard * self.amount;
            }
        }
    }
}

/// What the first two strings of a course are struck with, and what the others are.
fn shares(strings: usize) -> (f32, f32) {
    match strings {
        2 => (0.7, 0.0),
        3 => (0.5, 0.5),
        _ => (0.5, 0.7),
    }
}

/// The sum over the partials of `(a (s + loss) + b turn) / ((s + loss)^2 + turn^2)` at the
/// body mode's `s = -lost + i at`.
fn left_behind(
    part: &Partials,
    a: &[f32; PARTIALS],
    b: &[f32; PARTIALS],
    fours: usize,
    at: f32,
    lost: f32,
) -> (f32, f32) {
    use super::bank::Lanes;
    use cubed_simd::num::SimdFloat;
    let (mut re, mut im) = (Lanes::splat(0.0), Lanes::splat(0.0));
    let (w, lost) = (Lanes::splat(at), Lanes::splat(lost));
    for g in 0..fours {
        let load = |of: &[f32; PARTIALS]| Lanes::from_slice(&of[4 * g..]);
        let (turn, loss) = (load(&part.turn), load(&part.loss));
        let (a, b) = (load(a), load(b));
        // Never quite on top of each other.
        let d = (loss - lost).simd_min(Lanes::splat(-3.0));
        let (down_re, down_im) = (d * d - w * w + turn * turn, Lanes::splat(2.0) * d * w);
        let over = Lanes::splat(1.0) / (down_re * down_re + down_im * down_im);
        let (up_re, up_im) = (a * d + b * turn, a * w);
        re += (up_re * down_re + up_im * down_im) * over;
        im += (up_im * down_re - up_re * down_im) * over;
    }
    (re.reduce_sum(), im.reduce_sum())
}
