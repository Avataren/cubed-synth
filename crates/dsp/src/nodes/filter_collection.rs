#![allow(clippy::excessive_precision)]
#![allow(clippy::inline_always)]
// #![warn(unused_variables)] // Uncomment temporarily to help find unused variables

use crate::traits::{Inputs, Outputs};
use once_cell::sync::Lazy;
use rustc_hash::FxHashMap;
use rustfft::{num_complex::Complex, FftPlanner};
use std::any::Any;
use std::f32::consts::PI;
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::wasm_bindgen;

// Import necessary items from other modules (adjust paths as needed)
use crate::biquad::{Biquad, CascadedBiquad, Designs, Filter, FilterType, DESIGN_FRAMES};
use crate::graph::{ModulationProcessor, ModulationType};
use crate::modules::kit;
use crate::nodes::{oversample::StereoOversample2, BlockGlide};
use crate::traits::{AudioNode, PortId};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum FilterSlope {
    Db12 = 0,
    Db24 = 1,
}

impl<'de> Deserialize<'de> for FilterSlope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct FilterSlopeVisitor;

        impl<'de> Visitor<'de> for FilterSlopeVisitor {
            type Value = FilterSlope;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a filter slope as 0/1 or \"Db12\"/\"Db24\"")
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                match value {
                    0 => Ok(FilterSlope::Db12),
                    1 => Ok(FilterSlope::Db24),
                    other => Err(E::custom(format!(
                        "invalid filter_slope code {}, expected 0 or 1",
                        other
                    ))),
                }
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                if value < 0 {
                    return Err(E::custom(format!(
                        "invalid negative filter_slope code {}",
                        value
                    )));
                }
                self.visit_u64(value as u64)
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                let normalized = value.trim().to_ascii_lowercase();
                match normalized.as_str() {
                    "db12" => Ok(FilterSlope::Db12),
                    "db24" => Ok(FilterSlope::Db24),
                    other => Err(E::custom(format!(
                        "invalid filter_slope '{}', expected \"Db12\", \"Db24\" or 0/1",
                        other
                    ))),
                }
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                self.visit_str(&value)
            }
        }

        deserializer.deserialize_any(FilterSlopeVisitor)
    }
}

/// The Q of a resonance, 0 to 1.
#[inline(always)]
fn normalized_resonance_to_q(normalized: f32) -> f32 {
    let norm_clamped = normalized.clamp(0.0, 1.0);
    0.5 + norm_clamped.powf(1.7) * 11.5
}

/// The Q of each stage of a 24 dB filter.
#[inline(always)]
fn stage_q(q: f32) -> f32 {
    q.sqrt().max(0.501)
}

/// The ladder's feedback at a resonance, 0 to 1.
#[inline(always)]
fn ladder_feedback(resonance: f32) -> f32 {
    resonance.powf(1.8) * 4.0
}

static TANH_LUT: Lazy<[f32; 1024]> = Lazy::new(|| {
    let mut lut = [0.0; 1024];
    let x_min = -6.0;
    let x_max = 6.0;
    let step = (x_max - x_min) / 1023.0;
    for (i, value) in lut.iter_mut().enumerate() {
        let x = x_min + i as f32 * step;
        *value = x.tanh();
    }
    lut
});

/// `a.mul_add(b, c)` to the bit, without the call that is on a target without
/// FMA. The `f64` product of two `f32`s is exact, so rounding twice only goes
/// wrong when the sum lands on the middle between two `f32`s (or below the
/// normal ones, whose middles are elsewhere).
#[inline(always)]
fn fused(a: f32, b: f32, c: f32) -> f32 {
    let sum = a as f64 * b as f64 + c as f64;
    let middle = sum.to_bits() & 0x1fff_ffff == 0x1000_0000;
    let subnormal = sum != 0.0 && sum.abs() < f32::MIN_POSITIVE as f64;
    if middle || subnormal {
        a.mul_add(b, c)
    } else {
        sum as f32
    }
}

/// `tanh(x)` from the table.
#[inline(always)]
fn table_tanh(x: f32, lut: &[f32; 1024]) -> f32 {
    const LUT_SIZE_MINUS_1_F: f32 = 1023.0;
    const LUT_SIZE_MINUS_1_U: usize = 1023;
    const X_MIN: f32 = -6.0;
    const X_MAX: f32 = 6.0;
    const RANGE: f32 = X_MAX - X_MIN;
    const INV_RANGE: f32 = 1.0 / RANGE;

    let clamped = x.clamp(X_MIN, X_MAX);
    let normalized = (clamped - X_MIN) * INV_RANGE;
    let index_f = normalized * LUT_SIZE_MINUS_1_F;
    let index = (index_f as usize).min(LUT_SIZE_MINUS_1_U);
    let frac = index_f - index as f32;

    let y0 = lut[index];
    if index >= LUT_SIZE_MINUS_1_U {
        return y0;
    }
    fused(y0, 1.0 - frac, lut[index + 1] * frac)
}

const SAFE_NYQUIST_FACTOR: f32 = 0.49;
/// The lowest cutoff and comb pitch, in Hz.
const MIN_HZ: f32 = 10.0;
/// The most the output gain may be, either way: far outside what an editor
/// offers, for patches made elsewhere.
const MAX_GAIN_DB: f32 = 48.0;
/// What is louder than this (+200 dB) is a fault and not a sound.
const LOUDEST: f32 = 1e10;
/// The part of the input gain lost to the ladder's feedback that is given back.
/// (At a steady resonance that is what the filter's own gain does, so it is no
/// setting.)
const LADDER_MAKEUP: f32 = 0.5;
/// How much steeper than its argument the ladder's feedback saturator starts.
const LADDER_SLOPE: f32 = 1.2;
/// The most a stage of the exact ladder takes of its input at once. Wide open it
/// holds many times what it lets out, which would come out in one go when the cutoff
/// drops. It is reached near the top of what is heard: at 48 kHz and full resonance
/// from 17 kHz on.
const LADDER_WIDEST: f32 = 0.9;
/// How much of the way to the cutoff and resonance [`FilterResponse::Classic`]
/// goes per sample, whatever the rate, modulation and all.
const CLASSIC_SMOOTHING: f32 = 0.02;
/// How fast [`FilterResponse::Exact`] follows the knobs (the same at 48 kHz).
const KNOB_SECONDS: f32 = 0.00104;

/// Frames worked on at once: a longer block is cut up.
const FRAMES: usize = DESIGN_FRAMES;
/// A value per frame.
type Lane = [f32; FRAMES];

/// Built once: its design takes a while.
static OVERSAMPLER: Lazy<StereoOversample2> = Lazy::new(StereoOversample2::new);

static MAX_COMB_BUFFER_SIZE: Lazy<usize> = Lazy::new(|| {
    let sample_rate: f32 = 96000.0;
    let min_freq = 10.0;
    (sample_rate / min_freq).ceil() as usize + 8
});

/// How the filter answers to its settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterResponse {
    /// As patches from before there was a choice have it: cutoff modulation in Hz,
    /// slowed to about 150 Hz; key tracking that is right at 0 and 1 only; three
    /// times the gain asked for in the peaking and shelf types; a ladder that is up
    /// to six semitones flat, a comb that is flat with its damping.
    Classic,
    /// Cutoff modulation in octaves and at audio rate, which no speed of it can make
    /// unstable; key tracking of so many octaves per octave; the gain asked for; a ladder that rings at its cutoff
    /// (its 12 dB slope is the ladder's second stage), a comb in tune, which the
    /// cutoff input bends.
    Exact,
}

impl FilterResponse {
    /// From the number a patch has for it.
    pub fn from_code(code: u8) -> FilterResponse {
        match code {
            1 => FilterResponse::Exact,
            _ => FilterResponse::Classic,
        }
    }
}

/// The value of a power or a tangent at the last input it was asked for: they are
/// only taken again when the input moves.
#[derive(Clone, Copy)]
struct Memo(f32, f32);

impl Memo {
    fn empty() -> Memo {
        Memo(f32::NAN, 0.0)
    }

    #[inline(always)]
    fn get(&mut self, x: f32, f: impl FnOnce(f32) -> f32) -> f32 {
        if self.0 != x {
            *self = Memo(x, f(x));
        }
        self.1
    }
}

#[derive(Clone)]
pub struct FilterCollection {
    sample_rate: f32,
    base_cutoff: f32,
    base_resonance: f32,
    base_gain_db: f32,
    comb_dampening: f32,
    keyboard_tracking_sensitivity: f32,
    filter_type: FilterType,
    slope: FilterSlope,
    response: FilterResponse,
    enabled: bool,
    bypassed: bool,

    smoothed_cutoff: f32,
    smoothed_resonance: f32,
    /// How fast the exact response follows the knobs, per frame.
    knob_coef: f32,
    /// Nothing has been played since the settings were made: they apply at once.
    fresh: bool,
    output_gain: BlockGlide,
    drive: BlockGlide,
    comb_frequency: BlockGlide,

