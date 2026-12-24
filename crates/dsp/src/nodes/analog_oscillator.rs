//! Modernised analog wavetable oscillator.
//!
//! * Matches the feature‑set and fixes that were added to `WavetableOscillator`.
//! * Uses the portable‐SIMD API (`cubed_simd::Simd`) instead of the now‑removed
//!   `cubed_simd::f32x4` type.
//! * Removes manual `exp()`/`rem_euclid()` helpers – the scalar fall‑back is
//!   cheaper than the lane shuffle.
//! * Makes the SIMD hot‑path bit‑for‑bit identical to the scalar path so that a
//!   unit‑test comparing `unison = 1` against `unison = 2, spread = 0` passes.
//! * Keeps the public API unchanged.
//!
//! ## Important behavioural changes
//!
//! * **Phase‑mod input is always interpreted in radians** and converted to
//!   cycles (`0‥1`) in both SIMD and scalar paths. The previous version already
//!   did this in the scalar path but not in the SIMD path – the opposite of the
//!   bug we just fixed in `WavetableOscillator`.
//! * **Unison gain compensation**: output is normalised by the sum of
//!   `voice_weights`, not by `1/voices`, so you can change weights in the
//!   future without touching the normalisation.
//! * **Voice‑offset vector is resized**, not only reserved, whenever the voice
//!   count changes. This removes a whole class of offset‑length mismatches.
//!
//! -----

use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;
use rustfft::num_traits::Float;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::f32::consts::PI;
use std::sync::Arc;
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::*;

use crate::graph::ModulationProcessor;
use crate::{AudioNode, PortId};

use super::bandlimited::{sine_cycles, CleanWaves, Wave};
use super::unison::{CleanVoices, Controls, OscillatorTone, Waves};
use super::{Waveform, WavetableBank};

// ------------------------------------------------------------------------------------------------------------------
// Public state‑update struct
// ------------------------------------------------------------------------------------------------------------------

/// The most unison voices an oscillator has room for; a patch or an edit that asks
/// for more gets this many. Changing the count never allocates.
pub const MAX_UNISON_VOICES: usize = 16;

