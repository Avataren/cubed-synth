//! Struck things: bars, bells, bowls, drums, blocks, plates, strings. Hit by a
//! mallet of its own, or by whatever sound comes in.
//!
//! A solid body rings in modes, each a decaying sine with its own pitch, its own
//! loss and its own shape on the body. What one hears is the three together:
//!
//! - The *pitches* (a table per model) say what kind of thing it is.
//! - The *losses* say what it is made of. In wood they grow in step with the
//!   frequency, so it knocks; in metal and glass they are small until high up,
//!   so it rings. They depend on the frequency, not on the note, which is why a
//!   long bar rings longer than a short one of the same material.
//! - The *mallet* touches the body for a while: a soft one for longer than the
//!   high modes take to swing once, so it cannot wake them. And it cannot wake a
//!   mode where that mode stands still, so the place of the hit is heard.
//!
//! A mode is a point turning on a circle that shrinks ("coupled form"): a
//! rotation times a number under 1 cannot blow up however it is retuned while it
//! rings, and its angle is its pitch exactly.

use std::f64::consts::PI;
use std::sync::OnceLock;

use super::kit::{self, exp2, semitones, sin_cycle, Edge, Gate, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const MODEL: usize = 1;
const MATERIAL: usize = 2;
const HARDNESS: usize = 3;
const POSITION: usize = 4;
const DECAY: usize = 5;
const DAMPING: usize = 6;
const BRIGHTNESS: usize = 7;
const STRETCH: usize = 8;
const BEAT: usize = 9;
const NOISE: usize = 10;
const BEND: usize = 11;
const DAMPER: usize = 12;
const RELEASE: usize = 13;
const VEL_LEVEL: usize = 14;
const VEL_HARDNESS: usize = 15;
const VARIATION: usize = 16;
const STRIKE: usize = 17;
const INPUT: usize = 18;
const WIDTH: usize = 19;
const DETUNE_OCT: usize = 20;
const DETUNE_SEMI: usize = 21;
const DETUNE_CENTS: usize = 22;
const GAIN: usize = 23;

/// Modes run eight at a time.
const LANES: usize = 8;
/// The most modes a model has.
const MODES: usize = 32;
/// Every mode has room for a twin: round things are never quite round, and each
/// mode is then two that beat.
const SLOTS: usize = 2 * MODES;
/// Frames between two looks at the pitch and the controls.
const GRID: usize = 16;
/// Points of the tables of mode shapes, from the middle to the edge.
const PLACES: usize = 33;
/// The loudness of a full hit, over its first tenth of a second.
const LEVEL: f32 = 0.3;
/// The highest peak a full hit is let have (a short tick would need more for the
/// same loudness).
const PEAK: f32 = 1.25;
/// The most the loudest mode of a body is pushed for that.
const MOST: f32 = 10.0;
/// What a hit leaves of the ring of the last one on the same pitch.
const KEEP: f32 = 0.6;
/// Below this a mode has ended (-140 dB).
const SILENT: f32 = 1e-7;

const MODELS: &[&str] = &[
    "Bar",
    "Marimba",
    "Vibraphone",
    "Xylophone",
    "Kalimba",
    "Music box",
    "Tubular bell",
    "Church bell",
    "Hand bell",
    "Bowl",
    "Glass",
    "Steel pan",
    "Drum",
    "Timpani",
    "Tabla",
    "Wood block",
    "Cowbell",
    "Plate",
    "Gong",
    "String",
    "Claves",
    "Cross stick",
];

const MATERIALS: &[&str] = &[
    "Own", "Wood", "Metal", "Glass", "Ceramic", "Stone", "Plastic",
];

/// How fast a material eats a mode at `f` kHz: `a + b f + c f^2`, in 1/s of
/// amplitude (it takes 6.9 of them for 60 dB). `a` is the air and what holds the
/// body, `b` friction inside the material (a constant loss per swing), `c` what
/// grows faster still: heat flow in metal, sound leaving a stiff plate.
#[derive(Clone, Copy)]
struct Loss {
    a: f32,
    b: f32,
    c: f32,
}

const fn loss(a: f32, b: f32, c: f32) -> Loss {
    Loss { a, b, c }
}

impl Loss {
    #[inline(always)]
    fn at(self, khz: f32) -> f32 {
        self.a + khz * (self.b + khz * self.c)
    }
}

/// The materials of the list, after "Own": objects of a hand's size, lying or
/// held, as in measured impact sounds.
const LOSSES: [Loss; 6] = [
    loss(12.0, 22.0, 3.0),
    loss(0.7, 0.3, 0.1),
    loss(3.0, 3.0, 0.6),
    loss(5.0, 5.0, 0.8),
    loss(14.0, 11.0, 1.0),
    loss(15.0, 45.0, 4.0),
];

/// The shape of a mode, which says how well a hit at a place wakes it.
#[derive(Clone, Copy)]
enum Shape {
    /// A bar free at both ends, with `n + 1` nodes (n = 1 is the lowest).
    Bar(usize),
    /// A tongue held at one end, from the held end (the middle) to its tip.
    Tongue(usize),
    /// A string's `n`th partial, from its middle to its end.
    String(usize),
    /// A round skin: nodal lines, nodal circles (the rim is one).
    Skin(usize, usize),
    /// A free plate with so many nodal lines each way, along a line from the
    /// middle out to near a corner.
    Plate(usize, usize),
    /// A bell or a glass hit between its crown and its lip, with so many nodal
    /// circles. The lip is where all of them move.
    Rim(usize),
    /// Small, or not worth a shape: moves alike everywhere.
    Whole,
}

#[derive(Clone, Copy)]
struct Mode {
    /// Of the played pitch.
    ratio: f32,
    /// How well it is heard.
    level: f32,
    /// Its loss, times the material's.
    loss: f32,
    /// How far apart its two halves are, as a part of its frequency.
    split: f32,
    /// Seconds it takes to come up, for one that gets its sound from others.
    rise: f32,
    shape: Shape,
}

const fn mode(ratio: f32, level: f32, loss: f32, shape: Shape) -> Mode {
    Mode {
        ratio,
        level,
        loss,
        split: 0.0,
        rise: 0.0,
        shape,
    }
}

impl Mode {
    const fn split(mut self, split: f32) -> Mode {
        self.split = split;
        self
    }

    const fn rise(mut self, seconds: f32) -> Mode {
        self.rise = seconds;
        self
    }
}

/// A model with everything looked up: what the voices read while they play.
struct Model {
    modes: usize,
    /// How long its usual mallet touches it at A3, in seconds.
    contact: f32,
    /// Where it is usually hit: 0 its middle, 1 its edge.
    usual: f32,
    /// How much of the mallet itself is heard.
    knock: f32,
    own: Loss,
    /// Whether they come in pairs by themselves.
    paired: bool,
    /// The mode that is the note.
    main: usize,
    log_ratio: [f32; MODES],
    level: [f32; MODES],
    /// The highest of the levels.
    loudest: f32,
    loss: [f32; MODES],
    split: [f32; MODES],
    /// The part each mode takes of the `beat` setting.
    beat: [f32; MODES],
    /// The loss of a rising mode's counterpart, 0 for the others.
    rise: [f32; MODES],
    /// Which side it leans to, -1 to 1.
    pan: [f32; MODES],
    shape: [[f32; MODES]; PLACES],
}

impl Model {
    fn new(modes: &[Mode], own: Loss, contact_ms: f32, usual: f32, knock: f32) -> Model {
        let modes = &modes[..modes.len().min(MODES)];
        let mut model = Model {
            modes: modes.len(),
            contact: contact_ms * 1e-3,
            usual,
            knock,
            own,
            paired: modes.iter().any(|m| m.split > 0.0 || m.rise > 0.0),
            // The one that carries the note stays in the middle.
            main: modes.iter().position(|m| m.ratio >= 1.0).unwrap_or(0),
            log_ratio: [0.0; MODES],
            level: [0.0; MODES],
            loudest: modes.iter().fold(1e-3, |most, m| m.level.max(most)),
            loss: [1.0; MODES],
            split: [0.0; MODES],
            beat: [0.0; MODES],
            rise: [0.0; MODES],
            pan: [0.0; MODES],
            shape: [[0.0; MODES]; PLACES],
        };
        for (k, m) in modes.iter().enumerate() {
            model.log_ratio[k] = m.ratio.log2();
            model.level[k] = m.level;
            model.loss[k] = m.loss;
            model.split[k] = m.split;
            // Unequal, as they are in a cast or hammered thing.
            model.beat[k] = [1.0, 1.61, 0.73, 1.27, 2.1, 0.89, 1.43, 1.83][k % 8];
            model.rise[k] = if m.rise > 0.0 { 1.0 / m.rise } else { 0.0 };
            if k != model.main {
                model.pan[k] = [-0.55, 0.7, -0.8, 0.45, -0.65, 0.85, -0.4, 0.6][k % 8];
            }
            let skin = m.shape.skin();
            for (place, row) in model.shape.iter_mut().enumerate() {
                row[k] = m
                    .shape
                    .at(place as f64 / (PLACES - 1) as f64, skin.as_ref())
                    as f32;
            }
        }
        model
    }

    /// The modes in whole groups of eight.
    fn slots(&self) -> usize {
        self.modes.next_multiple_of(LANES).min(MODES)
    }

    /// The modes' shapes at `place`, 0 to 1.
    fn shape_at(&self, place: f32, out: &mut [f32; MODES]) {
        let at = place.max(0.0).min(1.0) * (PLACES - 1) as f32;
        let i = (at as usize).min(PLACES - 2);
        let f = at - i as f32;
        let (a, b) = (&self.shape[i], &self.shape[i + 1]);
        for k in 0..MODES {
            out[k] = a[k] + f * (b[k] - a[k]);
        }
    }
}

impl Shape {
    fn skin(self) -> Option<SkinMode> {
        match self {
            Shape::Skin(m, n) => Some(SkinMode::new(m, n)),
            _ => None,
        }
    }

    /// The movement at `place` (0 the middle, 1 the edge), its mean square over
    /// the body being 1. `skin` is the shape's own.
    fn at(self, place: f64, skin: Option<&SkinMode>) -> f64 {
        match self {
            Shape::Bar(n) => free_bar(n + 1, 0.5 - 0.5 * place),
            Shape::Tongue(n) => tongue(n, 0.35 + 0.65 * place),
            Shape::String(n) => 2f64.sqrt() * (n as f64 * PI * (0.5 - 0.47 * place)).sin(),
            Shape::Skin(..) => skin.map_or(0.0, |skin| skin.at(place)),
            Shape::Plate(m, n) => free_bar(m, 0.5 - 0.47 * place) * free_bar(n, 0.5 - 0.41 * place),
            Shape::Rim(circles) => (0.5 * PI * (1 + 2 * circles) as f64 * (0.25 + 0.75 * place))
                .sin()
                .abs()
                .max(0.05),
            Shape::Whole => 1.0,
        }
    }
}

/// A free bar's shape with `nodes` nodes, at `x` of its length from an end: 0 and
/// 1 nodes are the bar moving and turning as a whole (one side of a plate).
pub(super) fn free_bar(nodes: usize, x: f64) -> f64 {
    match nodes {
        0 => 1.0,
        1 => 3f64.sqrt() * (1.0 - 2.0 * x),
        _ => {
            let k = free_wave(nodes);
            // cosh - s sinh, written so that no large numbers cancel.
            let s = (k.cosh() - k.cos()) / (k.sinh() - k.sin());
            let grow = if nodes > 9 {
                (-k * x).exp() + sign(nodes) * (-k * (1.0 - x)).exp()
            } else {
                (k * x).cosh() - s * (k * x).sinh()
            };
            grow + (k * x).cos() - s * (k * x).sin()
        }
    }
}

fn sign(nodes: usize) -> f64 {
    if nodes % 2 == 0 {
        1.0
    } else {
        -1.0
    }
}

/// A bar held at `x = 0` and free at 1, its `n`th mode.
pub(super) fn tongue(n: usize, x: f64) -> f64 {
    let k = match n {
        1 => 1.875_104_068_7,
        2 => 4.694_091_133,
        3 => 7.854_757_438_2,
        n => (n as f64 - 0.5) * PI,
    };
    let s = (k.cosh() + k.cos()) / (k.sinh() + k.sin());
    (k * x).cosh() - (k * x).cos() - s * ((k * x).sinh() - (k * x).sin())
}

/// The Bessel function J of whole order `m`, from its integral.
pub(super) fn bessel(m: usize, x: f64) -> f64 {
    const STEPS: usize = 128;
    // The angles and their sines, which are the same every time.
    static ANGLES: OnceLock<[(f64, f64); STEPS]> = OnceLock::new();
    let angles = ANGLES.get_or_init(|| {
        std::array::from_fn(|i| {
            let t = PI * (i as f64 + 0.5) / STEPS as f64;
            (t, t.sin())
        })
    });
    let at = |&(t, sine): &(f64, f64)| (m as f64 * t - x * sine).cos();
    angles.iter().map(at).sum::<f64>() / STEPS as f64
}

/// The `n`th zero of J of order `m` (n from 1).
fn bessel_zero(m: usize, n: usize) -> f64 {
    // No two zeros are nearer than 3 to each other.
    let (mut x, step) = (m as f64 + 0.5, 0.5);
    let mut found = 0;
    let mut here = bessel(m, x);
    loop {
        let next = bessel(m, x + step);
        if here * next <= 0.0 {
            found += 1;
            if found == n {
                break;
            }
        }
        x += step;
        here = next;
    }
    let (mut low, mut high) = (x, x + step);
    for _ in 0..40 {
        let mid = 0.5 * (low + high);
        let between = bessel(m, mid);
        if here * between <= 0.0 {
            high = mid;
        } else {
            low = mid;
            here = between;
        }
    }
    0.5 * (low + high)
}

/// The mode of a skin with `m` lines and `n` circles that stand still. To find it is slow, and it
/// is the same at every place.
pub(super) struct SkinMode {
    m: usize,
    /// Where the edge lies on its Bessel function, which is its pitch in units of its own.
    pub zero: f64,
    /// The root of its mean square over the skin.
    norm: f64,
}

impl SkinMode {
    pub fn new(m: usize, n: usize) -> SkinMode {
        let zero = bessel_zero(m, n);
        let half = if m == 0 { 1.0 } else { 0.5f64.sqrt() };
        let norm = bessel(m + 1, zero).abs() * half;
        SkinMode { m, zero, norm }
    }

    /// How it moves at `place` (0 the middle, 1 the edge). Even a hit "on the rim" lands on the
    /// skin.
    pub fn at(&self, place: f64) -> f64 {
        bessel(self.m, self.zero * 0.96 * place) / self.norm
    }
}

/// The `n`th mode of a free bar of even thickness, of its first: Euler's bar,
/// near `(2n + 1)^2 / 9`.
pub(super) fn bar_ratio(n: usize) -> f32 {
    ((free_wave(n + 1) / free_wave(2)).powi(2)) as f32
}

/// How far the wave turns along a free bar with `nodes` nodes (2 or more).
fn free_wave(nodes: usize) -> f64 {
    match nodes {
        2 => 4.730_040_744_9,
        3 => 7.853_204_624_1,
        4 => 10.995_607_838,
        n => (n as f64 - 0.5) * PI,
    }
}

/// The models of [`MODELS`], built once for all voices.
fn models() -> &'static [Model] {
    static TABLES: OnceLock<Vec<Model>> = OnceLock::new();
    TABLES.get_or_init(build_models)
}