    q_memo: Memo,
    ladder_k_memo: Memo,
    ladder_g_memo: Memo,

    biquad: Biquad,
    cascaded: Option<CascadedBiquad>,
    /// The exact response's biquads.
    integrators: [[f32; 2]; 2],
    shape: Shape,
    ladder: LadderState,
    /// The ladder runs at twice the rate.
    oversampled: bool,
    oversampler: StereoOversample2,
    comb: CombState,
}

#[derive(Clone, Copy, Default)]
struct LadderState {
    stages: [f32; 4],
    /// The output of the sample before, which is fed back: saturated already in the
    /// classic response.
    output: f32,
}

#[derive(Clone)]
struct CombState {
    buffer: Vec<f32>,
    index: usize,
    last_output: f32,
    dc_prev: f32,
    dc_state: f32,
    /// How much of the period the damping takes, in samples.
    damping_delay: f32,
}

/// What the ladder's stages are set to, per frame.
struct LadderLanes {
    /// How much of its input a stage takes: g, or g / (1 + g) when exact.
    g: Lane,
    /// 1 / (1 + g).
    rest: Lane,
    feedback: Lane,
    makeup: Lane,
    drive: Lane,
    /// The drive undone, and the level put back.
    undrive: Lane,
    level: Lane,
}

// =======================================================================
// Primary Implementation Block for FilterCollection
// =======================================================================
impl FilterCollection {
    pub fn new(sample_rate: f32) -> Self {
        let base_cutoff = 20000.0;
        let base_resonance = 0.0;
        let base_gain_db = 0.0;
        let filter_type = FilterType::LowPass;
        let initial_q = normalized_resonance_to_q(base_resonance);

        Self {
            sample_rate,
            base_cutoff,
            base_resonance,
            base_gain_db,
            comb_dampening: 0.5,
            keyboard_tracking_sensitivity: 0.0,
            filter_type,
            slope: FilterSlope::Db12,
            response: FilterResponse::Classic,
            enabled: true,
            bypassed: false,
            smoothed_cutoff: base_cutoff,
            smoothed_resonance: base_resonance,
            knob_coef: kit::time_coef(KNOB_SECONDS, sample_rate),
            fresh: true,
            output_gain: BlockGlide::new(1.0),
            drive: BlockGlide::new(0.0),
            comb_frequency: BlockGlide::new(220.0),
            q_memo: Memo::empty(),
            ladder_k_memo: Memo::empty(),
            ladder_g_memo: Memo::empty(),
            biquad: Biquad::new(
                filter_type,
                sample_rate,
                base_cutoff,
                initial_q,
                base_gain_db,
            ),
            cascaded: None,
            integrators: [[0.0; 2]; 2],
            shape: Shape::new(filter_type, base_gain_db),
            ladder: LadderState::default(),
            oversampled: false,
            oversampler: OVERSAMPLER.clone(),
            comb: CombState {
                buffer: vec![0.0; *MAX_COMB_BUFFER_SIZE],
                index: 0,
                last_output: 0.0,
                dc_prev: 0.0,
                dc_state: 0.0,
                damping_delay: 0.0,
            },
        }
    }

    /// The cutoff in Hz and the resonance, 0 to 1. As in all the setters, a number
    /// out of range is held to it and one that is no number is ignored.
    pub fn set_params(&mut self, cutoff: f32, resonance: f32) {
        if !cutoff.is_nan() {
            self.base_cutoff = cutoff.clamp(MIN_HZ, self.highest_hz());
        }
        if !resonance.is_nan() {
            self.base_resonance = resonance.clamp(0.0, 1.0);
        }
    }

