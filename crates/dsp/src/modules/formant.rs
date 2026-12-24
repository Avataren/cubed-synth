//! The resonances of a throat or of an instrument's body, around a voice's sound.
//!
//! They stay where they are while the note moves: that is what makes a vowel a
//! vowel on every pitch, and a violin a box of wood rather than a string. As the
//! note moves its partials climb and fall over them, so a vibrato of pitch turns
//! into one of colour, each partial on its own.
//!
//! *A vowel* is five formants. The lowest is a low-pass with a peak, as in a
//! real throat, which passes what is below its first resonance; with band-passes
//! alone low notes would lose their ground. The others are band-passes whose
//! signs alternate, so that they fill the gaps between them and leave no holes. A
//! singer whose note climbs above the first formant opens the mouth until the
//! formant is on the note, and so does this.
//!
//! *A body* leaves the sound as it is and lifts or lowers it at its own modes: a
//! few strong ones of air and wood that players know by name, then a crowd too
//! dense to name, then a slope down.

use std::sync::OnceLock;

use cubed_simd::f32x4;

use super::kit::{self, exp2, sin_cycle, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const MODEL: usize = 1;
const VOWEL: usize = 2;
const VOICE: usize = 3;
const SHIFT: usize = 4;
const RESONANCE: usize = 5;
const BREATH: usize = 6;
const VARIATION: usize = 7;
const WIDTH: usize = 8;
const MIX: usize = 9;
const GAIN: usize = 10;

const LANES: usize = 8;
/// The most resonances a model has.
const BANDS: usize = 24;
/// Frames between two looks at the controls.
const GRID: usize = 16;

const MODELS: &[&str] = &[
    "Vowel",
    "Violin",
    "Viola",
    "Cello",
    "Double bass",
    "Guitar",
    "Piano",
    "Banjo",
    "Trumpet",
    "Horn",
    "Trombone",
    "Harmon mute",
    "Oboe",
    "Bassoon",
    "Clarinet",
    "Telephone",
    "Wooden box",
];

const VOWELS: usize = 5;
const FORMANTS: usize = 5;

/// A vowel of a voice: its formants' frequencies in Hz, levels in dB and widths
/// in Hz.
type Vowel = [[f32; FORMANTS]; 3];

/// The table of the Csound manual (after Bennett and Rodet), in the order in
/// which the mouth moves: ee, eh, ah, oh, oo. The second formant falls all the
/// way along it, so a sweep has no turns.
const VOICES: [[Vowel; VOWELS]; 4] = [
    // Bass
    [
        [
            [250.0, 1750.0, 2600.0, 3050.0, 3340.0],
            [0.0, -30.0, -16.0, -22.0, -28.0],
            [60.0, 90.0, 100.0, 120.0, 120.0],
        ],
        [
            [400.0, 1620.0, 2400.0, 2800.0, 3100.0],
            [0.0, -12.0, -9.0, -12.0, -18.0],
            [40.0, 80.0, 100.0, 120.0, 120.0],
        ],
        [
            [600.0, 1040.0, 2250.0, 2450.0, 2750.0],
            [0.0, -7.0, -9.0, -9.0, -20.0],
            [60.0, 70.0, 110.0, 120.0, 130.0],
        ],
        [
            [400.0, 750.0, 2400.0, 2600.0, 2900.0],
            [0.0, -11.0, -21.0, -20.0, -40.0],
            [40.0, 80.0, 100.0, 120.0, 120.0],
        ],
        [
            [350.0, 600.0, 2400.0, 2675.0, 2950.0],
            [0.0, -20.0, -32.0, -28.0, -36.0],
            [40.0, 80.0, 100.0, 120.0, 120.0],
        ],
    ],
    // Tenor
    [
        [
            [290.0, 1870.0, 2800.0, 3250.0, 3540.0],
            [0.0, -15.0, -18.0, -20.0, -30.0],
            [40.0, 90.0, 100.0, 120.0, 120.0],
        ],
        [
            [400.0, 1700.0, 2600.0, 3200.0, 3580.0],
            [0.0, -14.0, -12.0, -14.0, -20.0],
            [70.0, 80.0, 100.0, 120.0, 120.0],
        ],
        [
            [650.0, 1080.0, 2650.0, 2900.0, 3250.0],
            [0.0, -6.0, -7.0, -8.0, -22.0],
            [80.0, 90.0, 120.0, 130.0, 140.0],
        ],
        [
            [400.0, 800.0, 2600.0, 2800.0, 3000.0],
            [0.0, -10.0, -12.0, -12.0, -26.0],
            [70.0, 80.0, 100.0, 130.0, 135.0],
        ],
        [
            [350.0, 600.0, 2700.0, 2900.0, 3300.0],
            [0.0, -20.0, -17.0, -14.0, -26.0],
            [40.0, 60.0, 100.0, 120.0, 120.0],
        ],
    ],
    // Alto
    [
        [
            [350.0, 1700.0, 2700.0, 3700.0, 4950.0],
            [0.0, -20.0, -30.0, -36.0, -60.0],
            [50.0, 100.0, 120.0, 150.0, 200.0],
        ],
        [
            [400.0, 1600.0, 2700.0, 3300.0, 4950.0],
            [0.0, -24.0, -30.0, -35.0, -60.0],
            [60.0, 80.0, 120.0, 150.0, 200.0],
        ],
        [
            [800.0, 1150.0, 2800.0, 3500.0, 4950.0],
            [0.0, -4.0, -20.0, -36.0, -60.0],
            [80.0, 90.0, 120.0, 130.0, 140.0],
        ],
        [
            [450.0, 800.0, 2830.0, 3500.0, 4950.0],
            [0.0, -9.0, -16.0, -28.0, -55.0],
            [70.0, 80.0, 100.0, 130.0, 135.0],
        ],
        [
            [325.0, 700.0, 2530.0, 3500.0, 4950.0],
            [0.0, -12.0, -30.0, -40.0, -64.0],
            [50.0, 60.0, 170.0, 180.0, 200.0],
        ],
    ],
    // Soprano
    [
        [
            [270.0, 2140.0, 2950.0, 3900.0, 4950.0],
            [0.0, -12.0, -26.0, -26.0, -44.0],
            [60.0, 90.0, 100.0, 120.0, 120.0],
        ],
        [
            [350.0, 2000.0, 2800.0, 3600.0, 4950.0],
            [0.0, -20.0, -15.0, -40.0, -56.0],
            [60.0, 100.0, 120.0, 150.0, 200.0],
        ],
        [
            [800.0, 1150.0, 2900.0, 3900.0, 4950.0],
            [0.0, -6.0, -32.0, -20.0, -50.0],
            [80.0, 90.0, 120.0, 130.0, 140.0],
        ],
        [
            [450.0, 800.0, 2830.0, 3800.0, 4950.0],
            [0.0, -11.0, -22.0, -22.0, -50.0],
            [40.0, 80.0, 100.0, 120.0, 120.0],
        ],
        [
            [325.0, 700.0, 2700.0, 3800.0, 4950.0],
            [0.0, -16.0, -35.0, -40.0, -60.0],
            [50.0, 60.0, 170.0, 180.0, 200.0],
        ],
    ],
];

/// [`VOICES`] in octaves (of Hz, and of gain), in which the vowels are mixed:
/// half way between two pitches is their mean in music, not in Hz.
fn voices() -> &'static [[Vowel; VOWELS]; 4] {
    static OCTAVES: OnceLock<[[Vowel; VOWELS]; 4]> = OnceLock::new();
    OCTAVES.get_or_init(|| {
        VOICES.map(|voice| {
            voice.map(|[hz, db, width]| {
                [
                    hz.map(f32::log2),
                    db.map(|db| db / 6.020_6),
                    width.map(f32::log2),
                ]
            })
        })
    })
}

/// A resonance of a body: Hz, how sharp it is, and how far it lifts (or lowers)
/// the sound there, in dB.
type Row = (f64, f64, f64);

