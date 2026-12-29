//! What the note, the string and the instrument say about the line: where on the neck a note is
//! played, what a round trip costs, how stiff the string is, and how loud the pickups will hear
//! it.

use std::f32::consts::{PI, TAU};

use super::line::{Way, LOWEST};
use crate::modules::kit::{exp2, one_pole, sin_cycle};

/// The settings that are plain numbers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settings {
    pub strike: f32,
    pub impact: f32,
    /// Whether the noise of a slide follows the speed of the finger.
    pub scratch_speed: bool,
    pub angle: f32,
    pub scratch: f32,
    pub vel_hardness: f32,
    pub velocity: f32,
    pub decay: f32,
    pub damping: f32,
    pub turn: f32,
    pub stiffness: f32,
    pub tension: f32,
    pub wood: bool,
    pub harmonic: usize,
    pub release: f32,
    pub pickup: f32,
    pub second: f32,
    pub humbucker: f32,
    pub body: f32,
    pub body_size: f32,
    pub feed_partial: usize,
    pub bloom: f32,
    pub course: usize,
    pub spread: f32,
    pub low: f32,
    pub rasp: f32,
    pub rasp_time: f32,
    pub prompt: f32,
    pub drive: f32,
    /// How firmly the finger lies on the node of a harmonic: a light one leaves some of the open
    /// string under it.
    pub touch: f32,
    /// The fretting hand lies on the string, and nothing rings; a finger of the other comes down
    /// on it over the neck instead of plucking it.
    pub dead: bool,
    /// The palm lies on it.
    pub palm: bool,
    pub tap: bool,
    /// The note is fingered as a tab has it: who hammers there means it to be heard.
    pub fingered: bool,
    /// How hard that is, 0 to 1 (0: as the stroke before), and how much louder yet.
    pub force: f32,
    pub louder: f32,
    /// How much louder than the patch's own a stroke comes out, in doublings.
    pub blow: f32,
    /// Each fret is under the string, and counts for one round of hits.
    pub each: bool,
    /// How much is lost near the end of hearing, 0 to 1.
    pub top: f32,
}

/// The corner of what is lost near the end of hearing ([`Settings::top`]), in Hz. All of it is
/// about what a wound bass string was measured to lose at 5 kHz (1 to 2 s to -60 dB).
const TOP: f32 = 12_000.0;

/// How many semitones up the neck a note is: the lowest is an open string, those of the lowest
/// two octaves are found a few frets up on one string or another, and what is above them goes
/// up the last one.
pub fn fret(hz: f32, low: f32) -> f32 {
    let key = 69.0 + 12.0 * (hz / 440.0).log2();
    let above = (key - low).max(0.0);
    let first = 3.0 * (1.0 - (-0.2 * above).exp());
    let up = 0.4 * (above - 25.0);
    let last = if up > 20.0 { up } else { up.exp().ln_1p() };
    (first + 2.5 * last).min(36.0)
}

/// How fast a wave dies, as one over the seconds to -60 dB: all of it (up and down, sideways),
/// and what is above two corners.
#[derive(Clone, Copy, Debug, Default)]
pub struct Losses {
    all: [f32; 2],
    more: [f32; 2],
    corner: [f32; 2],
}

impl Losses {
    /// `hand`: how much the hand that lets go has laid itself on the string.
    pub fn at(set: &Settings, hz: f32, mute: f32, hand: f32) -> Losses {
        // Measured on electric guitars and basses: 8 to 12 s at the fundamental, 4 an octave
        // above, 1 to 2 s from 500 Hz on and less than one above 1.5 kHz; flat old strings lose
        // their highs ten times as fast.
        let low = (hz / 110.0).powf(0.15) / set.decay;
        let old = exp2(6.0 * (set.damping - 0.5));
        // The finger's flesh takes the highs first, and longer on a thick string.
        let felt = hand / (set.release * (110.0 / hz).max(0.3).min(3.0).powf(0.3));
        // (The palm is broad: it takes the highs also where they have a node under its middle.)
        let palm = mute * mute;
        let corner = 800.0 * (hz / 110.0).sqrt();
        Losses {
            all: [
                1.25 * low + felt + 3.0 * palm,
                0.5 * low + felt + 3.0 * palm,
            ],
            more: [
                1.3 * old + 2.0 * felt + 40.0 * mute,
                1.8 * old + 4.0 * felt + 12.0 * mute,
            ],
            corner: [corner, 6_000.0f32.max(2.0 * corner)],
        }
    }