    /// The output gain; in [`FilterResponse::Exact`] the peaking and shelf types have it
    /// in their band only.
    pub fn set_gain_db(&mut self, gain_db: f32) {
        if !gain_db.is_nan() {
            self.base_gain_db = gain_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB);
            self.set_output_gain();
        }
    }

    fn set_output_gain(&mut self) {
        let in_band = self.response == FilterResponse::Exact && self.type_has_gain();
        self.output_gain.set(if in_band {
            1.0
        } else {
            10f32.powf(self.base_gain_db / 20.0)
        });
    }

    /// How hard the ladder is driven, 0 to 1: a saturator at its input, inside the
    /// feedback, at about the same level. 0 is as good as linear.
    pub fn set_drive(&mut self, drive: f32) {
        if !drive.is_nan() {
            self.drive.set(drive.clamp(0.0, 1.0));
        }
    }

    /// Runs the ladder at twice the rate from a `factor` of 2 on.
    pub fn set_oversampling(&mut self, factor: u32) {
        if (factor >= 2) != self.oversampled {
            self.oversampled = factor >= 2;
            self.oversampler.reset();
        }
    }

    /// See [`FilterResponse`].
    pub fn set_response(&mut self, response: FilterResponse) {
        if response != self.response {
            self.response = response;
            self.fresh = true;
            self.set_output_gain();
        }
    }

    /// Lets the input through untouched (the filter's switch in a patch).
    pub fn set_bypassed(&mut self, bypassed: bool) {
        if bypassed != self.bypassed {
            self.bypassed = bypassed;
            self.reset();
        }
    }

    /// How far the cutoff (or the comb) follows the note: 1 for all the way. The
    /// cutoff is what it is set to at A4 (440 Hz).
    pub fn set_keyboard_tracking_sensitivity(&mut self, sensitivity: f32) {
        if !sensitivity.is_nan() {
            self.keyboard_tracking_sensitivity = sensitivity.clamp(0.0, 1.0);
        }
    }

    pub fn set_filter_type(&mut self, filter_type: FilterType) {
        if filter_type != self.filter_type {
            self.filter_type = filter_type;
            self.reset_filter_state();
            self.set_output_gain();
            if self.response == FilterResponse::Exact {
                // The knob it follows may be another one.
                self.fresh = true;
            }
            if self.is_cascade() {
                self.design_cascade(self.smoothed_cutoff, self.smoothed_resonance);
            } else {
                self.cascaded = None;
            }
        }
    }

    pub fn set_filter_slope(&mut self, slope: FilterSlope) {
        if slope != self.slope {
            self.slope = slope;
            if self.filter_type == FilterType::Ladder || self.filter_type == FilterType::Comb {
                self.reset_filter_state();
            } else if slope == FilterSlope::Db24 {
                self.design_cascade(self.smoothed_cutoff, self.smoothed_resonance);
                if let Some(cascaded) = &mut self.cascaded {
                    cascaded.reset();
                }
            } else {
                self.cascaded = None;
                Filter::reset(&mut self.biquad);
            }
        }
    }

    pub fn set_comb_target_frequency(&mut self, freq: f32) {
        if !freq.is_nan() {
            self.comb_frequency
                .set(freq.clamp(MIN_HZ, self.highest_hz()));
        }
    }

    pub fn set_comb_dampening(&mut self, dampening: f32) {
        if !dampening.is_nan() {
            self.comb_dampening = dampening.clamp(0.0, 1.0);
        }
    }

    fn highest_hz(&self) -> f32 {
        self.sample_rate * SAFE_NYQUIST_FACTOR
    }

    fn is_cascade(&self) -> bool {
        self.filter_type != FilterType::Ladder
            && self.filter_type != FilterType::Comb
            && self.slope == FilterSlope::Db24
    }

    fn type_has_gain(&self) -> bool {
        matches!(
            self.filter_type,
            FilterType::Peaking | FilterType::LowShelf | FilterType::HighShelf
        )
    }

    /// Designs both stages of a 24 dB filter; the second has the gain.
    fn design_cascade(&mut self, cutoff: f32, resonance: f32) {
        let (sr, filter_type, gain) = (self.sample_rate, self.filter_type, self.base_gain_db);
        let q = stage_q(self.q_memo.get(resonance, normalized_resonance_to_q));
        match &mut self.cascaded {
            Some(cascaded) => {
                cascaded.first.redesign(filter_type, sr, cutoff, q, 0.0);
                cascaded.second.filter_type = filter_type;
                cascaded.second.sample_rate = sr;
                cascaded.second.frequency = cutoff;
                cascaded.second.q = q;
                cascaded.second.gain_db = gain;
                cascaded.second.update_coefficients_from(&cascaded.first);
            }
            None => {
                self.cascaded = Some(CascadedBiquad::new_with_gain_split(
                    filter_type,
                    sr,
                    cutoff,
                    q,
                    0.0,
                    gain,
                ));
            }
        }
    }

    fn reset_filter_state(&mut self) {
        Filter::reset(&mut self.biquad);
        if let Some(cascaded) = &mut self.cascaded {
            cascaded.reset();
        }
        self.integrators = [[0.0; 2]; 2];
        self.ladder = LadderState::default();
        self.oversampler.reset();
        self.comb.buffer.fill(0.0);
        self.comb.index = 0;
        self.comb.last_output = 0.0;
        self.comb.dc_prev = 0.0;
        self.comb.dc_state = 0.0;
    }

    // --- Control: what the settings and their modulation come to, per frame ---

    /// What reaches a control input from frame `at` of the block on, as what it adds
    /// and what it multiplies by. False if nothing is connected.
    fn modulation(
        inputs: &Inputs<'_>,
        port: PortId,
        at: usize,
        add: &mut [f32],
        mul: &mut [f32],
    ) -> bool {
        let sources = inputs.get(&port).unwrap_or(&[]);
        if sources.is_empty() {
            return false;
        }
        add.fill(0.0);
        mul.fill(1.0);
        for source in sources {
            let from = source.buffer.get(at..).unwrap_or(&[]);
            let (amount, transform) = (source.amount, source.transformation);
            match source.mod_type {
                ModulationType::VCA => Self::apply_mul(from, mul, amount, transform),
                ModulationType::Bipolar => Self::apply_bipolar(from, mul, amount, transform),
                ModulationType::Additive => Self::apply_add(from, add, amount, transform),
            }
        }
        true
    }

    /// The note's frequency over 440 Hz, times the voice's pitch over 440 Hz.
    fn pitch_ratio(inputs: &Inputs<'_>, at: usize, ratio: &mut [f32]) {
        let (mut add, mut mul): (Lane, Lane) = ([0.0; FRAMES], [1.0; FRAMES]);
        let (add, mul) = (&mut add[..ratio.len()], &mut mul[..ratio.len()]);
        if Self::modulation(inputs, PortId::Frequency, at, add, mul) {
            for ((r, a), m) in ratio.iter_mut().zip(&*add).zip(&*mul) {
                *r = (a * m).max(10.0) / 440.0;
            }
        } else {
            ratio.fill(1.0);
        }
        if Self::modulation(inputs, PortId::GlobalFrequency, at, add, mul) {
            for ((r, a), m) in ratio.iter_mut().zip(&*add).zip(&*mul) {
                *r *= (a * m).max(10.0) / 440.0;
            }
        }
    }

    /// Fills `cut` with the cutoff per frame in Hz (a comb's pitch for a comb) and
    /// `res` with the resonance. Whether they move.
    fn control_classic(
        &mut self,
        inputs: &Inputs<'_>,
        at: usize,
        cut: &mut [f32],
        res: &mut [f32],
    ) -> bool {
        let frames = cut.len();
        let max = self.highest_hz();
        let (mut add, mut mul): (Lane, Lane) = ([0.0; FRAMES], [1.0; FRAMES]);
        let (add, mul) = (&mut add[..frames], &mut mul[..frames]);

        let sensitivity = self.keyboard_tracking_sensitivity;
        let tracks = sensitivity != 0.0;
        let mut tracking: Lane = [1.0; FRAMES];
        let tracking = &mut tracking[..frames];
        if tracks {
            Self::pitch_ratio(inputs, at, tracking);
            for t in tracking.iter_mut() {
                *t = ((1.0 - sensitivity) + *t * sensitivity).max(0.0);
            }
        }

        let modulated = Self::modulation(inputs, PortId::CutoffMod, at, add, mul);
        if modulated {
            for i in 0..frames {
                let base = (self.base_cutoff + add[i]) * mul[i];
                cut[i] = (base * tracking[i]).clamp(MIN_HZ, max);
            }
        } else {
            for (c, t) in cut.iter_mut().zip(&*tracking) {
                *c = (self.base_cutoff * t).clamp(MIN_HZ, max);
            }
        }
        let still = !(modulated || tracks) || is_still(cut);
        let cut_moves = follow(
            &mut self.smoothed_cutoff,
            cut,
            still,
            CLASSIC_SMOOTHING,
            (MIN_HZ, max),
        );

        let modulated = Self::modulation(inputs, PortId::ResonanceMod, at, add, mul);
        if modulated {
            for i in 0..frames {
                res[i] = ((self.base_resonance + add[i]) * mul[i]).clamp(0.0, 1.0);
            }
        } else {
            res.fill(self.base_resonance);
        }
        let still = !modulated || is_still(res);
        let res_moves = follow(
            &mut self.smoothed_resonance,
            res,
            still,
            CLASSIC_SMOOTHING,
            (0.0, 1.0),
        );

        if self.filter_type == FilterType::Comb {
            let (from, step) = self.comb_frequency.next(frames);
            for (i, (c, t)) in cut.iter_mut().zip(&*tracking).enumerate() {
                let base = from + step * (i + 1) as f32;
                *c = (base * t).clamp(MIN_HZ, max);
            }
        }
        cut_moves || res_moves
    }

    /// [`control_classic`](Self::control_classic) for [`FilterResponse::Exact`]: only
    /// the knobs are smoothed, and modulation is in octaves.
    fn control_exact(
        &mut self,
        inputs: &Inputs<'_>,
        at: usize,
        cut: &mut [f32],
        res: &mut [f32],
    ) -> bool {
        let frames = cut.len();
        let max = self.highest_hz();
        let (mut add, mut mul): (Lane, Lane) = ([0.0; FRAMES], [1.0; FRAMES]);
        let (add, mul) = (&mut add[..frames], &mut mul[..frames]);

        let knob = if self.filter_type == FilterType::Comb {
            self.comb_frequency.target()
        } else {
            self.base_cutoff
        };
        if self.fresh {
            self.smoothed_cutoff = knob;
            self.smoothed_resonance = self.base_resonance;
        }
        let coef = self.knob_coef;
        cut.fill(knob);
        let mut moves = follow(&mut self.smoothed_cutoff, cut, true, coef, (MIN_HZ, max));
        if Self::modulation(inputs, PortId::CutoffMod, at, add, mul) {
            for i in 0..frames {
                cut[i] *= mul[i].max(0.0) * kit::exp2(add[i]);
            }
            moves = true;
        }
        let sensitivity = self.keyboard_tracking_sensitivity;
        if sensitivity != 0.0 {
            Self::pitch_ratio(inputs, at, add);
            for (c, ratio) in cut.iter_mut().zip(&*add) {
                *c *= kit::exp2(sensitivity * log2(*ratio));
            }
            moves = true;
        }
        for c in cut.iter_mut() {
            // `max` first: a NaN is the lowest.
            *c = c.max(MIN_HZ).min(max);
        }
        moves = moves && !is_still(cut);

        res.fill(self.base_resonance);
        let mut res_moves = follow(&mut self.smoothed_resonance, res, true, coef, (0.0, 1.0));
        if Self::modulation(inputs, PortId::ResonanceMod, at, add, mul) {
            for i in 0..frames {
                res[i] = ((res[i] + add[i]) * mul[i]).max(0.0).min(1.0);
            }
            res_moves = !is_still(res);
        }
        moves || res_moves
    }

    // --- Sound ---

    /// Filters `out` in place; the control inputs are read from frame `at` on.
    fn render(&mut self, inputs: &Inputs<'_>, at: usize, out: &mut [f32]) {
        if self.bypassed || out.is_empty() {
            return;
        }
        let frames = out.len();
        let (mut cut, mut res): (Lane, Lane) = ([0.0; FRAMES], [0.0; FRAMES]);
        let exact = self.response == FilterResponse::Exact;
        let moves = if exact {
            self.control_exact(inputs, at, &mut cut[..frames], &mut res[..frames])
        } else {
            self.control_classic(inputs, at, &mut cut[..frames], &mut res[..frames])
        };
        match self.filter_type {
            FilterType::Ladder => self.run_ladder(out, &cut, &res, moves),
            FilterType::Comb if exact => self.run_comb_exact(out, &cut, &res),
            FilterType::Comb => self.run_comb_classic(out, &cut, &res),
            _ if exact => self.run_state_variable(out, &cut, &res, moves),
            _ if moves => self.run_biquads_moving(out, &cut, &res),
            _ => self.run_biquads(out, cut[0], res[0]),
        }
        self.fresh = false;

        let (gain, step) = self.output_gain.next(frames);
        if step == 0.0 {
            for o in out.iter_mut() {
                *o *= gain;
            }
        } else {
            for (i, o) in out.iter_mut().enumerate() {
                *o *= gain + step * (i + 1) as f32;
            }
        }

        // Nothing here makes a NaN or an infinity by itself, but one that comes in
        // would never leave the feedback again (and a number that is no sound any more
        // not for a long time).
        let state = self.state_sum() + out[frames - 1];
        let knobs = self.smoothed_cutoff + self.smoothed_resonance;
        if !(state.abs() < LOUDEST && knobs.is_finite()) {
            self.reset();
            out.fill(0.0);
        }
    }

    fn state_sum(&self) -> f32 {
        match (self.filter_type, &self.cascaded) {
            (FilterType::Ladder, _) => self.ladder.stages.iter().sum::<f32>() + self.ladder.output,
            (FilterType::Comb, _) => self.comb.last_output + self.comb.dc_prev + self.comb.dc_state,
            _ if self.response == FilterResponse::Exact => self.integrators.iter().flatten().sum(),
            (_, Some(cascaded)) => cascaded.first.state_sum() + cascaded.second.state_sum(),
            _ => self.biquad.state_sum(),
        }
    }

    /// One cutoff and resonance for the whole block.
    fn run_biquads(&mut self, out: &mut [f32], cutoff: f32, resonance: f32) {
        let (sr, filter_type, gain) = (self.sample_rate, self.filter_type, self.base_gain_db);
        let q = self.q_memo.get(resonance, normalized_resonance_to_q);
        match self.slope {
            FilterSlope::Db12 => {
                if !self.biquad.is_at(filter_type, sr, cutoff, q, gain) {
                    self.biquad.redesign(filter_type, sr, cutoff, q, gain);
                }
                self.biquad.run(out);
            }
            FilterSlope::Db24 => {
                let current = self.cascaded.as_ref().is_some_and(|c| {
                    c.first.is_at(filter_type, sr, cutoff, stage_q(q), 0.0)
                        && (c.second.gain_db - gain).abs() <= 1e-4
                });
                if !current {
                    self.design_cascade(cutoff, resonance);
                }
                if let Some(cascaded) = &mut self.cascaded {
                    cascaded.run(out);
                }
            }
        }
    }

    fn run_biquads_moving(&mut self, out: &mut [f32], cut: &Lane, res: &Lane) {
        if !Designs::knows(self.filter_type) {
            for (i, o) in out.iter_mut().enumerate() {
                self.run_biquads(std::slice::from_mut(o), cut[i], res[i]);
            }
            return;
        }
        let (sr, filter_type, gain) = (self.sample_rate, self.filter_type, self.base_gain_db);
        let cascade = self.slope == FilterSlope::Db24;
        if cascade && self.cascaded.is_none() {
            self.design_cascade(cut[0], res[0]);
        }
        let mut designs = Designs::new();
        // The Q per frame.
        let frames = out.len().min(FRAMES);
        for (q, r) in designs.q[..frames].iter_mut().zip(res) {
            *q = self.q_memo.get(*r, normalized_resonance_to_q);
        }
        if cascade {
            for q in &mut designs.q[..frames] {
                *q = stage_q(*q);
            }
        }
        // A design is kept until the wanted one is further off than that.
        let (held, held_gain) = match &self.cascaded {
            Some(c) => (&c.first, c.second.gain_db),
            None => (&self.biquad, self.biquad.gain_db),
        };
        let (mut frequency, mut q) = (held.frequency, held.q);
        if held.sample_rate != sr
            || held.filter_type != filter_type
            || (held_gain - gain).abs() > 1e-4
        {
            (frequency, q) = (cut[0], designs.q[0]);
        }
        for ((f, c), held_q) in designs.frequency[..frames]
            .iter_mut()
            .zip(cut)
            .zip(&mut designs.q[..frames])
        {
            if (frequency - c).abs() > 1e-4 || (q - *held_q).abs() > 1e-4 {
                (frequency, q) = (*c, *held_q);
            }
            (*f, *held_q) = (frequency, q);
        }
        designs.work_out(filter_type, sr, frames);
        match &mut self.cascaded {
            Some(cascaded) => {
                for stage in [&mut cascaded.first, &mut cascaded.second] {
                    (stage.filter_type, stage.sample_rate) = (filter_type, sr);
                }
                cascaded.second.gain_db = gain;
                cascaded.run_moving(&designs, out);
            }
            None => {
                (self.biquad.filter_type, self.biquad.sample_rate) = (filter_type, sr);
                self.biquad.gain_db = gain;
                self.biquad.run_moving(&designs, out);
            }
        }
    }

    /// The biquads' types in the exact response. A biquad whose cutoff moves at audio
    /// rate can take up energy from the movement and blow up; here every step can only
    /// lose it, whatever the settings do in between.
    fn run_state_variable(&mut self, out: &mut [f32], cut: &Lane, res: &Lane, moves: bool) {
        let frames = out.len().min(FRAMES);
        let steep = self.slope == FilterSlope::Db24;
        let shape = Shape::new(self.filter_type, self.base_gain_db);
        if self.fresh {
            self.shape = shape;
        }
        let from = std::mem::replace(&mut self.shape, shape);
        let still = !moves && from == shape;
        let gains = self.type_has_gain();

        let mut lanes = Integration {
            band: [0.0; FRAMES],
            cross: [0.0; FRAMES],
            low: [0.0; FRAMES],
            damping: [0.0; FRAMES],
        };
        // A steady filter needs the first frame's settings only.
        let wanted = if still { 1 } else { frames };
        let turn = PI / self.sample_rate;
        for i in 0..wanted {
            // `normalized_resonance_to_q`, and `stage_q`.
            let q = 0.5 + kit::exp2(1.7 * log2(res[i])) * 11.5;
            let q = if steep { q.sqrt().max(0.501) } else { q };
            let part = (i + 1) as f32 / frames as f32;
            let at = |a: f32, b: f32| a + (b - a) * part;
            let angle = turn * cut[i];
            let tan = sin_quarter(angle) / sin_quarter(std::f32::consts::FRAC_PI_2 - angle);
            let g = tan * at(from.cutoff, shape.cutoff);
            let k = at(from.damping, shape.damping) / q;
            let rest = 2.0 / (1.0 + g * (g + k));
            lanes.band[i] = rest - 1.0;
            lanes.cross[i] = g * rest;
            lanes.low[i] = g * g * rest;
            lanes.damping[i] = k;
        }
        if still {
            for lane in [
                &mut lanes.band,
                &mut lanes.cross,
                &mut lanes.low,
                &mut lanes.damping,
            ] {
                let first = lane[0];
                lane.fill(first);
            }
        }
        // A peak or a shelf comes once: twice would be twice the gain.
        let state = &mut self.integrators;
        if steep && !gains {
            state_variable::<true>(state, out, &lanes, from, shape);
        } else {
            state_variable::<false>(state, out, &lanes, from, shape);
        }
        for stage in &mut self.integrators {
            kit::flush(stage);
        }
    }

    fn run_ladder(&mut self, out: &mut [f32], cut: &Lane, res: &Lane, moves: bool) {
        let frames = out.len().min(FRAMES);
        let times = 1 + self.oversampled as usize;
        let rate = self.sample_rate * times as f32;
        let mut lanes = LadderLanes {
            g: [0.0; FRAMES],
            rest: [0.0; FRAMES],
            feedback: [0.0; FRAMES],
            makeup: [0.0; FRAMES],
            drive: [0.0; FRAMES],
            undrive: [0.0; FRAMES],
            level: [1.0; FRAMES],
        };
        // A steady filter needs the first frame's settings only.
        let wanted = if moves { frames } else { 1 };
        let exact = self.response == FilterResponse::Exact;
        if exact {
            lanes.set_exact(&cut[..wanted], &res[..wanted], rate);
        } else {
            for i in 0..wanted {
                let g = self
                    .ladder_g_memo
                    .get(cut[i], |cutoff| (PI * cutoff / rate).tan());
                let k = self.ladder_k_memo.get(res[i], ladder_feedback);
                lanes.g[i] = g;
                lanes.rest[i] = 1.0 / (1.0 + g);
                lanes.feedback[i] = k;
                lanes.makeup[i] = 1.0 + LADDER_MAKEUP * k * 0.5;
            }
        }
        if !moves {
            lanes.hold(frames);
        }
        let (drive, step) = self.drive.next(frames);
        let driven = drive > 0.0 || step != 0.0;
        if driven {
            lanes.set_drive(frames, drive, step);
        }

        // The 12 dB slope of the exact response is the ladder tapped half way.
        let tap = if exact && self.slope == FilterSlope::Db12 {
            1
        } else {
            3
        };
        let mut state = self.ladder;
        let oversampler = self.oversampled.then_some(&mut self.oversampler);
        if exact {
            ladder_exact(&mut state, out, &lanes, driven, tap, oversampler);
            kit::flush(&mut state.stages);
            kit::flush(std::slice::from_mut(&mut state.output));
        } else {
            let fed_back = moves || lanes.feedback[0] != 0.0;
            ladder_classic(&mut state, out, &lanes, driven, fed_back, oversampler);
        }
        self.ladder = state;
    }

    fn run_comb_classic(&mut self, out: &mut [f32], pitch: &Lane, res: &Lane) {
        let sample_rate = self.sample_rate;
        let alpha = self.comb_dampening;
        let comb = &mut self.comb;
        let size = comb.buffer.len();
        for ((o, freq), resonance) in out.iter_mut().zip(pitch).zip(res) {
            let delay_samples = (sample_rate / freq).max(2.0);
            let delay = delay_samples as usize;
            let frac = delay_samples - delay as f32;
            let [y0, y1] = comb.read(delay);
            let delayed = fused(y0, 1.0 - frac, y1 * frac);

            // The damping is a low-pass in the feedback.
            comb.last_output = comb.last_output * alpha + delayed * (1.0 - alpha);
            let written = *o + comb.last_output * resonance.clamp(0.0, 0.995);
            comb.buffer[comb.index] = written;
            comb.index += 1;
            if comb.index >= size {
                comb.index = 0;
            }

            // Takes out the DC.
            comb.dc_state = written - comb.dc_prev + 0.995 * comb.dc_state;
            comb.dc_prev = written;
            *o = comb.dc_state;
        }
    }

    /// The comb in tune: the damping holds the sound back too, and the delay is
    /// shorter by that.
    fn run_comb_exact(&mut self, out: &mut [f32], pitch: &Lane, res: &Lane) {
        let frames = out.len().min(FRAMES);
        let sample_rate = self.sample_rate;
        let alpha = self.comb_dampening;
        let comb = &mut self.comb;
        let size = comb.buffer.len();
        let damping_delay = damping_delay(alpha, pitch[frames - 1] / sample_rate);
        if self.fresh {
            comb.damping_delay = damping_delay;
        }
        let from = comb.damping_delay;
        let step = (damping_delay - from) / frames as f32;
        comb.damping_delay = damping_delay;
        // 5 Hz at any rate.
        let keep = 1.0 - 5.0 * std::f32::consts::TAU / sample_rate;
        for (i, ((o, freq), resonance)) in out.iter_mut().zip(pitch).zip(res).enumerate() {
            let held_back = from + step * (i + 1) as f32;
            let delay_samples = (sample_rate / freq - held_back)
                .max(1.0)
                .min((size - 2) as f32);
            let delay = delay_samples as usize;
            let frac = delay_samples - delay as f32;
            let [y0, y1] = comb.read(delay);
            let delayed = y0 + (y1 - y0) * frac;

            comb.last_output = comb.last_output * alpha + delayed * (1.0 - alpha);
            // Inaudible, and it keeps the loop out of the denormals.
            let written = *o + comb.last_output * resonance.min(0.995) + 1e-20;
            comb.buffer[comb.index] = written;
            comb.index += 1;
            if comb.index >= size {
                comb.index = 0;
            }

            comb.dc_state = written - comb.dc_prev + keep * comb.dc_state;
            comb.dc_prev = written;
            *o = comb.dc_state;
        }
        kit::flush(std::slice::from_mut(&mut comb.dc_state));
    }

    // --- Frequency Response Methods ---

    pub fn generate_frequency_response(&self, requested_length: usize) -> Vec<f32> {
        let impulse_length = 4096.max(requested_length * 4);
        let impulse = self.create_impulse_response(impulse_length);
        let fft_magnitude_db = self.calculate_fft_magnitude(impulse);

        let nyquist_hz = self.sample_rate * 0.5;
        let max_freq_hz = 20_000.0_f32.min(nyquist_hz);
        let min_freq_hz = 20.0_f32;
        let fft_bins = fft_magnitude_db.len();

        let bin_max =
            (max_freq_hz * (fft_bins as f32 * 2.0) / self.sample_rate).min(fft_bins as f32 - 1.0);
        let bin_min = (min_freq_hz * (fft_bins as f32 * 2.0) / self.sample_rate).max(0.0);

        let points = requested_length;
        let mut response_db_interpolated = Vec::with_capacity(points);

        if fft_bins == 0 || points == 0 {
            return vec![0.0; points];
        }

        let log_bin_min = (bin_min.max(0.0) + 1.0).ln();
        let log_bin_max = (bin_max.max(0.0) + 1.0).ln();
        let log_range = (log_bin_max - log_bin_min).max(f32::EPSILON);

        for i in 0..points {
            let factor = if points > 1 {
                i as f32 / (points - 1) as f32
            } else {
                0.0
            };
            let log_bin = log_bin_min + log_range * factor;
            let bin = log_bin.exp() - 1.0;

            let bin_floor = (bin.floor().max(0.0) as usize).min(fft_bins.saturating_sub(1));
            let bin_ceil = (bin_floor + 1).min(fft_bins.saturating_sub(1));
            let frac = bin - bin_floor as f32;

            let db_val =
                if bin_floor >= fft_magnitude_db.len() || bin_ceil >= fft_magnitude_db.len() {
                    *fft_magnitude_db.last().unwrap_or(&-120.0)
                } else if bin_floor == bin_ceil {
                    fft_magnitude_db[bin_floor]
                } else {
                    let mag0 = fft_magnitude_db[bin_floor];
                    let mag1 = fft_magnitude_db[bin_ceil];
                    // Manual lerp: mag0 * (1.0 - frac) + mag1 * frac
                    mag0.mul_add(1.0 - frac, mag1 * frac)
                };
            response_db_interpolated.push(db_val);
        }
        self.normalize_for_display_range(response_db_interpolated, -60.0, 18.0)
    }

    fn normalize_for_display_range(
        &self,
        mut data: Vec<f32>,
        db_floor: f32,
        db_ceiling: f32,
    ) -> Vec<f32> {
        let range = (db_ceiling - db_floor).max(1e-6);
        for value in &mut data {
            let clamped_db = value.clamp(db_floor, db_ceiling);
            *value = (clamped_db - db_floor) / range;
        }
        data
    }

    /// What the filter as it is set makes of a click, without key tracking and
    /// modulation.
    fn create_impulse_response(&self, length: usize) -> Vec<f32> {
        let mut filter = self.clone();
        filter.reset();
        let mut response = vec![0.0; length];
        if let Some(click) = response.first_mut() {
            *click = 1.0;
        }
        for block in response.chunks_mut(FRAMES) {
            filter.render(&Inputs::new(), 0, block);
        }
        response
    }

    fn calculate_fft_magnitude(&self, impulse_response: Vec<f32>) -> Vec<f32> {
        let fft_length = impulse_response.len();
        if fft_length == 0 {
            return vec![];
        }

        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_length);
        let mut buffer: Vec<Complex<f32>> = impulse_response
            .into_iter()
            .map(|x| Complex { re: x, im: 0.0 })
            .collect();
        fft.process(&mut buffer);

        let half_len = fft_length / 2;
        let epsilon = 1e-10;
        let magnitude_db: Vec<f32> = buffer
            .iter()
            .take(half_len)
            .map(|c| {
                let norm_sq = c.norm_sqr();
                10.0 * (norm_sq + epsilon).log10()
            })
            .collect();
        magnitude_db
    }
} // End of the main `impl FilterCollection` block