/// A body: its resonances with the slopes below and above them.
struct Body {
    hz: [f32; BANDS],
    /// One over the sharpness.
    width: [f32; BANDS],
    /// What the resonance adds at its peak, as a part of the sound.
    lift: [f32; BANDS],
    /// Below this the body is too small to move the air, above that too heavy to
    /// move itself.
    low: f32,
    high: f32,
    /// How far to the right each is heard (left, if below 0) at full width.
    lean: [f32; BANDS],
    /// Sets it as loud as the sound without it, on the left and on the right at
    /// full width.
    level: [f32; 2],
}

impl Body {
    fn new(lowest: f64, low: f64, high: f64, rows: &[Row]) -> Body {
        let rows = &rows[..rows.len().min(BANDS)];
        let mut body = Body {
            hz: [1_000.0; BANDS],
            width: [1.0; BANDS],
            lift: [0.0; BANDS],
            lean: [0.0; BANDS],
            low: low as f32,
            high: high as f32,
            level: [1.0; 2],
        };
        for (k, (hz, sharp, db)) in rows.iter().enumerate() {
            body.hz[k] = *hz as f32;
            body.width[k] = (1.0 / sharp) as f32;
            body.lift[k] = (10f64.powf(db / 20.0) - 1.0) as f32;
            // Low sound leaves a body all around, high sound in beams.
            let beam = (0.4 * (hz / 250.0).log2()).max(0.0).min(0.9);
            body.lean[k] = (beam * [-1.0, 0.7, 1.0, -0.8][k % 4]) as f32;
        }
        // Sawtooth notes over the instrument's lower two octaves, in and out.
        let (mut with, mut without) = ([0.0; 2], 0.0);
        for note in 0..25 {
            let hz = lowest * 2f64.powf(note as f64 / 12.0);
            for partial in 1..40 {
                let (f, power) = (hz * partial as f64, 1.0 / (partial * partial) as f64);
                if f < 12_000.0 {
                    for (with, side) in with.iter_mut().zip([-1.0, 1.0]) {
                        *with += power * body.response(f, side).powi(2);
                    }
                    without += power;
                }
            }
        }
        body.level = with.map(|with| (without / with).sqrt() as f32);
        body
    }

    /// The body's gain at `f` Hz as heard on the left (`side` -1), in the middle
    /// or on the right (1).
    fn response(&self, f: f64, side: f64) -> f64 {
        // Complex sums by hand: (re, im).
        let (mut re, mut im) = (1.0, 0.0);
        for k in 0..BANDS {
            // A band-pass with a peak of 1: 1 / (1 + j (f/F - F/f) / width).
            let x = f / self.hz[k] as f64;
            let off = (x - 1.0 / x) / self.width[k] as f64;
            let lift = self.lift[k] as f64 * (1.0 + side * self.lean[k] as f64);
            let size = lift / (1.0 + off * off);
            re += size;
            im -= size * off;
        }
        let slope = |x: f64| 1.0 / (1.0 + x.powi(4)).sqrt();
        re.hypot(im) * slope(self.low as f64 / f) * slope(f / self.high as f64)
    }
}

/// `count` modes from `from` to `to` Hz with nothing regular about them, lifting
/// and lowering in turns: what a sheet of wood does above the modes one can name.
fn crowd(from: f64, to: f64, count: usize, sharp: f64, db: f64) -> Vec<Row> {
    (0..count)
        .map(|i| {
            // The golden ratio scatters without ever lining up.
            let scatter = ((i as f64 + 1.0) * 0.618_034).fract() - 0.5;
            let at = (i as f64 + 0.5 + 0.7 * scatter) / count as f64;
            let sign = if i % 2 == 0 { 1.0 } else { -1.2 };
            (
                from * (to / from).powf(at),
                sharp,
                sign * db * (1.0 + scatter),
            )
        })
        .collect()
}

/// The bodies of [`MODELS`] after the first, built once for all voices.
fn bodies() -> &'static [Body] {
    static BODIES: OnceLock<Vec<Body>> = OnceLock::new();
    BODIES.get_or_init(|| {
        let body = |lowest: f64, low: f64, high: f64, named: &[Row], rest: Vec<Row>| {
            let rows: Vec<Row> = named.iter().copied().chain(rest).collect();
            Body::new(lowest, low, high, &rows)
        };
        // The violin's air (A0), the two modes of its box (B1- and B1+), the dip
        // before the hill its bridge makes. The larger ones are not the violin
        // scaled by their size: their makers cheat, and their modes lie higher.
        vec![
            body(
                196.0,
                215.0,
                5_200.0,
                &[
                    (278.0, 11.0, 6.5),
                    (405.0, 22.0, 2.0),
                    (462.0, 24.0, 6.5),
                    (548.0, 24.0, 7.0),
                    (1_350.0, 2.2, -4.0),
                    (2_600.0, 1.6, 6.0),
                ],
                crowd(640.0, 5_000.0, 18, 16.0, 4.5),
            ),
            body(
                131.0,
                150.0,
                4_300.0,
                &[
                    (222.0, 11.0, 6.0),
                    (300.0, 20.0, 2.0),
                    (352.0, 22.0, 6.0),
                    (425.0, 22.0, 6.5),
                    (1_100.0, 2.2, -3.0),
                    (1_950.0, 1.6, 5.0),
                ],
                crowd(500.0, 4_200.0, 18, 15.0, 4.5),
            ),
            body(
                65.0,
                66.0,
                3_300.0,
                &[
                    (102.0, 10.0, 5.5),
                    (148.0, 18.0, 4.0),
                    (178.0, 18.0, 6.0),
                    (215.0, 18.0, 4.5),
                    (620.0, 2.0, -3.0),
                    (1_350.0, 1.6, 4.5),
                ],
                crowd(270.0, 3_400.0, 18, 14.0, 4.5),
            ),
            body(
                41.0,
                42.0,
                2_200.0,
                &[
                    (62.0, 9.0, 5.0),
                    (102.0, 16.0, 5.5),
                    (128.0, 16.0, 4.5),
                    (420.0, 2.0, -2.5),
                    (800.0, 1.6, 4.0),
                ],
                crowd(165.0, 2_300.0, 19, 12.0, 4.0),
            ),
            // Air and top swing together at 100 Hz and against each other at 200,
            // with a gap between; then the top in two and in three.
            body(
                82.0,
                72.0,
                4_800.0,
                &[
                    (102.0, 13.0, 7.0),
                    (142.0, 8.0, -4.0),
                    (198.0, 16.0, 7.0),
                    (232.0, 18.0, 3.0),
                    (278.0, 24.0, 3.0),
                    (378.0, 22.0, 5.0),
                    (436.0, 24.0, 4.0),
                ],
                crowd(500.0, 4_600.0, 17, 18.0, 4.0),
            ),
            // A soundboard: hundreds of modes, none of them to be noticed.
            body(
                41.0,
                42.0,
                6_500.0,
                &[(95.0, 2.0, 2.0), (1_900.0, 1.2, 1.5)],
                crowd(58.0, 3_600.0, 22, 9.0, 3.2),
            ),
            // A skin with a rim: a bark in the middle and little below.
            body(
                147.0,
                190.0,
                5_800.0,
                &[
                    (330.0, 7.0, 6.0),
                    (610.0, 5.0, 5.0),
                    (950.0, 3.0, 3.5),
                    (2_900.0, 1.8, 4.0),
                ],
                crowd(400.0, 5_000.0, 16, 10.0, 4.0),
            ),
            // The brass and the reeds: their formants after Meyer.
            body(
                165.0,
                140.0,
                8_000.0,
                &[(1_250.0, 1.3, 5.0), (2_500.0, 2.2, 3.5), (650.0, 2.0, -1.5)],
                Vec::new(),
            ),
            body(
                62.0,
                55.0,
                2_200.0,
                &[(370.0, 1.5, 5.5), (760.0, 2.5, 2.0), (1_250.0, 2.5, 1.5)],
                Vec::new(),
            ),
            body(
                82.0,
                60.0,
                4_500.0,
                &[(560.0, 1.4, 5.0), (1_550.0, 2.0, 3.0), (2_400.0, 2.5, 2.0)],
                Vec::new(),
            ),
            // What comes out past the cork's seal and the small hole: the buzz.
            body(
                165.0,
                1_100.0,
                7_500.0,
                &[
                    (1_650.0, 3.0, 7.5),
                    (850.0, 2.0, -5.0),
                    (3_600.0, 3.0, 5.0),
                    (5_600.0, 4.0, 4.0),
                    (2_500.0, 3.0, -4.0),
                ],
                Vec::new(),
            ),
            body(
                233.0,
                220.0,
                7_500.0,
                &[
                    (1_120.0, 2.0, 6.5),
                    (1_850.0, 2.5, -3.0),
                    (2_750.0, 2.8, 5.0),
                    (4_500.0, 3.0, 1.5),
                ],
                Vec::new(),
            ),
            body(
                58.0,
                55.0,
                3_800.0,
                &[
                    (490.0, 2.0, 7.0),
                    (1_170.0, 2.6, 4.0),
                    (800.0, 3.0, -2.0),
                    (2_050.0, 3.0, 1.5),
                ],
                Vec::new(),
            ),
            body(
                147.0,
                120.0,
                7_000.0,
                &[(1_600.0, 1.6, 2.0), (3_300.0, 2.0, 3.5), (700.0, 1.8, -1.5)],
                Vec::new(),
            ),
            body(
                150.0,
                380.0,
                3_000.0,
                &[(950.0, 2.0, 3.0), (2_100.0, 2.5, 5.0), (300.0, 1.5, -5.0)],
                Vec::new(),
            ),
            body(
                130.0,
                130.0,
                5_000.0,
                &[
                    (185.0, 8.0, 6.5),
                    (330.0, 10.0, 5.0),
                    (505.0, 12.0, 5.0),
                    (720.0, 12.0, 4.0),
                ],
                crowd(850.0, 5_500.0, 14, 11.0, 4.5),
            ),
        ]
    })
}

