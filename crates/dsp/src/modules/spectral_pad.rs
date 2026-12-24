//! A pad oscillator that plays sounds no single instrument makes: string
//! sections, choirs, organs, glass, whose every partial is as wide as a crowd of
//! players would make it.
//!
//! PADsynth, Nasca Octavian Paul's method: a sound is drawn as a spectrum, each
//! partial a narrow hill in place of a line, and one inverse transform turns it
//! into a few seconds of sound that loop without a seam. The hills are what many
//! voices a little out of tune with each other add up to, so the ensemble is in
//! the table and costs nothing to play.
//!
//! Tables are built every four semitones, so the resonances of a violin's body
//! or a singer's mouth stay where they are while the note moves, as they do in
//! nature. Two sounds built with the same phases can be morphed into each other:
//! the spectra blend, partial by partial, without the hollow middle of a
//! crossfade.

use std::f64::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use super::kit::{self, exp2, sin_cycle, time_coef, Edge, Gate, Lane, Pitch, Rng, Shared};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const SOUND: usize = 1;
const MORPH_TO: usize = 2;
const MORPH: usize = 3;
const BANDWIDTH: usize = 4;
const TILT: usize = 5;
const ODD_EVEN: usize = 6;
const STRETCH: usize = 7;
const FORMANT: usize = 8;
const VARIATION: usize = 9;
const LAYERS: usize = 10;
const DETUNE: usize = 11;
const WIDTH: usize = 12;
const MOTION: usize = 13;
const VELOCITY: usize = 14;
const GAIN: usize = 15;
const DETUNE_OCT: usize = 16;
const DETUNE_SEMI: usize = 17;
const DETUNE_CENTS: usize = 18;

// ---------------------------------------------------------------------------
// The tables

/// The rate the tables are made for, whatever the device's: the sound is the
/// same on all of them.
const TABLE_RATE: f64 = 48_000.0;
/// The highest partial in a table, at its own pitch. Played as far up as a zone
/// goes it stays under half of 44.1 kHz.
const TOP_HZ: f64 = 18_400.0;

/// The lowest zone's pitch, and how many there are, three to an octave.
const LOWEST_HZ: f64 = 35.0;
const ZONES: usize = 24;
/// How far a glide takes a zone's table from its pitch before the next one
/// fades in, in semitones: a little past the middle, so that a vibrato there
/// stays in one zone.
const ZONE_REACH: f32 = 2.6;

/// A long table (2.7 seconds) for the zones whose partials are narrow, a short
/// one above.
const LONG_BITS: u32 = 17;
const SHORT_BITS: u32 = 16;
const LONG_ZONES: usize = 8;
/// The same for a sound whose partials swell and fade once in a loop: that must
/// not go twice as fast in the middle of the keyboard.
const LONG_ZONES_SWELLING: usize = 17;

/// Samples a read takes in.
const TAPS: usize = 8;
/// Places between two samples the reading weights are tabulated for.
const PLACES: usize = 128;

/// How many random phases a table is drawn with: one for each bin of a long one.
const PHASES: usize = 1 << (LONG_BITS - 1);

/// What a table is built from.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Recipe {
    sound: usize,
    bandwidth: f32,
    tilt: f32,
    odd_even: f32,
    stretch: f32,
    formant: f32,
    variation: u32,
    long_zones: usize,
    /// The highest partial: [`TOP_HZ`], or less on a device too slow for that.
    top: f64,
}

struct Zone {
    /// The pitch its table has at the table rate.
    hz: f32,
    /// The length of the loop, `1 << bits`.
    bits: u32,
    /// The value of one step of a sample.
    scale: f32,
    /// The loop, and its first [`TAPS`] samples again.
    samples: Box<[i16]>,
}

struct Table {
    zones: Vec<Zone>,
}

static TABLES: Shared<Recipe, Table> = Shared::new();
static WEIGHTS: Shared<(), Vec<[f32; TAPS]>> = Shared::new();

/// The level of a table: an RMS a little under the 0.3 a voice should have, as
/// its loudest moments are louder than its mean.
const LEVEL: f64 = 0.27;

/// The cardinal B-spline of order `order` at `x`: how a read weighs the samples
/// around it. Its spectrum is a sinc to that power, so the images of the table's
/// spectrum are all but gone, and what it takes off the highs the table is built
/// with too much of.
fn spline(order: usize, x: f64) -> f64 {
    if order == 1 {
        return if (0.0..1.0).contains(&x) { 1.0 } else { 0.0 };
    }
    let (m, less) = (order as f64, order - 1);
    (x * spline(less, x) + (m - x) * spline(less, x - 1.0)) / (m - 1.0)
}

fn build_weights() -> Vec<[f32; TAPS]> {
    (0..=PLACES)
        .map(|place| {
            // Just short of one: the last place is the end of this interval, not
            // the start of the next.
            let f = (place as f64 / PLACES as f64).min(1.0 - 1e-12);
            std::array::from_fn(|tap| spline(TAPS, f + (TAPS - 1 - tap) as f64) as f32)
        })
        .collect()
}

/// A hill at `hz` (a place in Hz, a height in dB, a width in octaves).
fn hill(hz: f64, (at, db, octaves): (f64, f64, f64)) -> f64 {
    let x = (hz / at).log2() / octaves;
    db * (-x * x).exp()
}

fn gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// A formant: where, how strong (dB), how wide (Hz).
type Formant = (f64, f64, f64);

/// The formants of a sung vowel for a bass, a tenor, an alto and a soprano, by
/// the pitch each is at home at (the values of the table for FOF synthesis in
/// the Csound manual; the ring of a solo voice around 2.8 kHz is turned down, as
/// singers in a choir do).
type Vowel = [(f64, [Formant; 5]); 4];

const AAH: Vowel = [
    (
        98.0,
        [
            (600.0, 0.0, 60.0),
            (1040.0, -7.0, 70.0),
            (2250.0, -15.0, 110.0),
            (2450.0, -15.0, 120.0),
            (2750.0, -22.0, 130.0),
        ],
    ),
    (
        196.0,
        [
            (650.0, 0.0, 80.0),
            (1080.0, -6.0, 90.0),
            (2650.0, -15.0, 120.0),
            (2900.0, -16.0, 130.0),
            (3250.0, -24.0, 140.0),
        ],
    ),
    (
        349.0,
        [
            (800.0, 0.0, 80.0),
            (1150.0, -4.0, 90.0),
            (2800.0, -18.0, 120.0),
            (3500.0, -28.0, 130.0),
            (4950.0, -44.0, 140.0),
        ],
    ),
    (
        587.0,
        [
            (800.0, 0.0, 80.0),
            (1150.0, -6.0, 90.0),
            (2900.0, -22.0, 120.0),
            (3900.0, -26.0, 130.0),
            (4950.0, -46.0, 140.0),
        ],
    ),
];

const OOH: Vowel = [
    (
        98.0,
        [
            (350.0, 0.0, 40.0),
            (600.0, -14.0, 80.0),
            (2400.0, -40.0, 100.0),
            (2675.0, -41.0, 120.0),
            (2950.0, -46.0, 120.0),
        ],
    ),
    (
        196.0,
        [
            (350.0, 0.0, 40.0),
            (600.0, -16.0, 60.0),
            (2700.0, -38.0, 100.0),
            (2900.0, -38.0, 120.0),
            (3300.0, -44.0, 120.0),
        ],
    ),
    (
        349.0,
        [
            (325.0, 0.0, 50.0),
            (700.0, -12.0, 60.0),
            (2530.0, -38.0, 170.0),
            (3500.0, -44.0, 180.0),
            (4950.0, -60.0, 200.0),
        ],
    ),
    (
        587.0,
        [
            (325.0, 0.0, 50.0),
            (700.0, -16.0, 60.0),
            (2700.0, -40.0, 170.0),
            (3800.0, -46.0, 180.0),
            (4950.0, -60.0, 200.0),
        ],
    ),
];

/// How strong a section singing `vowel` at `pitch` is at `hz`.
fn choir(vowel: &Vowel, pitch: f64, hz: f64) -> f64 {
    // Between two voice types their formants are in between too.
    let last = vowel.len() - 1;
    let above = vowel.iter().position(|(home, _)| pitch < *home);
    let (low, high, part) = match above {
        Some(0) => (0, 0, 0.0),
        None => (last, last, 0.0),
        Some(i) => {
            let span = (vowel[i].0 / vowel[i - 1].0).log2();
            (i - 1, i, (pitch / vowel[i - 1].0).log2() / span)
        }
    };
    let mix = |a: f64, b: f64| a + part * (b - a);
    let mut sum = 0.0;
    for (i, (a, b)) in vowel[low].1.iter().zip(&vowel[high].1).enumerate() {
        let mut at = mix(a.0, b.0);
        if i == 0 {
            // A singer opens the mouth so that the first formant is never under
            // the note.
            at = at.max(pitch);
        }
        // Many mouths, no two alike.
        let width = 1.9 * mix(a.2, b.2);
        let (x, damping) = (hz / at, width / at);
        let resonance = damping / ((1.0 - x * x).powi(2) + (damping * x).powi(2)).sqrt();
        sum += gain(mix(a.1, b.1)) * resonance;
        if i == 0 {
            // The first partial of a voice is strong whatever the vowel.
            sum += 0.22 / (1.0 + x.powi(4));
        }
    }
    sum
}