/// Whether every frame has the same value.
fn is_still(lane: &[f32]) -> bool {
    lane.iter().all(|x| *x == lane[0])
}

/// Lets `value` follow `lane` (which has the same value in every frame if it is
/// `still`) by `coef` a frame, and puts where it was in the lane. Whether it moved.
fn follow(value: &mut f32, lane: &mut [f32], still: bool, coef: f32, range: (f32, f32)) -> bool {
    let step = |from: f32, to: f32| (from * (1.0 - coef) + to * coef).clamp(range.0, range.1);
    if still && step(*value, lane[0]) == *value {
        // It has arrived, or as near as it will get.
        lane.fill(*value);
        return false;
    }
    let mut at = *value;
    for x in lane {
        at = step(at, *x);
        *x = at;
    }
    *value = at;
    true
}

/// `log2(x)` of a positive number, error under 1e-6; vectorizes.
#[inline(always)]
fn log2(x: f32) -> f32 {
    /// The bits of the square root of a half: what is split off is within a
    /// factor of root two of 1.
    const ROOT_HALF: i32 = 0x3f35_04f3;
    let bits = x.max(f32::MIN_POSITIVE).to_bits() as i32;
    let exponent = (bits - ROOT_HALF) >> 23;
    let m = f32::from_bits((bits - (exponent << 23)) as u32);
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let p = 0.576_765_66 + t2 * 0.430_394_45;
    let p = 0.961_798_4 + t2 * p;
    exponent as f32 + t * (2.885_390_1 + t2 * p)
}