fn build_models() -> Vec<Model> {
    use Shape::*;
    // A bar cut into an arch: the maker files the first overtones into tune, the
    // rest fall where they do.
    let filed = |ratios: &[f32], levels: &[f32], losses: &[f32]| -> Vec<Mode> {
        (0..ratios.len())
            .map(|k| mode(ratios[k], levels[k], losses[k], Bar(k + 1)))
            .collect()
    };
    let bar: Vec<Mode> = (1..=16)
        .map(|n| mode(bar_ratio(n), bar_ratio(n).powf(-0.3), 1.0, Bar(n)))
        .collect();
    let marimba = filed(
        &[1.0, 4.0, 10.0, 17.5, 25.8, 32.7],
        &[1.0, 0.8, 0.8, 0.6, 0.5, 0.4],
        &[1.0, 1.1, 1.2, 1.2, 1.2, 1.2],
    );
    let vibraphone = filed(
        &[1.0, 4.0, 10.67, 17.98, 23.68, 33.64],
        &[1.0, 0.6, 0.5, 0.4, 0.3, 0.3],
        &[1.0, 2.2, 2.2, 2.0, 2.0, 2.0],
    );
    let xylophone = filed(
        &[1.0, 3.0, 6.16, 10.6, 16.0, 22.3],
        &[1.0, 1.0, 1.0, 0.8, 0.6, 0.5],
        &[1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
    );
    // Measured kalimbas have their first overtone at 5.3 to 5.9 and the next near
    // 14, less than a tongue held firmly: the bridge gives.
    let kalimba = [
        mode(1.0, 1.0, 1.0, Tongue(1)),
        mode(5.4, 0.5, 3.0, Tongue(2)),
        mode(14.2, 0.35, 3.5, Tongue(3)),
        mode(27.5, 0.2, 3.5, Tongue(4)),
    ];
    let music_box = [
        mode(1.0, 1.0, 1.0, Tongue(1)),
        mode(6.267, 0.5, 1.8, Tongue(2)),
        mode(17.55, 0.35, 1.8, Tongue(3)),
        mode(34.39, 0.15, 1.8, Tongue(4)),
    ];
    // A free tube is a free bar. Its fourth, fifth and sixth modes are nearly
    // 2 : 3 : 4, and the ear hears the 1 that is not there.
    let tubular: Vec<Mode> = (1..=14)
        .map(|n| {
            let level = [
                0.12, 0.3, 0.5, 1.0, 0.95, 0.8, 0.6, 0.45, 0.33, 0.25, 0.2, 0.15, 0.12, 0.1,
            ];
            let ratio = bar_ratio(n) * 2.0 / bar_ratio(4);
            mode(ratio, level[n - 1], 1.0, Bar(n)).split(0.0004)
        })
        .collect();
    // A tuned church bell: hum, prime, tierce, quint, nominal and on (after
    // Rossing and Perrin).
    let church = [
        mode(0.5, 0.45, 0.5, Rim(0)),
        mode(1.0, 0.6, 0.9, Rim(1)),
        mode(1.183, 0.75, 0.8, Rim(0)),
        mode(1.506, 0.25, 1.6, Rim(1)),
        mode(2.0, 1.0, 1.2, Rim(0)),
        mode(2.514, 0.35, 1.4, Rim(1)),
        mode(2.662, 0.4, 1.4, Rim(1)),
        mode(3.011, 0.65, 1.2, Rim(0)),
        mode(4.166, 0.5, 1.2, Rim(0)),
        mode(5.433, 0.4, 1.2, Rim(0)),
        mode(6.796, 0.3, 1.2, Rim(0)),
        mode(8.215, 0.22, 1.2, Rim(0)),
    ]
    .map(|m| m.split(0.0009));
    // A small hand bell as measured, every mode a pair.
    let hand = [
        (1.0, 1.0, 0.0019, 0),
        (1.797, 0.2, 0.0041, 1),
        (2.521, 0.3, 0.0009, 0),
        (2.992, 0.7, 0.0011, 0),
        (3.796, 0.35, 0.0050, 1),
        (4.572, 0.3, 0.0014, 1),
        (5.038, 0.3, 0.0031, 0),
        (5.993, 0.2, 0.0050, 1),
        (6.428, 0.2, 0.0048, 0),
        (7.087, 0.16, 0.0014, 1),
        (7.437, 0.14, 0.0050, 1),
        (9.1, 0.1, 0.0030, 0),
    ]
    .map(|(ratio, level, split, circles)| mode(ratio, level, 1.0, Rim(circles)).split(split));
    let bowl = [
        (1.0, 1.0, 0.0026),
        (2.778, 0.85, 0.0021),
        (5.181, 0.5, 0.0014),
        (8.163, 0.3, 0.0011),
        (11.661, 0.2, 0.0009),
        (15.638, 0.12, 0.0008),
        (19.99, 0.08, 0.0008),
    ]
    .map(|(ratio, level, split)| mode(ratio, level, 1.0, Rim(0)).split(split));
    let glass = [
        (1.0, 1.0),
        (2.32, 0.8),
        (4.25, 0.6),
        (6.63, 0.45),
        (9.38, 0.3),
        (12.6, 0.2),
        (16.2, 0.14),
    ]
    .map(|(ratio, level)| mode(ratio, level, 1.0, Rim(0)).split(0.0016));
    // A pan's note is hammered until its first modes are harmonics. They trade
    // energy, so the octave swells after the hit; the notes around it answer.
    let pan = [
        mode(1.0, 1.0, 1.2, Whole),
        mode(2.003, 0.8, 0.9, Skin(1, 1)).rise(0.012),
        mode(3.01, 0.45, 1.0, Skin(1, 1)).rise(0.008),
        mode(4.02, 0.35, 1.0, Skin(2, 1)).rise(0.006),
        mode(1.497, 0.05, 0.7, Whole),
        mode(1.994, 0.16, 0.6, Whole),
        mode(5.05, 0.14, 1.4, Skin(2, 1)),
        mode(6.1, 0.12, 1.5, Skin(3, 1)),
        mode(7.3, 0.08, 1.6, Skin(3, 1)),
        mode(8.15, 0.07, 1.6, Skin(2, 2)),
        mode(9.6, 0.05, 1.8, Skin(3, 2)),
        mode(11.3, 0.04, 2.0, Skin(3, 2)),
    ];
    // An even skin over a shell. Its round modes push air as one and are heard
    // and spent first; the ones with nodal lines pump air from side to side.
    let mut skins: Vec<(f64, usize, usize)> = (0..9)
        .flat_map(|m| (1..5).map(move |n| (bessel_zero(m, n), m, n)))
        .collect();
    skins.sort_by(|a, b| a.0.total_cmp(&b.0));
    let drum: Vec<Mode> = skins
        .iter()
        .take(24)
        .map(|&(zero, m, n)| {
            let (level, loss) = match m {
                0 => (1.0, 1.25),
                1 => (0.55, 1.0),
                _ => (0.6 / m as f32, 0.9),
            };
            mode((zero / skins[0].0) as f32, level, loss, Skin(m, n))
        })
        .collect();
    // Air in the kettle and around the skin pulls the modes with nodal lines to
    // 2 : 3 : 4 : 5 : 6, and those are the ones that last. The note is (1,1).
    let timpani = [
        mode(1.0, 1.0, 1.7, Skin(1, 1)),
        mode(1.504, 0.8, 1.0, Skin(2, 1)),
        mode(1.983, 0.42, 0.85, Skin(3, 1)),
        mode(2.44, 0.35, 0.9, Skin(4, 1)),
        mode(2.894, 0.28, 1.0, Skin(5, 1)),
        mode(3.35, 0.25, 1.1, Skin(6, 1)),
        mode(3.79, 0.18, 1.3, Skin(7, 1)),
        mode(0.85, 0.5, 9.0, Skin(0, 1)),
        mode(1.742, 0.5, 8.0, Skin(0, 2)),
        mode(2.245, 0.4, 5.0, Skin(1, 2)),
        mode(2.8, 0.3, 4.0, Skin(2, 2)),
        mode(2.98, 0.3, 6.0, Skin(0, 3)),
        mode(3.46, 0.25, 4.0, Skin(3, 2)),
        mode(3.61, 0.2, 5.0, Skin(1, 3)),
        mode(4.23, 0.15, 2.0, Skin(8, 1)),
        mode(4.9, 0.12, 5.0, Skin(4, 2)),
    ];
    // The paste in its middle makes a tabla's first modes harmonics (Raman).
    let tabla = [
        mode(1.0, 0.7, 1.0, Skin(0, 1)),
        mode(2.0, 1.0, 0.9, Skin(1, 1)),
        mode(3.01, 0.8, 1.0, Skin(2, 1)).split(0.004),
        mode(4.01, 0.55, 1.1, Skin(3, 1)).split(0.004),
        mode(5.02, 0.4, 1.2, Skin(4, 1)).split(0.006),
        mode(6.08, 0.2, 1.4, Skin(2, 2)),
        mode(6.99, 0.2, 1.5, Skin(5, 1)),
        mode(8.01, 0.14, 1.6, Skin(3, 2)),
        mode(9.02, 0.1, 1.8, Skin(6, 1)),
    ];
    // The block's top is a wooden bar; the slot under it is a small box of air.
    let block = [
        mode(1.0, 1.0, 1.0, Bar(1)),
        mode(1.42, 0.45, 1.8, Whole),
        mode(2.572, 0.7, 1.0, Bar(2)),
        mode(3.35, 0.2, 1.2, Whole),
        mode(4.644, 0.45, 1.0, Bar(3)),
        mode(6.984, 0.35, 1.0, Bar(4)),
        mode(9.723, 0.25, 1.0, Bar(5)),
        mode(12.0, 0.2, 1.0, Bar(6)),
    ];
    // Two bars, free at both ends, and never cut to the same length: the hand that is hollow
    // under one of them holds up its lowest mode, the other is damped by the fist.
    let claves = [
        mode(1.0, 1.0, 1.0, Whole),
        mode(0.922, 0.65, 2.2, Whole),
        mode(1.17, 0.12, 1.3, Whole),
        mode(2.54, 0.3, 1.6, Whole),
        mode(2.756, 0.45, 1.3, Whole),
        mode(4.98, 0.12, 1.5, Whole),
        mode(5.404, 0.16, 1.3, Whole),
    ];
    // A stick laid on a drum and struck down on its rim: the skin gives one low thump (the
    // note), the stick and the shell a crowd of short modes above it, none of them a pitch.
    let cross_stick = [
        mode(1.0, 1.0, 1.0, Whole),
        mode(1.57, 0.4, 1.3, Whole),
        mode(2.4, 0.3, 1.3, Whole),
        mode(4.35, 0.4, 1.2, Whole),
        mode(5.15, 0.65, 0.9, Whole),
        mode(5.9, 0.45, 1.1, Whole),
        mode(6.95, 0.5, 0.9, Whole),
        mode(8.3, 0.45, 1.0, Whole),
        mode(10.1, 0.45, 1.0, Whole),
        mode(12.4, 0.42, 1.0, Whole),
        mode(15.3, 0.42, 1.0, Whole),
        mode(18.7, 0.4, 1.0, Whole),
        mode(23.6, 0.36, 1.0, Whole),
        mode(29.8, 0.3, 1.0, Whole),
        mode(38.5, 0.24, 1.0, Whole),
        mode(49.0, 0.16, 1.0, Whole),
    ];
    // Two walls that swing together and against each other, a fifth apart.
    let cowbell = [
        mode(1.0, 1.0, 1.0, Rim(0)),
        mode(1.482, 0.95, 1.0, Rim(0)),
        mode(2.43, 0.3, 1.3, Rim(1)),
        mode(3.12, 0.35, 1.3, Rim(0)),
        mode(4.21, 0.35, 1.3, Rim(1)),
        mode(5.44, 0.3, 1.4, Rim(0)),
        mode(6.6, 0.24, 1.4, Rim(1)),
        mode(8.27, 0.2, 1.5, Rim(0)),
        mode(9.9, 0.16, 1.5, Rim(1)),
        mode(11.7, 0.12, 1.5, Rim(0)),
        mode(13.9, 0.1, 1.5, Rim(1)),
        mode(16.3, 0.08, 1.5, Rim(0)),
    ];
    // A free plate, a third longer than wide.
    let mut plates: Vec<(f64, usize, usize)> = (0..12)
        .flat_map(|m| (0..12).map(move |n| (free_plate(m, n, 1.37), m, n)))
        .filter(|(f, _, _)| *f > 0.0)
        .collect();
    plates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let plate: Vec<Mode> = plates
        .iter()
        .take(MODES)
        .map(|&(f, m, n)| {
            let ratio = (f / plates[0].0) as f32;
            mode(ratio, ratio.powf(-0.25), 1.0, Plate(m, n))
        })
        .collect();
    // A gong with a boss: the note and its octave, a crowd above that the first
    // swing feeds, so it opens up after the hit.
    let gong: Vec<Mode> = (0..MODES)
        .map(|k| match k {
            0 => mode(1.0, 1.0, 0.6, Rim(0)),
            1 => mode(1.985, 0.8, 0.8, Rim(0)),
            _ => {
                let i = (k - 2) as f32;
                // Fixed, scattered: no law fits a hammered plate.
                let scatter = ((k * 37 % 29) as f32 / 29.0 - 0.5) * 0.22;
                let ratio = 1.47 + 0.46 * i + 0.012 * i * i + scatter;
                let level = 0.8 * ratio.powf(-0.4);
                mode(ratio, level, 1.0, Rim(k % 3)).rise(0.004 + 0.0022 * i)
            }
        })
        .collect();
    // Hammered strings, two to a note, a little stiff.
    let string: Vec<Mode> = (1..=MODES)
        .map(|n| {
            let (k, stiff) = (n as f32, 0.000_25);
            let ratio = k * ((1.0 + stiff * k * k) / (1.0 + stiff)).sqrt();
            let level = k.powf(-0.4) / (1.0 + (k / 18.0).powi(2));
            mode(ratio, level, 1.0, String(n)).split(0.0011)
        })
        .collect();

    // In the order of MODELS: modes, losses, contact in ms, place, knock.
    vec![
        Model::new(&bar, loss(0.6, 0.5, 0.06), 0.24, 0.18, 0.6),
        Model::new(&marimba, loss(1.0, 22.0, 3.0), 0.9, 0.16, 1.0),
        Model::new(&vibraphone, loss(0.45, 0.6, 0.12), 0.8, 0.16, 0.6),
        Model::new(&xylophone, loss(2.0, 22.0, 3.0), 0.32, 0.2, 1.3),
        Model::new(&kalimba, loss(2.2, 2.5, 0.5), 0.3, 0.85, 1.0),
        Model::new(&music_box, loss(1.4, 1.0, 0.2), 0.15, 0.9, 0.7),
        Model::new(&tubular, loss(0.35, 0.5, 0.1), 0.4, 0.97, 0.6),
        Model::new(&church, loss(0.2, 0.4, 0.14), 0.45, 0.95, 0.4),
        Model::new(&hand, loss(0.6, 0.6, 0.15), 0.4, 0.95, 0.4),
        Model::new(&bowl, loss(0.25, 0.25, 0.1), 1.1, 1.0, 0.4),
        Model::new(&glass, loss(1.2, 2.5, 0.4), 0.3, 1.0, 0.5),
        Model::new(&pan, loss(3.6, 1.8, 0.8), 0.9, 0.35, 0.7),
        Model::new(&drum, loss(5.5, 10.0, 5.0), 1.5, 0.3, 1.4),
        Model::new(&timpani, loss(2.4, 2.5, 2.0), 1.9, 0.72, 1.0),
        Model::new(&tabla, loss(4.5, 5.0, 2.0), 0.6, 0.5, 1.2),
        Model::new(&block, loss(22.0, 26.0, 3.0), 0.24, 0.25, 1.4),
        Model::new(&cowbell, loss(8.0, 6.0, 0.8), 0.22, 0.9, 0.9),
        Model::new(&plate, loss(2.0, 1.5, 0.3), 0.3, 0.55, 0.9),
        Model::new(&gong, loss(0.65, 0.6, 0.15), 2.2, 0.8, 0.5),
        Model::new(&string, loss(0.9, 1.3, 0.25), 0.5, 0.75, 0.9),
        Model::new(&claves, loss(4.0, 5.0, 1.5), 0.16, 0.5, 0.5),
        Model::new(&cross_stick, loss(55.0, 12.0, 1.0), 0.16, 0.5, 0.8),
    ]
}

/// The frequency of a free plate's mode with `m` and `n` nodal lines, `long`
/// times as long as wide (Warburton's formula, any unit).
pub(super) fn free_plate(m: usize, n: usize, long: f64) -> f64 {
    let terms = |n: usize| -> (f64, f64, f64) {
        match n {
            0 => (0.0, 0.0, 0.0),
            1 => (0.0, 0.0, 12.0 / (PI * PI)),
            2 => (1.506, 1.248, 5.017),
            n => {
                let g = n as f64 - 0.5;
                let h = g * g * (1.0 - 2.0 / (g * PI));
                (g, h, g * g * (1.0 + 6.0 / (g * PI)))
            }
        }
    };
    const POISSON: f64 = 0.3;
    let ((gx, hx, jx), (gy, hy, jy)) = (terms(m), terms(n));
    let twist = POISSON * hx * hy + (1.0 - POISSON) * jx * jy;
    (gx.powi(4) + (gy * long).powi(4) + 2.0 * long * long * twist).sqrt()
}

/// How much of a mode that swings `x` times while it lasts a raised-cosine push
/// leaves: 1 for a slow mode, a half at 1, little from 2 on (with its sign).
#[inline(always)]
fn hann(x: f32) -> f32 {
    let x = x.max(1e-3);
    let gap = 1.0 - x * x;
    // Around 1 both parts are 0 and the value is a half.
    let den = if gap.abs() < 0.01 { 1.0 } else { gap };
    let value = sin_cycle(0.5 * x) / (std::f32::consts::PI * x * den);
    if gap.abs() < 0.01 {
        0.5
    } else {
        value
    }
}

/// A mallet's push: its soft outside lies on for the whole contact, its core
/// comes through in the middle for a quarter of it, the more the harder the hit.
#[derive(Clone, Copy, Default)]
struct Push {
    /// The frame it has come to, its length, and its core's.
    at: usize,
    length: usize,
    core: usize,
    /// The core's part of the push.
    hard: f32,
    /// What a bent pitch comes down by while it lasts, as a ratio.
    sinks: f32,
}

impl Push {
    fn new(seconds: f32, hard: f32, sample_rate: f32) -> Push {
        let length = ((seconds * sample_rate).round() as usize).max(2);
        Push {
            at: 0,
            length,
            core: (length / 4).max(2),
            hard,
            sinks: 1.0,
        }
    }

    fn lasts(&self) -> bool {
        self.at < self.length
    }

    /// The next frames; the whole push adds up to 1.
    fn fill(&mut self, out: &mut [f32]) {
        let bump = |i: usize, from: usize, length: usize| {
            let i = i.wrapping_sub(from);
            if i < length {
                let turn = 1.0 / length as f32;
                turn * (1.0 - sin_cycle((i as f32 + 0.5) * turn + 0.25))
            } else {
                0.0
            }
        };
        for (i, out) in out.iter_mut().enumerate() {
            let i = self.at + i;
            let core = bump(i, (self.length - self.core) / 2, self.core);
            *out = (1.0 - self.hard) * bump(i, 0, self.length) + self.hard * core;
        }
        self.at += out.len();
    }

    /// How far it holds a mode with `turn` swings per frame aside at its height,
    /// of what the same push all at once would.
    fn holds(&self, turn: f32) -> f32 {
        let height = (1.0 - self.hard) / self.length as f32 + self.hard / self.core as f32;
        (height / (std::f32::consts::PI * turn)).min(1.0)
    }

    /// How much of a mode with `turn` swings per frame it leaves.
    #[inline(always)]
    fn reach(&self, turn: f32) -> f32 {
        let outside = (1.0 - self.hard) * hann(turn * self.length as f32);
        (outside + self.hard * hann(turn * self.core as f32)).abs()
    }
}

type Lanes = [f32; LANES];

/// The ringing modes and the gains they are heard with.
#[derive(Clone)]
struct Bank {
    /// One frame's turn: cosine and sine of the angle, times the loss.
    cos: [f32; SLOTS],
    sin: [f32; SLOTS],
    x: [f32; SLOTS],
    y: [f32; SLOTS],
    left: [f32; SLOTS],
    right: [f32; SLOTS],
}

/// What moves the modes over a stretch of frames.
struct Drive<'a> {
    push: &'a [f32],
    push_gain: &'a [f32; SLOTS],
    input: &'a [f32],
    input_gain: &'a [f32; SLOTS],
}