    /// The rate at `f`, up and down.
    pub fn rate(&self, f: f32) -> f32 {
        let above = |k: usize| self.more[k] * f * f / (f * f + self.corner[k] * self.corner[k]);
        self.all[0] + above(0) + above(1)
    }

    pub fn way(&self, set: &Settings, hz: f32, rate: f32) -> Way {
        let lost = |per_second: f32| -(-6.907_755 * per_second / hz).exp_m1();
        let gain = self.all.map(|r| 1.0 - lost(r));
        let more = self.more.map(lost);
        // Both together never take more than there is.
        let most = (0.98 * gain[0].min(gain[1]) / (more[0] + more[1]).max(1e-9)).min(1.0);
        // The bridge gives way to a string that moves up and down, not to one that moves along
        // it: they are a cent or two apart, and the second one rings on when the first has gone.
        let apart = 0.0014 * set.turn * (220.0 / hz).sqrt().min(1.0);
        let angle = 0.35 * apart;
        Way {
            gain,
            lost: more.map(|m| [m * most, 0.4 * m * most]),
            corner: self.corner.map(|f| one_pole(f.min(0.45 * rate), rate)),
            turn: [sin_cycle(angle), sin_cycle(angle + 0.25)],
            apart: -(rate / hz * apart).min(0.8),
            top: [set.top, one_pole(TOP.min(0.45 * rate), rate)],
        }
    }
}

/// What the neck and the bridge take of the motion up and down in the first moments of a note, in
/// 1/s, for a string that swings as wide as `swings` (1: plucked as hard as it can be). They give
/// way to it all along, and a wide swing loses more yet: it brushes the frets and pulls at its
/// ends. (Measured on four basses: a soft stroke falls 2 to 3 dB in its first sixth of a second,
/// a hard one 10 to 15, and from there all go on alike, sideways. That is about a half here.)
pub fn at_first(prompt: f32, swings: f32) -> f32 {
    prompt * (3.0 + 27.0 * swings * swings)
}

/// The inharmonicity `B` of the string: thick low strings and short pieces of a string are
/// stiffer.
fn inharmonicity(hz: f32, fret: f32, stiffness: f32) -> f32 {
    let shape = (110.0 / hz).max(0.05) * exp2(fret / 6.0);
    (4e-6 * exp2(9.0 * stiffness) * shape).min(0.02)
}

/// Finds the all-passes that make the high partials sharp as a stiff string does,
/// `f(n) = n f1 sqrt((1 + B n^2) / (1 + B))`: how many (if there are not `some` already), and
/// what one delays a slow wave.
pub fn stiff(hz: f32, fret: f32, stiffness: f32, rate: f32, some: Option<usize>) -> (usize, f32) {
    let period = rate / hz;
    let stages = some.unwrap_or(match period {
        p if p > 90.0 => 8,
        p if p > 45.0 => 4,
        p if p > 28.0 => 2,
        _ => 0,
    });
    if stages == 0 || stiffness <= 0.0 {
        return (stages.min(2), 1.0);
    }
    let b = inharmonicity(hz, fret, stiffness);
    let stretched = |n: f32| n * hz * ((1.0 + b * n * n) / (1.0 + b)).sqrt();
    let mut n = (2_500.0 / hz).max(6.0).min(26.0).floor();
    while n > 2.0 && stretched(n) > 0.25 * rate {
        n -= 1.0;
    }
    let sooner = period - n * rate / stretched(n);
    let count = stages as f32;
    let (w1, wn) = (TAU * hz / rate, TAU * stretched(n) / rate);
    let (t1, tn) = ((0.5 * w1).tan(), (0.5 * wn).tan());
    let gives = |m: f32| count * 2.0 * ((m * t1).atan() / w1 - (m * tn).atan() / wn);
    // The most that fits: three quarters of the way stay a plain line.
    let most = (0.25 * period / count - 1.0).max(1.0);
    let (mut low, mut high) = (1.0, most);
    for _ in 0..16 {
        let middle = 0.5 * (low + high);
        if gives(middle) < sooner {
            low = middle;
        } else {
            high = middle;
        }
    }
    (stages, 0.5 * (low + high))
}