/// A per-unison-voice vector of `len` copies of `fill` with room for
/// [`MAX_UNISON_VOICES`].
pub(crate) fn unison_vec(len: usize, fill: f32) -> Vec<f32> {
    let mut v = Vec::with_capacity(MAX_UNISON_VOICES.max(len));
    v.resize(len, fill);
    v
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", wasm_bindgen)]
pub struct AnalogOscillatorStateUpdate {
    #[cfg_attr(feature = "wasm", wasm_bindgen(skip))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub phase_mod_amount: f32,
    #[serde(default)]
    pub freq_mod_amount: f32,
    #[serde(default)]
    pub detune_oct: f32,
    #[serde(default)]
    pub detune_semi: f32,
    #[serde(default)]
    pub detune_cents: f32,
    pub detune: f32, // Base detune offset in cents
    pub hard_sync: bool,
    pub gain: f32,
    pub active: bool,
    pub feedback_amount: f32,
    pub waveform: Waveform,
    pub unison_voices: u32,
    pub spread: f32, // Total width in cents (peak‑to‑peak)
    #[serde(default)]
    pub wave_index: f32,
}

#[cfg(feature = "wasm")]
#[cfg_attr(feature = "wasm", wasm_bindgen)]
impl AnalogOscillatorStateUpdate {
    #[cfg_attr(feature = "wasm", wasm_bindgen(constructor))]
    pub fn new(
        phase_mod_amount: f32,
        detune: f32,
        hard_sync: bool,
        gain: f32,
        active: bool,
        feedback_amount: f32,
        waveform: Waveform,
        unison_voices: u32,
        spread: f32,
    ) -> Self {
        Self {
            id: None,
            phase_mod_amount,
            freq_mod_amount: 0.0,
            detune_oct: 0.0,
            detune_semi: 0.0,
            detune_cents: 0.0,
            detune,
            hard_sync,
            gain,
            active,
            feedback_amount,
            waveform,
            unison_voices,
            spread,
            wave_index: 0.0,
        }
    }
}

// ------------------------------------------------------------------------------------------------------------------
// Helper aliases / consts
// ------------------------------------------------------------------------------------------------------------------

const SIMD_WIDTH: usize = 4;

/// A setting that moved by no more than this fraction of its range since the last
/// block glides over the block. A live edit moves a setting in steps smaller than
/// that; a bigger one was made while the voice was idle or the output ducked.
pub(crate) const GLIDE_LIMIT: f32 = 0.05;

/// The [`Waveform::Sine`] of the clean quality.
struct Sine;

impl Waves for Sine {
    type Level = ();
    fn level(&self, _speed: f32) {}
    fn same(&self, _a: (), _b: ()) -> bool {
        true
    }
    #[inline(always)]
    fn read<const N: usize>(&self, _level: &[(); N], _at: [usize; N], x: [f32; N]) -> [f32; N] {
        sine_cycles(x)
    }
}

/// The other waveforms of the clean quality.
impl Waves for Wave {
    type Level = usize;
    fn level(&self, speed: f32) -> usize {
        Wave::level(self, speed)
    }
    fn same(&self, a: usize, b: usize) -> bool {
        a == b
    }
    #[inline(always)]
    fn read<const N: usize>(&self, level: &[usize; N], _at: [usize; N], x: [f32; N]) -> [f32; N] {
        Wave::read(self, *level, x)
    }
}

// ------------------------------------------------------------------------------------------------------------------
// The oscillator struct
// ------------------------------------------------------------------------------------------------------------------

pub struct AnalogOscillator {
    // --- static params -------------------------------------------------------------------
    sample_rate_recip: f32,
    cent_ratio: f32,
    semitone_ratio: f32,
    two_pi_recip: f32,
    feedback_divisor: f32,

    wavetable_banks: Arc<FxHashMap<Waveform, Arc<WavetableBank>>>,

    // --- smoothed / target params --------------------------------------------------------
    smoothing_coeff: f32,

    target_gain: f32,
    target_feedback: f32,
    target_phase_mod_amount: f32,
    target_detune_cents: f32,
    target_spread_cents: f32,

    smoothed_gain: f32,
    smoothed_feedback: f32,
    smoothed_phase_mod_amount: f32,
    smoothed_spread_cents: f32,
    /// The spread the voices' offsets were made for, and whether they follow every
    /// change of it. They do from the first edit of a playing oscillator on. Until
    /// then a change of half a cent in a block or less is ignored, as it always
    /// was: a patch within that of the 10 cents a new oscillator starts with has
    /// been heard at 10.
    offsets_spread: f32,
    follow_spread: bool,
    /// The gain, feedback and phase modulation amount that were set in the last
    /// block, if there was one.
    last_settings: Option<[f32; 3]>,

    // --- the clean quality ---------------------------------------------------------------
    tone: OscillatorTone,
    clean: CleanVoices,
    clean_waves: Arc<CleanWaves>,

    // --- live state ----------------------------------------------------------------------
    active: bool,
    hard_sync: bool,
    last_gate_val: f32,
    waveform: Waveform,

    unison_voices: usize,
    voice_phases: Vec<f32>,
    voice_last_out: Vec<f32>,
    voice_offsets: Vec<f32>,
    voice_weights: Vec<f32>, // allows future thick/super‑saw tricks

    // --- scratch buffers (audio‑rate) ----------------------------------------------------
    mod_add: Vec<f32>,
    mod_mul: Vec<f32>,
    gate_buf: Vec<f32>,
    freq_buf: Vec<f32>,
    phase_mod_buf: Vec<f32>,
    mod_index_buf: Vec<f32>,
    feedback_buf: Vec<f32>,
    gain_buf: Vec<f32>,
    detune_mod_buf: Vec<f32>,
    global_freq_buf: Vec<f32>,
    /// Per unison voice: its equal-power pan gains and its detune factor
    /// (kept while the voices, their offsets and the detune input stay put).
    pan_l: Vec<f32>,
    pan_r: Vec<f32>,
    pan_for: (usize, f32),
    /// One voice's block (four voices' for the frequency): effective frequency,
    /// lookup phase, extra phase.
    eff_buf: Vec<f32>,
    look_buf: Vec<f32>,
    ext_buf: Vec<f32>,
    spare_buf: Vec<f32>,
}

impl ModulationProcessor for AnalogOscillator {}

// ------------------------------------------------------------------------------------------------------------------
// Construction helpers
// ------------------------------------------------------------------------------------------------------------------

fn smoothing_coeff(sample_rate: f32, time_ms: f32) -> f32 {
    let samples = sample_rate * (time_ms / 1000.0);
    if samples > 0.0 {
        1.0 - (-1.0 / samples).exp()
    } else {
        1.0
    }
}

/// Sets `setting` to `value`, unless that is no number.
pub(crate) fn set_finite(setting: &mut f32, value: f32) {
    if value.is_finite() {
        *setting = value;
    }
}

/// Where a setting glides from over this block: from what it was in the last block
/// (`before`), if an edit has moved it by no more than [`GLIDE_LIMIT`] of `range`.
/// The settings are compared, not their smoothed values: those move in the blocks
/// after a patch is loaded too.
pub(crate) fn glide_from(before: f32, now: f32, range: f32) -> Option<f32> {
    let small = (now - before).abs() <= GLIDE_LIMIT * range;
    (small && now != before).then_some(before)
}

/// Fills `target` with a line from `from` to `to`.
pub(crate) fn glide(target: &mut [f32], from: f32, to: f32) {
    let step = (to - from) / target.len() as f32;
    for (i, t) in target.iter_mut().enumerate() {
        *t = from + step * (i + 1) as f32;
    }
}

impl AnalogOscillator {
    pub fn new(
        sample_rate: f32,
        waveform: Waveform,
        wavetable_banks: Arc<FxHashMap<Waveform, Arc<WavetableBank>>>,
    ) -> Self {
        // --- initial values --------------------------------------------------------------
        let init_gain = 1.0;
        let init_fb = 0.0;
        let init_pm = 0.0;
        let init_detune = 0.0;
        let init_spread = 10.0;
        let init_freq = 440.0;
        let init_voice_count = 1;
        let max_spread_cents = 100.0;

        // --- smoothed/target -----------------------------------------------------------------
        let smoothing_ms = 1.0;
        let smooth_coeff = smoothing_coeff(sample_rate, smoothing_ms);

        // --- scratch buffer capacity ---------------------------------------------------------
        let buf_cap = 128;

        let mut osc = Self {
            // static
            sample_rate_recip: 1.0 / sample_rate,
            cent_ratio: 2.0_f32.powf(1.0 / 1200.0),
            semitone_ratio: 2.0_f32.powf(1.0 / 12.0),
            two_pi_recip: 1.0 / (2.0 * PI),
            feedback_divisor: PI * 1.5,
            wavetable_banks,

            // smoothing
            smoothing_coeff: smooth_coeff,
            target_gain: init_gain,
            target_feedback: init_fb,
            target_phase_mod_amount: init_pm,
            target_detune_cents: init_detune,
            target_spread_cents: init_spread.clamp(0.0, max_spread_cents),
            smoothed_gain: init_gain,
            smoothed_feedback: init_fb,
            smoothed_phase_mod_amount: init_pm,
            smoothed_spread_cents: init_spread.clamp(0.0, max_spread_cents),
            offsets_spread: init_spread,
            follow_spread: false,
            last_settings: None,

            // the clean quality: the level of a single voice is the classic one's
            tone: OscillatorTone::default(),
            clean: CleanVoices::new(sample_rate, std::f32::consts::FRAC_1_SQRT_2),
            clean_waves: CleanWaves::shared(sample_rate),

            // live state
            active: true,
            hard_sync: false,
            last_gate_val: 0.0,
            waveform,

            unison_voices: init_voice_count,
            voice_phases: unison_vec(init_voice_count, 0.0),
            voice_last_out: unison_vec(init_voice_count, 0.0),
            voice_offsets: unison_vec(init_voice_count, 0.0),
            voice_weights: unison_vec(init_voice_count, 1.0),

            // scratch
            mod_add: vec![0.0; buf_cap],
            mod_mul: vec![1.0; buf_cap],
            gate_buf: vec![0.0; buf_cap],
            freq_buf: vec![init_freq; buf_cap],
            phase_mod_buf: vec![0.0; buf_cap],
            mod_index_buf: vec![init_pm; buf_cap],
            feedback_buf: vec![init_fb; buf_cap],
            gain_buf: vec![init_gain; buf_cap],
            detune_mod_buf: vec![0.0; buf_cap],
            global_freq_buf: vec![init_freq; buf_cap],
            pan_l: unison_vec(0, 0.0),
            pan_r: unison_vec(0, 0.0),
            pan_for: (0, 0.0),
            eff_buf: vec![0.0; SIMD_WIDTH * buf_cap],
            look_buf: vec![0.0; buf_cap],
            ext_buf: vec![0.0; buf_cap],
            spare_buf: Vec::new(),
        };

        osc.recalc_voice_offsets();
        osc
    }

    // --------------------------------------------------------------------------------------------------------------
    // Parameter updates & helpers
    // --------------------------------------------------------------------------------------------------------------

    pub fn update_params(&mut self, p: &AnalogOscillatorStateUpdate) {
        set_finite(&mut self.target_gain, p.gain);
        set_finite(&mut self.target_feedback, p.feedback_amount);
        set_finite(&mut self.target_phase_mod_amount, p.phase_mod_amount);
        set_finite(&mut self.target_detune_cents, p.detune);
        let spread = self.target_spread_cents;
        set_finite(&mut self.target_spread_cents, p.spread.clamp(0.0, 100.0));
        self.follow_spread |= self.last_settings.is_some() && spread != self.target_spread_cents;

        self.hard_sync = p.hard_sync;
        self.active = p.active;
        self.waveform = p.waveform;

        let new_voice_count = p.unison_voices.clamp(1, MAX_UNISON_VOICES as u32) as usize;
        if new_voice_count != self.unison_voices {
            self.unison_voices = new_voice_count;
            self.voice_phases.resize(new_voice_count, 0.0);
            self.voice_last_out.resize(new_voice_count, 0.0);
            self.voice_weights.resize(new_voice_count, 1.0);
            self.voice_offsets.resize(new_voice_count, 0.0);
            self.recalc_voice_offsets();
        }
    }

    /// Sets the quality and the unison's width.
    pub fn set_tone(&mut self, tone: OscillatorTone) {
        if tone.quality != self.tone.quality {
            self.clean.reset();
        }
        self.tone = OscillatorTone {
            quality: tone.quality,
            unison_width: tone.width(),
        };
    }

    #[inline]
    fn recalc_voice_offsets(&mut self) {
        self.offsets_spread = self.smoothed_spread_cents;
        let n = self.unison_voices;
        let half = self.smoothed_spread_cents / 2.0;
        for (i, offset) in self.voice_offsets.iter_mut().enumerate() {
            if n > 1 {
                let norm = (i as f32 / (n - 1) as f32) * 2.0 - 1.0;
                *offset = (norm * half) / 100.0;
            } else {
                *offset = 0.0;
            }
        }
    }

    #[inline]
    fn ensure_buf<T: Clone>(buf: &mut Vec<T>, required: usize, fill: T) {
        if buf.len() < required {
            buf.resize(required, fill);
        }
    }

    fn ensure_scratch_capacity(&mut self, size: usize) {
        Self::ensure_buf(&mut self.mod_add, size, 0.0);
        Self::ensure_buf(&mut self.mod_mul, size, 1.0);
        Self::ensure_buf(&mut self.gate_buf, size, 0.0);
        Self::ensure_buf(&mut self.freq_buf, size, 440.0);
        Self::ensure_buf(&mut self.phase_mod_buf, size, 0.0);
        Self::ensure_buf(&mut self.mod_index_buf, size, 0.0);
        Self::ensure_buf(&mut self.feedback_buf, size, 0.0);
        Self::ensure_buf(&mut self.gain_buf, size, 1.0);
        Self::ensure_buf(&mut self.detune_mod_buf, size, 0.0);
        Self::ensure_buf(&mut self.global_freq_buf, size, 440.0);
        Self::ensure_buf(&mut self.eff_buf, SIMD_WIDTH * size, 0.0);
        Self::ensure_buf(&mut self.look_buf, size, 0.0);
        Self::ensure_buf(&mut self.ext_buf, size, 0.0);
    }

    /// The pan gains of every unison voice (equal power, the first voice on the
    /// right).
    fn update_pans(&mut self) {
        let n = self.unison_voices;
        let width = self.tone.unison_width;
        if self.pan_for == (n, width) {
            return;
        }
        self.pan_for = (n, width);
        self.pan_l.clear();
        self.pan_r.clear();
        let total = n as f32;
        for v in 0..n {
            let pan = if total > 1.0 {
                (v as f32 / (total - 1.0)) * 2.0 - 1.0
            } else {
                0.0
            };
            let pan_norm = (pan * width + 1.0) * 0.5;
            self.pan_l
                .push(((1.0 - pan_norm) * std::f32::consts::FRAC_PI_2).cos());
            self.pan_r
                .push((pan_norm * std::f32::consts::FRAC_PI_2).cos());
        }
    }

    /// Renders samples `from..to` of every unison voice into the outputs'
    /// running sums, voice after voice (the order the sums were always added in).
    #[inline(never)]
    fn render_span(
        &mut self,
        bank: &WavetableBank,
        from: usize,
        to: usize,
        detune_fixed: bool,
        no_feedback: bool,
        ext_tame: bool,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        if from >= to {
            return;
        }
        let n = self.unison_voices;
        let len = to - from;
        let base_detune = self.cent_ratio.powf(self.target_detune_cents);
        let semitone_ln = self.semitone_ratio.ln();
        // Voices in full groups of four (or every voice when there are fewer
        // than four) take the `exp` form, the rest the `powf` form.
        let grouped = if n < SIMD_WIDTH {
            n
        } else {
            n - n % SIMD_WIDTH
        };
        let mut v = 0;
        while v < n {
            let exp_form = v < grouped;
            // With feedback a voice waits for its last sample, so a group runs
            // side by side.
            let lanes = if !no_feedback && v + SIMD_WIDTH <= grouped {
                SIMD_WIDTH
            } else {
                1
            };
            let freq = &self.freq_buf[from..to];
            for (k, eff) in self.eff_buf.chunks_mut(len).take(lanes).enumerate() {
                let offs = self.voice_offsets[v + k];
                if detune_fixed {
                    let o = offs + self.detune_mod_buf[from];
                    let fac = if exp_form {
                        (o * semitone_ln).exp()
                    } else {
                        self.semitone_ratio.powf(o)
                    };
                    for (e, &f) in eff.iter_mut().zip(freq) {
                        *e = fac * (f * base_detune);
                    }
                } else {
                    let det = &self.detune_mod_buf[from..to];
                    for ((e, &f), &d) in eff.iter_mut().zip(freq).zip(det) {
                        let o = offs + d;
                        let fac = if exp_form {
                            (o * semitone_ln).exp()
                        } else {
                            self.semitone_ratio.powf(o)
                        };
                        *e = fac * (f * base_detune);
                    }
                }
            }
            if lanes == SIMD_WIDTH {
                self.render_fed_group(bank, v, from, to, out_l, out_r);
                v += SIMD_WIDTH;
                continue;
            }
            let eff = &self.eff_buf[..len];
            let one_table = one_table(bank, eff);
            let (gl, gr) = (self.pan_l[v], self.pan_r[v]);
            let ext = &self.ext_buf[from..to];
            let (ol, or) = (&mut out_l[from..to], &mut out_r[from..to]);
            let sr = self.sample_rate_recip;
            let mut phase = self.voice_phases[v];
            if no_feedback && ext_tame && one_table.is_some() {
                let table = one_table.unwrap();
                let look = &mut self.look_buf[from..to];
                for ((l, &e), &x) in look.iter_mut().zip(eff.iter()).zip(ext) {
                    phase = wrap01(phase + e * sr);
                    *l = phase + x;
                }
                self.voice_last_out[v] = lookup_block(table, look, gl, gr, ol, or);
            } else {
                let mut last = self.voice_last_out[v];
                let fb_amt = &self.feedback_buf[from..to];
                let div = self.feedback_divisor;
                for i in 0..eff.len() {
                    phase = wrap01(phase + eff[i] * sr);
                    let fb = if exp_form {
                        last * (fb_amt[i] / div)
                    } else {
                        (last * fb_amt[i]) / div
                    };
                    let table = match one_table {
                        Some(t) => t,
                        None => &bank.select_table(eff[i]).samples[..],
                    };
                    last = cubic_any(table, phase + ext[i] + fb);
                    ol[i] += last * gl;
                    or[i] += last * gr;
                }
                self.voice_last_out[v] = last;
            }
            self.voice_phases[v] = phase;
            v += 1;
        }
    }

    /// Four unison voices from `first` on with feedback, a lane each: `eff_buf` holds
    /// their frequencies one after the other.
    fn render_fed_group(
        &mut self,
        bank: &WavetableBank,
        first: usize,
        from: usize,
        to: usize,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        const L: usize = SIMD_WIDTH;
        let len = to - from;
        let eff: [&[f32]; L] = std::array::from_fn(|k| &self.eff_buf[k * len..(k + 1) * len]);
        let fixed: [Option<&[f32]>; L] = std::array::from_fn(|k| one_table(bank, eff[k]));
        let mut tables: [&[f32]; L] = std::array::from_fn(|k| fixed[k].unwrap_or(&[]));
        let every_fixed = fixed.iter().all(Option::is_some);
        let at = |x: &[f32]| -> [f32; L] { std::array::from_fn(|k| x[first + k]) };
        let mut phase = at(&self.voice_phases);
        let mut last = at(&self.voice_last_out);
        let (gl, gr) = (at(&self.pan_l), at(&self.pan_r));
        let (ext, fb) = (&self.ext_buf[from..to], &self.feedback_buf[from..to]);
        let (sr, div) = (self.sample_rate_recip, self.feedback_divisor);
        for (i, (l, r)) in out_l[from..to]
            .iter_mut()
            .zip(&mut out_r[from..to])
            .enumerate()
        {
            if !every_fixed {
                for k in 0..L {
                    if fixed[k].is_none() {
                        tables[k] = &bank.select_table(eff[k][i]).samples[..];
                    }
                }
            }
            let bend = fb[i] / div;
            for k in 0..L {
                phase[k] += eff[k][i] * sr;
            }
            phase = wrap_lanes(phase);
            let mut at = [0f32; L];
            for k in 0..L {
                at[k] = phase[k] + ext[i] + last[k] * bend;
            }
            if at.iter().any(|x| x.abs() >= 8_388_607.0) {
                at = at.map(|x| x.rem_euclid(1.0));
            }
            last = read_lanes(tables, at);
            for k in 0..L {
                *l += last[k] * gl[k];
                *r += last[k] * gr[k];
            }
        }
        self.voice_phases[first..first + L].copy_from_slice(&phase);
        self.voice_last_out[first..first + L].copy_from_slice(&last);
    }

    /// Renders the block in the clean quality.
    fn render_clean(
        &mut self,
        size: usize,
        modulated: impl Fn(PortId) -> bool,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        self.clean.place(
            self.unison_voices,
            self.smoothed_spread_cents,
            self.tone.unison_width,
        );
        let controls = Controls {
            freq: &self.freq_buf[..size],
            tuning: self.cent_ratio.powf(self.target_detune_cents),
            detune: modulated(PortId::DetuneMod).then_some(&self.detune_mod_buf[..size]),
            phase: modulated(PortId::PhaseMod).then_some(&self.ext_buf[..size]),
            feedback: &self.feedback_buf[..size],
            sync: self.hard_sync.then_some(&self.gate_buf[..size]),
            gain: &self.gain_buf[..size],
        };
        match self.clean_waves.get(self.waveform) {
            Some(wave) => self.clean.render(wave, &controls, out_l, out_r),
            None => self.clean.render(&Sine, &controls, out_l, out_r),
        }
    }
}

/// The one table that serves every frequency of `eff`, if one does.
fn one_table<'a>(bank: &'a WavetableBank, eff: &[f32]) -> Option<&'a [f32]> {
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for &e in eff {
        lo = lo.min(e);
        hi = hi.max(e);
    }
    let (a, b) = (bank.select_index(lo), bank.select_index(hi));
    (a == b).then(|| &bank.tables[a].samples[..])
}