/// `sin(x)` for `x` in 0..PI/2, as exact near 0 as an `f32` is; vectorizes.
#[inline(always)]
fn sin_quarter(x: f32) -> f32 {
    let z = x * x;
    let p = -2.505_076e-8 + z * 1.589_691e-10;
    let p = 2.755_731_4e-6 + z * p;
    let p = -1.984_127e-4 + z * p;
    let p = 8.333_333e-3 + z * p;
    let p = -0.166_666_67 + z * p;
    x + x * z * p
}

/// How many samples a one-pole low-pass (`y += (1 - a) (x - y)`) holds a sine of
/// `f` (over the sample rate) back.
fn damping_delay(a: f32, f: f32) -> f32 {
    let w = std::f32::consts::TAU * f;
    let (sin, cos) = w.sin_cos();
    (a * sin).atan2(1.0 - a * cos) / w
}

impl CombState {
    /// The samples written `delay` and `delay + 1` samples ago.
    #[inline(always)]
    fn read(&self, delay: usize) -> [f32; 2] {
        let size = self.buffer.len();
        let back = |delay: usize| {
            let delay = if delay >= size { delay % size } else { delay };
            let at = self.index + size - delay;
            self.buffer[if at >= size { at - size } else { at }]
        };
        [back(delay), back(delay + 1)]
    }
}