/// One partial of a sound.
struct Partial {
    /// Its pitch against the note's.
    ratio: f64,
    gain: f64,
}

/// What a sound is made of.
struct Sound {
    name: &'static str,
    /// How wide a partial of 440 Hz is, in cents to either side, and how the
    /// width grows with the partial's number: 1 keeps the cents, less keeps the
    /// high partials clearer.
    cents: f64,
    growth: f64,
    /// How much of each partial comes and goes once in a loop, each in its turn.
    swell: f64,
    /// Breath and bow: noise of this level (dB against the partials).
    noise: f64,
}

const SOUNDS: [Sound; 11] = [
    Sound {
        name: "Warm strings",
        cents: 17.0,
        growth: 0.92,
        swell: 0.0,
        noise: -42.0,
    },
    Sound {
        name: "Bright strings",
        cents: 17.0,
        growth: 0.92,
        swell: 0.0,
        noise: -34.0,
    },
    Sound {
        name: "Choir aah",
        cents: 20.0,
        growth: 0.9,
        swell: 0.0,
        noise: -36.0,
    },
    Sound {
        name: "Choir ooh",
        cents: 20.0,
        growth: 0.9,
        swell: 0.0,
        noise: -36.0,
    },
    Sound {
        name: "Organ",
        cents: 3.0,
        growth: 0.8,
        swell: 0.0,
        noise: -56.0,
    },
    Sound {
        name: "Glass",
        cents: 5.0,
        growth: 1.0,
        swell: 0.7,
        noise: -50.0,
    },
    Sound {
        name: "Bell",
        cents: 4.0,
        growth: 1.0,
        swell: 0.35,
        noise: -120.0,
    },
    Sound {
        name: "Saw",
        cents: 18.0,
        growth: 1.0,
        swell: 0.0,
        noise: -120.0,
    },
    Sound {
        name: "Hollow",
        cents: 15.0,
        growth: 1.0,
        swell: 0.0,
        noise: -52.0,
    },
    Sound {
        name: "Halo",
        cents: 8.0,
        growth: 0.9,
        swell: 1.0,
        noise: -46.0,
    },
    Sound {
        name: "Breath",
        cents: 60.0,
        growth: 0.7,
        swell: 0.0,
        noise: -13.0,
    },
];

const fn names<const N: usize>(first: Option<&'static str>) -> [&'static str; N] {
    let mut out = [""; N];
    let mut at = 0;
    if let Some(name) = first {
        out[0] = name;
        at = 1;
    }
    let mut i = 0;
    while i < SOUNDS.len() {
        out[at + i] = SOUNDS[i].name;
        i += 1;
    }
    out
}

const SOUND_NAMES: &[&str] = &names::<{ SOUNDS.len() }>(None);
const MORPH_NAMES: &[&str] = &names::<{ SOUNDS.len() + 1 }>(Some("Off"));

const WARM_STRINGS: usize = 0;
const BRIGHT_STRINGS: usize = 1;
const CHOIR_AAH: usize = 2;
const CHOIR_OOH: usize = 3;
const ORGAN: usize = 4;
const GLASS: usize = 5;
const BELL: usize = 6;
const HOLLOW: usize = 8;
const HALO: usize = 9;
const BREATH: usize = 10;

/// What the instrument's body or mouth does to a partial at `hz`, for a note at
/// `pitch`.
fn body(sound: usize, pitch: f64, hz: f64) -> f64 {
    let low_pass = |at: f64| 1.0 / (1.0 + (hz / at).powi(2));
    match sound {
        // The air and wood resonances of violins to basses run together into
        // broad hills; the bridge gives one more around 2.5 kHz.
        WARM_STRINGS => {
            let hills = hill(hz, (290.0, 4.0, 0.35))
                + hill(hz, (480.0, 3.0, 0.3))
                + hill(hz, (1000.0, 2.5, 0.35))
                + hill(hz, (2400.0, 4.0, 0.5));
            gain(hills) * low_pass(3600.0) / (1.0 + (100.0 / hz).powi(2))
        }
        BRIGHT_STRINGS => {
            let hills = hill(hz, (290.0, 3.0, 0.3))
                + hill(hz, (520.0, 3.0, 0.3))
                + hill(hz, (1200.0, 3.0, 0.35))
                + hill(hz, (2900.0, 9.0, 0.7));
            gain(hills) * low_pass(9000.0) / (1.0 + (125.0 / hz).powi(2))
        }
        CHOIR_AAH => choir(&AAH, pitch, hz),
        CHOIR_OOH => choir(&OOH, pitch, hz),
        BREATH => choir(&OOH, pitch, hz) * 0.6 + 0.25 * low_pass(2500.0),
        ORGAN => low_pass(6500.0),
        GLASS | BELL => low_pass(9000.0),
        HOLLOW => gain(hill(hz, (1500.0, 3.0, 0.6))) * low_pass(4500.0),
        HALO => low_pass(5000.0),
        _ => 1.0,
    }
}

/// The partials of a sound for a note at `pitch`, up to `top` times the note.
fn partials(sound: usize, top: f64) -> Vec<Partial> {
    let count = top as usize;
    let from = |list: &[(f64, f64)]| -> Vec<Partial> {
        let one = |&(ratio, db): &(f64, f64)| Partial {
            ratio,
            gain: gain(db),
        };
        list.iter().map(one).filter(|p| p.ratio <= top).collect()
    };
    match sound {
        // A principal chorus: open pipes of 8, 4, 2 2/3, 2 and 1 1/3 feet over a
        // stopped 16. The ranks share most of their partials.
        ORGAN => {
            const PIPE: [f64; 8] = [1.0, 0.55, 0.32, 0.18, 0.11, 0.07, 0.045, 0.03];
            const RANKS: [(usize, f64); 6] = [
                (1, 0.3),
                (2, 1.0),
                (4, 0.6),
                (6, 0.28),
                (8, 0.32),
                (12, 0.14),
            ];
            let mut halves = vec![0.0; 100];
            for (rank, level) in RANKS {
                for (i, pipe) in PIPE.iter().enumerate() {
                    // A stopped pipe has the odd partials alone.
                    if rank > 1 || i % 2 == 0 {
                        halves[rank * (i + 1)] += level * pipe;
                    }
                }
            }
            let partial = |(i, gain): (usize, &f64)| Partial {
                ratio: 0.5 * i as f64,
                gain: *gain,
            };
            let all = halves.iter().enumerate().map(partial);
            all.filter(|p| p.gain > 0.0 && p.ratio <= top).collect()
        }
        GLASS => from(&[
            (1.0, 0.0),
            (2.0, -15.0),
            (3.0, -11.0),
            (4.0, -21.0),
            (5.0, -20.0),
            (6.0, -17.0),
            (8.0, -24.0),
            (10.0, -23.0),
            (12.0, -29.0),
            (15.0, -30.0),
            (20.0, -34.0),
        ]),
        // The modes of a long tube, tuned so that the fourth, fifth and sixth
        // (2, 3 and 4.2 times the note that is heard) make the pitch.
        BELL => from(&[
            (0.5, -20.0),
            (1.0, -3.0),
            (2.0, 0.0),
            (3.0, -3.0),
            (4.17, -6.0),
            (5.43, -10.0),
            (6.80, -13.0),
            (8.22, -17.0),
            (9.76, -21.0),
            (11.4, -26.0),
        ]),
        HOLLOW => (0..count.div_ceil(2))
            .map(|i| (2 * i + 1) as f64)
            .map(|n| Partial {
                ratio: n,
                gain: 1.0 / n,
            })
            .collect(),
        // The formants say how strong a sung partial is; there is no slope below
        // them.
        CHOIR_AAH | CHOIR_OOH => (1..=count)
            .map(|n| Partial {
                ratio: n as f64,
                gain: 1.0,
            })
            .collect(),
        _ => (1..=count)
            .map(|n| Partial {
                ratio: n as f64,
                gain: 1.0 / n as f64,
            })
            .collect(),
    }
}

/// The partials whose level is evened out: those above are weaker and close
/// enough together to even each other out.
const EVEN_PARTIALS: usize = 8;
/// How often each goes to the signal and back. The first few do nearly all of
/// it.
const ROUNDS: usize = 3;

/// Complex numbers, the real parts apart from the imaginary ones: the compiler
/// takes four of a kind at a time.
#[derive(Default)]
struct Parts {
    re: Vec<f32>,
    im: Vec<f32>,
}

/// The height of a hill `x` from its middle, in units of its spread.
#[inline(always)]
fn hill_shape(x: f32) -> f32 {
    exp2(-std::f32::consts::LOG2_E * x * x)
}

/// Adds a hill to the bins from `first` on, with the phases given.
fn add_hill(out: [&mut [f32]; 2], phases: [&[f32]; 2], centre: f32, narrow: f32, level: f32) {
    let ([re, im], [cos, sin]) = (out, phases);
    let n = re.len();
    let (im, cos, sin) = (&mut im[..n], &cos[..n], &sin[..n]);
    for i in 0..n {
        let height = level * hill_shape((i as i32 as f32 - centre) * narrow);
        re[i] += height * cos[i];
        im[i] += height * sin[i];
    }
}