#[inline(always)]
fn lanes(from: &[f32; SLOTS], group: usize) -> Lanes {
    std::array::from_fn(|k| from[group * LANES + k])
}

impl Bank {
    fn new() -> Bank {
        Bank {
            cos: [0.0; SLOTS],
            sin: [0.0; SLOTS],
            x: [0.0; SLOTS],
            y: [0.0; SLOTS],
            left: [0.0; SLOTS],
            right: [0.0; SLOTS],
        }
    }

    fn silence(&mut self) {
        self.x = [0.0; SLOTS];
        self.y = [0.0; SLOTS];
    }

    /// Runs eight modes for some frames and adds them to the sums. With `GLIDE`
    /// the gains go to `to`, which they reach after `until` frames.
    #[inline(always)]
    fn ring<const DRIVEN: bool, const GLIDE: bool>(
        &mut self,
        group: usize,
        drive: &Drive<'_>,
        to: (&[f32; SLOTS], &[f32; SLOTS]),
        until: usize,
        sums: &mut [[Lanes; 2]],
    ) {
        let (cos, sin) = (lanes(&self.cos, group), lanes(&self.sin, group));
        let (mut x, mut y) = (lanes(&self.x, group), lanes(&self.y, group));
        let (mut left, mut right) = (lanes(&self.left, group), lanes(&self.right, group));
        let (pushed, fed) = (
            lanes(drive.push_gain, group),
            lanes(drive.input_gain, group),
        );
        let part = 1.0 / until.max(1) as f32;
        let (to_left, to_right) = (lanes(to.0, group), lanes(to.1, group));
        let step_left: Lanes = std::array::from_fn(|k| (to_left[k] - left[k]) * part);
        let step_right: Lanes = std::array::from_fn(|k| (to_right[k] - right[k]) * part);
        for (i, sum) in sums.iter_mut().enumerate() {
            let (p, e) = if DRIVEN {
                (drive.push[i], drive.input[i])
            } else {
                (0.0, 0.0)
            };
            let [sum_left, sum_right] = sum;
            for k in 0..LANES {
                let mut nx = cos[k] * x[k] - sin[k] * y[k];
                if DRIVEN {
                    nx += pushed[k] * p + fed[k] * e;
                }
                let ny = sin[k] * x[k] + cos[k] * y[k];
                x[k] = nx;
                y[k] = ny;
                if GLIDE {
                    left[k] += step_left[k];
                    right[k] += step_right[k];
                }
                sum_left[k] += ny * left[k];
                sum_right[k] += ny * right[k];
            }
        }
        let at = group * LANES;
        self.x[at..at + LANES].copy_from_slice(&x);
        self.y[at..at + LANES].copy_from_slice(&y);
        if GLIDE {
            self.left[at..at + LANES].copy_from_slice(&left);
            self.right[at..at + LANES].copy_from_slice(&right);
        }
    }