impl LadderLanes {
    /// The stages of a ladder that rings at `cut` (Hz) for its frames, `rate` being
    /// what it runs at.
    ///
    /// The feedback comes a sample late, which turns the phase further than the
    /// four stages should and so tunes the ladder down. The stages are opened by as
    /// much as makes the loop's phase right at the cutoff: with an angle of
    /// `PI / 4 - PI f / 2` each instead of `PI / 4`. That is the whole truth where it
    /// rings by itself; with less feedback it is taken in part, so that without any
    /// the cutoff is the plain filter's.
    fn set_exact(&mut self, cut: &[f32], res: &[f32], rate: f32) {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
        for i in 0..cut.len().min(res.len()).min(FRAMES) {
            // `ladder_feedback`.
            let k = 4.0 * kit::exp2(1.8 * log2(res[i]));
            let rings = (k * (LADDER_SLOPE * 0.25)).min(1.0);
            let w = PI * cut[i] / rate;
            let angle = FRAC_PI_4 - 0.5 * w * rings;
            let (sin_w, cos_w) = (sin_quarter(w), sin_quarter(FRAC_PI_2 - w));
            let (sin_a, cos_a) = (sin_quarter(angle), sin_quarter(FRAC_PI_2 - angle));
            // g is tan(w) / tan(angle).
            let (open, shut) = (sin_w * cos_a, cos_w * sin_a);
            let whole = 1.0 / (open + shut);
            let g = (open * whole).min(LADDER_WIDEST);
            self.g[i] = g;
            self.rest[i] = 1.0 - g;
            // The stages let more through at the cutoff now: feed back less, and
            // keep the level of the lows.
            let square = cos_a * cos_a;
            let feedback = k * 0.25 / (square * square);
            self.feedback[i] = feedback;
            self.makeup[i] = (1.0 + LADDER_MAKEUP * 0.5 * k) * (1.0 + LADDER_SLOPE * feedback)
                / (1.0 + LADDER_SLOPE * k);
        }
    }

    /// Every frame is as the first.
    fn hold(&mut self, frames: usize) {
        for lane in [
            &mut self.g,
            &mut self.rest,
            &mut self.feedback,
            &mut self.makeup,
        ] {
            let first = lane[0];
            lane[..frames].fill(first);
        }
    }

    /// The saturator, for a drive of `from + step` and so on: its gain, the
    /// inverse, and the gain that brings a level of 0.5 back to where it was.
    fn set_drive(&mut self, frames: usize, from: f32, step: f32) {
        /// The gain into the saturator at full drive.
        const MOST: f32 = 10.0;
        for i in 0..frames.min(FRAMES) {
            let drive = (from + step * (i + 1) as f32).max(0.0);
            // Never quite 0, where it is linear.
            let gain = MOST * drive * drive + 1e-3;
            self.drive[i] = gain;
            self.undrive[i] = 1.0 / gain;
            self.level[i] = 0.5 * gain / kit::tanh(0.5 * gain);
        }
    }
}

/// What makes a state variable filter one of the types: how much of the input, of
/// its band-pass (times the damping) and of its low-pass is in the output, and what
/// the gain does to its cutoff and its damping.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    input: f32,
    band: f32,
    low: f32,
    cutoff: f32,
    damping: f32,
}

impl Shape {
    fn new(filter_type: FilterType, gain_db: f32) -> Shape {
        let mix = |input, band, low| Shape {
            input,
            band,
            low,
            cutoff: 1.0,
            damping: 1.0,
        };
        // The root of the gain, and the gain.
        let a = 10f32.powf(gain_db / 40.0);
        let gain = a * a;
        match filter_type {
            FilterType::HighPass => mix(1.0, -1.0, -1.0),
            FilterType::BandPass => mix(0.0, 1.0, 0.0),
            FilterType::Notch => mix(1.0, -1.0, 0.0),
            FilterType::Peaking => Shape {
                damping: 1.0 / a,
                ..mix(1.0, gain - 1.0, 0.0)
            },
            FilterType::LowShelf => Shape {
                cutoff: 1.0 / a.sqrt(),
                ..mix(1.0, a - 1.0, gain - 1.0)
            },
            FilterType::HighShelf => Shape {
                cutoff: a.sqrt(),
                ..mix(gain, a * (1.0 - a), 1.0 - gain)
            },
            _ => mix(0.0, 0.0, 1.0),
        }
    }
}

/// What the integrators of a state variable filter do with what they hold and get,
/// per frame. With g the tangent of half the cutoff's angle, k the damping (1 / Q)
/// and r = 2 / (1 + g (g + k)):
struct Integration {
    /// r - 1
    band: Lane,
    /// g r
    cross: Lane,
    /// g g r
    low: Lane,
    /// k
    damping: Lane,
}

/// Two trapezoidal integrators in a loop, once or `TWICE` in a row, over the block
/// in place. The output goes from one shape to another.
#[inline(always)]
fn state_variable<const TWICE: bool>(
    state: &mut [[f32; 2]; 2],
    out: &mut [f32],
    lanes: &Integration,
    from: Shape,
    to: Shape,
) {
    let [mut first, mut second] = *state;
    let per_frame = 1.0 / out.len().max(1) as f32;
    let steps = [
        (to.input - from.input) * per_frame,
        (to.band - from.band) * per_frame,
        (to.low - from.low) * per_frame,
    ];
    let settings = lanes
        .band
        .iter()
        .zip(&lanes.cross)
        .zip(lanes.low.iter().zip(&lanes.damping));
    for (i, (o, ((b, c), (l, k)))) in out.iter_mut().zip(settings).enumerate() {
        let at = (i + 1) as f32;
        // Halved: an integrator's output is the mean of what it held and holds.
        let taps = [
            from.input + steps[0] * at,
            (from.band + steps[1] * at) * k * 0.5,
            (from.low + steps[2] * at) * 0.5,
        ];
        let stage = |held: &mut [f32; 2], x: f32| {
            let [band, low] = *held;
            let above = x - low;
            let next = [b * band + c * above, low + (c * band + l * above)];
            *held = next;
            taps[0] * x + (taps[1] * (next[0] + band) + taps[2] * (next[1] + low))
        };
        let mut y = stage(&mut first, *o);
        if TWICE {
            y = stage(&mut second, y);
        }
        *o = y;
    }
    *state = [first, second];
}

/// Runs `step` (a sample in, a sample out, at a frame of the lanes) over the block,
/// at twice the rate with an oversampler.
#[inline(always)]
fn ladder_run(
    out: &mut [f32],
    oversampler: Option<&mut StereoOversample2>,
    mut step: impl FnMut(usize, f32) -> f32,
) {
    let Some(oversampler) = oversampler else {
        for (i, x) in out.iter_mut().enumerate() {
            *x = step(i, *x);
        }
        return;
    };
    // The right channel stays empty.
    let mut right: Lane = [0.0; FRAMES];
    let mut wide = [0.0; 4 * FRAMES];
    oversampler.up(out, &right, &mut wide);
    for (i, w) in wide.chunks_exact_mut(4).enumerate().take(out.len()) {
        w[0] = step(i, w[0]);
        w[1] = step(i, w[1]);
    }
    oversampler.down(&wide, out, &mut right);
}

/// What goes into the first stage: the input less the feedback, saturated.
#[inline(always)]
fn ladder_input<const DRIVEN: bool>(lanes: &LadderLanes, i: usize, x: f32) -> f32 {
    if DRIVEN {
        kit::tanh(x * lanes.drive[i]) * lanes.undrive[i]
    } else {
        x.clamp(-2.0, 2.0)
    }
}

/// Four one-pole stages (trapezoidal), the last one's saturated output fed back to
/// the input a sample later.
fn ladder_classic(
    state: &mut LadderState,
    out: &mut [f32],
    lanes: &LadderLanes,
    driven: bool,
    fed_back: bool,
    oversampler: Option<&mut StereoOversample2>,
) {
    #[inline(always)]
    fn run<const DRIVEN: bool, const FED_BACK: bool>(
        state: &mut LadderState,
        out: &mut [f32],
        lanes: &LadderLanes,
        oversampler: Option<&mut StereoOversample2>,
    ) {
        let lut: &[f32; 1024] = &TANH_LUT;
        let mut s = state.stages;
        let mut output = state.output;
        let mut last = 0.0;
        let any = !out.is_empty();
        ladder_run(out, oversampler, |i, x| {
            let i = i.min(FRAMES - 1);
            let (g, rest) = (lanes.g[i], lanes.rest[i]);
            // Without resonance no sample waits for the one before it to come all the
            // way round, which is three times as fast.
            let input = if FED_BACK {
                x * lanes.makeup[i] - lanes.feedback[i] * output
            } else {
                x
            };
            let mut v = ladder_input::<DRIVEN>(lanes, i, input);
            for s in &mut s {
                v = (*s + g * v) * rest;
                *s = 2.0 * v - *s;
            }
            if FED_BACK {
                output = table_tanh(v * LADDER_SLOPE, lut);
            } else {
                last = v;
            }
            if DRIVEN {
                v * lanes.level[i]
            } else {
                v
            }
        });
        if !FED_BACK && any {
            output = table_tanh(last * LADDER_SLOPE, lut);
        }
        *state = LadderState { stages: s, output };
    }
    match (driven, fed_back) {
        (false, false) => run::<false, false>(state, out, lanes, oversampler),
        (false, true) => run::<false, true>(state, out, lanes, oversampler),
        (true, false) => run::<true, false>(state, out, lanes, oversampler),
        (true, true) => run::<true, true>(state, out, lanes, oversampler),
    }
}