type Bands = [f32; BANDS];

/// The settings of the resonances, trapezoidal state-variable filters side by
/// side, and what each side hears of them.
#[derive(Clone, Copy)]
struct Tract {
    /// The tangent of the half angle, and the damping (one over the sharpness).
    turn: Bands,
    damp: Bands,
    /// What the left and the right hear of the band-passes.
    band: [Bands; 2],
    /// And of the low-passes: the lowest formant is one.
    low: [Bands; 2],
    /// Of the sound itself.
    direct: [f32; 2],
    /// The tangents of a body's slopes, and how much of the sound goes through
    /// them: a vowel's does not.
    floor: f32,
    top: f32,
    sloped: f32,
}

impl Tract {
    const SILENT: Tract = Tract {
        turn: [0.1; BANDS],
        damp: [1.0; BANDS],
        band: [[0.0; BANDS]; 2],
        low: [[0.0; BANDS]; 2],
        direct: [0.0; 2],
        floor: 0.0,
        top: 1.0,
        sloped: 0.0,
    };

    /// Moves `part` of the way to `goal`; whether it is there.
    fn approach(&mut self, goal: &Tract, part: f32) -> bool {
        let mut far = 0.0f32;
        let mut step = |now: &mut f32, goal: f32| {
            let way = goal - *now;
            far = far.max(way.abs());
            *now += part * way;
        };
        for k in 0..BANDS {
            step(&mut self.turn[k], goal.turn[k]);
            step(&mut self.damp[k], goal.damp[k]);
            for side in 0..2 {
                step(&mut self.band[side][k], goal.band[side][k]);
                step(&mut self.low[side][k], goal.low[side][k]);
            }
        }

        for side in 0..2 {
            step(&mut self.direct[side], goal.direct[side]);
        }
        step(&mut self.floor, goal.floor);
        step(&mut self.top, goal.top);
        step(&mut self.sloped, goal.sloped);
        far < 1e-4
    }

    /// How many groups of eight filters are heard.
    fn groups(&self) -> usize {
        let heard = |k: &usize| {
            let gains = self.band.iter().chain(&self.low);
            gains.map(|gains| gains[*k].abs()).sum::<f32>() > 0.0
        };
        (0..BANDS).rev().find(heard).map_or(0, |k| k / LANES + 1)
    }
}

/// The filters' memories for one sound.
#[derive(Clone, Copy)]
struct Memory {
    a: Bands,
    b: Bands,
    /// Of the slopes: high-pass, low-pass.
    slopes: [[f32; 2]; 2],
}

impl Memory {
    const EMPTY: Memory = Memory {
        a: [0.0; BANDS],
        b: [0.0; BANDS],
        slopes: [[0.0; 2]; 2],
    };

    fn flush(&mut self) {
        kit::flush(&mut self.a);
        kit::flush(&mut self.b);
        self.slopes.iter_mut().for_each(|s| kit::flush(s));
    }
}

/// Filters run eight at a time, as two times four: enough to keep the processor
/// busy while each waits for its own last sample.
const HALVES: usize = LANES / 4;

#[inline(always)]
fn lanes(from: &Bands, group: usize) -> [f32x4; HALVES] {
    std::array::from_fn(|h| {
        let at = group * LANES + 4 * h;
        f32x4::from_array([from[at], from[at + 1], from[at + 2], from[at + 3]])
    })
}

#[inline(always)]
fn store(from: &[f32x4; HALVES], to: &mut Bands, group: usize) {
    for (h, from) in from.iter().enumerate() {
        let at = group * LANES + 4 * h;
        to[at..at + 4].copy_from_slice(from.as_array());
    }
}

/// The controls over a block, a value per frame.
struct Controls<'a> {
    note: Option<&'a [f32]>,
    vowel: &'a [f32],
    voice: &'a [f32],
    shift: &'a [f32],
    resonance: &'a [f32],
    breath: &'a [f32],
    width: &'a [f32],
}

/// The settings the resonances were last worked out for.
#[derive(Clone, Copy, PartialEq)]
struct Pose {
    model: usize,
    variation: f32,
    vowel: f32,
    voice: f32,
    shift: f32,
    resonance: f32,
    width: f32,
    /// The note, if there is one and it bears on the vowel.
    note: f32,
}

pub struct Formant {
    pitch: Pitch,
    vowel: Lane,
    voice: Lane,
    shift: Lane,
    resonance: Lane,
    breath: Lane,
    width: Lane,
    mix: Lane,
    gain: Lane,
    dry: [Vec<f32>; 2],
    wet: [Vec<f32>; 2],
    filter: Resonances,
}

/// The filters and what they are set to.
struct Resonances {
    sample_rate: f32,
    voices: &'static [[Vowel; VOWELS]; 4],
    bodies: &'static [Body],
    model: usize,
    variation: f32,
    /// This voice's own throat: its formants, in octaves off the table's.
    throat: [f32; FORMANTS],
    rng: Rng,

    pose: Option<Pose>,
    goal: Tract,
    /// Where the last look left them and where they will be at the next.
    from: Tract,
    to: Tract,
    moving: bool,
    /// How many groups of filters are heard, or will be.
    groups: usize,
    /// On the way to another model: not at once.
    switching: bool,
    /// Frames to the next look at the controls.
    until: usize,
    memory: [Memory; 2],

    /// How loud the sound is just now, for the breath, and how fast that rises
    /// and falls.
    loud: f32,
    rise: f32,
    fall: f32,
    /// White noise is spread thinner at a higher sample rate.
    hiss: f32,
}