/// Evens out a partial. With random phases a hill is a tone whose level rises
/// and falls as much as noise does; the phases found here keep the hill as it is
/// and give a tone of steady level that wanders in pitch instead, as good
/// players do. (Gerchberg and Saxton's way: to the signal and back, each time
/// putting right what must be right there.)
struct Steady {
    planner: FftPlanner<f32>,
    work: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl Steady {
    /// The widest hill it takes, in bins; one as wide as that is a noise.
    const WIDEST: usize = 1024;

    fn even_out(&mut self, hill: &mut [Complex<f32>]) {
        if hill.len() < 3 || hill.len() > Self::WIDEST {
            return;
        }
        // The hill alone, moved to the bottom of a spectrum of its own: its level
        // over time is the same there, and twice its width is room enough.
        let size = (2 * hill.len()).next_power_of_two();
        let forward = self.planner.plan_fft_forward(size);
        let inverse = self.planner.plan_fft_inverse(size);
        let scratch = forward.get_inplace_scratch_len();
        let scratch = scratch.max(inverse.get_inplace_scratch_len());
        self.scratch.resize(scratch, Complex::default());
        let unit = |c: Complex<f32>| c / c.norm().max(1e-20);
        for _ in 0..ROUNDS {
            self.work.clear();
            self.work.extend_from_slice(hill);
            self.work.resize(size, Complex::default());
            inverse.process_with_scratch(&mut self.work, &mut self.scratch);
            for x in &mut self.work {
                *x = unit(*x);
            }
            forward.process_with_scratch(&mut self.work, &mut self.scratch);
            for (h, x) in hill.iter_mut().zip(&self.work) {
                *h = unit(*x) * h.norm();
            }
        }
    }
}

/// Draws the spectrum of one zone: bin `i` is `i * TABLE_RATE / size` Hz.
fn draw(
    recipe: &Recipe,
    (zone, zone_hz): (usize, f64),
    size: usize,
    phases: [&[f32]; 2],
    steady: &mut Steady,
    out: &mut Parts,
) {
    let sound = &SOUNDS[recipe.sound];
    let bins = size as f64 / TABLE_RATE;
    let shift = 2f64.powf(recipe.formant as f64 / 12.0);
    let shaped = |hz: f64| body(recipe.sound, zone_hz / shift, hz / shift);
    let [cos, sin] = phases;
    let (re, im) = (&mut out.re[..], &mut out.im[..]);
    let mut hill: Vec<Complex<f32>> = Vec::new();
    let mut power = 0.0;
    let top = recipe.top.max(zone_hz);
    for (number, partial) in partials(recipe.sound, top / zone_hz).iter().enumerate() {
        let Partial { ratio, gain } = *partial;
        let mut level = gain * ratio.max(1.0).powf(recipe.tilt as f64 / 6.02);
        // Only whole ratios are odd or even.
        let whole = ratio.fract() == 0.0;
        let odd = ratio % 2.0 == 1.0;
        let balance = recipe.odd_even as f64;
        if whole && !odd {
            level *= 1.0 - balance.max(0.0);
        } else if whole {
            level *= 1.0 + balance.min(0.0);
        }
        // The partials of a stiff string or bar: the higher, the sharper.
        let stiff = 0.02 * (recipe.stretch as f64).powi(2);
        let ratio = ratio * ((1.0 + stiff * ratio * ratio) / (1.0 + stiff)).sqrt();
        let hz = ratio * zone_hz;
        if hz > top || level < 1e-5 {
            continue;
        }
        level *= shaped(hz);

        // Players miss a high note by fewer cents than a low one.
        let register = (440.0 / zone_hz).powf(0.15);
        let cents = sound.cents
            * recipe.bandwidth as f64
            * register
            * ratio.max(1.0).powf(sound.growth - 1.0);
        let spread = (hz * bins * (2f64.powf(cents / 1200.0) - 1.0)).max(0.35);
        let centre = hz * bins;
        let first = (centre - 2.6 * spread).ceil().max(1.0) as usize;
        let last = ((centre + 2.6 * spread) as usize).min(size / 2 - 1);
        if first > last {
            continue;
        }
        power += level * level;
        // The same power however wide: the sum over the bins, or, of a hill of
        // many, the integral.
        let (centre, narrow) = ((centre - first as f64) as f32, 1.0 / spread as f32);
        let bins_of_hill = last - first + 1;
        let shape = |i: usize| hill_shape((i as f32 - centre) * narrow);
        let energy = if spread > 3.0 {
            spread as f32 * std::f32::consts::FRAC_PI_2.sqrt()
        } else {
            (0..bins_of_hill).map(|i| shape(i).powi(2)).sum()
        };
        let level = level as f32 / energy.sqrt().max(1e-9);
        // Phases of its own, or hills that overlap would add up as one and the
        // highs grow with the width; the same for a partial of any sound, or two
        // sounds could not be morphed.
        let key = (2.0 * partial.ratio).round() as usize;
        let from = (first + 97 * key + 128 * zone) % PHASES;
        let (cos, sin) = (&cos[from..][..bins_of_hill], &sin[from..][..bins_of_hill]);
        // The first partial carries the note and stays.
        let swell = sound.swell * (number as f64 * 0.5).min(1.0);
        if number >= EVEN_PARTIALS && swell == 0.0 {
            let out = [&mut re[first..=last], &mut im[first..=last]];
            add_hill(out, [cos, sin], centre, narrow, level);
            continue;
        }

        hill.clear();
        hill.extend((0..bins_of_hill).map(|i| {
            let height = level * shape(i);
            Complex::new(height * cos[i], height * sin[i])
        }));
        if number < EVEN_PARTIALS {
            steady.even_out(&mut hill);
        }
        if swell > 0.0 {
            // Times `((1 + cos) / 2)^2`, once around the loop: four neighbours of
            // each bin. Its place in the loop goes by the golden ratio, so that
            // partials next to each other are far apart in time.
            let when = TAU * ((number as f64 * 0.618_034 + 0.25).fract());
            let turn = |j: f64| Complex::from_polar(1.0, -when * j);
            let part = |weight: f64, j: f64| {
                let c = turn(j) * (weight * swell);
                Complex::new(c.re as f32, c.im as f32)
            };
            let whole = (1.0 - swell + 0.375 * swell) as f32;
            let near = [
                (-2i64, part(0.0625, -2.0)),
                (-1, part(0.25, -1.0)),
                (1, part(0.25, 1.0)),
                (2, part(0.0625, 2.0)),
            ];
            // A swell takes power; give it back.
            let back =
                1.0 / (whole * whole + near.iter().map(|(_, c)| c.norm_sqr()).sum::<f32>()).sqrt();
            for (i, h) in hill.iter().enumerate() {
                re[first + i] += h.re * whole * back;
                im[first + i] += h.im * whole * back;
                for (step, c) in near {
                    let at = (first + i) as i64 + step;
                    if at > 0 && at < (size / 2) as i64 {
                        let x = h * c * back;
                        re[at as usize] += x.re;
                        im[at as usize] += x.im;
                    }
                }
            }
        } else {
            for (i, h) in hill.iter().enumerate() {
                re[first + i] += h.re;
                im[first + i] += h.im;
            }
        }
    }

    // Bow and breath: a broad noise, most of it from one to seven kilohertz.
    let level = gain(sound.noise) * power.sqrt();
    if level > 1e-6 * power.sqrt() {
        let span = (300.0 * bins) as usize..(16_000.0 * bins) as usize;
        let colour = |i: usize| {
            let hz = i as f64 / bins / shift;
            1.0 / ((1.0 + (1100.0 / hz).powi(2)) * (1.0 + (hz / 7000.0).powi(4)).sqrt())
        };
        // Smooth enough to work out for every sixteenth bin.
        let mut energy = 0.0;
        for i in span.clone().step_by(16) {
            energy += 16.0 * colour(i).powi(2);
        }
        let level = level / energy.sqrt();
        for start in span.step_by(16) {
            let height = (level * colour(start)) as f32;
            for i in start..start + 16 {
                // Other phases than the partials have there.
                re[i] += height * sin[i + 37];
                im[i] += height * cos[i + 37];
            }
        }
    }
}

fn build_table(recipe: &Recipe) -> Table {
    let mut planner = FftPlanner::<f32>::new();
    let mut steady = Steady {
        planner: FftPlanner::new(),
        work: vec![],
        scratch: vec![],
    };
    // Random phases, one set for all sounds: two tables of one variation are in
    // step, partial by partial.
    let mut rng = Rng::new(recipe.variation as u64 ^ 0x5061_6453);
    let turns: Vec<f32> = (0..PHASES).map(|_| rng.unit()).collect();
    // Twice, so that a hill can start anywhere.
    let twice = |shift: f32| {
        let once = turns.iter().map(|t| sin_cycle(t + shift));
        once.clone().chain(once).collect::<Vec<f32>>()
    };
    let (cos, sin) = (twice(0.25), twice(0.0));
    let lift: Vec<f32> = (0..PHASES).map(|i| against_spline(i, 2 * PHASES)).collect();

    let mut zones = Vec::with_capacity(ZONES);
    let mut spectra = [Parts::default(), Parts::default()];
    let mut work = Vec::new();
    let mut scratch = Vec::new();
    let mut at = 0;
    while at < ZONES {
        let bits = bits_of(at, recipe.long_zones);
        let size = 1usize << bits;
        let fft: Arc<dyn Fft<f32>> = planner.plan_fft_inverse(size);
        // One complex transform makes two real tables.
        let pair = if at + 1 < ZONES && bits_of(at + 1, recipe.long_zones) == bits {
            2
        } else {
            1
        };
        let mut zone_hz = [0.0; 2];
        let mut rms = [1.0; 2];
        for (which, spectrum) in spectra.iter_mut().enumerate() {
            for part in [&mut spectrum.re, &mut spectrum.im] {
                part.clear();
                part.resize(size / 2, 0.0);
            }
            if which >= pair {
                continue;
            }
            // On a bin, so that the partials of a harmonic sound are too.
            let bin = TABLE_RATE / size as f64;
            let hz = LOWEST_HZ * 2f64.powf((at + which) as f64 / 3.0);
            zone_hz[which] = (hz / bin).round() * bin;
            draw(
                recipe,
                (at + which, zone_hz[which]),
                size,
                [&cos, &sin],
                &mut steady,
                spectrum,
            );
            let mut power = 0.0f32;
            // Every bin of a short table is one of a long one's.
            let stride = 1 << (LONG_BITS - bits);
            let (re, im) = (&mut spectrum.re, &mut spectrum.im);
            for i in 0..size / 2 {
                power += re[i] * re[i] + im[i] * im[i];
                re[i] *= lift[i * stride];
                im[i] *= lift[i * stride];
            }
            rms[which] = (2.0 * power as f64).sqrt().max(1e-9);
        }
        work.clear();
        work.resize(size, Complex::default());
        let [a, b] = &spectra;
        for i in 1..size / 2 {
            // `a + i b`, both real once transformed.
            work[i] = Complex::new(a.re[i] - b.im[i], a.im[i] + b.re[i]);
            work[size - i] = Complex::new(a.re[i] + b.im[i], b.re[i] - a.im[i]);
        }
        scratch.resize(fft.get_inplace_scratch_len(), Complex::default());
        fft.process_with_scratch(&mut work, &mut scratch);
        for which in 0..pair {
            let value = |c: &Complex<f32>| if which == 0 { c.re } else { c.im };
            let peak = work.iter().fold(1e-9f32, |m, c| m.max(value(c).abs()));
            let to_int = 32_700.0 / peak;
            let mut samples = Vec::with_capacity(size + TAPS);
            // (`as` rounds towards zero: half a step more is the nearest.)
            samples.extend(work.iter().map(|c| {
                let x = value(c) * to_int;
                (x + 0.5f32.copysign(x)) as i16
            }));
            samples.extend_from_within(..TAPS);
            zones.push(Zone {
                hz: zone_hz[which] as f32,
                bits,
                scale: (LEVEL / rms[which]) as f32 / to_int,
                samples: samples.into_boxed_slice(),
            });
        }
        at += pair;
    }
    Table { zones }
}

fn bits_of(zone: usize, long_zones: usize) -> u32 {
    if zone < long_zones {
        LONG_BITS
    } else {
        SHORT_BITS
    }
}

/// What the reading [`spline`] takes off bin `i`, turned around.
fn against_spline(i: usize, size: usize) -> f32 {
    if i == 0 {
        return 1.0;
    }
    let x = std::f64::consts::PI * i as f64 / size as f64;
    (x / x.sin()).powi(TAPS as i32) as f32
}

// ---------------------------------------------------------------------------
// The module

/// Reading heads of one side at most.
const LAYERS_MAX: usize = 3;
const HEADS: usize = 2 * LAYERS_MAX;

/// Frames from one look at the slow controls to the next at 48 kHz.
const TICK_SECONDS: f32 = 32.0 / 48_000.0;
/// How long a zone takes to fade into the next.
const FADE_SECONDS: f32 = 0.015;
/// How far a head wanders from its pitch at full motion, RMS, in cents, and how
/// far the morph does, as a part of its range.
const WANDER_CENTS: f32 = 4.0;
/// How far its level does, in dB.
const WANDER_LEVEL: f32 = 3.0;
const WANDER_MORPH: f32 = 0.22;

/// The heads of the left side for one, two and three layers, as the detune and
/// the level of each. The first is in tune and leads, so that the beats of the
/// others never swallow it; the right side has the detunes mirrored, so that
/// neither side is the sharp one.
const SPOTS: [[(f32, f32); LAYERS_MAX]; LAYERS_MAX] = [
    [(0.0, 1.0), (0.0, 0.0), (0.0, 0.0)],
    [(0.0, 0.9), (1.0, 0.436), (0.0, 0.0)],
    [(0.0, 0.8), (-1.0, 0.424), (0.93, 0.424)],
];

/// The tables a voice plays, built together.
struct Bank {
    first: Arc<Table>,
    /// What the first is morphed into.
    second: Option<Arc<Table>>,
    /// How alike the two are in each zone, 0 to 1: alike sounds add up, others
    /// add their power.
    alike: Vec<f32>,
}

/// Six heads reading one zone.
#[derive(Clone, Copy, Default)]
struct Deck {
    zone: usize,
    /// Where each head is in the loop, as a part of 2^64: it wraps by itself.
    at: [u64; HEADS],
}

pub struct SpectralPad {
    rng: Rng,
    sample_rate: f32,
    weights: Arc<Vec<[f32; TAPS]>>,
    bank: Option<Bank>,
    pitch: Pitch,
    gate: Gate,