    /// Whether the group has any sound left; puts it to rest if not.
    fn awake(&mut self, group: usize) -> bool {
        let at = group * LANES;
        let (x, y) = (&mut self.x[at..at + LANES], &mut self.y[at..at + LANES]);
        let mut most = 0.0f32;
        for k in 0..LANES {
            most = most.max(x[k].abs()).max(y[k].abs());
        }
        if most > SILENT && most < 1e6 {
            return true;
        }
        if most != 0.0 {
            x.fill(0.0);
            y.fill(0.0);
        }
        false
    }
}

/// The settings the modes' turns were last worked out for.
#[derive(Clone, Copy, PartialEq)]
struct Tuning {
    hz: f32,
    decay: f32,
    damping: f32,
    stretch: f32,
    beat: f32,
    release: f32,
    model: usize,
    material: usize,
}

/// The settings the gains were last worked out for.
#[derive(Clone, Copy, PartialEq)]
struct Voicing {
    brightness: f32,
    width: f32,
}

/// The sound of the mallet itself: a short burst of noise, as dull as the mallet
/// is soft.
#[derive(Clone, Copy, Default)]
struct Knock {
    gain: f32,
    /// A critically damped swell and its coefficient.
    env: [f32; 2],
    fall: f32,
    low: [f32; 2],
    coef: f32,
}

impl Knock {
    fn hit(&mut self, gain: f32, contact: f32, sample_rate: f32) {
        if gain <= 0.0 {
            return;
        }
        let time = contact.max(0.000_4).min(0.004);
        self.fall = 1.0 - kit::time_coef(time, sample_rate);
        self.coef = kit::one_pole((0.8 / contact).min(9_000.0), sample_rate);
        // The filter's own loss of level, taken out.
        let pole = 1.0 - self.coef;
        let power = self.coef.powi(4) * (1.0 + pole * pole) / (1.0 - pole * pole).powi(3);
        self.gain = gain / power.max(1e-9).sqrt();
        // What is left of the last one goes on under this one.
        self.env[0] = self.env[0].max((1.0 - self.fall) * std::f32::consts::E);
    }

    fn sounds(&self) -> bool {
        self.gain != 0.0
    }

    #[inline(always)]
    fn next(&mut self, rng: &mut Rng) -> f32 {
        self.env[1] = self.fall * (self.env[1] + self.env[0]);
        self.env[0] *= self.fall;
        self.low[0] += self.coef * (rng.bipolar() - self.low[0]);
        self.low[1] += self.coef * (self.low[0] - self.low[1]);
        self.low[1] * self.env[1] * self.gain
    }

    fn settle(&mut self) {
        if self.env[1] + self.env[0] < 1e-6 {
            *self = Knock::default();
        }
    }
}

/// How loud (RMS, the louder side) modes that swing this wide are through these
/// gains.
fn loudness(swings: &[f32; SLOTS], ears: &[[f32; SLOTS]; 2]) -> f32 {
    let mut sums = [[0.0f32; LANES]; 2];
    for group in 0..SLOTS / LANES {
        for k in 0..LANES {
            let i = group * LANES + k;
            for side in 0..2 {
                let heard = swings[i] * ears[side][i];
                sums[side][k] += heard * heard;
            }
        }
    }
    let [left, right] = sums.map(|sum| 0.5 * sum.iter().sum::<f32>());
    left.max(right).sqrt()
}

/// What rang when a new hit came, fading under it: a bar that is hit again is
/// touched by the mallet, and a voice that moves to another note leaves its old
/// bar behind.
struct Ghost {
    bank: Bank,
    left: usize,
    length: usize,
}

/// The controls over a block, a value per frame.
struct Controls<'a> {
    hz: &'a [f32],
    hardness: &'a [f32],
    position: &'a [f32],
    decay: &'a [f32],
    damping: &'a [f32],
    brightness: &'a [f32],
    stretch: &'a [f32],
    beat: &'a [f32],
    width: &'a [f32],
    gain: &'a [f32],
    /// The sound coming in, if there is any.
    fed: Option<&'a [f32]>,
}

/// The settings that are read at a hit or as they are.
#[derive(Clone, Copy, Default)]
struct Settings {
    model: usize,
    material: usize,
    noise: f32,
    bend: f32,
    damper: bool,
    release: f32,
    vel_level: f32,
    vel_hardness: f32,
    variation: f32,
    strike: f32,
    input: f32,
}

pub struct Modal {
    pitch: Pitch,
    gate: Gate,
    hardness: Lane,
    position: Lane,
    decay: Lane,
    damping: Lane,
    brightness: Lane,
    stretch: Lane,
    beat: Lane,
    width: Lane,
    gain: Lane,
    fed: Vec<f32>,
    octaves: f32,
    semis: f32,
    cents: f32,
    body: Body,
}

/// The struck thing and what strikes it.
struct Body {
    sample_rate: f32,
    models: &'static [Model],
    set: Settings,
    rng: Rng,
    /// The key is up and the damper lies on.
    damped: bool,

    bank: Bank,
    ghost: Ghost,
    /// Where the gains will be at the next look, and where they are going.
    next: [[f32; SLOTS]; 2],
    goal: [[f32; SLOTS]; 2],
    gliding: bool,
    /// How much of the way to the goal a look covers.
    glide: f32,
    /// Each mode's frequency and loss, as last worked out, and how well it would be
    /// heard if ears had no upper end, both sides together.
    hz: [f32; SLOTS],
    fall: [f32; SLOTS],
    /// Whether the modes come in pairs just now.
    paired: bool,
    heard: [f32; MODES],
    /// How much of each one ears do hear: 0 on top.
    seen: [f32; MODES],
    /// The gains if they heard all of it.
    whole: [[f32; SLOTS]; 2],
    tuning: Option<Tuning>,
    voicing: Option<Voicing>,
    /// Frames to the next look at the controls.
    until: usize,

    push: Push,
    push_gain: [f32; SLOTS],
    /// The pitch of the last hit.
    struck_hz: f32,
    /// How far that hit has bent it, in semitones, and what is left of the bend
    /// from look to look.
    bent: f32,
    unbend: f32,
    knock: Knock,

    /// What an input wakes, the place that was worked out for, and how much of
    /// it is let in: now, and what that changes by per frame.
    input_gain: [f32; SLOTS],
    input_place: Option<f32>,
    let_in: f32,
    let_in_step: f32,
    /// What came in since the last look, and the most a frame may bring.
    poured: f32,
    most_in: f32,
}