impl VoiceModule for Formant {
    const SPEC: NodeSpec = NodeSpec::module(
        "formant",
        "Vowel or body",
        Category::Filter,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            audio_in(PortId::AudioInput0, "In"),
            audio_in(PortId::AudioInput1, "Right in"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Vowel"),
            modulated(PortId::ParamMod2, "Shift"),
            modulated(PortId::ParamMod3, "Resonance"),
            modulated(PortId::ParamMod4, "Mix"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("model", "Model", MODELS, 0),
            ParamSpec::float("vowel", "Vowel (ee eh ah oh oo)", 0.0, 4.0, 2.0)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("voice", "Voice (bass to soprano)", 0.0, 1.0, 0.5),
            ParamSpec::float("shift", "Shift", -12.0, 12.0, 0.0)
                .unit("st")
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("resonance", "Resonance", 0.25, 4.0, 1.0)
                .unit("x")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("breath", "Breath", 0.0, 1.0, 0.0),
            ParamSpec::float("variation", "Singers differ", 0.0, 1.0, 0.3),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.5),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 1.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 1.0).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let block = || vec![0.0; ctx.block_size];
        Formant {
            pitch: Pitch::new(ctx),
            vowel: lane(VOWEL),
            voice: lane(VOICE),
            shift: lane(SHIFT),
            resonance: lane(RESONANCE),
            breath: lane(BREATH),
            width: lane(WIDTH),
            mix: lane(MIX),
            gain: lane(GAIN),
            dry: [block(), block()],
            wet: [block(), block()],
            filter: Resonances::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let filter = &mut self.filter;
        match index {
            MODEL => {
                let model = (value as usize).min(MODELS.len() - 1);
                filter.switching |= model != filter.model;
                filter.model = model;
            }
            VOWEL => self.vowel.set(value),
            VOICE => self.voice.set(value),
            SHIFT => self.shift.set(value),
            RESONANCE => self.resonance.set(value),
            BREATH => self.breath.set(value),
            VARIATION => {
                filter.switching |= value != filter.variation;
                filter.variation = value;
            }
            WIDTH => self.width.set(value),
            MIX => self.mix.set(value),
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let sides = 1 + kit::connected(inputs, PortId::AudioInput1) as usize;
        for (port, dry) in [PortId::AudioInput0, PortId::AudioInput1]
            .into_iter()
            .zip(&mut self.dry)
            .take(sides)
        {
            let dry = &mut dry[..frames];
            kit::mix_input(inputs, port, dry);
            for x in dry {
                // Whatever a sound can be passes; NaN and the like do not.
                *x = if x.abs() < 64.0 { *x } else { 0.0 };
            }
        }
        // With no note to go by a vowel is what the table says.
        let note = kit::connected(inputs, PortId::GlobalFrequency);
        let controls = Controls {
            note: note.then_some(self.pitch.fill(inputs, frames)),
            vowel: self.vowel.fill(inputs, frames),
            voice: self.voice.fill(inputs, frames),
            shift: self.shift.fill(inputs, frames),
            resonance: self.resonance.fill(inputs, frames),
            breath: self.breath.fill(inputs, frames),
            width: self.width.fill(inputs, frames),
        };
        let dry = [&self.dry[0][..frames], &self.dry[sides - 1][..frames]];
        let [left, right] = &mut self.wet;
        self.filter.run(
            dry,
            sides,
            &controls,
            [&mut left[..frames], &mut right[..frames]],
        );
        let mix = self.mix.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        for (side, port) in [PortId::AudioOutput0, PortId::AudioOutput1]
            .into_iter()
            .enumerate()
        {
            if let Some(out) = outputs.get_mut(&port) {
                let (dry, wet) = (dry[side], &self.wet[side][..frames]);
                for (i, out) in out[..frames].iter_mut().enumerate() {
                    *out = gain[i] * (dry[i] + mix[i] * (wet[i] - dry[i]));
                }
            }
        }
    }

    fn reset(&mut self) {
        self.filter.reset();
        for lane in [
            &mut self.vowel,
            &mut self.voice,
            &mut self.shift,
            &mut self.resonance,
            &mut self.breath,
            &mut self.width,
            &mut self.mix,
            &mut self.gain,
        ] {
            lane.snap();
        }
    }

    fn bypass(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let right = if kit::connected(inputs, PortId::AudioInput1) {
            PortId::AudioInput1
        } else {
            PortId::AudioInput0
        };
        for (port, from) in [
            (PortId::AudioOutput0, PortId::AudioInput0),
            (PortId::AudioOutput1, right),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                kit::mix_input(inputs, from, &mut out[..frames]);
            }
        }
    }
}

impl Resonances {
    fn new(ctx: &Context) -> Resonances {
        let mut rng = Rng::new(ctx.seed);
        // A tract some percent longer or shorter, and no two mouths alike.
        let length = rng.bipolar();
        let throat = std::array::from_fn(|_| 0.12 * length + 0.05 * rng.bipolar());
        Resonances {
            sample_rate: ctx.sample_rate,
            voices: voices(),
            bodies: bodies(),
            model: 0,
            variation: 0.0,
            throat,
            rng,
            pose: None,
            goal: Tract::SILENT,
            from: Tract::SILENT,
            to: Tract::SILENT,
            moving: false,
            groups: 0,
            switching: false,
            until: 0,
            memory: [Memory::EMPTY; 2],
            loud: 0.0,
            rise: kit::time_coef(0.004, ctx.sample_rate),
            fall: kit::time_coef(0.03, ctx.sample_rate),
            hiss: (ctx.sample_rate / 48_000.0).sqrt(),
        }
    }

    fn reset(&mut self) {
        self.memory = [Memory::EMPTY; 2];
        self.loud = 0.0;
        self.until = 0;
        self.pose = None;
    }

    /// The sound of `sides` sources (the second `dry` is the first if there is
    /// one) through the resonances, for both ears.
    fn run(
        &mut self,
        dry: [&[f32]; 2],
        sides: usize,
        controls: &Controls<'_>,
        wet: [&mut [f32]; 2],
    ) {
        let [left, right] = wet;
        let frames = left.len();
        let mut at = 0;
        while at < frames {
            if self.until == 0 {
                self.look(at, controls);
                self.until = GRID;
            }
            let n = self.until.min(frames - at);
            let mut x = [[0.0; GRID]; 2];
            for side in 0..sides {
                x[side][..n].copy_from_slice(&dry[side][at..at + n]);
            }
            self.breathe(&mut x, sides, &controls.breath[at..at + n]);
            let done = (GRID - self.until) as f32;
            let mut out = [[0.0; GRID]; 2];
            if sides == 1 {
                out = self.filter(0, &x[0][..n], done);
            } else {
                out[0] = self.filter(0, &x[0][..n], done)[0];
                out[1] = self.filter(1, &x[1][..n], done)[1];
            }
            left[at..at + n].copy_from_slice(&out[0][..n]);
            right[at..at + n].copy_from_slice(&out[1][..n]);
            self.until -= n;
            at += n;
        }
        self.memory.iter_mut().for_each(Memory::flush);
        kit::flush(std::slice::from_mut(&mut self.loud));
    }

    /// Lets air through the voice: noise as loud as the sound is, in place of
    /// some of it.
    fn breathe(&mut self, x: &mut [[f32; GRID]; 2], sides: usize, breath: &[f32]) {
        if breath[0] <= 0.0 && breath[breath.len() - 1] <= 0.0 {
            return;
        }
        for (i, breath) in breath.iter().enumerate() {
            let size = x[..sides].iter().fold(0.0f32, |m, x| m.max(x[i].abs()));
            let way = size - self.loud;
            self.loud += way * if way > 0.0 { self.rise } else { self.fall };
            let air = 2.4 * breath * self.hiss * self.loud * self.rng.bipolar();
            for x in &mut x[..sides] {
                x[i] = x[i] * (1.0 - 0.7 * breath) + air;
            }
        }
    }