    recipe: Recipe,
    morph_to: usize,
    morph: Lane,
    detune: Lane,
    width: Lane,
    motion: Lane,
    gain: Lane,
    layers: usize,
    velocity_depth: f32,
    tuning: [f32; 3],

    /// The zone that sounds and the one that fades out.
    decks: [Deck; 2],
    /// How far the first has faded in, 0 to 1, and its step a frame.
    fade: f32,
    fade_step: f32,

    velocity: f32,
    velocity_target: f32,
    velocity_coef: f32,

    tick: usize,
    until_tick: usize,
    glide: f32,
    /// Each head's level and its step a frame.
    level: [f32; HEADS],
    level_step: [f32; HEADS],
    ratio: [f32; HEADS],
    /// Slow noise through two low-passes: a pitch for each head, a level for
    /// each, a morph for each side.
    wander: [[f32; 2]; 2 * HEADS + 2],
    wander_coef: f32,
    wander_rms: f32,
    morph_offset: [f32; 2],
    morph_step: [f32; 2],
    fresh: bool,

    /// One side of one deck, from the first table and from the second.
    raw: [Vec<f32>; 2],
    sides: [Vec<f32>; 2],
    detunes: Vec<f32>,
    motions: Vec<f32>,
    velocities: Vec<f32>,
    morphs: Vec<f32>,
    hz: Vec<f32>,
}

/// The zone whose pitch is nearest.
fn zone_of(hz: f32) -> usize {
    let third = 3.0 * (hz / LOWEST_HZ as f32).log2();
    (third + 0.5).max(0.0).min((ZONES - 1) as f32) as usize
}

/// How alike two tables are in a zone, by the angle between them.
fn likeness(a: &Zone, b: &Zone) -> f32 {
    let (mut ab, mut aa, mut bb) = (0.0f64, 0.0f64, 0.0f64);
    for (a, b) in a.samples.iter().zip(&b.samples).step_by(5) {
        let (a, b) = (*a as f64, *b as f64);
        ab += a * b;
        aa += a * a;
        bb += b * b;
    }
    (ab / (aa * bb).sqrt().max(1.0)).max(0.0) as f32
}

/// Adds to `out` what a head reads from one or two loops of the same length.
/// `at` goes on by `hz * speed` a frame.
fn read<const BOTH: bool>(
    zones: [&Zone; 2],
    weights: &[[f32; TAPS]],
    at: &mut u64,
    speed: f64,
    hz: &[f32],
    level: [f32; 2],
    out: [&mut [f32]; 2],
) {
    let shift = 64 - zones[0].bits;
    let mask = (1usize << zones[0].bits) - 1;
    let [mut level, step] = level;
    let [first, second] = out;
    let (a, b) = (&zones[0].samples[..], &zones[1].samples[..]);
    if a.len() < mask + 1 + TAPS || b.len() < a.len() || weights.len() <= PLACES {
        return;
    }
    let scales = [zones[0].scale, zones[1].scale];
    for ((hz, first), second) in hz.iter().zip(first).zip(second) {
        level += step;
        let index = (*at >> shift) as usize & mask;
        // The next bits: which place between two samples, and how far past it.
        let rest = ((*at << zones[0].bits) >> 40) as i32 as f32 * (PLACES as f32 / 16_777_216.0);
        let place = rest as usize & (PLACES - 1);
        let part = rest - place as f32;
        let (w, next) = (&weights[place], &weights[place + 1]);
        let mut weight = [0.0f32; TAPS];
        for t in 0..TAPS {
            weight[t] = w[t] + part * (next[t] - w[t]);
        }
        let dot = |samples: &[i16]| {
            let samples: &[i16; TAPS] = samples[index..index + TAPS].try_into().expect("eight");
            let mut product = [0.0f32; TAPS];
            for t in 0..TAPS {
                product[t] = samples[t] as f32 * weight[t];
            }
            let pair = |i: usize| product[i] + product[i + 4];
            (pair(0) + pair(2)) + (pair(1) + pair(3))
        };
        *first += level * scales[0] * dot(a);
        if BOTH {
            *second += level * scales[1] * dot(b);
        }
        // SAFETY: a pitch is under half the sample rate and a loop thousands of
        // cycles long, so a step is a small part of 2^64 (and never a NaN, see
        // `Pitch`).
        let step = unsafe { (*hz as f64 * speed).to_int_unchecked::<i64>() };
        *at = at.wrapping_add(step as u64);
    }
}

impl SpectralPad {
    /// A place in the loop for every head, and a wander under way.
    fn scatter(&mut self) {
        for at in &mut self.decks[0].at {
            *at = (self.rng.next_u32() as u64) << 32;
        }
        for wander in &mut self.wander {
            let noise = self.rng.bipolar() + self.rng.bipolar() + self.rng.bipolar();
            *wander = [self.wander_rms * noise; 2];
        }
    }