/// The same ladder with what the last stage has in store worked out ahead, so that
/// the way round is shorter, and a cheaper saturator in it.
fn ladder_exact(
    state: &mut LadderState,
    out: &mut [f32],
    lanes: &LadderLanes,
    driven: bool,
    tap: usize,
    oversampler: Option<&mut StereoOversample2>,
) {
    #[inline(always)]
    fn run<const DRIVEN: bool>(
        state: &mut LadderState,
        out: &mut [f32],
        lanes: &LadderLanes,
        tap: usize,
        oversampler: Option<&mut StereoOversample2>,
    ) {
        let [mut s0, mut s1, mut s2, mut s3] = state.stages;
        let mut output = state.output;
        ladder_run(out, oversampler, |i, x| {
            let i = i.min(FRAMES - 1);
            let (g, rest) = (lanes.g[i], lanes.rest[i]);
            let (r0, r1, r2, r3) = (s0 * rest, s1 * rest, s2 * rest, s3 * rest);
            let stored = r3 + g * (r2 + g * (r1 + g * r0));
            let g2 = g * g;
            let all = g2 * g2;

            let fed_back = lanes.feedback[i] * soft_clip(output * LADDER_SLOPE);
            // What is fed back is bounded, so without drive nothing here is clipped.
            let input = x * lanes.makeup[i] - fed_back;
            let input = if DRIVEN {
                ladder_input::<true>(lanes, i, input)
            } else {
                input
            };
            output = stored + all * input;
            let v0 = r0 + g * input;
            let v1 = r1 + g * v0;
            let v2 = r2 + g * v1;
            s0 = 2.0 * v0 - s0;
            s1 = 2.0 * v1 - s1;
            s2 = 2.0 * v2 - s2;
            s3 = 2.0 * output - s3;
            let v = if tap == 1 { v1 } else { output };
            if DRIVEN {
                v * lanes.level[i]
            } else {
                v
            }
        });
        *state = LadderState {
            stages: [s0, s1, s2, s3],
            output,
        };
    }
    if driven {
        run::<true>(state, out, lanes, tap, oversampler)
    } else {
        run::<false>(state, out, lanes, tap, oversampler)
    }
}

/// Near enough `tanh(x)` (within 2.5 %) and exactly 1 from 3 on.
#[inline(always)]
fn soft_clip(x: f32) -> f32 {
    let x = x.max(-3.0).min(3.0);
    let z = x * x;
    x * (27.0 + z) / (27.0 + 9.0 * z)
}

// =======================================================================
// ModulationProcessor Implementation (unchanged)
// =======================================================================
impl ModulationProcessor for FilterCollection {}

// =======================================================================
// AudioNode Implementation
// =======================================================================
impl AudioNode for FilterCollection {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::AudioInput0, false),
            (PortId::CutoffMod, false),
            (PortId::ResonanceMod, false),
            (PortId::Frequency, false),
            (PortId::GlobalFrequency, false),
            (PortId::AudioOutput0, true),
        ]
        .iter()
        .cloned()
        .collect()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        let Some(output) = outputs.get_mut(&PortId::AudioOutput0) else {
            return;
        };
        let output = &mut output[..buffer_size];
        output.fill(0.0);
        if !self.enabled {
            return;
        }
        for source in inputs.get(&PortId::AudioInput0).unwrap_or(&[]) {
            Self::apply_add(source.buffer, output, source.amount, source.transformation);
        }
        for (k, block) in output.chunks_mut(FRAMES).enumerate() {
            self.render(inputs, k * FRAMES, block);
        }
    }

    fn reset(&mut self) {
        self.reset_filter_state();
        self.smoothed_cutoff = self.base_cutoff.clamp(MIN_HZ, self.highest_hz());
        self.smoothed_resonance = self.base_resonance.clamp(0.0, 1.0);
        self.fresh = true;
        for setting in [
            &mut self.output_gain,
            &mut self.drive,
            &mut self.comb_frequency,
        ] {
            setting.snap();
        }
        if self.is_cascade() {
            self.design_cascade(self.smoothed_cutoff, self.smoothed_resonance);
        } else {
            self.cascaded = None;
        }
    }

    fn is_active(&self) -> bool {
        self.enabled
    }

    fn set_active(&mut self, active: bool) {
        if !active && self.enabled {
            self.reset();
        }
        self.enabled = active;
    }

    fn name(&self) -> &'static str {
        "Filter Collection"
    }

    fn node_type(&self) -> &str {
        "filtercollection"
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
} // End of `impl AudioNode for FilterCollection` block