    /// Follows the controls, once every [`GRID`] frames.
    fn look(&mut self, at: usize, controls: &Controls<'_>) {
        let vowel = self.model == 0;
        let pose = Pose {
            model: self.model,
            variation: self.variation,
            vowel: controls.vowel[at],
            voice: controls.voice[at],
            shift: controls.shift[at],
            resonance: controls.resonance[at],
            width: controls.width[at],
            note: match controls.note {
                Some(note) if vowel => note[at],
                _ => 0.0,
            },
        };
        if self.pose != Some(pose) {
            self.goal = if vowel {
                self.vowel(&pose)
            } else {
                self.body(&pose)
            };
            if self.pose.is_none() {
                self.to = self.goal;
                self.switching = false;
            }
            self.pose = Some(pose);
            self.moving = true;
        }
        if self.moving {
            self.from = self.to;
            let part = if self.switching { 0.05 } else { 1.0 };
            if self.to.approach(&self.goal, part) {
                self.to = self.goal;
                self.from = self.goal;
                self.moving = false;
                self.switching = false;
            }
            self.groups = self.from.groups().max(self.to.groups());
            for memory in &mut self.memory {
                // The others start from rest when their turn comes.
                memory.a[self.groups * LANES..].fill(0.0);
                memory.b[self.groups * LANES..].fill(0.0);
            }
        }
    }

    /// The tangent a filter at `hz` turns by.
    fn tangent(&self, hz: f32) -> f32 {
        let half = 0.5 * (hz / self.sample_rate).min(0.42);
        sin_cycle(half) / sin_cycle(half + 0.25)
    }

    fn vowel(&self, pose: &Pose) -> Tract {
        let mut tract = Tract::SILENT;
        let (i, v) = split(pose.vowel, VOWELS);
        let (j, u) = split(pose.voice * (VOICES.len() - 1) as f32, VOICES.len());
        let table = self.voices;
        let corners = [
            (&table[j][i], (1.0 - u) * (1.0 - v)),
            (&table[j][i + 1], (1.0 - u) * v),
            (&table[j + 1][i], u * (1.0 - v)),
            (&table[j + 1][i + 1], u * v),
        ];
        let [pitches, gains, widths] = std::array::from_fn(|what| -> [f32; FORMANTS] {
            std::array::from_fn(|k| {
                corners
                    .iter()
                    .map(|(vowel, part)| part * vowel[what][k])
                    .sum()
            })
        });
        let size = pose.shift / 12.0;
        let (mut below, mut first, mut power) = (0.0f32, 1.0f32, [0.0f32; 2]);
        for k in 0..FORMANTS {
            let mut octaves = pitches[k] + size + pose.variation * self.throat[k];
            // The first formant never falls below the note, the second never
            // onto the first.
            let least = if k == 0 {
                pose.note.max(20.0).log2()
            } else {
                below + 0.3
            };
            octaves = above(octaves, least);
            below = octaves;
            let hz = exp2(octaves);
            // High notes are sung with softer peaks, or they would jump out one
            // by one.
            let width = exp2(widths[k] + size).hypot(0.15 * pose.note) / pose.resonance;
            let damp = (width / hz).min(1.5);
            // The table's levels are those of the sung sound itself, to which a
            // sawtooth adds its own fall of 6 dB an octave. Half of that is made
            // good: all of it is one singer near by, none of it a choir afar.
            first = if k == 0 { hz } else { first };
            let gain = exp2(gains[k]) * (hz / first).sqrt();
            tract.turn[k] = self.tangent(hz);
            tract.damp[k] = damp;
            // Neighbours in opposite phase, so that they add up between them.
            let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
            let lean = pose.width * [0.0, 0.2, -0.35, 0.45, -0.5][k];
            for (side, lean) in [-lean, lean].into_iter().enumerate() {
                let weight = gain * damp * (1.0 + lean);
                if k == 0 {
                    tract.low[side][k] = weight;
                } else {
                    tract.band[side][k] = sign * weight;
                }
            }
            for (sum, power) in power
                .iter_mut()
                .zip(self.passes(pose.note, hz, damp, gain, k == 0))
            {
                *sum += power;
            }
        }
        // The air above the table's formants.
        let air = FORMANTS;
        tract.turn[air] = self.tangent(7_000.0 * exp2(0.5 * size));
        tract.damp[air] = 0.5;
        tract.band = tract.band.map(|mut side| {
            side[air] = -0.02 * tract.damp[air];
            side
        });
        // As loud as what came in, whatever the vowel and the note; some of what
        // a partial gains on a peak is left to it, or a vibrato would be flat.
        let [exact, even] = power;
        let level = 1.0 / (exact.powf(0.35) * even.powf(0.15)).max(0.02);
        for side in 0..2 {
            for k in 0..BANDS {
                tract.band[side][k] *= level;
                tract.low[side][k] *= level;
            }
        }
        tract
    }

    /// How much of a sawtooth's power a formant passes: with its partials where
    /// they are, and on average wherever they are.
    fn passes(&self, note: f32, hz: f32, damp: f32, gain: f32, lowest: bool) -> [f32; 2] {
        let note = if note > 0.0 { note } else { 220.0 };
        // All of its power: the sum of 1 / n^2.
        const ALL: f32 = 1.645;
        let x = note / hz;
        // As if they lay close: the area under the peak, where a partial's power
        // falls with the square of its number.
        let around = 1.57 * damp * x;
        let power = gain * gain / ALL;
        if !lowest {
            return [power * around; 2];
        }
        // The lowest formant passes most of it, and on a high note one or two
        // partials are all there is of it.
        let (mut exact, mut even) = (0.0, 0.0);
        let broad = damp * damp + 0.25 * x * x;
        for n in 1..=4 {
            let n = n as f32;
            let off = 1.0 - (n * x) * (n * x);
            let size = damp * damp / (n * n);
            exact += size / (off * off + damp * damp * (n * x) * (n * x));
            even += size * (broad.sqrt() / damp) / (off * off + broad);
        }
        // Beyond the fourth they are close.
        let far = (1.0 / x.max(1e-3) - 4.0).max(0.0).min(1.0);
        [
            power * (exact + far * around),
            power * (even + far * around),
        ]
    }

    fn body(&self, pose: &Pose) -> Tract {
        let body = &self.bodies[pose.model - 1];
        let mut tract = Tract::SILENT;
        let size = exp2(pose.shift / 12.0);
        let (sharp, lift) = (pose.resonance.sqrt(), pose.resonance.powf(0.6));
        // Both sides as loud, however wide: in dB between the middle's level and
        // the sides'.
        let middle = (body.level[0] * body.level[1]).sqrt();
        let level = body
            .level
            .map(|side| middle * (side / middle).powf(pose.width));
        for k in 0..BANDS {
            tract.turn[k] = self.tangent(body.hz[k] * size);
            tract.damp[k] = body.width[k] / sharp;
            let lean = pose.width * body.lean[k];
            let weight = body.lift[k] * lift * tract.damp[k];
            tract.band[0][k] = level[0] * weight * (1.0 - lean);
            tract.band[1][k] = level[1] * weight * (1.0 + lean);
        }
        tract.direct = level;
        tract.floor = self.tangent(body.low * size);
        tract.top = self.tangent(body.high * size);
        tract.sloped = 1.0;

        tract
    }