// ------------------------------------------------------------------------------------------------------------------
// Small helpers that didn’t fit anywhere else
// ------------------------------------------------------------------------------------------------------------------

/// `x.rem_euclid(1.0)`, with the phases a voice passes through done without
/// the `fmodf` library call it is.
#[inline(always)]
pub(crate) fn wrap01(x: f32) -> f32 {
    if (0.0..1.0).contains(&x) {
        x
    } else if (1.0..2.0).contains(&x) {
        x - 1.0
    } else if x.abs() < 8_388_608.0 {
        // SAFETY: |x| < 2^23 fits an i32.
        let r = x - unsafe { x.to_int_unchecked::<i32>() } as f32;
        if r < 0.0 {
            r + 1.0
        } else {
            r
        }
    } else {
        x.rem_euclid(1.0)
    }
}

/// Cubic (Catmull-Rom) lookup of a cyclic table at `phase` in 0..=1.
#[inline(always)]
fn cubic_unit(samples: &[f32], phase: f32) -> f32 {
    let n = samples.len();
    let phase = if phase >= 1.0 { 0.0 } else { phase };
    let pos = phase * n as f32;
    // SAFETY: `phase` is in 0..1 (NaN reads as 0 through the clamp).
    let i = unsafe { pos.max(0.0).min(8_388_608.0).to_int_unchecked::<i32>() };
    let frac = pos - i as f32;
    let i = i as usize;
    let p = if i >= 1 && i + 2 < n {
        let w = &samples[i - 1..i + 3];
        [w[0], w[1], w[2], w[3]]
    } else {
        let w = |j: usize| samples[j % n];
        [w(i + n - 1), w(i), w(i + 1), w(i + 2)]
    };
    cubic_poly(p[0], p[1], p[2], p[3], frac)
}