    /// Puts the first head of the right side about half a loop from the left
    /// one's, a whole number of the note's cycles: a deep tone without width is in
    /// step on both sides, and the bass does not cancel when they are mixed.
    fn pair(&mut self) {
        let Some(bank) = &self.bank else {
            return;
        };
        let deck = &mut self.decks[0];
        let zone = &bank.first.zones[deck.zone];
        let cycles = zone.hz as f64 * (1u64 << zone.bits) as f64 / TABLE_RATE;
        let apart = (0.5 * cycles).round() / cycles * 2f64.powi(63);
        deck.at[LAYERS_MAX] = deck.at[0].wrapping_add(2 * apart as u64);
    }

    /// Goes to the zone for `hz` if that is another one and the last change is
    /// over.
    fn choose(&mut self, hz: f32, reach: f32) {
        let zone = zone_of(hz);
        if self.fresh {
            self.decks[0].zone = zone;
            self.fade = 1.0;
            self.pair();
            return;
        }
        let Some(bank) = &self.bank else {
            return;
        };
        let now = self.decks[0].zone;
        if zone == now || self.fade < 1.0 {
            return;
        }
        let away = 12.0 * (hz / bank.first.zones[now].hz).log2().abs();
        if away > reach {
            self.decks[1] = self.decks[0];
            self.decks[0].zone = zone;
            self.fade = 0.0;
            self.pair();
        }
    }

    fn strike(&mut self, inputs: &Inputs<'_>, at: usize) {
        let velocity = kit::velocity(inputs, at);
        self.velocity_target = 1.0 + self.velocity_depth * (velocity * velocity - 1.0);
        if self.fresh {
            self.velocity = self.velocity_target;
        }
        // A new note takes the nearest zone, however near the last one is.
        self.choose(self.hz[at], 0.0);
    }

    /// The slow controls, every [`TICK_SECONDS`].
    fn control(&mut self, at: usize) {
        self.choose(self.hz[at], ZONE_REACH);

        let per_frame = 1.0 / self.tick as f32;
        for [first, second] in &mut self.wander {
            *first += self.wander_coef * (self.rng.bipolar() - *first);
            *second += self.wander_coef * (*first - *second);
        }
        let motion = self.motions[at] / self.wander_rms;
        let detune = self.detunes[at];
        for h in 0..HEADS {
            let (spot, level) = SPOTS[self.layers - 1][h % LAYERS_MAX];
            let mirror = if h < LAYERS_MAX { 1.0 } else { -1.0 };
            // The first heads of both sides stay together.
            let wander = self.wander[if h == LAYERS_MAX { 0 } else { h }][1];
            let cents = mirror * spot * detune + motion * WANDER_CENTS * wander;
            self.ratio[h] = exp2(cents * (1.0 / 1200.0));

            let swing = motion * WANDER_LEVEL * self.wander[HEADS + h][1];
            let target = level * kit::db_gain(swing.max(-9.0).min(6.0));
            if self.fresh || (level == 0.0 && self.level[h] < 1e-4) {
                self.level[h] = target;
            }
            self.level_step[h] = (target - self.level[h]) * self.glide * per_frame;
        }
        for side in 0..2 {
            let target = motion * WANDER_MORPH * self.wander[2 * HEADS + side][1];
            if self.fresh {
                self.morph_offset[side] = target;
            }
            self.morph_step[side] = (target - self.morph_offset[side]) * per_frame;
        }
        self.fresh = false;
    }