    /// `x` through one set of the filters, as the left and the right hear it.
    /// `done` frames of the way from look to look are behind it.
    fn filter(&mut self, side: usize, x: &[f32], done: f32) -> [[f32; GRID]; 2] {
        let mut sloped = [0.0; GRID];
        let sloped = &mut sloped[..x.len()];
        sloped.copy_from_slice(x);
        if self.moving || self.to.sloped > 0.0 {
            self.slope(side, sloped, done);
            let (from, way) = (self.from.sloped, self.to.sloped - self.from.sloped);
            if from + way < 1.0 {
                // On the way between a vowel and a body.
                for (i, (sloped, x)) in sloped.iter_mut().zip(x).enumerate() {
                    let part = from + way * (done + i as f32 + 1.0) / GRID as f32;
                    *sloped = x + part * (*sloped - x);
                }
            }
        }
        let mut sums = [[f32x4::splat(0.0); 2]; GRID];
        let sums = &mut sums[..x.len()];
        let groups = self.groups;
        let memory = &mut self.memory[side];
        let (from, to) = (&self.from, &self.to);
        // The low-passes are a vowel's lowest formant: a body has none.
        match (self.moving, self.model == 0) {
            (true, _) => {
                for group in 0..groups {
                    ring::<true, true>(memory, group, [from, to], done, sloped, sums);
                }
            }
            (false, true) => {
                for group in 0..groups {
                    ring::<false, true>(memory, group, [to; 2], done, sloped, sums);
                }
            }
            (false, false) => {
                for group in 0..groups {
                    ring::<false, false>(memory, group, [to; 2], done, sloped, sums);
                }
            }
        }
        let mut out = [[0.0; GRID]; 2];
        let direct = [0, 1].map(|side| {
            let from = self.from.direct[side];
            (from, (self.to.direct[side] - from) / GRID as f32)
        });
        for (i, (sum, x)) in sums.iter().zip(&*sloped).enumerate() {
            for side in 0..2 {
                let own = x * (direct[side].0 + direct[side].1 * (done + i as f32 + 1.0));
                let [p, q, r, s] = sum[side].to_array();
                out[side][i] = own + (p + q) + (r + s);
            }
        }
        out
    }

    /// The slopes below and above a body: a high-pass and a low-pass of 12 dB an
    /// octave.
    fn slope(&mut self, side: usize, x: &mut [f32], done: f32) {
        let slopes = &mut self.memory[side].slopes;
        let (from, to) = (&self.from, &self.to);
        slope::<true>(&mut slopes[0], [from.floor, to.floor], done, x);
        slope::<false>(&mut slopes[1], [from.top, to.top], done, x);
    }
}

/// A Butterworth filter in place, a high-pass or a low-pass, whose tangent goes from
/// the first of `turns` to the second from look to look.
#[inline(never)]
fn slope<const HIGH: bool>(memory: &mut [f32; 2], turns: [f32; 2], done: f32, x: &mut [f32]) {
    const DAMP: f32 = std::f32::consts::SQRT_2;
    let part = |turn: f32| 1.0 / (1.0 + turn * (turn + DAMP));
    let [from, to] = turns;
    let (mut turn, mut solved) = (to, part(to));
    let step = (to - from) / GRID as f32;
    let [mut a, mut b] = *memory;
    for (i, x) in x.iter_mut().enumerate() {
        if step != 0.0 {
            turn = from + step * (done + i as f32 + 1.0);
            solved = part(turn);
        }
        let band = (a + turn * (*x - b)) * solved;
        let low = b + turn * band;
        a = 2.0 * band - a;
        b = 2.0 * low - b;
        *x = if HIGH { *x - DAMP * band - low } else { low };
    }
    *memory = [a, b];
}

/// Values of a group's filters that go from look to look in even steps.
#[derive(Clone, Copy)]
struct Way {
    from: [f32x4; HALVES],
    step: [f32x4; HALVES],
}

impl Way {
    #[inline(always)]
    fn new(from: &Bands, to: &Bands, group: usize) -> Way {
        let (from, to) = (lanes(from, group), lanes(to, group));
        let part = f32x4::splat(1.0 / GRID as f32);
        Way {
            from,
            step: std::array::from_fn(|h| (to[h] - from[h]) * part),
        }
    }

    /// The values `t` frames after the look.
    #[inline(always)]
    fn at<const MOVING: bool>(&self, half: usize, t: f32x4) -> f32x4 {
        if MOVING {
            self.from[half] + t * self.step[half]
        } else {
            self.from[half]
        }
    }
}

/// Eight filters over some frames, added to the sums. With `MOVING` they go from
/// the first of `tracts` to the second; with `LOW` the low-passes are heard too.
#[inline(always)]
fn ring<const MOVING: bool, const LOW: bool>(
    memory: &mut Memory,
    group: usize,
    tracts: [&Tract; 2],
    done: f32,
    x: &[f32],
    sums: &mut [[f32x4; 2]],
) {
    let [from, to] = tracts;
    let turn = Way::new(&from.turn, &to.turn, group);
    let damp = Way::new(&from.damp, &to.damp, group);
    let bands = [0, 1].map(|side| Way::new(&from.band[side], &to.band[side], group));
    let lows = [0, 1].map(|side| Way::new(&from.low[side], &to.low[side], group));
    let (mut a, mut b) = (lanes(&memory.a, group), lanes(&memory.b, group));
    let (one, two) = (f32x4::splat(1.0), f32x4::splat(2.0));
    // The part of the equations that needs a division. On the move it is worked out
    // for every frame: on a straight line between two looks far apart it would be so
    // much too large in the middle that the filters gain by every turn.
    let solve = |g: f32x4, k: f32x4| one / (one + g * (g + k));
    let still: [f32x4; HALVES] = std::array::from_fn(|h| solve(turn.from[h], damp.from[h]));
    for (i, (x, sum)) in x.iter().zip(sums).enumerate() {
        let t = f32x4::splat(done + i as f32 + 1.0);
        let x = f32x4::splat(*x);
        for h in 0..HALVES {
            let g = turn.at::<MOVING>(h, t);
            let d = if MOVING {
                solve(g, damp.at::<true>(h, t))
            } else {
                still[h]
            };
            let band = (a[h] + g * (x - b[h])) * d;
            let low = b[h] + g * band;
            a[h] = two * band - a[h];
            b[h] = two * low - b[h];
            for side in 0..2 {
                sum[side] += band * bands[side].at::<MOVING>(h, t);
                if LOW {
                    sum[side] += low * lows[side].at::<MOVING>(h, t);
                }
            }
        }
    }
    store(&a, &mut memory.a, group);
    store(&b, &mut memory.b, group);
}

/// A position along `count` points as the point before it (never the last) and
/// how far it is to the next.
fn split(at: f32, count: usize) -> (usize, f32) {
    let i = (at as usize).min(count - 2);
    (i, at - i as f32)
}

/// The higher of the two, with the corner rounded.
fn above(x: f32, least: f32) -> f32 {
    let way = least - x;
    x + 0.5 * (way + (way * way + 0.01).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::f64::consts::PI;

    use super::super::shaper::probe;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules::{ModuleNode, VoiceNode};
    use crate::traits::AudioNode;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;

    /// The node with a note, and with a sound going into it.
    struct Rig {
        node: VoiceNode<Formant>,
        rate: f32,
        hz: f32,
        frame: usize,
    }

    impl Rig {
        fn new(rate: f32, settings: &[(usize, f32)]) -> Rig {
            let ctx = Context {
                sample_rate: rate,
                block_size: BLOCK,
                seed: 5,
            };
            let mut rig = Rig {
                node: VoiceNode::new(&ctx),
                rate,
                hz: 220.0,
                frame: 0,
            };
            // The table's throat, heard from the middle.
            for (index, value) in [(VARIATION, 0.0), (WIDTH, 0.0)].iter().chain(settings) {
                rig.set(*index, *value);
            }
            // The lanes arrive before a sound does.
            rig.play(0.06, &|_| 0.0);
            rig.frame = 0;
            rig
        }

        fn set(&mut self, index: usize, value: f32) {
            ModuleNode::set_param(&mut self.node, index, value);
        }

        /// Both sides of the next `seconds`, with a sound in each input.
        fn play_both(
            &mut self,
            seconds: f32,
            sounds: [Option<&dyn Fn(f32) -> f32>; 2],
        ) -> [Vec<f32>; 2] {
            let mut out = [Vec::new(), Vec::new()];
            for _ in 0..(seconds * self.rate / BLOCK as f32).round() as usize {
                let hz = [self.hz; BLOCK];
                let audio = sounds.map(|sound| {
                    let at = |i: usize| (self.frame + i) as f32 / self.rate;
                    let mut block = [0.0; BLOCK];
                    if let Some(sound) = sound {
                        block = std::array::from_fn(|i| sound(at(i)));
                    }
                    block
                });
                self.frame += BLOCK;
                let source = |buffer| {
                    [ModulationSource {
                        buffer,
                        amount: 1.0,
                        mod_type: ModulationType::Additive,
                        transformation: ModulationTransformation::None,
                    }]
                };
                let sources = [
                    source(&hz[..]),
                    source(&audio[0][..]),
                    source(&audio[1][..]),
                ];
                let mut inputs = Inputs::new();
                inputs.insert(PortId::GlobalFrequency, &sources[0]);
                inputs.insert(PortId::AudioInput0, &sources[1]);
                if sounds[1].is_some() {
                    inputs.insert(PortId::AudioInput1, &sources[2]);
                }
                let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut left);
                outputs.insert(PortId::AudioOutput1, &mut right);
                self.node.process(&inputs, &mut outputs, BLOCK);
                drop(outputs);
                out[0].extend_from_slice(&left);
                out[1].extend_from_slice(&right);
            }
            out
        }

        fn play(&mut self, seconds: f32, sound: &dyn Fn(f32) -> f32) -> Vec<f32> {
            let [left, _] = self.play_both(seconds, [Some(sound), None]);
            left
        }

        /// What a click leaves behind.
        fn ring(&mut self, seconds: f32) -> Vec<f32> {
            self.play(seconds, &|t| (t == 0.0) as u8 as f32)
        }

        /// How much louder a sawtooth of `hz` comes out than it went in, in dB.
        fn level(&mut self, hz: f32) -> f32 {
            self.hz = hz;
            let saw = move |t: f32| {
                let partials = (9_000.0 / hz) as usize;
                let phase = 2.0 * std::f32::consts::PI * (hz * t).fract();
                (1..=partials)
                    .map(|n| 0.3 * (n as f32 * phase).sin() / n as f32)
                    .sum()
            };
            self.play(0.05, &saw);
            let out = self.play(0.1, &saw);
            let power = (1..=(9_000.0 / hz) as usize)
                .map(|n| 0.045 / (n * n) as f32)
                .sum::<f32>();
            20.0 * (rms(&out) / power.sqrt()).log10()
        }
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// The gain at `hz` of a thing whose answer to a click is `ring`, in dB.
    fn gain_at(ring: &[f32], hz: f64, rate: f32) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, x) in ring.iter().enumerate() {
            let phase = 2.0 * PI * hz * i as f64 / rate as f64;
            re += *x as f64 * phase.cos();
            im += *x as f64 * phase.sin();
        }
        20.0 * re.hypot(im).log10()
    }