/// [`cubic_unit`] at `x.rem_euclid(1.0)` for any `x`, without a branch on
/// where `x` lies: a modulated phase crosses the table's ends unpredictably.
#[inline(always)]
fn cubic_any(samples: &[f32], x: f32) -> f32 {
    if !(x.abs() < 8_388_608.0) {
        return cubic_unit(samples, x.rem_euclid(1.0));
    }
    let n = samples.len();
    // SAFETY: |x| < 2^23 fits an i32.
    let t = x - unsafe { x.to_int_unchecked::<i32>() } as f32;
    // One more when negative.
    let t = t + f32::from_bits(((t.to_bits() as i32 >> 31) as u32) & 1f32.to_bits());
    let pos = t * n as f32;
    // SAFETY: `t` is in 0..=1.
    let i = unsafe { pos.to_int_unchecked::<i32>() };
    let frac = pos - i as f32;
    let i = i as usize;
    let p = if i >= 1 && i + 2 < n {
        let w = &samples[i - 1..i + 3];
        [w[0], w[1], w[2], w[3]]
    } else {
        // `i == n` (a phase that rounded to 1) is the start again.
        let w = |j: usize| samples[j % n];
        [w(i + n - 1), w(i), w(i + 1), w(i + 2)]
    };
    cubic_poly(p[0], p[1], p[2], p[3], frac)
}