impl VoiceModule for Modal {
    const SPEC: NodeSpec = NodeSpec::module(
        "modal",
        "Struck bar, bell or drum",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            audio_in(PortId::AudioInput0, "Strike with"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Hardness"),
            modulated(PortId::ParamMod2, "Position"),
            modulated(PortId::ParamMod3, "Decay"),
            modulated(PortId::ParamMod4, "Brightness"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("model", "Model", MODELS, 1),
            ParamSpec::enumeration("material", "Material", MATERIALS, 0),
            ParamSpec::float("hardness", "Mallet hardness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("position", "Strike position", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("decay", "Decay", 0.05, 10.0, 1.0)
                .unit("x")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("damping", "Damping of highs", 0.0, 1.0, 0.5),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("stretch", "Stretch partials", -1.0, 1.0, 0.0),
            ParamSpec::float("beat", "Beating", 0.0, 10.0, 0.0).unit("Hz"),
            ParamSpec::float("noise", "Mallet noise", 0.0, 1.0, 0.2),
            ParamSpec::float("bend", "Pitch drop", 0.0, 12.0, 0.0).unit("st"),
            ParamSpec::boolean("damper", "Damp on release", false),
            ParamSpec::float("release", "Release", 0.02, 5.0, 0.15)
                .unit("s")
                .log(),
            ParamSpec::float("vel_level", "Velocity to level", 0.0, 1.0, 0.75),
            ParamSpec::float("vel_hardness", "Velocity to hardness", 0.0, 1.0, 0.5),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.3),
            ParamSpec::float("strike", "Strike level", 0.0, 1.0, 1.0),
            ParamSpec::float("input", "Input level", 0.0, 2.0, 1.0),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.5),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0).unit("cents"),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Modal {
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            hardness: lane(HARDNESS),
            position: lane(POSITION),
            decay: lane(DECAY),
            damping: lane(DAMPING),
            brightness: lane(BRIGHTNESS),
            stretch: lane(STRETCH),
            beat: lane(BEAT),
            width: lane(WIDTH),
            gain: lane(GAIN),
            fed: vec![0.0; ctx.block_size],
            octaves: 0.0,
            semis: 0.0,
            cents: 0.0,
            body: Body::new(ctx),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let set = &mut self.body.set;
        match index {
            MODEL => {
                set.model = (value as usize).min(MODELS.len() - 1);
                self.body.rest_unused();
                self.body.voicing = None;
                self.body.input_place = None;
            }
            MATERIAL => set.material = (value as usize).min(LOSSES.len()),
            HARDNESS => self.hardness.set(value),
            POSITION => self.position.set(value),
            DECAY => self.decay.set(value),
            DAMPING => self.damping.set(value),
            BRIGHTNESS => self.brightness.set(value),
            STRETCH => self.stretch.set(value),
            BEAT => self.beat.set(value),
            NOISE => set.noise = value,
            BEND => set.bend = value,
            DAMPER => set.damper = value != 0.0,
            RELEASE => set.release = value,
            VEL_LEVEL => set.vel_level = value,
            VEL_HARDNESS => set.vel_hardness = value,
            VARIATION => set.variation = value,
            STRIKE => set.strike = value,
            INPUT => {
                set.input = value;
                self.body.input_place = None;
            }
            WIDTH => self.width.set(value),
            DETUNE_OCT => self.octaves = value,
            DETUNE_SEMI => self.semis = value,
            DETUNE_CENTS => self.cents = value,
            GAIN => self.gain.set(value),
            _ => {}
        }
        if matches!(index, DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS) {
            self.pitch
                .tune(12.0 * self.octaves + self.semis + 0.01 * self.cents);
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let fed = self.body.set.input > 0.0 && kit::connected(inputs, PortId::AudioInput0);
        if fed {
            let input = &mut self.fed[..frames];
            kit::mix_input(inputs, PortId::AudioInput0, input);
            for x in input {
                // Whatever a sound can be passes; NaN and the like do not.
                *x = if x.abs() < 64.0 { *x } else { 0.0 };
            }
        }
        let controls = Controls {
            hz: self.pitch.fill(inputs, frames),
            hardness: self.hardness.fill(inputs, frames),
            position: self.position.fill(inputs, frames),
            decay: self.decay.fill(inputs, frames),
            damping: self.damping.fill(inputs, frames),
            brightness: self.brightness.fill(inputs, frames),
            stretch: self.stretch.fill(inputs, frames),
            beat: self.beat.fill(inputs, frames),
            width: self.width.fill(inputs, frames),
            gain: self.gain.fill(inputs, frames),
            fed: fed.then_some(&self.fed[..frames]),
        };
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let Some(left) = left else { return };
        let mut outs = [
            &mut left[..frames],
            right.map_or(&mut [], |r| &mut r[..frames]),
        ];

        let body = &mut self.body;
        body.damped = body.set.damper && !self.gate.is_on();
        let mut from = 0;
        while let Some((at, edge)) = self.gate.next(inputs, PortId::CombinedGate, from, frames) {
            body.run(from, at, &controls, &mut outs);
            body.damped = body.set.damper && edge == Edge::Off;
            if edge == Edge::On {
                body.hit(at, kit::velocity(inputs, at), &controls);
            }
            // The frame of the edge is the first of what follows.
            body.until = 0;
            body.run(at, at + 1, &controls, &mut outs);
            from = at + 1;
        }
        body.run(from, frames, &controls, &mut outs);
        body.knock.settle();
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.body.reset();
    }

    fn keeps_sounding(&self) -> bool {
        // A hit whose gate closed in the same block has yet to be heard.
        self.body.push.lasts()
    }
}

impl Body {
    fn new(ctx: &Context) -> Body {
        Body {
            sample_rate: ctx.sample_rate,
            models: models(),
            set: Settings::default(),
            rng: Rng::new(ctx.seed),
            damped: false,
            bank: Bank::new(),
            ghost: Ghost {
                bank: Bank::new(),
                left: 0,
                length: ((0.004 * ctx.sample_rate) as usize).max(1),
            },
            next: [[0.0; SLOTS]; 2],
            goal: [[0.0; SLOTS]; 2],
            gliding: false,
            glide: kit::time_coef(0.004, ctx.sample_rate / GRID as f32),
            hz: [440.0; SLOTS],
            fall: [1.0; SLOTS],
            paired: false,
            heard: [0.0; MODES],
            seen: [0.0; MODES],
            whole: [[0.0; SLOTS]; 2],
            tuning: None,
            voicing: None,
            until: 0,
            push: Push::default(),
            push_gain: [0.0; SLOTS],
            struck_hz: 0.0,
            bent: 0.0,
            unbend: 0.0,
            knock: Knock::default(),
            input_gain: [0.0; SLOTS],
            input_place: None,
            let_in: 1.0,
            let_in_step: 0.0,
            poured: 0.0,
            most_in: 0.0,
        }
    }

    fn reset(&mut self) {
        self.bank.silence();
        self.ghost.left = 0;
        self.damped = false;
        self.gliding = false;
        self.tuning = None;
        self.voicing = None;
        self.until = 0;
        self.push = Push::default();
        self.struck_hz = 0.0;
        self.bent = 0.0;
        self.knock = Knock::default();
        self.input_place = None;
        self.let_in = 1.0;
        self.let_in_step = 0.0;
        self.poured = 0.0;
    }

    fn model(&self) -> &'static Model {
        &self.models[self.set.model]
    }

    /// The groups of eight modes the model has, its twins after them.
    fn groups(&self) -> impl Iterator<Item = usize> {
        let used = self.model().slots() / LANES;
        (0..SLOTS / LANES).filter(move |g| g % (MODES / LANES) < used)
    }

    /// Puts to rest the modes that the model does not have: nothing runs them, and
    /// they would ring on when a model that has them comes back.
    fn rest_unused(&mut self) {
        let used = self.model().slots();
        for half in [0, MODES] {
            self.bank.x[half + used..half + MODES].fill(0.0);
            self.bank.y[half + used..half + MODES].fill(0.0);
        }
    }

    fn awake(&mut self) -> bool {
        self.groups()
            .fold(false, |any, group| self.bank.awake(group) || any)
    }

    /// Renders the frames `from..to`, in which the gate does nothing.
    fn run(&mut self, from: usize, to: usize, controls: &Controls<'_>, outs: &mut [&mut [f32]; 2]) {
        let mut at = from;
        while at < to {
            if self.until == 0 {
                self.look(at, controls);
                self.until = GRID;
            }
            let n = self.until.min(to - at);
            self.sound(at, n, controls, outs);
            self.until -= n;
            at += n;
        }
    }

    /// Follows the pitch and the controls, once every [`GRID`] frames.
    fn look(&mut self, at: usize, controls: &Controls<'_>) {
        if controls.fed.is_none() && !self.push.lasts() && !self.awake() {
            // At rest: whatever moves meanwhile is looked up at the next hit.
            self.tuning = None;
            return;
        }
        self.follow(at, controls);
        if self.gliding && !self.awake() {
            // Nothing rings: gains on their way up would swallow the start of what
            // comes in.
            self.arrive();
        }
        self.bent *= self.unbend;
        if controls.fed.is_some() {
            self.open_input(controls.position[at]);
        }
        if self.gliding {
            let mut far = 0.0f32;
            for (side, goal) in self.goal.iter().enumerate() {
                let now = [&self.bank.left, &self.bank.right][side];
                let next = &mut self.next[side];
                for k in 0..SLOTS {
                    let way = goal[k] - now[k];
                    next[k] = now[k] + self.glide * way;
                    far = far.max(way.abs());
                }
            }
            if far < 1e-5 {
                self.arrive();
            }
        }
    }

    /// The gains are where they are going.
    fn arrive(&mut self) {
        self.bank.left = self.goal[0];
        self.bank.right = self.goal[1];
        self.next = self.goal;
        self.gliding = false;
    }

    /// Works out the modes' turns and gains if anything they hang on has moved.
    fn follow(&mut self, at: usize, controls: &Controls<'_>) {
        let bend = if self.bent > 1e-3 {
            semitones(self.bent)
        } else {
            1.0
        };
        let tuning = Tuning {
            hz: controls.hz[at] * bend,
            decay: controls.decay[at],
            damping: controls.damping[at],
            stretch: controls.stretch[at],
            beat: controls.beat[at],
            release: if self.damped { self.set.release } else { 0.0 },
            model: self.set.model,
            material: self.set.material,
        };
        let voicing = Voicing {
            brightness: controls.brightness[at],
            width: controls.width[at],
        };
        let retuned = self.tuning != Some(tuning);
        if retuned {
            self.tuning = Some(tuning);
            self.tune(&tuning);
        }
        if retuned || self.voicing != Some(voicing) {
            self.voicing = Some(voicing);
            self.balance(&voicing);
        }
    }

    fn tune(&mut self, t: &Tuning) {
        let model = self.model();
        let own = match t.material {
            0 => model.own,
            m => LOSSES[m - 1],
        };
        let ratio_of = 1.0 + 0.25 * t.stretch;
        // An eighth to eight times the difference to the lowest losses.
        let high = exp2((t.damping - 0.5) * 6.0);
        let base = own.at(t.hz * 1e-3);
        let slower = 1.0 / t.decay;
        // The felt takes the high modes first.
        let felt = if t.release > 0.0 {
            6.9 / t.release
        } else {
            0.0
        };
        let used = model.slots();
        for k in 0..used {
            let octaves = model.log_ratio[k] * ratio_of;
            let hz = t.hz * exp2(octaves);
            let apart = 0.5 * (model.split[k] * hz + t.beat * model.beat[k]);
            // A rising mode is the difference of two on one pitch.
            let apart = if model.rise[k] > 0.0 { 0.0 } else { apart };
            let more = own.at(hz * 1e-3) * model.loss[k] - base;
            let fall = (base + more.min(0.0) + more.max(0.0) * high) * slower
                + felt * exp2(0.35 * octaves.max(0.0));
            self.hz[k] = hz - apart;
            self.hz[MODES + k] = hz + apart;
            self.fall[k] = fall;
            self.fall[MODES + k] = fall + model.rise[k];
        }
        self.paired = model.paired || t.beat > 0.0;
        self.turn(0, used);
        // (Twins that ring go on doing so when the beating is turned off.)
        if self.paired || self.bank.x[MODES..].iter().any(|x| *x != 0.0) {
            self.turn(MODES, used);
        }
    }

    /// The turns of `count` modes from `first` on, from their pitches and losses.
    fn turn(&mut self, first: usize, count: usize) {
        let per_frame = 1.0 / self.sample_rate;
        let bank = &mut self.bank;
        for k in first..(first + count).min(SLOTS) {
            // The cosine by way of the half angle, and the length set to 1: a
            // cosine near 1 that is off by a hair is a wrong decay.
            let turn = (self.hz[k] * per_frame).min(0.49);
            let half = sin_cycle(0.5 * turn);
            let (cos, sin) = (1.0 - 2.0 * half * half, sin_cycle(turn));
            let x = self.fall[k] * per_frame;
            // exp(-x), never negative.
            let keep = 1.0 / (1.0 + x * (1.0 + x * (0.5 + x * (1.0 / 6.0))));
            let keep = keep * (1.5 - 0.5 * (cos * cos + sin * sin));
            bank.cos[k] = keep * cos;
            bank.sin[k] = keep * sin;
        }
    }

    /// Works out how well each mode is heard on each side.
    fn balance(&mut self, v: &Voicing) {
        let model = self.model();
        // Up to 9 dB an octave darker or brighter.
        let tilt = (v.brightness - 0.5) * 3.0;
        // Nobody hears the ones on top, and they would fold back.
        let top = (0.45 * self.sample_rate).min(19_000.0);
        let fade = 1.0 / (0.15 * top);
        for k in 0..model.slots() {
            let seen = ((top - self.hz[MODES + k]) * fade).max(0.0).min(1.0);
            let whole = model.level[k] * exp2(tilt * model.log_ratio[k]);
            let lean = v.width * model.pan[k];
            // A mode's twin stands across from it.
            let twin_lean = v.width
                * if model.pan[k] == 0.0 {
                    0.5
                } else {
                    -model.pan[k]
                };
            let twin_lean = if model.rise[k] > 0.0 { lean } else { twin_lean };
            self.heard[k] = whole;
            self.seen[k] = seen;
            for (at, lean) in [(k, lean), (MODES + k, twin_lean)] {
                for (side, gain) in [1.0 - lean, 1.0 + lean].into_iter().enumerate() {
                    self.whole[side][at] = whole * gain;
                    self.goal[side][at] = whole * seen * gain;
                }
            }
        }
        // What was hit as a dull thing and is a bright one now has highs that
        // nobody meant to be heard: louder than a full hit it does not get.
        let power = self.power(&self.goal);
        const FULL: f32 = 2.0 * LEVEL * LEVEL;
        if power > FULL {
            let now = self.power(&[self.bank.left, self.bank.right]);
            let less = (now.max(FULL) / power).min(1.0).sqrt();
            for gain in self.goal.iter_mut().flatten() {
                *gain *= less;
            }
            // The next hit is normal again.
            self.voicing = None;
        }
        self.gliding = true;
    }

    /// How loud what rings now would be with these gains: its mean square, of the
    /// louder side.
    fn power(&self, gains: &[[f32; SLOTS]; 2]) -> f32 {
        let bank = &self.bank;
        let mut sums = [[0.0f32; LANES]; 2];
        for group in 0..SLOTS / LANES {
            for k in 0..LANES {
                let i = group * LANES + k;
                let swing = bank.x[i] * bank.x[i] + bank.y[i] * bank.y[i];
                sums[0][k] += swing * gains[0][i] * gains[0][i];
                sums[1][k] += swing * gains[1][i] * gains[1][i];
            }
        }
        let [left, right] = sums.map(|sum| 0.5 * sum.iter().sum::<f32>());
        left.max(right)
    }

    /// How a push at `place` moves the modes: fills `gains` so that it is one full
    /// hit. `hard` is the velocity, `twins` how the two halves of a mode share it,
    /// `reached` how much of each mode is there to be moved.
    fn full_hit(
        &self,
        place: f32,
        push: &Push,
        hard: f32,
        twins: [f32; 2],
        reached: &[f32; MODES],
        gains: &mut [f32; SLOTS],
    ) {
        let model = self.model();
        let mut shape = [0.0; MODES];
        model.shape_at(place, &mut shape);
        // The loudness over the first tenth of a second.
        const WINDOW: f32 = 0.1;
        const LOG2_E: f32 = std::f32::consts::LOG2_E;
        let per_frame = 1.0 / self.sample_rate;
        let mut power = 0.0f32;
        let mut size = [0.0f32; MODES];
        for (shape, reached) in shape.iter_mut().zip(reached) {
            *shape *= reached;
        }
        let mut pressed = 0.0f32;
        for k in 0..model.modes {
            let turn = self.hz[k] * per_frame;
            let mut reach = push.reach(turn);
            if push.sinks < 1.0 {
                // The mallet still lies on a pitch that has come down.
                reach = reach.max(push.reach(turn * push.sinks));
            }
            let mut part = twins;
            let mut both = 1.0;
            if model.rise[k] > 0.0 {
                // What a mode gets from others hangs on their swing, not on the
                // mallet, and grows with its square. The difference of a slow and
                // a quick decay comes up and goes.
                let far = 0.3 * turn * push.length as f32;
                let own = reach.max(1e-3);
                reach = hard / (1.0 + far * far);
                part = [reach / own, -reach / own];
            } else if self.paired {
                // Two halves of a mode start as one and part as they beat.
                let apart = (self.hz[MODES + k] - self.hz[k]) * WINDOW * 4.5;
                both += 2.0 * twins[0] * twins[1] / (1.0 + apart * apart);
            } else {
                part = [1.0, 0.0];
            }
            size[k] = shape[k] * self.heard[k] * reach * both.sqrt();
            if turn * push.length as f32 > 1.0 {
                // A slow push leaves little of this mode, but holds it aside while
                // it lasts.
                pressed += shape[k] * self.heard[k] * (part[0] + part[1]) * push.holds(turn);
            }
            gains[k] = shape[k] * part[0];
            gains[MODES + k] = shape[k] * part[1];
            let x = (2.0 * WINDOW * self.fall[k]).max(1e-3);
            power += 0.5 * size[k] * size[k] * (1.0 - exp2(-x * LOG2_E)) / x;
        }
        // (It is one bump and no ring: it may go higher.)
        let peak = self.first_peak(&size).max(0.6 * pressed.abs());
        let scale = (LEVEL / power.sqrt().max(1e-9)).min(PEAK / peak.max(1e-9));
        // A hit right on the rim, where next to nothing moves, stays a soft one.
        let scale = scale.min(MOST / model.loudest);
        for gain in gains {
            *gain *= scale;
        }
    }

    /// The highest peak of modes of these sizes that start together: it is among
    /// the first swings, before the high modes are gone.
    fn first_peak(&self, size: &[f32; MODES]) -> f32 {
        let model = self.model();
        let used = model.slots();
        // Small steps while the high modes are there, longer ones when they are
        // not: as far as a few swings of the note.
        let (mut fast, mut all) = (0.0f32, 1e-20f32);
        for (size, hz) in size[..used].iter().zip(&self.hz) {
            let power = size * size;
            fast += power * hz * hz;
            all += power;
        }
        let fast = 1.0 / (fast / all).sqrt().max(1.0);
        let slow = (0.083 / self.hz[model.main]).min(0.2 * fast);
        let first = slow.min(0.06 * fast);
        const POINTS: usize = 64;
        let more = (slow - first) / POINTS as f32;
        let (mut peak, mut t) = (0.0f32, 0.0f32);
        for i in 0..POINTS {
            t += first + more * i as f32;
            let mut sum = [0.0f32; LANES];
            let modes = size[..used].chunks_exact(LANES);
            let modes = modes.zip(self.hz.chunks_exact(LANES));
            for ((size, hz), fall) in modes.zip(self.fall.chunks_exact(LANES)) {
                for k in 0..LANES {
                    let left = 1.0 / (1.0 + t * fall[k]);
                    sum[k] += size[k] * left * sin_cycle(t * hz[k]);
                }
            }
            peak = peak.max(sum.iter().sum::<f32>().abs());
        }
        peak
    }

    /// The strike position as a place on the body: a half is the usual one.
    fn place(&self, position: f32) -> f32 {
        let usual = self.model().usual;
        if position < 0.5 {
            usual * 2.0 * position
        } else {
            usual + (1.0 - usual) * (2.0 * position - 1.0)
        }
    }

    /// The mallet comes down.
    fn hit(&mut self, at: usize, velocity: f32, controls: &Controls<'_>) {
        let set = self.set;
        let hz = controls.hz[at];
        let ringing = self.awake();
        if set.strike <= 0.0 {
            // Only what comes in plays it.
            self.struck_hz = hz;
            return;
        }
        let same = (hz / self.struck_hz.max(1.0) - 1.0).abs() < 0.03;
        self.struck_hz = hz;
        if ringing {
            // The mallet takes some of the ring; another note takes all of it.
            let keep = if same { KEEP } else { 0.0 };
            self.ghost.bank.clone_from(&self.bank);
            self.ghost.left = self.ghost.length;
            for state in [&mut self.bank.x, &mut self.bank.y] {
                state.iter_mut().for_each(|s| *s *= keep);
            }
            for state in [&mut self.ghost.bank.x, &mut self.ghost.bank.y] {
                state.iter_mut().for_each(|s| *s *= 1.0 - keep);
            }
        }
        self.bent = set.bend * velocity * velocity;
        self.input_place = None;
        self.follow(at, controls);
        if !(ringing && same) {
            self.arrive();
        }
        // The stretch that raises the pitch goes with the square of the swing.
        let main = self.fall[self.model().main].max(2.0);
        self.unbend =
            kit::exp2(-2.0 * main * std::f32::consts::LOG2_E * GRID as f32 / self.sample_rate);

        // No two hits are quite alike.
        let some = set.variation;
        let mut chance = |size: f32| some * size * self.rng.bipolar();
        let place = controls.position[at] + chance(0.08);
        let hardness =
            controls.hardness[at] + set.vel_hardness * 0.5 * (velocity - 1.0) + chance(0.12);
        let loud = kit::db_gain(chance(1.5));
        let angle = 0.105 + chance(0.06);
        let twins = [sin_cycle(angle + 0.25), sin_cycle(angle)];

        // Smaller bars get lighter mallets. However soft, one never lies on so
        // long that it stops the note itself.
        let model = self.model();
        let seconds =
            model.contact * exp2((0.5 - hardness) * 5.0) * exp2(-0.6 * (hz / 220.0).log2());
        let seconds = seconds.max(0.000_06).min(1.1 / hz).min(0.03);
        let mut push = Push::new(seconds, 0.06 + 0.12 * velocity, self.sample_rate);
        let left = kit::exp2(self.unbend.max(1e-9).log2() * push.length as f32 / GRID as f32);
        push.sinks = semitones(self.bent * (left - 1.0));
        let mut gains = [0.0; SLOTS];
        self.full_hit(
            self.place(place.max(0.0).min(1.0)),
            &push,
            velocity,
            twins,
            // One that nobody hears now would jump out if the pitch fell.
            &self.seen,
            &mut gains,
        );
        if ringing && same {
            // The gains still on their way from a brighter setting would make a
            // shriek of this hit: the old ring takes them along then.
            let per_frame = 1.0 / self.sample_rate;
            let swings = std::array::from_fn(|k| gains[k] * push.reach(self.hz[k] * per_frame));
            let now = loudness(&swings, &[self.bank.left, self.bank.right]);
            if now > 1.5 * loudness(&swings, &self.goal) {
                for state in [&mut self.ghost.bank.x, &mut self.ghost.bank.y] {
                    state.iter_mut().for_each(|s| *s /= 1.0 - KEEP);
                }
                self.bank.silence();
                self.tuning = None;
                self.follow(at, controls);
                self.arrive();
            }
        }
        let level = loud * set.strike * exp2(2.0 * set.vel_level * velocity.max(1e-3).log2());
        for gain in &mut gains {
            *gain *= level;
        }
        self.push_gain = gains;
        self.push = push;
        self.knock
            .hit(set.noise * model.knock * level, seconds, self.sample_rate);
    }

    /// What comes in pushes the body as the mallet does: a click of full height
    /// and a fifth of a millisecond is one full hit. A sound that goes on would
    /// pile up without end in a body that rings for long, so less of it is let in
    /// the louder the body is.
    fn open_input(&mut self, position: f32) {
        // A step this small is not heard.
        if !self
            .input_place
            .is_some_and(|place| (place - position).abs() < 0.02)
        {
            self.input_place = Some(position);
            const CLICK: f32 = 0.000_2;
            let mut gains = [0.0; SLOTS];
            let push = Push::new(CLICK, 0.0, self.sample_rate);
            let place = self.place(position);
            self.full_hit(place, &push, 1.0, [0.8, 0.6], &[1.0; MODES], &mut gains);
            let scale = self.set.input / (CLICK * self.sample_rate);
            for gain in &mut gains {
                *gain *= scale;
            }
            self.input_gain = gains;
        }
        // (What ears cannot hear counts too: it would be there when the pitch falls.
        // And gains on their way down from a brighter sound are still up.)
        let ears = [&self.bank.left, &self.bank.right];
        let ears =
            [0, 1].map(|side| std::array::from_fn(|k| self.whole[side][k].max(ears[side][k])));
        let power = self.power(&ears);
        let full = power * (1.0 / (LEVEL * LEVEL));
        let full = full * full;
        let let_in = 1.0 / (1.0 + full * full);
        // Nor more than a hit and a half before there is another look: the pitch
        // and the brightness may have moved since the gains were worked out.
        // (As much will come as did since the last one, or it is cut off.)
        let hit = loudness(&self.input_gain, &ears) * (1.0 / LEVEL);
        let let_in = let_in.min(1.5 / (hit * self.poured).max(1.5));
        self.poured = 0.0;
        self.most_in = 3.0 / GRID as f32 / hit.max(1e-9);
        // Shut at once: what comes in on the way there is too much already.
        if let_in < 0.5 * self.let_in {
            self.let_in = let_in;
        }
        self.let_in_step = (let_in - self.let_in) / GRID as f32;
    }

    /// Up to [`GRID`] frames between two looks at the controls.
    fn sound(&mut self, at: usize, n: usize, controls: &Controls<'_>, outs: &mut [&mut [f32]; 2]) {
        let (mut push, mut input) = ([0.0; GRID], [0.0; GRID]);
        let pushing = self.push.lasts();
        if pushing {
            self.push.fill(&mut push[..n]);
        }
        if let Some(fed) = controls.fed {
            for (x, fed) in input[..n].iter_mut().zip(&fed[at..]) {
                self.let_in += self.let_in_step;
                self.poured += fed.abs();
                *x = fed.max(-self.most_in).min(self.most_in) * self.let_in;
            }
        }
        let drive = Drive {
            push: &push[..n],
            push_gain: &self.push_gain,
            input: &input[..n],
            input_gain: &self.input_gain,
        };
        let driven = pushing || controls.fed.is_some();
        let mut sums = [[[0.0; LANES]; 2]; GRID];
        let sums = &mut sums[..n];
        let to = (&self.next[0], &self.next[1]);
        let until = self.until;
        for group in self.groups() {
            let bank = &mut self.bank;
            if !driven && !bank.awake(group) {
                continue;
            }
            match (driven, self.gliding) {
                (false, false) => bank.ring::<false, false>(group, &drive, to, until, sums),
                (false, true) => bank.ring::<false, true>(group, &drive, to, until, sums),
                (true, false) => bank.ring::<true, false>(group, &drive, to, until, sums),
                (true, true) => bank.ring::<true, true>(group, &drive, to, until, sums),
            }
        }
        if self.ghost.left > 0 {
            self.fade_ghost(sums);
        }
        for (i, [left, right]) in sums.iter().enumerate() {
            let knock = if self.knock.sounds() {
                self.knock.next(&mut self.rng)
            } else {
                0.0
            };
            let gain = controls.gain[at + i];
            for (out, lanes) in outs.iter_mut().zip([left, right]) {
                if let Some(out) = out.get_mut(at + i) {
                    let pairs = [
                        lanes[0] + lanes[4],
                        lanes[1] + lanes[5],
                        lanes[2] + lanes[6],
                        lanes[3] + lanes[7],
                    ];
                    *out = gain * (knock + (pairs[0] + pairs[1]) + (pairs[2] + pairs[3]));
                }
            }
        }
    }

    /// Adds what rang before the hit, on its way out.
    fn fade_ghost(&mut self, sums: &mut [[Lanes; 2]]) {
        const STILL: [f32; SLOTS] = [0.0; SLOTS];
        const NOTHING: [f32; GRID] = [0.0; GRID];
        let nothing = Drive {
            push: &NOTHING,
            push_gain: &STILL,
            input: &NOTHING,
            input_gain: &STILL,
        };
        let mut old = [[[0.0; LANES]; 2]; GRID];
        let old = &mut old[..sums.len()];
        let ghost = &mut self.ghost;
        for group in 0..SLOTS / LANES {
            if ghost.bank.awake(group) {
                ghost
                    .bank
                    .ring::<false, false>(group, &nothing, (&STILL, &STILL), 1, old);
            }
        }
        for (sum, old) in sums.iter_mut().zip(old) {
            let x = ghost.left as f32 / ghost.length as f32;
            let fade = x * x * (3.0 - 2.0 * x);
            for side in 0..2 {
                for k in 0..LANES {
                    sum[side][k] += fade * old[side][k];
                }
            }
            ghost.left = ghost.left.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules::{ModuleNode, VoiceNode};
    use crate::traits::AudioNode;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;

    /// The node with a keyboard in front of it.
    struct Rig {
        node: VoiceNode<Modal>,
        rate: f32,
        hz: f32,
        velocity: f32,
        gate: bool,
        /// Frames of the block to come before the gate changes.
        late: usize,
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
                velocity: 1.0,
                gate: false,
                late: 0,
            };
            // Bare, so that a test sees what it asks for.
            for (index, value) in [(NOISE, 0.0), (VARIATION, 0.0), (GAIN, 1.0)] {
                rig.set(index, value);
            }
            for (index, value) in settings {
                rig.set(*index, *value);
            }
            rig
        }

        fn set(&mut self, index: usize, value: f32) {
            ModuleNode::set_param(&mut self.node, index, value);
        }

        /// The left side of the next `seconds`, with `input` coming in.
        fn play_with(&mut self, seconds: f32, input: Option<&dyn Fn(usize) -> f32>) -> Vec<f32> {
            let blocks = (seconds * self.rate / BLOCK as f32).round() as usize;
            let mut out = Vec::with_capacity(blocks * BLOCK);
            for block in 0..blocks {
                let gate: Vec<f32> = (0..BLOCK)
                    .map(|i| (self.gate != (block == 0 && i < self.late)) as u8 as f32)
                    .collect();
                let (hz, velocity) = ([self.hz; BLOCK], [self.velocity; BLOCK]);
                let audio: Vec<f32> = (0..BLOCK)
                    .map(|i| input.map_or(0.0, |f| f(block * BLOCK + i)))
                    .collect();
                let source = |buffer| {
                    [ModulationSource {
                        buffer,
                        amount: 1.0,
                        mod_type: ModulationType::Additive,
                        transformation: ModulationTransformation::None,
                    }]
                };
                let sources = [
                    (PortId::GlobalFrequency, source(&hz[..])),
                    (PortId::CombinedGate, source(&gate[..])),
                    (PortId::GlobalVelocity, source(&velocity[..])),
                    (PortId::AudioInput0, source(&audio[..])),
                ];
                let mut inputs = Inputs::new();
                for (port, source) in &sources {
                    if *port != PortId::AudioInput0 || input.is_some() {
                        inputs.insert(*port, source);
                    }
                }
                let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut left);
                outputs.insert(PortId::AudioOutput1, &mut right);
                self.node.process(&inputs, &mut outputs, BLOCK);
                drop(outputs);
                assert!(right.iter().all(|x| x.is_finite()));
                out.extend_from_slice(&left);
            }
            self.late = 0;
            out
        }

        fn play(&mut self, seconds: f32) -> Vec<f32> {
            self.play_with(seconds, None)
        }

        /// A note from the first frame on.
        fn note(&mut self, hz: f32, seconds: f32) -> Vec<f32> {
            self.gate = false;
            // Long enough for a setting to arrive.
            self.play(0.05);
            self.hz = hz;
            self.gate = true;
            self.play(seconds)
        }
    }