    /// The largest third difference: what a click has and a slow sound has not.
    fn edge(x: &[f32]) -> f32 {
        x.windows(4)
            .map(|x| (x[3] - 3.0 * x[2] + 3.0 * x[1] - x[0]).abs())
            .fold(0.0, f32::max)
    }

    fn model(name: &str) -> f32 {
        MODELS.iter().position(|m| *m == name).expect("a model") as f32
    }

    #[test]
    fn formants_are_where_the_table_has_them() {
        for (j, voice) in VOICES.iter().enumerate() {
            for (i, vowel) in voice.iter().enumerate() {
                let place = j as f32 / (VOICES.len() - 1) as f32;
                let mut rig = Rig::new(RATE, &[(VOWEL, i as f32), (VOICE, place)]);
                rig.hz = 80.0;
                rig.play(0.02, &|_| 0.0);
                rig.frame = 0;
                let ring = rig.ring(0.15);
                let at = |hz: f32| gain_at(&ring, hz as f64, RATE);
                for k in 0..2 {
                    if vowel[1][k] < -16.0 {
                        continue; // In the shadow of the first.
                    }
                    let hz = vowel[0][k];
                    let peak = [0.96, 0.98, 1.0, 1.02, 1.04].map(|x| at(x * hz));
                    let peak = peak.into_iter().fold(f64::MIN, f64::max);
                    assert!(peak > at(0.88 * hz) + 2.0, "voice {j} vowel {i} at {hz} Hz");
                    assert!(peak > at(1.12 * hz) + 2.0, "voice {j} vowel {i} at {hz} Hz");
                }
            }
        }
    }

    #[test]
    fn a_vowel_is_as_loud_as_the_note_that_sings_it() {
        for voice in [0.0, 0.5, 1.0] {
            for vowel in 0..VOWELS {
                let mut rig = Rig::new(RATE, &[(VOWEL, vowel as f32), (VOICE, voice)]);
                for note in 0..13 {
                    let hz = 65.4 * exp2(note as f32 * 0.31);
                    let level = rig.level(hz);
                    assert!(
                        level.abs() < 3.5,
                        "vowel {vowel}, voice {voice}, {hz} Hz: {level} dB"
                    );
                }
            }
        }
    }

    #[test]
    fn the_second_formant_falls_all_the_way_from_ee_to_oo() {
        let filter = Resonances::new(&Context {
            sample_rate: RATE,
            block_size: BLOCK,
            seed: 1,
        });
        for voice in 0..=9 {
            let mut last = f32::MAX;
            for vowel in 0..=80 {
                let tract = filter.vowel(&Pose {
                    model: 0,
                    variation: 0.0,
                    vowel: vowel as f32 / 20.0,
                    voice: voice as f32 / 9.0,
                    shift: 0.0,
                    resonance: 1.0,
                    width: 0.0,
                    note: 0.0,
                });
                assert!(tract.turn[1] < last, "voice {voice} at {vowel}");
                last = tract.turn[1];
            }
        }
    }

    #[test]
    fn a_high_note_takes_the_first_formant_with_it() {
        // 800 Hz is far above the 325 Hz of a soprano's oo, which would leave
        // next to nothing of it.
        let mut rig = Rig::new(RATE, &[(VOWEL, 4.0), (VOICE, 1.0)]);
        rig.hz = 800.0;
        rig.play(0.05, &|_| 0.0);
        rig.frame = 0;
        let ring = rig.ring(0.1);
        let (own, below) = (gain_at(&ring, 800.0, RATE), gain_at(&ring, 325.0, RATE));
        assert!(own > below, "{own} dB on the note, {below} dB below it");
        assert!(own.abs() < 6.0, "{own} dB on the note");
    }

    #[test]
    fn a_morph_makes_no_clicks() {
        let sine = |t: f32| 0.4 * (2.0 * std::f32::consts::PI * 110.0 * t).sin();
        let mut rig = Rig::new(RATE, &[(VOWEL, 0.0)]);
        rig.hz = 110.0;
        rig.play(0.2, &sine);
        let changes = [
            (VOWEL, 4.0),
            (VOICE, 1.0),
            (SHIFT, 7.0),
            (RESONANCE, 4.0),
            (MIX, 0.3),
            (MODEL, model("Violin")),
            (MODEL, model("Harmon mute")),
            (MODEL, 0.0),
        ];
        for (index, value) in changes {
            rig.set(index, value);
            let found = edge(&rig.play(0.15, &sine));
            // A level that jumped would make one of a tenth and more.
            assert!(found < 4e-3, "setting {index} to {value}: {found}");
        }
    }

    /// A sine of `hz` through the node while the shift moves as `shift` has it, the
    /// range either way being 0.5.
    fn shifted(rate: f32, set: &[(&str, f32)], hz: f32, shift: &[f32]) -> Vec<f32> {
        let x = probe::sine((hz / rate) as f64, 0.3, shift.len());
        let take = probe::Take {
            module: "formant",
            rate,
            set,
            turn: &[],
            inputs: &[(PortId::AudioInput0, &x), (PortId::ParamMod2, shift)],
        };
        let [left, _] = take.play();
        left
    }