    /// Adds the frames `from..to` to `sides`.
    fn play(&mut self, from: usize, to: usize) {
        let Some(bank) = &self.bank else {
            return;
        };
        let frames = to - from;
        let fading = self.fade < 1.0;
        for (d, deck) in self.decks.iter_mut().enumerate() {
            if d == 1 && !fading {
                break;
            }
            let first = &bank.first.zones[deck.zone];
            let second = bank.second.as_ref().map(|t| &t.zones[deck.zone]);
            let alike = bank.alike.get(deck.zone).copied().unwrap_or(1.0);
            // Cycles of the loop a second for each Hz of the note, of 2^64.
            let cycles = TABLE_RATE / (first.hz as f64 * (1u64 << first.bits) as f64);
            let speed = cycles / self.sample_rate as f64 * 2f64.powi(64);
            for (side, out) in self.sides.iter_mut().enumerate() {
                let [a, b] = &mut self.raw;
                let (a, b) = (&mut a[..frames], &mut b[..frames]);
                a.fill(0.0);
                b.fill(0.0);
                for layer in 0..LAYERS_MAX {
                    let h = side * LAYERS_MAX + layer;
                    let level = [self.level[h], self.level_step[h]];
                    if level == [0.0; 2] {
                        continue;
                    }
                    let zones = [first, second.unwrap_or(first)];
                    let speed = speed * self.ratio[h] as f64;
                    let at = &mut deck.at[h];
                    let hz = &self.hz[from..to];
                    if second.is_some() {
                        read::<true>(zones, &self.weights, at, speed, hz, level, [a, b]);
                    } else {
                        read::<false>(zones, &self.weights, at, speed, hz, level, [a, b]);
                    }
                }
                let out = &mut out[from..to];
                if second.is_some() {
                    let morphs = &self.morphs[from..to];
                    let (offset, step) = (self.morph_offset[side], self.morph_step[side]);
                    for i in 0..frames {
                        let m = morphs[i] + offset + step * (i + 1) as f32;
                        let m = m.max(0.0).min(1.0);
                        let n = 1.0 - m;
                        let power = n * n + m * m + 2.0 * alike * m * n;
                        a[i] = (n * a[i] + m * b[i]) / power.sqrt();
                    }
                }
                if fading {
                    // Two zones have nothing in common: their power is shared.
                    let (fade, step) = (self.fade, self.fade_step);
                    for i in 0..frames {
                        let part = (fade + step * (i + 1) as f32).min(1.0);
                        let part = if d == 0 { part } else { 1.0 - part };
                        out[i] += sin_cycle(0.25 * part) * a[i];
                    }
                } else {
                    for i in 0..frames {
                        out[i] += a[i];
                    }
                }
            }
        }
        let frames = frames as f32;
        if fading {
            self.fade = (self.fade + self.fade_step * frames).min(1.0);
        }
        for (level, step) in self.level.iter_mut().zip(&self.level_step) {
            *level += step * frames;
        }
        for (offset, step) in self.morph_offset.iter_mut().zip(&self.morph_step) {
            *offset += step * frames;
        }
    }
}

impl VoiceModule for SpectralPad {
    const SPEC: NodeSpec = NodeSpec::module(
        "spectral_pad",
        "Spectral pad",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune mod"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Morph"),
            modulated(PortId::ParamMod2, "Layer detune"),
            modulated(PortId::ParamMod3, "Width"),
            modulated(PortId::ParamMod4, "Motion"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("sound", "Sound", SOUND_NAMES, WARM_STRINGS).rebuild(),
            ParamSpec::enumeration("morph_to", "Morph to", MORPH_NAMES, 0).rebuild(),
            ParamSpec::float("morph", "Morph", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod1),
            ParamSpec::float("bandwidth", "Bandwidth", 0.1, 8.0, 1.0)
                .unit("x")
                .log()
                .rebuild(),
            ParamSpec::float("tilt", "Tilt", -12.0, 12.0, 0.0)
                .unit("dB/oct")
                .rebuild(),
            ParamSpec::float("odd_even", "Even / odd", -1.0, 1.0, 0.0).rebuild(),
            ParamSpec::float("stretch", "Stretch", 0.0, 1.0, 0.0).rebuild(),
            ParamSpec::float("formant", "Formant shift", -12.0, 12.0, 0.0)
                .unit("st")
                .rebuild(),
            ParamSpec::int("variation", "Variation", 1.0, 99.0, 1.0).rebuild(),
            ParamSpec::int("layers", "Layers", 1.0, LAYERS_MAX as f64, 2.0),
            ParamSpec::float("detune", "Layer detune", 0.5, 50.0, 5.0)
                .unit("cents")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("width", "Width", 0.0, 1.0, 1.0).modulated_by(PortId::ParamMod3),
            ParamSpec::float("motion", "Motion", 0.0, 1.0, 0.3).modulated_by(PortId::ParamMod4),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 0.5),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0).unit("cents"),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let zeros = || vec![0.0; ctx.block_size];
        let tick = ((TICK_SECONDS * ctx.sample_rate).round() as usize).max(1);
        let tick_rate = ctx.sample_rate / tick as f32;
        let wander_coef = time_coef(1.2, tick_rate);
        let mut module = SpectralPad {
            rng: Rng::new(ctx.seed),
            sample_rate: ctx.sample_rate,
            weights: WEIGHTS.get((), build_weights),
            bank: None,
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            recipe: Recipe {
                sound: WARM_STRINGS,
                bandwidth: 1.0,
                tilt: 0.0,
                odd_even: 0.0,
                stretch: 0.0,
                formant: 0.0,
                variation: 1,
                long_zones: LONG_ZONES,
                top: TOP_HZ.min(TOP_HZ / 44_100.0 * ctx.sample_rate as f64),
            },
            morph_to: 0,
            morph: lane(MORPH),
            detune: lane(DETUNE),
            width: lane(WIDTH),
            motion: lane(MOTION),
            gain: lane(GAIN),
            layers: 2,
            velocity_depth: 0.5,
            tuning: [0.0; 3],
            decks: [Deck::default(); 2],
            fade: 1.0,
            fade_step: 1.0 / (FADE_SECONDS * ctx.sample_rate),
            velocity: 1.0,
            velocity_target: 1.0,
            velocity_coef: time_coef(0.002, ctx.sample_rate),
            tick,
            until_tick: 0,
            glide: time_coef(0.004, tick_rate),
            level: [0.0; HEADS],
            level_step: [0.0; HEADS],
            ratio: [1.0; HEADS],
            wander: [[0.0; 2]; 2 * HEADS + 2],
            wander_coef,
            // What the two filters leave of uniform noise.
            wander_rms: 0.577 * (wander_coef / (2.0 - wander_coef) * 0.5).sqrt(),
            morph_offset: [0.0; 2],
            morph_step: [0.0; 2],
            fresh: true,
            raw: [zeros(), zeros()],
            sides: [zeros(), zeros()],
            detunes: zeros(),
            motions: zeros(),
            velocities: zeros(),
            morphs: zeros(),
            hz: zeros(),
        };
        module.scatter();
        module
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            SOUND => self.recipe.sound = (value as usize).min(SOUNDS.len() - 1),
            MORPH_TO => self.morph_to = (value as usize).min(SOUNDS.len()),
            MORPH => self.morph.set(value),
            BANDWIDTH => self.recipe.bandwidth = value,
            TILT => self.recipe.tilt = value,
            ODD_EVEN => self.recipe.odd_even = value,
            STRETCH => self.recipe.stretch = value,
            FORMANT => self.recipe.formant = value,
            VARIATION => self.recipe.variation = value as u32,
            LAYERS => self.layers = (value as usize).max(1).min(LAYERS_MAX),
            DETUNE => self.detune.set(value),
            WIDTH => self.width.set(value),
            MOTION => self.motion.set(value),
            VELOCITY => self.velocity_depth = value,
            GAIN => self.gain.set(value),
            DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS => {
                self.tuning[index - DETUNE_OCT] = value;
                let [octaves, semitones, cents] = self.tuning;
                self.pitch.tune(12.0 * octaves + semitones + 0.01 * cents);
            }
            _ => {}
        }
    }

    fn prepare(&mut self) {
        let mut first = self.recipe;
        let mut second = Recipe {
            sound: self.morph_to.saturating_sub(1),
            ..first
        };
        let morphs = self.morph_to > 0 && second.sound != first.sound;
        // Both read at one place, so both have loops of one length.
        let swells = |recipe: &Recipe| SOUNDS[recipe.sound].swell > 0.0;
        if swells(&first) || (morphs && swells(&second)) {
            first.long_zones = LONG_ZONES_SWELLING;
        }
        second.long_zones = first.long_zones;
        let first = TABLES.get(first, || build_table(&first));
        let second = morphs.then(|| TABLES.get(second, || build_table(&second)));
        let alike = second.as_ref().map_or(Vec::new(), |second| {
            let zones = first.zones.iter().zip(&second.zones);
            zones.map(|(a, b)| likeness(a, b)).collect()
        });
        self.bank = Some(Bank {
            first,
            second,
            alike,
        });
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let (Some(left), Some(right)) = (left, right) else {
            return;
        };
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let gate = PortId::CombinedGate;
        let mut edge = self.gate.next(inputs, gate, 0, frames);
        let mut at = 0;
        if self.fresh && kit::connected(inputs, gate) {
            // Silent until the first note.
            at = edge.map_or(frames, |(i, _)| i);
        }
        left[..at].fill(0.0);
        right[..at].fill(0.0);
        if at == frames {
            return;
        }

        let start = at;
        self.hz[..frames].copy_from_slice(self.pitch.fill(inputs, frames));
        self.morphs[..frames].copy_from_slice(self.morph.fill(inputs, frames));
        self.detunes[..frames].copy_from_slice(self.detune.fill(inputs, frames));
        self.motions[..frames].copy_from_slice(self.motion.fill(inputs, frames));
        for side in &mut self.sides {
            side[..frames].fill(0.0);
        }
        while at < frames {
            if let Some((i, kind)) = edge.filter(|(i, _)| *i == at) {
                if kind == Edge::On {
                    self.strike(inputs, i);
                }
                edge = self.gate.next(inputs, gate, i + 1, frames);
            }
            if self.until_tick == 0 {
                self.until_tick = self.tick;
                self.control(at);
            }
            let end = (at + self.until_tick).min(edge.map_or(frames, |(i, _)| i));
            self.until_tick -= end - at;
            self.play(at, end);
            let velocities = &mut self.velocities[at..end];
            if (self.velocity_target - self.velocity).abs() < 1e-5 {
                velocities.fill(self.velocity);
            } else {
                for velocity in velocities {
                    self.velocity += self.velocity_coef * (self.velocity_target - self.velocity);
                    *velocity = self.velocity;
                }
            }
            at = end;
        }

        let width = &self.width.fill(inputs, frames)[start..];
        let gain = &self.gain.fill(inputs, frames)[start..];
        let velocities = &self.velocities[start..frames];
        let [a, b] = &self.sides;
        let (a, b) = (&a[start..frames], &b[start..frames]);
        let (left, right) = (&mut left[start..], &mut right[start..]);
        for i in 0..a.len() {
            // Each side takes some of the other, by angle: the two have nothing in
            // common, so the power stays.
            let turn = 0.125 * (1.0 - width[i]);
            let (own, other) = (sin_cycle(turn + 0.25), sin_cycle(turn));
            let gain = gain[i] * velocities[i];
            left[i] = gain * (own * a[i] + other * b[i]);
            right[i] = gain * (own * b[i] + other * a[i]);
        }
    }

    fn is_endless(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.scatter();
        self.gate.reset();
        self.until_tick = 0;
        self.fade = 1.0;
        self.fresh = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;

    /// A pad and what goes into it, by the frame.
    struct Rig {
        module: SpectralPad,
        rate: f32,
        clock: usize,
        hz: Box<dyn Fn(f32) -> f32>,
        gate: fn(f32) -> f32,
    }

    impl Rig {
        /// One layer that does not move, at full gain, and `settings`.
        fn new(rate: f32, hz: f32, settings: &[(&str, f32)]) -> Rig {
            let ctx = Context {
                sample_rate: rate,
                block_size: BLOCK,
                seed: 5,
            };
            let mut rig = Rig {
                module: SpectralPad::new(&ctx),
                rate,
                clock: 0,
                hz: Box::new(move |_| hz),
                gate: |_| 1.0,
            };
            for (index, p) in SpectralPad::SPEC.params.iter().enumerate().skip(1) {
                rig.module.set_param(index, p.default as f32);
            }
            let still = [
                ("velocity", 0.0),
                ("gain", 1.0),
                ("layers", 1.0),
                ("motion", 0.0),
            ];
            still.iter().chain(settings).for_each(|s| rig.set(*s));
            rig.module.prepare();
            rig
        }

        fn set(&mut self, (key, value): (&str, f32)) {
            let index = SpectralPad::SPEC.param_index(key).expect("a setting");
            self.module.set_param(index, value);
        }

        fn play(&mut self, frames: usize) -> [Vec<f32>; 2] {
            let mut out = [vec![], vec![]];
            for _ in 0..frames.div_ceil(BLOCK) {
                let start = self.clock;
                self.clock += BLOCK;
                let time = |i: usize| (start + i) as f32 / self.rate;
                let hz: Vec<f32> = (0..BLOCK).map(|i| (self.hz)(time(i))).collect();
                let gate: Vec<f32> = (0..BLOCK).map(|i| (self.gate)(time(i))).collect();
                let source = |buffer| {
                    [ModulationSource {
                        buffer,
                        amount: 1.0,
                        mod_type: ModulationType::Additive,
                        transformation: ModulationTransformation::None,
                    }]
                };
                let (pitch, gate) = (source(&hz[..]), source(&gate[..]));
                let mut inputs = Inputs::new();
                inputs.insert(PortId::GlobalFrequency, &pitch);
                inputs.insert(PortId::CombinedGate, &gate);
                let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut l);
                outputs.insert(PortId::AudioOutput1, &mut r);
                self.module.render(&inputs, &mut outputs, BLOCK);
                out[0].extend(l);
                out[1].extend(r);
            }
            out
        }
    }

    fn sound(name: &str) -> f32 {
        let at = SOUND_NAMES.iter().position(|n| *n == name);
        at.expect("a sound") as f32
    }

    /// The power of each bin through a Blackman-Harris window (side lobes under
    /// -92 dB), so that a sine of amplitude 1 has 1 at its peak.
    fn spectrum(x: &[f32]) -> Vec<f64> {
        let window = |i: usize| {
            let t = TAU * i as f64 / x.len() as f64;
            0.358_75 - 0.488_29 * t.cos() + 0.141_28 * (2.0 * t).cos() - 0.011_68 * (3.0 * t).cos()
        };
        let windowed = x.iter().enumerate().map(|(i, x)| *x as f64 * window(i));
        let mut bins: Vec<_> = windowed.map(|x| Complex::new(x, 0.0)).collect();
        FftPlanner::new()
            .plan_fft_forward(bins.len())
            .process(&mut bins);
        let peak = 0.358_75 * 0.5 * x.len() as f64;
        let half = &bins[..x.len() / 2];
        half.iter().map(|c| c.norm_sqr() / (peak * peak)).collect()
    }

    /// The power between two pitches.
    fn power(lines: &[f64], rate: f32, from: f64, to: f64) -> f64 {
        let bins = 2.0 * lines.len() as f64 / rate as f64;
        let range = (from * bins) as usize..((to * bins) as usize).min(lines.len());
        lines[range].iter().sum::<f64>().max(1e-20)
    }

    fn db(power: f64) -> f64 {
        10.0 * power.log10()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// The levels of tenths of a second, in dB against 0.3.
    fn levels(x: &[f32]) -> Vec<f32> {
        let level = |x: &[f32]| 20.0 * (rms(x) / 0.3).max(1e-6).log10();
        x.chunks_exact(4_800).map(level).collect()
    }

    fn deviation(x: &[f32]) -> f32 {
        let mean = x.iter().sum::<f32>() / x.len() as f32;
        let off: Vec<f32> = x.iter().map(|x| x - mean).collect();
        rms(&off)
    }

    #[test]
    fn the_pitch_is_the_notes_in_every_zone_and_at_every_rate() {
        let settings = [("sound", sound("Hollow")), ("bandwidth", 0.1)];
        for (rate, notes) in [
            (44_100.0, &[33.0f32, 440.0][..]),
            (48_000.0, &[70.0, 98.0, 247.0, 311.1, 987.8, 4_186.0]),
            (96_000.0, &[61.7, 1_568.0]),
        ] {
            for hz in notes {
                let [x, _] = Rig::new(rate, *hz, &settings).play(1 << 17);
                let lines = spectrum(&x);
                // The middle of the first partial's hill.
                let bins = x.len() as f64 / rate as f64;
                let near = |part: f64| (*hz as f64 * part * bins) as usize;
                let range = near(0.9)..near(1.1);
                let sum: f64 = lines[range.clone()].iter().sum();
                let middle = range.map(|i| i as f64 * lines[i]).sum::<f64>() / sum;
                let cents = 1200.0 * (middle / bins / *hz as f64).log2();
                assert!(cents.abs() < 0.8, "{hz} Hz at {rate}: {cents:.2} cents");
            }
        }
    }

    /// How strong the partials of a note are, in dB against the strongest.
    fn partials_of(rig: &mut Rig, hz: f64, count: usize) -> Vec<f64> {
        let [x, _] = rig.play(1 << 17);
        let lines = spectrum(&x);
        let one = |n: usize| {
            power(
                &lines,
                rig.rate,
                hz * (n as f64 - 0.5),
                hz * (n as f64 + 0.5),
            )
        };
        let all: Vec<f64> = (1..=count).map(|n| db(one(n))).collect();
        let top = all.iter().fold(f64::MIN, |m, x| m.max(*x));
        all.iter().map(|x| x - top).collect()
    }

    #[test]
    fn a_vowel_stays_where_the_mouth_puts_it() {
        for (name, vowel) in [("Choir aah", &AAH), ("Choir ooh", &OOH)] {
            // Two notes that share a zone's table hear it a little shifted; these
            // are in the middle of theirs.
            for zone in [4, 8, 10, 13] {
                let hz = LOWEST_HZ * 2f64.powf(zone as f64 / 3.0);
                let settings = [("sound", sound(name))];
                let mut rig = Rig::new(RATE, hz as f32, &settings);
                let count = (3_000.0 / hz) as usize;
                let heard = partials_of(&mut rig, hz, count);
                let expected: Vec<f64> = (1..=count)
                    .map(|n| 20.0 * choir(vowel, hz, n as f64 * hz).log10())
                    .collect();
                let top = expected.iter().fold(f64::MIN, |m, x| m.max(*x));
                for (n, (heard, expected)) in heard.iter().zip(&expected).enumerate() {
                    let expected = expected - top;
                    assert!(
                        (heard - expected).abs() < 2.0 || expected < -30.0,
                        "{name} at {hz:.0} Hz, partial {}: {heard:.1} for {expected:.1} dB",
                        n + 1
                    );
                }
            }
        }
        // The strongest part of an aah is around 700 Hz whether a bass or an alto
        // sings it, and an octave up if it is told to.
        let first_formant = |hz: f64, shift: f32| {
            let settings = [("sound", sound("Choir aah")), ("formant", shift)];
            let heard = partials_of(&mut Rig::new(RATE, hz as f32, &settings), hz, 14);
            let top = heard.iter().position(|x| *x == 0.0).unwrap() + 1;
            top as f64 * hz
        };
        for hz in [98.0, 165.0, 247.0, 330.0] {
            let at = first_formant(hz, 0.0);
            assert!((480.0..900.0).contains(&at), "{hz}: {at}");
        }
        let at = first_formant(110.0, 12.0);
        assert!((1_000.0..1_500.0).contains(&at), "{at}");
    }

    #[test]
    fn a_saw_falls_six_decibels_an_octave_to_the_top() {
        // What reading between the samples takes off the highs is made up for.
        let settings = [("sound", sound("Saw"))];
        for rate in [44_100.0, 96_000.0] {
            let heard = partials_of(&mut Rig::new(rate, 220.0, &settings), 220.0, 80);
            // Hills that overlap add up to a little more or less; twenty of them
            // do not.
            for (group, heard) in heard.chunks(20).enumerate() {
                let slope = |i: usize| -20.0 * ((20 * group + i) as f64 + 1.0).log10();
                let off = heard.iter().enumerate().map(|(i, x)| x - slope(i));
                let off = off.sum::<f64>() / heard.len() as f64;
                assert!(off.abs() < 0.8, "partials {group} at {rate}: {off:.2} dB");
            }
        }
    }

    #[test]
    fn the_sounds_are_not_alike() {
        // Octave bands from 125 Hz of each at A3.
        let bands: Vec<Vec<f64>> = (0..SOUNDS.len())
            .map(|i| {
                let [x, _] = Rig::new(RATE, 220.0, &[("sound", i as f32)]).play(1 << 16);
                let lines = spectrum(&x);
                let third = |b: i32| 180.0 * 2f64.powf(b as f64 / 2.0);
                let level = |b| db(power(&lines, RATE, third(b), third(b + 1))).max(-60.0);
                (0..12).map(level).collect()
            })
            .collect();
        for i in 0..bands.len() {
            for j in 0..i {
                let apart = bands[i].iter().zip(&bands[j]);
                let apart: f64 = apart.map(|(a, b)| (a - b).powi(2)).sum();
                let apart = (apart / 12.0).sqrt();
                let names = (SOUND_NAMES[i], SOUND_NAMES[j]);
                assert!(apart > 2.5, "{names:?} are {apart:.1} dB apart");
            }
        }
    }

    #[test]
    fn a_partial_is_as_wide_as_the_bandwidth_says() {
        for (width, factor) in [(0.5f32, 0.5f64), (1.0, 1.0), (4.0, 4.0)] {
            let settings = [("sound", sound("Saw")), ("bandwidth", width)];
            let [x, _] = Rig::new(RATE, 440.0, &settings).play(1 << 17);
            let lines = spectrum(&x);
            let bins = x.len() as f64 / RATE as f64;
            let range = (4.5 * 440.0 * bins) as usize..(5.5 * 440.0 * bins) as usize;
            let sum: f64 = lines[range.clone()].iter().sum();
            let off = |i: usize| 1200.0 * (i as f64 / bins / 2_200.0).log2();
            let square: f64 = range.map(|i| off(i).powi(2) * lines[i]).sum();
            // The spread is where a hill's height is down to 1/e: its power's
            // deviation is half of that.
            let heard = (square / sum).sqrt();
            let expected = 18.0 * factor / 2.0;
            let error = heard / expected;
            assert!((0.8..1.25).contains(&error), "{heard:.1} for {expected:.1}");
        }
    }

    #[test]
    fn the_level_is_even_and_steady() {
        for name in 0..SOUNDS.len() {
            for hz in [32.7, 130.8, 392.0, 1_046.5, 2_093.0] {
                let mut rig = Rig::new(RATE, hz, &[("sound", name as f32)]);
                let sides = rig.play(120_000);
                rig.set(("layers", 2.0));
                rig.set(("motion", 0.3));
                let layered = rig.play(120_000);
                // Partials that swell, each in its turn, are meant to be heard.
                let alone = if SOUNDS[name].swell > 0.0 { 3.2 } else { 2.4 };
                for (x, loudest, wander) in [
                    (&sides[0], 2.8, alone),
                    (&sides[1], 2.8, alone),
                    (&layered[0], 4.2, 3.5),
                ] {
                    let levels = levels(x);
                    let top = levels.iter().fold(-99.0f32, |m, x| m.max(*x));
                    let moves = deviation(&levels);
                    let peak = x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                    assert!(
                        (-2.0..loudest).contains(&top) && moves < wander && peak < 1.5,
                        "{} at {hz} Hz: {top:.1} dB, moves {moves:.1}, peak {peak:.2}",
                        SOUND_NAMES[name]
                    );
                }
            }
        }
    }

    #[test]
    fn a_morph_goes_through_the_middle_of_the_two_sounds() {
        let hz = 146.8;
        let play = |from: &str, morph: f32| {
            let to = sound("Choir aah") + 1.0;
            let settings = [("sound", sound(from)), ("morph_to", to), ("morph", morph)];
            let mut rig = Rig::new(RATE, hz as f32, &settings);
            let heard = partials_of(&mut rig, hz, 16);
            let level = rms(&rig.play(48_000)[0]);
            (heard, 20.0 * (level / 0.27).log10())
        };
        let (start, _) = play("Choir ooh", 0.0);
        let (middle, level) = play("Choir ooh", 0.5);
        let (end, _) = play("Choir ooh", 1.0);
        let (aah, _) = play("Choir aah", 0.0);
        assert!(level.abs() < 1.6, "the middle is not hollow: {level:.1} dB");
        for n in 0..16 {
            let off = (end[n] - aah[n]).abs();
            assert!(off < 0.1, "partial {n}: at the end {off:.2} dB off");
            // Both have the same phases, so the partials add up and none drops
            // out, as they would in a crossfade.
            let sum = 0.5 * (10f64.powf(start[n] / 20.0) + 10f64.powf(end[n] / 20.0));
            let off = middle[n] - 20.0 * sum.log10();
            assert!((-3.0..6.0).contains(&off), "partial {n}: {off:.1} dB off");
        }
    }

    #[test]
    fn voices_share_their_tables_and_a_variation_is_always_the_same() {
        let table = |variation: f32| {
            let mut rig = Rig::new(RATE, 220.0, &[("variation", variation)]);
            rig.module.bank.take().expect("a bank").first
        };
        let (a, b, other) = (table(7.0), table(7.0), table(8.0));
        assert!(Arc::ptr_eq(&a, &b));
        let bytes = |t: &Table| t.zones.iter().map(|z| 2 * z.samples.len()).sum::<usize>();
        assert!(bytes(&a) < 4_500_000);
        let first = a.zones[9].samples.to_vec();
        assert_ne!(first, other.zones[9].samples.to_vec());
        // Built anew once nobody holds them.
        drop((a, b));
        assert_eq!(first, table(7.0).zones[9].samples.to_vec());
    }

    #[test]
    fn nothing_is_heard_beside_the_partials() {
        // Lines as narrow as they get, on none of each other's images.
        let ratios = [0.5, 1.0, 2.0, 3.0, 4.17, 5.43, 6.8, 8.22, 9.76, 11.4];
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for hz in [130.8, 466.2, 1_318.5, 2_349.3] {
                let settings = [("sound", sound("Bell")), ("bandwidth", 0.1)];
                let [x, _] = Rig::new(rate, hz, &settings).play(1 << 16);
                let mut lines = spectrum(&x);
                let all = lines.iter().fold(0.0f64, |m, x| m.max(*x));
                let bins = x.len() as f64 / rate as f64;
                for ratio in ratios {
                    let at = ratio * hz as f64 * bins;
                    let wide = 16.0 + 0.01 * at;
                    let end = ((at + wide) as usize).min(lines.len());
                    let from = ((at - wide) as usize).min(end);
                    lines[from..end].fill(0.0);
                }
                let top = (20_000.0 * bins) as usize;
                let stray = lines[20..top].iter().fold(0.0f64, |m, x| m.max(*x));
                let stray = db(stray / all);
                assert!(stray < -74.0, "{hz} Hz at {rate}: {stray:.1} dB");
            }
        }
    }

    /// A headset with its microphone on runs at 16 kHz.
    #[test]
    fn nothing_folds_back_on_a_slow_device() {
        let hz = 466.2;
        for rate in [16_000.0, 24_000.0] {
            let settings = [("sound", sound("Saw")), ("bandwidth", 0.1), ("tilt", 6.0)];
            let [x, _] = Rig::new(rate, hz, &settings).play(1 << 15);
            let mut lines = spectrum(&x);
            let all = lines.iter().fold(0.0f64, |m, x| m.max(*x));
            let line = hz as f64 * x.len() as f64 / rate as f64;
            for n in 1..(0.5 * rate / hz) as usize + 1 {
                let at = n as f64 * line;
                let wide = 16.0 + 0.01 * at;
                let end = ((at + wide) as usize).min(lines.len());
                lines[(at - wide) as usize..end].fill(0.0);
            }
            let stray = lines[20..].iter().fold(0.0f64, |m, x| m.max(*x));
            let stray = db(stray / all);
            assert!(stray < -70.0, "at {rate}: {stray:.1} dB");
        }
    }

    #[test]
    fn a_glide_through_the_zones_is_smooth() {
        let settings = [("sound", sound("Hollow")), ("bandwidth", 0.3)];
        let mut rig = Rig::new(RATE, 0.0, &settings);
        // Two octaves in two seconds.
        rig.hz = Box::new(|t| 196.0 * 2f32.powf((t - 0.5).max(0.0).min(2.0)));
        let [x, _] = rig.play(144_000);
        assert!(rig.module.decks[0].zone >= zone_of(196.0) + 5);
        let levels = levels(&x);
        assert!(levels.iter().all(|x| x.abs() < 3.5), "{levels:?}");
        // A click is a turn sharper than the wave has.
        let turn = |x: &[f32]| {
            let turns = x.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs());
            turns.fold(0.0f32, f32::max)
        };
        let end = turn(&x[125_000..]);
        assert!(turn(&x[..120_000]) < 1.5 * end);
        // A vibrato stays in one zone.
        let mut rig = Rig::new(RATE, 0.0, &settings);
        let edge = LOWEST_HZ as f32 * 2f32.powf(8.5 / 3.0);
        rig.hz = Box::new(move |t| edge * 2f32.powf(0.03 * (t * 35.0).sin()));
        rig.play(4_800);
        let zone = rig.module.decks[0].zone;
        for _ in 0..200 {
            rig.play(BLOCK);
            assert!(rig.module.decks[0].zone == zone && rig.module.fade == 1.0);
        }
    }

    #[test]
    fn a_new_note_goes_on_from_the_last() {
        let play = |gate| {
            let mut rig = Rig::new(RATE, 220.0, &[("layers", 3.0), ("motion", 1.0)]);
            rig.gate = gate;
            rig.play(48_000)
        };
        let held = play(|_| 1.0);
        let struck = play(|t| ((t / 0.13).fract() < 0.97) as u32 as f32);
        let apart = held[0].iter().zip(&struck[0]).map(|(a, b)| (a - b).abs());
        let apart = apart.fold(0.0, f32::max);
        assert!(apart < 1e-3, "{apart}");
        // Before the first note there is nothing.
        let [late, _] = play(|t| (t > 0.5) as u32 as f32);
        assert!(late[..24_000].iter().all(|x| *x == 0.0));
        assert!(rms(&late[24_100..]) > 0.1);
    }

    #[test]
    fn the_sides_are_wide_and_their_sum_keeps_the_bass() {
        let alike = |hz: f32, settings: &[(&str, f32)]| {
            let [l, r] = Rig::new(RATE, hz, settings).play(144_000);
            let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
            dot(&l, &r) / (dot(&l, &l) * dot(&r, &r)).sqrt()
        };
        let strings = alike(330.0, &[]);
        assert!(strings.abs() < 0.35, "{strings}");
        for name in ["Glass", "Organ", "Bell"] {
            for hz in [32.7, 49.0, 65.4] {
                let sum = alike(hz, &[("sound", sound(name))]);
                assert!(sum > -0.25, "{name} at {hz} Hz cancels: {sum}");
            }
        }
        assert!(alike(330.0, &[("width", 0.0)]) > 0.999, "no width is mono");
    }
}