#[inline(always)]
fn cubic_poly(p0: f32, p1: f32, p2: f32, p3: f32, frac: f32) -> f32 {
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * frac
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * frac * frac
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * frac * frac * frac)
}

/// [`wrap01`] of each lane.
#[inline(always)]
fn wrap_lanes<const L: usize>(x: [f32; L]) -> [f32; L] {
    // False for a NaN too.
    if !x.iter().all(|x| x.abs() < 8_388_608.0) {
        return x.map(|x| x.rem_euclid(1.0));
    }
    let mut out = [0f32; L];
    for k in 0..L {
        // SAFETY: |x| < 2^23 fits an i32.
        let t = x[k] - unsafe { x[k].to_int_unchecked::<i32>() } as f32;
        out[k] = if t < 0.0 { t + 1.0 } else { t };
    }
    out
}

/// Wraps each lane's phase (|phase| < 2^23) and looks it up in the lane's table.
#[inline(always)]
fn read_lanes<const L: usize>(tables: [&[f32]; L], x: [f32; L]) -> [f32; L] {
    let mut idx = [0i32; L];
    let mut frac = [0f32; L];
    for k in 0..L {
        // rem_euclid(1.0), then the guard for a phase that rounds to 1.
        let v = x[k].max(-8_388_607.0).min(8_388_607.0);
        // SAFETY: clamped to what an i32 holds.
        let t = v - unsafe { v.to_int_unchecked::<i32>() } as f32;
        let t = if t < 0.0 { t + 1.0 } else { t };
        let t = if t >= 1.0 { 0.0 } else { t };
        let pos = t * tables[k].len() as f32;
        // SAFETY: `t` is in 0..1 and a table has far fewer than 2^23 samples.
        idx[k] = unsafe { pos.to_int_unchecked::<i32>() };
        frac[k] = pos - idx[k] as f32;
    }
    let mut p = [[0f32; L]; 4];
    for k in 0..L {
        let (i, n) = (idx[k] as usize, tables[k].len());
        if i >= 1 && i + 2 < n {
            let w = &tables[k][i - 1..i + 3];
            for j in 0..4 {
                p[j][k] = w[j];
            }
        } else {
            for j in 0..4 {
                p[j][k] = tables[k][(i + n - 1 + j) % n];
            }
        }
    }
    let mut out = [0f32; L];
    for k in 0..L {
        out[k] = cubic_poly(p[0][k], p[1][k], p[2][k], p[3][k], frac[k]);
    }
    out
}