    #[test]
    fn a_shift_that_jumps_at_every_look_blows_nothing_up() {
        for rate in [8_000.0, 22_050.0, 32_000.0, 48_000.0] {
            for (name, resonance) in [("Vowel", 4.0), ("Harmon mute", 4.0), ("Violin", 1.0)] {
                let set = [("model", model(name)), ("resonance", resonance)];
                // Up and down, half way and all the way, never twice the same.
                let size = |i: usize| 0.25 + 0.25 * ((i / GRID) as f32 * 0.618).fract();
                let jumps: Vec<f32> = (0..9_600)
                    .map(|i| size(i) * if (i / GRID) % 2 == 0 { 1.0 } else { -1.0 })
                    .collect();
                let peak = probe::peak(&shifted(rate, &set, 440.0, &jumps));
                assert!(peak < 12.0, "{name} at {rate}: {peak}");
            }
        }
    }

    #[test]
    fn a_body_that_grows_and_shrinks_does_it_without_steps() {
        // Steps from look to look would mirror the tone at the rate of the looks.
        let (hz, looks) = (2_200.0, RATE / GRID as f32);
        let wobble = probe::sine(60.0 / RATE as f64, 0.35, 24_000);
        // (A body that is little more than its two slopes.)
        let set = [("model", model("Horn")), ("breath", 0.0)];
        let y = shifted(RATE, &set, hz, &wobble);
        let at = |hz: f32| probe::level_at(&y[4_800..], (hz / RATE) as f64);
        let around = |hz: f32| -> f32 {
            let sides = (-3..=3).map(|k| at(hz + 60.0 * k as f32));
            sides.map(|x| x * x).sum::<f32>().sqrt()
        };
        let mirrored = probe::db(around(hz + looks) / around(hz));
        assert!(mirrored < -65.0, "{mirrored} dB");
    }

    #[test]
    fn bodies_colour_and_neither_honk_nor_ring() {
        let lowest = [
            196.0, 131.0, 65.0, 41.0, 82.0, 41.0, 147.0, 165.0, 62.0, 82.0, 165.0, 233.0, 58.0,
            147.0, 150.0, 130.0,
        ];
        for (i, lowest) in lowest.into_iter().enumerate() {
            let name = MODELS[i + 1];
            let mut rig = Rig::new(RATE, &[(MODEL, i as f32 + 1.0)]);
            let ring = rig.ring(0.4);
            let most = (0..200)
                .map(|k| gain_at(&ring[..12_000], 60.0 * 1.0233f64.powi(k), RATE))
                .fold(f64::MIN, f64::max);
            // The mute takes the lows away, and what is left makes up for them.
            let limit = if name == "Harmon mute" { 10.0 } else { 7.5 };
            assert!(most > 2.0 && most < limit, "{name}: {most} dB at the most");
            let late = rms(&ring[(0.25 * RATE) as usize..][..2_000]);
            assert!(late < 3e-6, "{name} still rings: {late}");
            // As loud as without it over three octaves, on average and nearly on
            // every note.
            let levels: Vec<f32> = (0..18)
                .map(|note| rig.level(lowest * exp2(note as f32 / 6.0)))
                .collect();
            let mean = levels.iter().sum::<f32>() / levels.len() as f32;
            assert!(mean.abs() < 2.0, "{name}: {mean} dB");
            for level in levels {
                assert!(
                    (level - mean).abs() < 5.5,
                    "{name}: {level} dB around {mean}"
                );
            }
        }
    }

    #[test]
    fn a_violin_has_its_named_modes() {
        // Found on Stradivari's: the air at 270 to 290 Hz, the box at 430 to 480
        // and 510 to 580.
        let ring = Rig::new(RATE, &[(MODEL, model("Violin"))]).ring(0.3);
        let at = |hz: f64| gain_at(&ring, hz, RATE);
        for (hz, low, high) in [
            (278.0, 235.0, 330.0),
            (462.0, 433.0, 505.0),
            (548.0, 505.0, 600.0),
        ] {
            assert!(at(hz) > at(low) + 2.0, "{hz} Hz over {low} Hz");
            assert!(at(hz) > at(high) + 2.0, "{hz} Hz over {high} Hz");
        }
        // Below the air mode a box this small gives up.
        assert!(at(98.0) < at(278.0) - 12.0);
    }

    #[test]
    fn a_vibrato_of_pitch_becomes_one_of_colour() {
        // The second partial of a C4 sharp passes over the violin's B1+.
        let tau = 2.0 * std::f32::consts::PI;
        let wave = |t: f32| 0.4 * (tau * 535.0 * t - 1.6 * (tau * 6.0 * t).cos()).sin();
        let swing = |settings: &[(usize, f32)]| {
            let x = Rig::new(RATE, settings).play(0.5, &wave);
            let sizes: Vec<f32> = x[9_600..].chunks_exact(480).map(rms).collect();
            let most = sizes.iter().copied().fold(0.0, f32::max);
            let least = sizes.iter().copied().fold(f32::MAX, f32::min);
            20.0 * (most / least).log10()
        };
        let (bare, violin) = (swing(&[(MIX, 0.0)]), swing(&[(MODEL, model("Violin"))]));
        assert!(violin > bare + 1.0, "{violin} dB, {bare} dB without");
    }

    #[test]
    fn it_sounds_the_same_at_every_sample_rate() {
        for name in ["Vowel", "Violin", "Trumpet"] {
            let rings = [44_100.0, 48_000.0, 96_000.0]
                .map(|rate| (Rig::new(rate, &[(MODEL, model(name))]).ring(0.2), rate));
            for hz in [110.0, 278.0, 640.0, 1_080.0, 2_600.0, 5_000.0] {
                let [a, b, c] = rings
                    .each_ref()
                    .map(|(ring, rate)| gain_at(ring, hz, *rate));
                assert!((a - b).abs() < 1.0, "{name} at {hz} Hz: {a}, {b}");
                assert!((c - b).abs() < 1.0, "{name} at {hz} Hz: {c}, {b}");
            }
        }
    }

    #[test]
    fn two_sounds_stay_apart_and_one_spreads() {
        let sine = |t: f32| 0.4 * (2.0 * std::f32::consts::PI * 600.0 * t).sin();
        let settings = [(MODEL, model("Guitar")), (WIDTH, 1.0)];
        let mut rig = Rig::new(RATE, &settings);
        let [left, right] = rig.play_both(0.2, [Some(&sine), Some(&|_| 0.0)]);
        assert!(rms(&left) > 0.1);
        assert_eq!(rms(&right), 0.0);
        let mut rig = Rig::new(RATE, &settings);
        let [left, right] = rig.play_both(0.2, [Some(&sine), None]);
        let apart: Vec<f32> = left.iter().zip(&right).map(|(l, r)| l - r).collect();
        assert!(rms(&apart) > 0.02 * rms(&left));
        assert!((rms(&right) / rms(&left)).log2().abs() < 1.0);
    }

    #[test]
    fn breath_is_heard_between_the_partials() {
        let settings = |breath| [(VOWEL, 2.0), (BREATH, breath)];
        let sine = |t: f32| 0.4 * (2.0 * std::f32::consts::PI * 220.0 * t).sin();
        let hiss = |breath: f32| {
            let x = Rig::new(RATE, &settings(breath)).play(0.5, &sine);
            // What is left when the 220 Hz are taken out, with what is before it
            // by a whole number of periods.
            let period = 2_400;
            let left: Vec<f32> = x[4_800..]
                .iter()
                .zip(&x[4_800 - period..])
                .map(|(a, b)| a - b)
                .collect();
            20.0 * (rms(&left) / rms(&x[4_800..])).log10()
        };
        let (none, some, all) = (hiss(0.0), hiss(0.2), hiss(1.0));
        assert!(none < -60.0, "{none} dB");
        assert!(
            some > -30.0 && some < all - 6.0,
            "{some} dB, {all} dB at the most"
        );
        // And with nothing to sing there is nothing to breathe.
        let mut rig = Rig::new(RATE, &settings(1.0));
        rig.play(0.1, &sine);
        rig.play(2.0, &|_| 0.0);
        assert_eq!(rms(&rig.play(0.1, &|_| 0.0)), 0.0);
    }
}