/// Partials that count for a note's level.
const PARTIALS: usize = 24;

/// How sharp partial `n` of a string is, for one that is to sound in tune by itself.
pub fn stretch(hz: f32, fret: f32, stiffness: f32, n: usize) -> f32 {
    let b = inharmonicity(hz, fret, stiffness);
    let n = n as f32;
    ((1.0 + b * n * n) / (1.0 + b)).sqrt()
}

/// What the level of a note is worked out from.
pub struct Sound {
    pub hz: f32,
    pub losses: Losses,
    /// Where it is plucked or struck, how long the finger takes to let go (or lies on it), how
    /// much of it is a blow, and how much goes up and down.
    pub place: f32,
    pub seconds: f32,
    pub strike: f32,
    pub upright: f32,
}

/// What the pickups hear of a partial.
pub struct Ears {
    /// Where they are, and how much of each is heard; how far apart their coils are.
    pub coils: [(f32, f32); 2],
    pub wide: f32,
    /// The coil's resonance: Hz and Q.
    pub tone: (f32, f32),
}

impl Ears {
    /// The power of partial `n`, at `f`, for a wave of 1.
    pub fn power(&self, n: f32, f: f32) -> f32 {
        let mut heard = 0.0;
        for (x, much) in self.coils {
            heard += much * sin_cycle(0.5 * n * x);
        }
        let heard = 2.0 * heard * sin_cycle(0.25 * n * self.wide + 0.25);
        let u = f / self.tone.0;
        heard * heard / ((1.0 - u * u).powi(2) + (u / self.tone.1).powi(2))
    }
}

impl Sound {
    /// How loud (RMS over the first eighth of a second) a string is that is let go with a jump
    /// of 1 in its wave; `through` is the power that the ear gets of a partial's wave.
    pub fn level(&self, through: impl Fn(f32, f32) -> f32) -> f32 {
        let mut power = 0.0;
        for i in 1..=PARTIALS {
            let n = i as f32;
            let f = n * self.hz;
            if f > 14_000.0 && i > 1 {
                break;
            }
            let x = (f * self.seconds).min(20.0);
            // The corner of the pull is as round as the finger is slow.
            let below = 1.0 - 4.0 * x * x;
            let edge = if below.abs() < 1e-3 {
                0.25 * PI
            } else {
                sin_cycle(0.5 * x + 0.25) / below
            };
            let bow = 2.0 * sin_cycle(0.5 * n * self.place) * edge;
            let pull = (1.0 - self.strike) / (PI * n);
            let blow = 2.0 * self.strike * BLOW;
            // What an ear leaves out below 60 Hz.
            let ear = f * f / (f * f + 1_600.0);
            let fades = 13.8 * 0.125 * self.losses.rate(f);
            let lasts = (1.0 - (-fades).exp()) / fades.max(1e-6);
            let wave = 0.5 * bow * bow * (pull * pull + blow * blow);
            power += wave * through(n, f) * ear * lasts;
        }
        self.upright * power.sqrt()
    }
}

/// How much a blow moves the string against a pull, as a part of a round trip.
pub const BLOW: f32 = 0.12;

/// The part of the way from the bridge to the finger that a distance on an open string is.
pub fn along(x: f32, fret: f32) -> f32 {
    (x * exp2(fret / 12.0)).max(0.012).min(0.5)
}

/// The lowest of the partials' own string that has room, for a harmonic.
pub fn harmonic(hz: f32, wanted: usize) -> usize {
    let mut n = wanted.max(1);
    while n > 1 && hz / (n as f32) < 1.2 * LOWEST {
        n -= 1;
    }
    n
}

/// From where on the bridge of a body of this size moves less and less, in Hz: 3 kHz on a violin,
/// under 1 kHz on a double bass.
pub fn heavy(size: f32) -> f32 {
    3_400.0 / size.max(0.5)
}