/// Wraps each phase of `look` (|phase| < 2^23), looks it up in `table` and
/// adds it, panned, to the outputs. Returns the last sample.
#[inline(always)]
fn lookup_block(
    table: &[f32],
    look: &[f32],
    gl: f32,
    gr: f32,
    ol: &mut [f32],
    or: &mut [f32],
) -> f32 {
    const L: usize = 4;
    let mut last = 0.0;
    let whole = look.len() - look.len() % L;
    for ((x, l), r) in look[..whole]
        .chunks_exact(L)
        .zip(ol[..whole].chunks_exact_mut(L))
        .zip(or[..whole].chunks_exact_mut(L))
    {
        let s = read_lanes([table; L], [x[0], x[1], x[2], x[3]]);
        for k in 0..L {
            l[k] += s[k] * gl;
            r[k] += s[k] * gr;
        }
        last = s[L - 1];
    }
    for i in whole..look.len() {
        last = cubic_unit(table, wrap01(look[i]));
        ol[i] += last * gl;
        or[i] += last * gr;
    }
    last
}

// ------------------------------------------------------------------------------------------------------------------
// AudioNode trait impl
// ------------------------------------------------------------------------------------------------------------------

impl AudioNode for AnalogOscillator {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::GlobalFrequency, false),
            (PortId::FrequencyMod, false),
            (PortId::PhaseMod, false),
            (PortId::ModIndex, false),
            (PortId::DetuneMod, false),
            (PortId::GainMod, false),
            (PortId::FeedbackMod, false),
            (PortId::GlobalGate, false),
            (PortId::AudioOutput0, true),
            (PortId::AudioOutput1, true),
        ]
        .into_iter()
        .collect()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // inactive? → clear & return
        if !self.active {
            if let Some(o) = outputs.get_mut(&PortId::AudioOutput0) {
                o[..buffer_size].fill(0.0);
            }
            if let Some(o) = outputs.get_mut(&PortId::AudioOutput1) {
                o[..buffer_size].fill(0.0);
            }
            return;
        }

        // Resize scratch
        self.ensure_scratch_capacity(buffer_size);

        // Check that we have at least one output
        if !outputs.contains_key(&PortId::AudioOutput0)
            && !outputs.contains_key(&PortId::AudioOutput1)
        {
            return;
        }

        // --- 1) parameter smoothing ---------------------------------------------------------------------------
        let alpha = (self.smoothing_coeff * buffer_size as f32).min(1.0);
        self.smoothed_gain += alpha * (self.target_gain - self.smoothed_gain);
        self.smoothed_feedback += alpha * (self.target_feedback - self.smoothed_feedback);
        self.smoothed_phase_mod_amount +=
            alpha * (self.target_phase_mod_amount - self.smoothed_phase_mod_amount);
        let spread_before = self.smoothed_spread_cents;
        self.smoothed_spread_cents +=
            alpha * (self.target_spread_cents - self.smoothed_spread_cents);
        if (self.smoothed_spread_cents - spread_before).abs() > 0.5
            || (self.follow_spread && self.smoothed_spread_cents != self.offsets_spread)
        {
            self.recalc_voice_offsets();
        }

        // --- 2) modulation helpers ---------------------------------------------------------------------------
        let settings = [
            self.target_gain,
            self.target_feedback,
            self.target_phase_mod_amount,
        ];
        let before = self.last_settings.replace(settings).unwrap_or(settings);
        let from = |i: usize, range: f32| {
            // Blocks too short to take a setting over at once smooth it already.
            let whole = alpha >= 1.0;
            whole.then(|| glide_from(before[i], settings[i], range))?
        };
        let mut scratch = |port: PortId, from: Option<f32>, base: f32, target: &mut [f32]| {
            let target = &mut target[..buffer_size];
            let sources = inputs.get(&port).filter(|s| !s.is_empty());
            if let Some(from) = from {
                glide(target, from, base);
            }
            if sources.is_none() {
                if from.is_none() {
                    target.fill(base);
                }
                return;
            }
            Self::accumulate_modulations_inplace(
                buffer_size,
                sources,
                &mut self.mod_add,
                &mut self.mod_mul,
            );
            if from.is_some() {
                let moved = self.mod_add.iter().zip(&self.mod_mul);
                for (t, (add, mul)) in target.iter_mut().zip(moved) {
                    *t = (*t + add) * mul;
                }
                return;
            }
            Self::combine_modulation_inplace(
                target,
                buffer_size,
                base,
                &self.mod_add,
                &self.mod_mul,
            );
        };

        scratch(PortId::PhaseMod, None, 0.0, &mut self.phase_mod_buf);
        scratch(
            PortId::ModIndex,
            from(2, 30.0),
            self.smoothed_phase_mod_amount,
            &mut self.mod_index_buf,
        );
        scratch(
            PortId::GainMod,
            from(0, 1.0),
            self.smoothed_gain,
            &mut self.gain_buf,
        );
        scratch(
            PortId::FeedbackMod,
            from(1, 1.0),
            self.smoothed_feedback,
            &mut self.feedback_buf,
        );
        scratch(PortId::DetuneMod, None, 0.0, &mut self.detune_mod_buf);

        // gate
        self.gate_buf[..buffer_size].fill(0.0);
        if let Some(gs) = inputs.get(&PortId::GlobalGate) {
            for src in gs {
                Self::apply_add(
                    src.buffer,
                    &mut self.gate_buf[..buffer_size],
                    src.amount,
                    src.transformation,
                );
            }
        }

        // frequency handling (global freq + modulation)
        {
            self.mod_add[..buffer_size].fill(0.0);
            self.mod_mul[..buffer_size].fill(1.0);
            if let Some(fm) = inputs.get(&PortId::FrequencyMod) {
                if !fm.is_empty() {
                    Self::accumulate_modulations_inplace(
                        buffer_size,
                        Some(fm),
                        &mut self.mod_add,
                        &mut self.mod_mul,
                    );
                }
            }

            if let Some(gf) = inputs.get(&PortId::GlobalFrequency) {
                if !gf.is_empty() && !gf[0].buffer.is_empty() {
                    let src = &gf[0].buffer;
                    let n = src.len().min(buffer_size);
                    self.global_freq_buf[..n].copy_from_slice(&src[..n]);
                    if n < buffer_size {
                        self.global_freq_buf[n..buffer_size].fill(src[n - 1]);
                    }
                    Self::combine_modulation_inplace_varying_base(
                        &mut self.freq_buf[..buffer_size],
                        buffer_size,
                        &self.global_freq_buf,
                        &self.mod_add,
                        &self.mod_mul,
                    );
                } else {
                    Self::combine_modulation_inplace(
                        &mut self.freq_buf[..buffer_size],
                        buffer_size,
                        440.0,
                        &self.mod_add,
                        &self.mod_mul,
                    );
                }
            } else {
                Self::combine_modulation_inplace(
                    &mut self.freq_buf[..buffer_size],
                    buffer_size,
                    440.0,
                    &self.mod_add,
                    &self.mod_mul,
                );
            }
        }

        // --- 3) run voices -------------------------------------------------------------------------------
        let bank = match self.wavetable_banks.get(&self.waveform) {
            Some(b) => b.clone(),
            // A custom waveform has no table: silence (nothing to print from here).
            None => {
                if let Some(o) = outputs.get_mut(&PortId::AudioOutput0) {
                    o[..buffer_size].fill(0.0);
                }
                if let Some(o) = outputs.get_mut(&PortId::AudioOutput1) {
                    o[..buffer_size].fill(0.0);
                }
                return;
            }
        };

        // Initialize output buffers
        if let Some(o) = outputs.get_mut(&PortId::AudioOutput0) {
            o[..buffer_size].fill(0.0);
        }
        if let Some(o) = outputs.get_mut(&PortId::AudioOutput1) {
            o[..buffer_size].fill(0.0);
        }

        // The phase every voice reads ahead of its own (the phase modulation),
        // in cycles.
        let mut tame = true;
        {
            let two_pi_recip = self.two_pi_recip;
            let mut most = 0.0f32;
            for ((x, &p), &m) in self.ext_buf[..buffer_size]
                .iter_mut()
                .zip(&self.phase_mod_buf[..buffer_size])
                .zip(&self.mod_index_buf[..buffer_size])
            {
                *x = (p * m) * two_pi_recip;
                most = most.max(x.abs());
            }
            tame &= most < 1.0e6 && self.ext_buf[..buffer_size].iter().all(|x| x.is_finite());
        }
        let unmodulated = |port: PortId| inputs.get(&port).is_none_or(|sources| sources.is_empty());
        let detune_fixed = unmodulated(PortId::DetuneMod);
        let no_feedback = self.feedback_buf[..buffer_size].iter().all(|&f| f == 0.0);
        self.update_pans();

        let [out0, out1] = outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        // A host may take one side only: the other goes to a spare buffer.
        let mut spare = std::mem::take(&mut self.spare_buf);
        if out0.is_none() || out1.is_none() {
            spare.clear();
            spare.resize(buffer_size, 0.0);
        }
        let (out_l, out_r) = match (out0, out1) {
            (Some(l), Some(r)) => (&mut l[..], &mut r[..]),
            (Some(l), None) => (&mut l[..], &mut spare[..]),
            (None, Some(r)) => (&mut spare[..], &mut r[..]),
            (None, None) => return,
        };
        let (out_l, out_r) = (&mut out_l[..buffer_size], &mut out_r[..buffer_size]);

        if self.tone.quality != 0 {
            self.render_clean(buffer_size, |port| !unmodulated(port), out_l, out_r);
            self.spare_buf = spare;
            return;
        }

        // Hard sync restarts every phase where the gate opens: the block is
        // rendered in the spans between those samples.
        let mut from = 0;
        if self.hard_sync {
            for i in 0..buffer_size {
                let gate = self.gate_buf[i];
                if gate > 0.0 && self.last_gate_val <= 0.0 {
                    self.render_span(
                        &bank,
                        from,
                        i,
                        detune_fixed,
                        no_feedback,
                        tame,
                        out_l,
                        out_r,
                    );
                    for ph in &mut self.voice_phases {
                        *ph = 0.0;
                    }
                    from = i;
                }
                self.last_gate_val = gate;
            }
        } else if buffer_size > 0 {
            self.last_gate_val = self.gate_buf[buffer_size - 1];
        }
        self.render_span(
            &bank,
            from,
            buffer_size,
            detune_fixed,
            no_feedback,
            tame,
            out_l,
            out_r,
        );

        let total_weight: f32 = self.voice_weights.iter().sum();
        let norm = if total_weight == 0.0 {
            1.0
        } else {
            1.0 / total_weight
        };
        for ((l, r), &gain) in out_l
            .iter_mut()
            .zip(out_r)
            .zip(&self.gain_buf[..buffer_size])
        {
            *l = *l * norm * gain;
            *r = *r * norm * gain;
        }
        self.spare_buf = spare;
        // A frequency or a modulation that was no number must not stay.
        let states = self.voice_phases.iter().chain(&self.voice_last_out);
        if !states.copied().all(f32::is_finite) {
            self.voice_phases.fill(0.0);
            self.voice_last_out.fill(0.0);
        }
    }

    fn is_endless(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.clean.reset();
        self.last_gate_val = 0.0;
        for p in &mut self.voice_phases {
            *p = 0.0;
        }
        for o in &mut self.voice_last_out {
            *o = 0.0;
        }
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is_active(&self) -> bool {
        self.active
    }
    fn set_active(&mut self, active: bool) {
        self.active = active;
        if !active {
            self.reset();
        }
    }
    fn name(&self) -> &'static str {
        "Analog Oscillator"
    }
    fn node_type(&self) -> &str {
        "analog_oscillator"
    }
}