// =======================================================================
// Unit Tests
// =======================================================================
#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ModulationSource;
    use crate::graph::{ModulationTransformation, ModulationType};
    use crate::PortMap;
    // Removed the Lerp trait definition - no longer needed

    const TEST_SAMPLE_RATE: f32 = 48000.0;
    const FFT_LEN: usize = 8192;

    // Helper using manual lerp
    fn get_fft_magnitude_at_freq(
        fft_magnitudes_db: &[f32],
        freq_hz: f32,
        sample_rate: f32,
        fft_len: usize,
    ) -> Option<f32> {
        let num_bins = fft_magnitudes_db.len();
        if num_bins == 0 || freq_hz < 0.0 || freq_hz > sample_rate * 0.5 {
            return None;
        }
        let bin_index_f = freq_hz * fft_len as f32 / sample_rate;

        if bin_index_f < 0.0 {
            return fft_magnitudes_db.first().copied();
        }
        if bin_index_f >= (num_bins - 1) as f32 {
            return fft_magnitudes_db.last().copied();
        }

        let bin_index0 = bin_index_f.floor() as usize;
        let bin_index1 = bin_index0 + 1;
        let frac = bin_index_f - bin_index0 as f32;

        let mag0 = fft_magnitudes_db[bin_index0];
        let mag1 = fft_magnitudes_db[bin_index1];
        // Manual lerp: mag0 * (1.0 - frac) + mag1 * frac
        Some(mag0.mul_add(1.0 - frac, mag1 * frac))
    }

    // --- All tests below are unchanged from the previous version ---
    // --- They should now compile and run correctly ---

    #[test]
    fn test_filter_collection_lowpass_response_12db() {
        let cutoff_hz = 1000.0;
        let resonance_norm = 0.0;
        let mut fc = FilterCollection::new(TEST_SAMPLE_RATE);
        fc.set_filter_type(FilterType::LowPass);
        fc.set_filter_slope(FilterSlope::Db12);
        fc.set_params(cutoff_hz, resonance_norm);
        fc.set_gain_db(0.0);

        let ir = fc.create_impulse_response(FFT_LEN);
        let mag_db = fc.calculate_fft_magnitude(ir);

        let mag_pass =
            get_fft_magnitude_at_freq(&mag_db, cutoff_hz * 0.1, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_cutoff =
            get_fft_magnitude_at_freq(&mag_db, cutoff_hz, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_stop1 =
            get_fft_magnitude_at_freq(&mag_db, cutoff_hz * 2.0, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_stop2 =
            get_fft_magnitude_at_freq(&mag_db, cutoff_hz * 4.0, TEST_SAMPLE_RATE, FFT_LEN).unwrap();

        println!("LPF 12dB Response @{:.1}Hz Res={:.2}: Pass={:.2}dB, Cutoff={:.2}dB, Stop1={:.2}dB, Stop2={:.2}dB", cutoff_hz, resonance_norm, mag_pass, mag_cutoff, mag_stop1, mag_stop2);

        assert!(
            mag_pass.abs() < 1.5,
            "Passband gain ({:.2}dB) should be near 0dB",
            mag_pass
        );
        assert!(
            (mag_cutoff - -6.0).abs() < 2.0,
            "Cutoff gain ({:.2}dB) should be near -6dB for low Q",
            mag_cutoff
        );
        let attenuation1 = mag_pass - mag_stop1;
        assert!(
            attenuation1 > 9.0 && attenuation1 < 15.0,
            "Attenuation at 1 octave ({:.2}dB) should be approx 12dB",
            attenuation1
        );
        let attenuation2 = mag_pass - mag_stop2;
        assert!(
            attenuation2 > 21.0 && attenuation2 < 28.0,
            "Attenuation at 2 octaves ({:.2}dB) should be approx 24dB",
            attenuation2
        );
    }
    #[test]
    fn test_filter_collection_lowpass_response_24db_resonance() {
        let cutoff_hz = 1000.0;
        let resonance_norm = 0.7;
        let mut fc = FilterCollection::new(TEST_SAMPLE_RATE);
        fc.set_filter_type(FilterType::LowPass);
        fc.set_filter_slope(FilterSlope::Db24);
        fc.set_params(cutoff_hz, resonance_norm);
        fc.set_gain_db(0.0);

        let ir = fc.create_impulse_response(FFT_LEN);
        let mag_db = fc.calculate_fft_magnitude(ir);

        let mag_pass =
            get_fft_magnitude_at_freq(&mag_db, cutoff_hz * 0.1, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_peak_freq = cutoff_hz * 0.9;
        let mag_peak =
            get_fft_magnitude_at_freq(&mag_db, mag_peak_freq, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_cutoff =
            get_fft_magnitude_at_freq(&mag_db, cutoff_hz, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_stop1 =
            get_fft_magnitude_at_freq(&mag_db, cutoff_hz * 2.0, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_stop2 =
            get_fft_magnitude_at_freq(&mag_db, cutoff_hz * 4.0, TEST_SAMPLE_RATE, FFT_LEN).unwrap();

        println!("LPF 24dB Response @{:.1}Hz Res={:.2}: Pass={:.2}dB, Peak(~{:.1}Hz)={:.2}dB, Cutoff={:.2}dB, Stop1={:.2}dB, Stop2={:.2}dB", cutoff_hz, resonance_norm, mag_pass, mag_peak_freq, mag_peak, mag_cutoff, mag_stop1, mag_stop2);

        assert!(
            mag_pass.abs() < 2.0,
            "Passband gain ({:.2}dB) should be near 0dB",
            mag_pass
        );
        let expected_q = normalized_resonance_to_q(resonance_norm);
        let expected_peak_db = (20.0 * expected_q.log10()).max(0.0);
        println!(
            "Expected Q: {:.2}, Estimated single peak: {:.2}dB",
            expected_q, expected_peak_db
        );
        assert!(
            mag_peak > 3.0,
            "Expected resonant peak near cutoff ({:.2}dB), but peak is too low or flat",
            mag_peak
        );

        let attenuation1 = mag_pass - mag_stop1;
        assert!(
            attenuation1 > 18.0,
            "Attenuation at 1 octave ({:.2}dB) is too low (expected > ~24dB eventually)",
            attenuation1
        );
        let attenuation2 = mag_pass - mag_stop2;
        assert!(
            attenuation2 > 40.0,
            "Attenuation at 2 octaves ({:.2}dB) is too low (expected > ~48dB eventually)",
            attenuation2
        );
    }

    #[test]
    fn test_ladder_stability_high_cutoff_resonance() {
        let cutoff_hz = TEST_SAMPLE_RATE * SAFE_NYQUIST_FACTOR * 0.99;
        let resonance_norm = 0.95;
        let mut fc = FilterCollection::new(TEST_SAMPLE_RATE);
        fc.set_filter_type(FilterType::Ladder);
        fc.set_params(cutoff_hz, resonance_norm);
        fc.set_gain_db(0.0);

        let buffer_size = 512;
        let mut output_buffer = vec![0.0; buffer_size];
        let mut outputs = Outputs::default();
        outputs.insert(PortId::AudioOutput0, output_buffer.as_mut_slice());

        let audio_input_data = vec![0.0; buffer_size];
        let audio_source = || ModulationSource {
            buffer: &audio_input_data,
            amount: 1.0,
            mod_type: ModulationType::Additive,
            transformation: ModulationTransformation::None,
        };
        let mut inputs: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs.insert(PortId::AudioInput0, vec![audio_source()]);

        for _ in 0..5 {
            fc.process(&inputs.as_inputs(), &mut outputs, buffer_size);
        }

        let is_finite = output_buffer.iter().all(|&x| x.is_finite());
        assert!(
            is_finite,
            "Ladder filter output contains NaN or Inf at high cutoff/resonance"
        );

        let max_abs_val = output_buffer
            .iter()
            .fold(0.0f32, |max_val, &val| max_val.max(val.abs()));

        let expected_max = 4.0 / (1.0 + LADDER_MAKEUP * resonance_norm * 4.0) * 1.5;
        println!(
            "Ladder max output at high settings: {:.4} (Expected limit ~{:.4})",
            max_abs_val, expected_max
        );
        assert!(max_abs_val < expected_max.max(2.0),
            "Ladder filter output magnitude ({:.2}) seems excessively high ({:.2}), potential instability?", max_abs_val, expected_max);
    }

    #[test]
    fn test_ladder_20khz_cutoff_fixed() {
        // Test that 20kHz cutoff behaves properly after pre-warping fix
        let cutoff_hz = 20000.0;
        let resonance_norm = 0.0;
        let mut fc = FilterCollection::new(TEST_SAMPLE_RATE);
        fc.set_filter_type(FilterType::Ladder);
        fc.set_params(cutoff_hz, resonance_norm);
        fc.set_gain_db(0.0);

        let ir = fc.create_impulse_response(FFT_LEN);
        let mag_db = fc.calculate_fft_magnitude(ir);

        // Test frequencies
        let freq_pass = 10000.0; // Well below cutoff
        let freq_cutoff = cutoff_hz; // At cutoff
        let freq_nyquist = TEST_SAMPLE_RATE * 0.49; // Near Nyquist

        let mag_pass =
            get_fft_magnitude_at_freq(&mag_db, freq_pass, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_cutoff =
            get_fft_magnitude_at_freq(&mag_db, freq_cutoff, TEST_SAMPLE_RATE, FFT_LEN).unwrap();
        let mag_nyquist =
            get_fft_magnitude_at_freq(&mag_db, freq_nyquist, TEST_SAMPLE_RATE, FFT_LEN).unwrap();

        println!("Ladder 20kHz Response (Fixed): Pass@{:.0}Hz={:.2}dB, Cutoff@{:.0}Hz={:.2}dB, Nyquist@{:.0}Hz={:.2}dB",
                 freq_pass, mag_pass, freq_cutoff, mag_cutoff, freq_nyquist, mag_nyquist);

        // Passband should be relatively flat (< 1dB variation)
        assert!(
            mag_pass.abs() < 2.0,
            "Passband gain ({:.2}dB) should be near 0dB",
            mag_pass
        );

        // At cutoff, 4-pole filter should be approximately -12dB (4 poles × -3dB each)
        assert!(
            mag_cutoff > -15.0 && mag_cutoff < -9.0,
            "Cutoff gain ({:.2}dB) should be around -12dB for 4-pole filter",
            mag_cutoff
        );

        // No unexpected resonance peaks
        assert!(
            mag_cutoff < 3.0,
            "No resonance peak expected at cutoff with res=0, got {:.2}dB",
            mag_cutoff
        );

        // Proper roll-off beyond cutoff
        assert!(
            mag_nyquist < mag_cutoff,
            "Magnitude near Nyquist ({:.2}dB) should be less than at cutoff ({:.2}dB)",
            mag_nyquist,
            mag_cutoff
        );
    }

    #[test]
    fn test_ladder_self_oscillation_moog_style() {
        // Test that high resonance causes self-oscillation like authentic Moog
        let cutoff_hz = 1000.0;
        let resonance_norm = 0.98; // Very high resonance
        let mut fc = FilterCollection::new(TEST_SAMPLE_RATE);
        fc.set_filter_type(FilterType::Ladder);
        fc.set_params(cutoff_hz, resonance_norm);
        fc.set_gain_db(0.0);

        let buffer_size = 2048;

        // Start with impulse
        let mut input_buffer = vec![0.0; buffer_size];
        input_buffer[0] = 1.0;

        let mut output_buffer = vec![0.0; buffer_size];
        let mut outputs = Outputs::default();
        outputs.insert(PortId::AudioOutput0, output_buffer.as_mut_slice());

        let audio_source = ModulationSource {
            buffer: &input_buffer,
            amount: 1.0,
            mod_type: ModulationType::Additive,
            transformation: ModulationTransformation::None,
        };
        let mut inputs: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs.insert(PortId::AudioInput0, vec![audio_source]);

        fc.process(&inputs.as_inputs(), &mut outputs, buffer_size);

        // Check for sustained oscillation after initial impulse
        let first_samples = &output_buffer[0..10];
        let rms_early = (output_buffer[100..200].iter().map(|x| x * x).sum::<f32>() / 100.0).sqrt();
        let rms_late =
            (output_buffer[1500..1600].iter().map(|x| x * x).sum::<f32>() / 100.0).sqrt();
        let max_output = output_buffer.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

        println!("Self-Oscillation Test: First10={:?}", first_samples);
        println!(
            "Self-Oscillation Test: Early RMS={:.4}, Late RMS={:.4}, Max={:.4}",
            rms_early, rms_late, max_output
        );

        assert!(
            rms_late > 0.01,
            "Filter should self-oscillate at high resonance (late RMS={:.4})",
            rms_late
        );

        // Late oscillation should be sustained (not decay to near zero)
        assert!(
            rms_late > rms_early * 0.3,
            "Self-oscillation should be sustained (late={:.4} vs early={:.4})",
            rms_late,
            rms_early
        );
    }
}