    fn model(name: &str) -> f32 {
        MODELS.iter().position(|m| *m == name).expect("a model") as f32
    }

    fn material(name: &str) -> f32 {
        let found = MATERIALS.iter().position(|m| *m == name);
        found.expect("a material") as f32
    }

    /// The size and phase (in turns) of the part of `x` around `hz`, a Hann
    /// window over all of it.
    fn part(x: &[f32], hz: f64, rate: f32) -> (f64, f64) {
        let n = x.len() as f64;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = 1.0 - (2.0 * PI * (i as f64 + 0.5) / n).cos();
            let phase = 2.0 * PI * hz * i as f64 / rate as f64;
            re += w * *v as f64 * phase.cos();
            im -= w * *v as f64 * phase.sin();
        }
        (2.0 * re.hypot(im) / n, im.atan2(re) / (2.0 * PI))
    }

    /// How far a partial near `hz` is from it, in cents: its phase drifts.
    fn cents_off(x: &[f32], hz: f64, rate: f32) -> f64 {
        let half = x.len() / 2;
        let hop = (rate as f64 / hz).round().max(1.0) as usize;
        let (_, a) = part(&x[..half], hz, rate);
        let (_, b) = part(&x[hop..hop + half], hz, rate);
        let mut turn = b - a - hz * hop as f64 / rate as f64;
        turn -= turn.round();
        let off = turn * rate as f64 / hop as f64;
        1200.0 * (1.0 + off / hz).log2()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-12).log10()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    /// Seconds for 60 dB of the partial at `hz`, from its size at two times.
    fn t60(x: &[f32], hz: f64, rate: f32, from: f32, to: f32) -> f64 {
        let window = (0.04 * rate) as usize;
        let at = |t: f32| {
            let i = (t * rate) as usize;
            db(part(&x[i..i + window], hz, rate).0)
        };
        60.0 * (to - from) as f64 / (at(from) - at(to))
    }

    /// Where the weight of the spectrum is, by a coarse sum over partials.
    fn centre(x: &[f32], rate: f32) -> f64 {
        let (mut sum, mut weight) = (0.0, 0.0);
        let mut hz = 60.0;
        while hz < 16_000.0 {
            let power = part(x, hz, rate).0.powi(2) * hz;
            sum += power * hz;
            weight += power;
            hz *= 1.02;
        }
        sum / weight
    }

    #[test]
    fn the_shapes_are_those_of_bars_and_skins() {
        // Zeros of J0, J1, J2 and J5, and the nodes of a free bar's first mode.
        for (m, n, zero) in [
            (0, 1, 2.404_825_6),
            (0, 3, 8.653_727_9),
            (1, 1, 3.831_706),
            (2, 2, 8.417_244_1),
            (5, 1, 8.771_483_8),
        ] {
            assert!((bessel_zero(m, n) - zero).abs() < 1e-6, "J{m}, zero {n}");
        }
        assert!(free_bar(2, 0.2242).abs() < 2e-3);
        assert!(tongue(2, 0.7834).abs() < 2e-3);
        // Every shape has a mean square of 1 over the body.
        for nodes in 0..34 {
            let square = |i: usize| free_bar(nodes, (i as f64 + 0.5) / 2_000.0).powi(2);
            let mean = (0..2_000).map(square).sum::<f64>() / 2_000.0;
            assert!((mean - 1.0).abs() < 0.02, "{nodes} nodes: {mean}");
        }
        // A bar that rings freely, and Leissa's square plate.
        assert!((bar_ratio(2) - 2.7565).abs() < 1e-3 && (bar_ratio(3) - 5.4039).abs() < 1e-3);
        assert!((free_plate(2, 1, 1.0) / free_plate(1, 1, 1.0) - 2.596).abs() < 0.12);
    }

    #[test]
    fn every_partial_sounds_at_its_place_on_every_key() {
        for rate in [44_100.0, 96_000.0] {
            for (hz, name, ratios) in [
                (32.7_f32, "Marimba", &[1.0, 4.0][..]),
                (220.0, "Vibraphone", &[1.0, 4.0, 10.67]),
                (1_046.5, "Bar", &[1.0, 2.7565, 5.4039]),
                (2_093.0, "Xylophone", &[1.0, 3.0]),
                (261.6, "Kalimba", &[1.0, 5.4]),
                (4_186.0, "Music box", &[1.0]),
            ] {
                let mut rig = Rig::new(rate, &[(MODEL, model(name)), (DECAY, 5.0)]);
                let x = rig.note(hz, 0.7);
                for ratio in ratios {
                    let off = cents_off(&x[2_000..], (hz * ratio) as f64, rate);
                    assert!(off.abs() < 0.3, "{name} at {hz}, {ratio}: {off} cents");
                }
            }
        }
    }

    #[test]
    fn a_material_takes_each_mode_as_fast_as_it_should() {
        // The marimba's rosewood: 1 + 22 f + 3 f^2 per second, f in kHz.
        let mut rig = Rig::new(RATE, &[(MODEL, model("Marimba"))]);
        let x = rig.note(220.0, 1.0);
        let want = 6.908 / (1.0 + 22.0 * 0.22 + 3.0 * 0.0484);
        let got = t60(&x, 220.0, RATE, 0.1, 0.8);
        assert!((got / want - 1.0).abs() < 0.02, "{got} for {want} s");
        // An octave up it is over in little more than half the time.
        let x = rig.note(440.0, 1.0);
        let up = t60(&x, 440.0, RATE, 0.05, 0.5);
        assert!((0.5..0.65).contains(&(up / got)), "{got} then {up}");
        // One shape in several materials: how long it rings, and how much faster
        // its fourth partial goes.
        let ring = |name: &str| {
            let mut rig = Rig::new(RATE, &[(MATERIAL, material(name))]);
            let x = rig.note(440.0, 1.0);
            (
                t60(&x, 440.0, RATE, 0.02, 0.15),
                t60(&x, 1_760.0, RATE, 0.02, 0.06),
            )
        };
        let order = ["Plastic", "Wood", "Stone", "Ceramic", "Glass", "Metal"].map(ring);
        for pair in order.windows(2) {
            assert!(pair[1].0 > 0.95 * pair[0].0, "{order:?}");
        }
        let faster = |x: (f64, f64)| x.0 / x.1;
        assert!(
            faster(order[1]) > 2.8 && faster(order[5]) < 2.2,
            "{order:?}"
        );
        assert!(order[5].0 > 5.0 && order[0].0 < 0.25, "{order:?}");
    }

    #[test]
    fn a_full_hit_is_as_loud_on_every_model_and_key() {
        for (index, name) in MODELS.iter().enumerate() {
            let mut rig = Rig::new(RATE, &[(MODEL, index as f32)]);
            for octave in 0..=6 {
                let hz = 32.703 * (1 << octave) as f32;
                let x = rig.note(hz, 0.4);
                rig.node.reset();
                let window = (0.1 * RATE) as usize;
                let loud = x.chunks(480).enumerate().map(|(i, _)| {
                    let from = (i * 480).min(x.len() - window);
                    rms(&x[from..from + window])
                });
                let loud = db(loud.fold(0.0, f64::max) / LEVEL as f64);
                let peak = peak(&x);
                assert!(peak < 1.6, "{name} at {hz}: a peak of {peak}");
                // A tick too short for the loudness goes as high as it may.
                assert!(
                    loud.abs() < 3.0 || (loud < 0.0 && peak > 1.0),
                    "{name} at {hz}: {loud} dB, peak {peak}"
                );
            }
        }
    }

    #[test]
    fn the_mallet_and_its_place_are_heard() {
        let mut rig = Rig::new(RATE, &[(MODEL, model("Vibraphone"))]);
        let early = |rig: &mut Rig| {
            let x = rig.note(220.0, 0.1);
            rig.node.reset();
            x
        };
        let mut last = 0.0;
        for hardness in [0.0, 0.25, 0.5, 0.75, 1.0] {
            rig.set(HARDNESS, hardness);
            let now = centre(&early(&mut rig), RATE);
            assert!(now > last, "{hardness}: {now} after {last}");
            last = now;
        }
        // Played softly the same mallet is duller.
        rig.set(HARDNESS, 0.5);
        let loud = early(&mut rig);
        rig.velocity = 0.3;
        let soft = early(&mut rig);
        rig.velocity = 1.0;
        let fourth = |x: &[f32]| db(part(x, 880.0, RATE).0 / part(x, 220.0, RATE).0);
        assert!(fourth(&loud) - fourth(&soft) > 4.0);
        let level = db(rms(&soft) / rms(&loud));
        assert!((-18.0..-13.0).contains(&level), "{level} dB");
        // A bar's second mode stands still in the middle.
        rig.set(POSITION, 0.0);
        let middle = early(&mut rig);
        assert!(fourth(&middle) < -60.0, "{}", fourth(&middle));
        // A skin hit in the middle moves its round modes only.
        let mut rig = Rig::new(RATE, &[(MODEL, model("Drum")), (POSITION, 0.0)]);
        let x = early(&mut rig);
        let line = part(&x, 220.0 * 1.5933, RATE).0;
        let circle = part(&x, 220.0 * 2.2954, RATE).0;
        assert!(circle > 30.0 * line, "{circle} and {line}");
    }

    #[test]
    fn what_was_not_meant_to_be_heard_never_jumps_out() {
        // Hit as dull as can be, then made as bright as can be; and hit too high
        // to hear, then brought down by an octave and a half.
        for name in ["Bar", "Plate", "Wood block", "String"] {
            let mut rig = Rig::new(RATE, &[(MODEL, model(name)), (BRIGHTNESS, 0.0)]);
            rig.note(110.0, 0.02);
            rig.set(BRIGHTNESS, 1.0);
            let peak = rig.play(0.3).iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak < 4.0, "{name}: {peak} once it is bright");
            let mut rig = Rig::new(RATE, &[(MODEL, model(name)), (DECAY, 10.0)]);
            rig.note(15_000.0, 0.02);
            rig.hz = 5_000.0;
            let peak = rig.play(0.3).iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak < 4.0, "{name}: {peak} once it is lower");
        }
    }

    #[test]
    fn no_partial_folds_back() {
        for rate in [44_100.0, 48_000.0] {
            let set = [(HARDNESS, 1.0), (BRIGHTNESS, 1.0), (DECAY, 10.0)];
            let mut rig = Rig::new(rate, &set);
            rig.set(MODEL, model("Bar"));
            let x = rig.note(3_000.0, 0.3);
            // Modes at 3000, 8270 and 16212 Hz; the next is at 26.8 kHz.
            let loud = part(&x[1_000..], 3_000.0, rate).0;
            for n in 4..8 {
                let mirrored = rate as f64 - 3_000.0 * bar_ratio(n) as f64;
                let level = db(part(&x[1_000..], mirrored.abs(), rate).0 / loud);
                assert!(level < -80.0, "mode {n} at {mirrored}: {level} dB");
            }
        }
    }

    /// The largest jump of the third difference: a click stands out in it, a tone
    /// does not.
    fn edge(x: &[f32]) -> f32 {
        x.windows(4).fold(0.0, |m, w| {
            m.max((w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0]).abs())
        })
    }

    #[test]
    fn nothing_clicks_while_it_rings() {
        let set = [(MODEL, model("Vibraphone")), (HARDNESS, 0.3)];
        // A new note on a ringing voice: the click of a cut would stand out.
        let mut rig = Rig::new(RATE, &set);
        rig.note(330.0, 0.3);
        rig.velocity = 0.05;
        rig.late = 37;
        rig.gate = false;
        rig.play(0.01);
        rig.gate = true;
        rig.hz = 247.0;
        let x = rig.play(0.1);
        assert!(edge(&x) < 2e-4, "another note: {}", edge(&x));
        // Any setting, all the way at once.
        for (index, param) in Modal::SPEC.params.iter().enumerate().skip(2) {
            if matches!(index, DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS | GAIN) {
                continue;
            }
            for value in [param.min as f32, param.max as f32] {
                let mut rig = Rig::new(RATE, &set);
                rig.note(330.0, 0.3);
                rig.set(index, value);
                let x = rig.play(0.05);
                // Some settings make it brighter; that is no click.
                let (now, then) = (edge(&x[..960]), edge(&x[960..]));
                assert!(
                    now < 1.5 * then + 1.2e-3,
                    "{} to {value}: {now}, then {then}",
                    param.key
                );
            }
        }
    }

    #[test]
    fn the_hit_is_on_the_frame_of_the_gate() {
        let mut rig = Rig::new(RATE, &[(HARDNESS, 1.0)]);
        rig.gate = true;
        rig.late = 77;
        let x = rig.play(0.01);
        assert!(x[..77].iter().all(|v| *v == 0.0));
        assert!(peak(&x[77..100]) > 0.01);
    }

    #[test]
    fn it_ends_in_silence_and_a_damper_ends_it_sooner() {
        let set = [(MODEL, model("Vibraphone")), (RELEASE, 0.1)];
        let mut rig = Rig::new(RATE, &set);
        rig.note(440.0, 0.3);
        rig.gate = false;
        let ringing = rig.play(0.3);
        assert!(rms(&ringing[9_600..]) > 0.15, "it rings on");
        rig.set(DAMPER, 1.0);
        rig.note(440.0, 0.3);
        rig.gate = false;
        let damped = rig.play(0.3);
        let fell = t60(&damped, 440.0, RATE, 0.0, 0.05);
        assert!((0.07..0.13).contains(&fell), "{fell} s");
        assert_eq!(peak(&rig.play(0.5)[12_000..]), 0.0);
        // A short thing ends by itself.
        rig.set(MODEL, model("Wood block"));
        rig.note(440.0, 1.0);
        assert_eq!(peak(&rig.play(0.2)), 0.0);
    }

    #[test]
    fn hits_differ_a_little_if_asked() {
        let mut rig = Rig::new(RATE, &[]);
        let hit = |rig: &mut Rig| {
            let x = rig.note(330.0, 0.1);
            rig.gate = false;
            // Until it is at rest.
            rig.play(4.0);
            x
        };
        let (a, b) = (hit(&mut rig), hit(&mut rig));
        assert_eq!(a, b, "no variation");
        rig.set(VARIATION, 0.3);
        let levels: Vec<f64> = (0..20).map(|_| db(rms(&hit(&mut rig)))).collect();
        let (low, high) = levels
            .iter()
            .fold((0.0f64, -99.0f64), |(l, h), x| (l.min(*x), h.max(*x)));
        assert!((0.2..1.5).contains(&(high - low)), "{} dB", high - low);
    }

    #[test]
    fn a_hard_hit_bends_the_pitch_up() {
        let mut rig = Rig::new(
            RATE,
            &[(MODEL, model("Drum")), (BEND, 4.0), (POSITION, 0.0)],
        );
        let x = rig.note(110.0, 1.5);
        let start = cents_off(&x[..2_400], 110.0 * 1.2, RATE) + 1_200.0 * 1.2f64.log2();
        let end = cents_off(&x[40_000..60_000], 110.0, RATE);
        assert!((200.0..400.0).contains(&start), "starts {start} cents up");
        assert!(end.abs() < 3.0, "ends {end} cents off");
    }

    #[test]
    fn what_comes_in_plays_it_and_never_runs_away() {
        let mut rig = Rig::new(RATE, &[(STRIKE, 0.0), (MODEL, model("Bowl"))]);
        rig.hz = 330.0;
        assert_eq!(peak(&rig.note(330.0, 0.1)), 0.0, "nothing strikes it");
        // A click of a fifth of a millisecond is one hit.
        let click = |i: usize| if i < 10 { 1.0 } else { 0.0 };
        let x = rig.play_with(0.3, Some(&click));
        let level = db(rms(&x[..4_800]) / LEVEL as f64);
        assert!(level.abs() < 3.0, "a click: {level} dB");
        // Its own note, held against it for long.
        let tone = |i: usize| (2.0 * PI * 330.0 * i as f64 / RATE as f64).sin() as f32;
        let x = rig.play_with(4.0, Some(&tone));
        assert!(peak(&x) < 2.0, "{}", peak(&x));
        let held = rms(&x[96_000..]);
        assert!((0.2..1.0).contains(&held), "{held}");
    }

    #[test]
    fn what_comes_in_first_is_as_loud_as_what_comes_later() {
        let mut rig = Rig::new(RATE, &[(STRIKE, 0.0), (MODEL, model("Plate"))]);
        rig.gate = true;
        let click = |i: usize| if i < 10 { 1.0 } else { 0.0 };
        let mut start = || {
            let heard = rig.play_with(4.0, Some(&click));
            heard[..480].iter().fold(0.0f32, |m, x| m.max(x.abs()))
        };
        let (first, second) = (start(), start());
        let apart = 20.0 * (first / second).log10();
        assert!(apart.abs() < 0.2, "{apart:.1} dB");
    }

    #[test]
    fn a_soft_mallet_on_a_bright_body_stays_soft() {
        for name in ["Marimba", "Drum", "Wood block", "Plate"] {
            for octave in 0..=6 {
                let set = [
                    (MODEL, model(name)),
                    (HARDNESS, 0.0),
                    (BRIGHTNESS, 1.0),
                    (POSITION, 0.75),
                ];
                let hz = 32.703 * (1 << octave) as f32;
                let peak = peak(&Rig::new(RATE, &set).note(hz, 0.1));
                assert!(peak < 3.0, "{name} at {hz}: {peak}");
            }
        }
    }

    #[test]
    fn nothing_waits_in_the_modes_a_model_lacks() {
        // The many modes of a plate, then a kalimba until all is silent.
        let mut rig = Rig::new(RATE, &[(MODEL, model("Plate")), (DECAY, 4.0)]);
        rig.note(220.0, 0.1);
        rig.gate = false;
        rig.set(MODEL, model("Kalimba"));
        rig.set(DECAY, 0.1);
        assert!(peak(&rig.play(1.5)[60_000..]) < 1e-4);
        rig.set(MODEL, model("Plate"));
        let peak = peak(&rig.play(0.1));
        assert!(peak < 1e-4, "{peak} from nowhere");
    }

    #[test]
    fn a_damper_lands_on_both_halves_of_a_beat() {
        let set = [(BEAT, 2.0), (DAMPER, 1.0), (RELEASE, 0.05), (DECAY, 10.0)];
        let mut rig = Rig::new(RATE, &set);
        rig.note(220.0, 0.2);
        rig.set(BEAT, 0.0);
        rig.play(0.2);
        rig.gate = false;
        let left = peak(&rig.play(0.5)[14_400..]);
        assert!(left < 1e-3, "{left}");
    }

    #[test]
    fn what_comes_in_stays_bounded_while_the_body_changes() {
        let mut rng = Rng::new(4);
        for name in ["Marimba", "Plate", "Bowl"] {
            let mut rig = Rig::new(RATE, &[(MODEL, model(name)), (DECAY, 0.05)]);
            rig.note(110.0, 0.05);
            let tone = |i: usize| (2.0 * PI * 110.0 * i as f64 / RATE as f64).sin() as f32;
            let mut top = 0.0f32;
            for i in 0..300 {
                rig.set(BRIGHTNESS, (i / 5 % 2) as f32);
                rig.set(POSITION, rng.unit());
                top = top.max(peak(&rig.play_with(0.002_7, Some(&tone))));
            }
            assert!(top < 4.0, "{name}: {top}");
        }
    }

    #[test]
    fn a_reset_body_is_a_new_one() {
        let set = [(NOISE, 0.5), (VARIATION, 0.5)];
        let mut rig = Rig::new(RATE, &set);
        let new = rig.note(330.0, 0.1);
        rig.note(200.0, 0.1);
        rig.node.reset();
        // But for its luck, which goes on.
        rig.node.module().body.rng = Rng::new(5);
        assert!(new == rig.note(330.0, 0.1));
    }
}
