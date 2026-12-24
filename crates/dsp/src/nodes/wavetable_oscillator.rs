use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;
use rustfft::num_traits::Float;
use std::any::Any;
use std::cell::RefCell;
use std::f32::consts::PI;
use std::rc::Rc;
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::*;

use super::analog_oscillator::{
    glide, glide_from, set_finite, unison_vec, wrap01, MAX_UNISON_VOICES,
};
use super::morph_wavetable::{
    lookup_block, CleanMorph, Morph, PairReader, WavetableMorphCollection, WavetableSynthBank,
};
use super::unison::{CleanVoices, Controls, OscillatorTone};
use crate::graph::ModulationProcessor;
use crate::{AudioNode, PortId};
use serde::{Deserialize, Serialize};

#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WavetableOscillatorStateUpdate {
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
    pub detune: f32,
    pub hard_sync: bool,
    pub gain: f32,
    pub active: bool,
    pub feedback_amount: f32,
    #[serde(default)]
    pub waveform: u32,
    pub unison_voices: u32,
    pub spread: f32,
    #[serde(default)]
    #[serde(rename = "wave_index")]
    pub wavetable_index: f32,
}

#[cfg(feature = "wasm")]
#[cfg_attr(feature = "wasm", wasm_bindgen)]
impl WavetableOscillatorStateUpdate {
    #[cfg_attr(feature = "wasm", wasm_bindgen(constructor))]
    pub fn new(
        phase_mod_amount: f32,
        detune: f32,
        hard_sync: bool,
        gain: f32,
        active: bool,
        feedback_amount: f32,
        unison_voices: u32,
        spread: f32,
        wavetable_index: f32,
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
            waveform: 0,
            unison_voices,
            spread,
            wavetable_index,
        }
    }
}

pub struct WavetableOscillator {
    smoothing_coeff: f32,

    // smoothed parameters
    target_gain: f32,
    target_feedback_amount: f32,
    target_phase_mod_amount: f32,
    target_detune: f32,
    target_spread: f32,
    target_wavetable_index: f32,

    smoothed_gain: f32,
    smoothed_feedback_amount: f32,
    smoothed_phase_mod_amount: f32,
    smoothed_spread: f32,
    smoothed_wavetable_index: f32,
    /// The spread the voices' offsets were made for, and whether they follow every
    /// change of it (see `AnalogOscillator`).
    offsets_spread: f32,
    follow_spread: bool,
    /// The gain, feedback, phase modulation amount and wavetable index that were set
    /// in the last block, if there was one.
    last_settings: Option<[f32; 4]>,

    // the clean quality
    tone: OscillatorTone,
    clean: CleanVoices,

    // live state
    active: bool,
    hard_sync: bool,
    last_gate_value: f32,
    frequency: f32,

    // unison
    unison_voices: usize,
    voice_phases: Vec<f32>,
    voice_last_outputs: Vec<f32>,
    voice_weights: Vec<f32>,
    voice_offsets: Vec<f32>,

    // wavetable lookup
    collection_name: String,
    wavetable_bank: Rc<RefCell<WavetableSynthBank>>,

    // constants
    two_pi_recip: f32,
    feedback_divisor: f32,
    cent_ratio: f32,
    semitone_ratio: f32,
    sample_rate_recip: f32,

    // scratch buffers
    mod_scratch_add: Vec<f32>,
    mod_scratch_mult: Vec<f32>,
    gate_buffer: Vec<f32>,
    scratch_freq: Vec<f32>,
    scratch_phase_mod: Vec<f32>,
    scratch_gain_mod: Vec<f32>,
    scratch_feedback_mod: Vec<f32>,
    scratch_mod_index: Vec<f32>,
    scratch_wavetable_index: Vec<f32>,
    scratch_detune_mod: Vec<f32>,
    global_freq_buffer: Vec<f32>,
    /// Where each sample reads the wavetable's frames.
    morph: Morph,
    /// Up to [`LANES`] voices' blocks, one after the other: their frequency, their
    /// phase in the cycle (one voice's), their sound.
    voice_freq: Vec<f32>,
    voice_phase: Vec<f32>,
    voice_wave: Vec<f32>,
    /// The side a host does not take.
    spare_buffer: Vec<f32>,
}

impl ModulationProcessor for WavetableOscillator {}

/// Unison voices that run side by side.
const LANES: usize = 4;

/// What the voices of a block in the classic quality have in common.
struct ClassicBlock {
    /// The oscillator's own detune, as a ratio.
    base_detune: f32,
    feeds_back: bool,
    /// Whether the gate opens in this block and starts the phases over, and the
    /// gate just before it.
    restarts: bool,
    gate_before: f32,
}

/// Equal power pan gains of unison voice `v` of `total`, the first on the right.
fn pan_gains(v: usize, total: f32, width: f32) -> (f32, f32) {
    let pan = if total > 1.0 {
        (v as f32 / (total - 1.0)) * 2.0 - 1.0
    } else {
        0.0
    };
    let pan_norm = (pan * width + 1.0) * 0.5; // Normalize to 0..1
    (
        ((1.0 - pan_norm) * std::f32::consts::FRAC_PI_2).cos(),
        (pan_norm * std::f32::consts::FRAC_PI_2).cos(),
    )
}

impl WavetableOscillator {
    pub fn new(sample_rate: f32, bank: Rc<RefCell<WavetableSynthBank>>) -> Self {
        let initial_capacity = 128;
        let initial_frequency = 440.0;
        let initial_gain = 1.0;
        let initial_feedback = 0.0;
        let initial_phase_mod = 0.0;
        let initial_detune = 0.0;
        let initial_spread = 10.0;
        let initial_wt_index = 0.0;
        let max_spread_cents = 100.0;

        let smoothing_time_ms = 1.0;
        let smoothing_time_samples = sample_rate * (smoothing_time_ms / 1000.0);
        let smoothing_coeff = if smoothing_time_samples > 0.0 {
            1.0 - (-1.0 / smoothing_time_samples).exp()
        } else {
            1.0
        };

        let mut osc = Self {
            smoothing_coeff,

            target_gain: initial_gain,
            target_feedback_amount: initial_feedback,
            target_phase_mod_amount: initial_phase_mod,
            target_detune: initial_detune,
            target_spread: initial_spread.clamp(0.0, max_spread_cents),
            target_wavetable_index: initial_wt_index,

            smoothed_gain: initial_gain,
            smoothed_feedback_amount: initial_feedback,
            smoothed_phase_mod_amount: initial_phase_mod,
            smoothed_spread: initial_spread.clamp(0.0, max_spread_cents),
            smoothed_wavetable_index: initial_wt_index,
            offsets_spread: initial_spread,
            follow_spread: false,
            last_settings: None,

            tone: OscillatorTone::default(),
            // A single voice is as loud on each side as in the classic quality.
            clean: CleanVoices::new(sample_rate, 1.0),

            active: true,
            hard_sync: false,
            last_gate_value: 0.0,
            frequency: initial_frequency,

            unison_voices: 1,
            voice_phases: unison_vec(1, 0.0),
            voice_last_outputs: unison_vec(1, 0.0),
            voice_weights: unison_vec(0, 1.0),
            voice_offsets: unison_vec(0, 0.0),

            collection_name: "default".to_string(),
            wavetable_bank: bank,

            two_pi_recip: 1.0 / (PI * 2.0),
            feedback_divisor: PI * 1.5,
            cent_ratio: 2.0_f32.powf(1.0 / 1200.0),
            semitone_ratio: 2.0_f32.powf(1.0 / 12.0),
            sample_rate_recip: 1.0 / sample_rate,

            mod_scratch_add: vec![0.0; initial_capacity],
            mod_scratch_mult: vec![1.0; initial_capacity],
            gate_buffer: vec![0.0; initial_capacity],
            scratch_freq: vec![initial_frequency; initial_capacity],
            scratch_phase_mod: vec![0.0; initial_capacity],
            scratch_gain_mod: vec![initial_gain; initial_capacity],
            scratch_feedback_mod: vec![initial_feedback; initial_capacity],
            scratch_mod_index: vec![initial_phase_mod; initial_capacity],
            scratch_wavetable_index: vec![initial_wt_index; initial_capacity],
            scratch_detune_mod: vec![0.0; initial_capacity],
            global_freq_buffer: vec![initial_frequency; initial_capacity],
            morph: Morph::with_capacity(initial_capacity),
            voice_freq: vec![0.0; LANES * initial_capacity],
            voice_phase: vec![0.0; initial_capacity],
            voice_wave: vec![0.0; LANES * initial_capacity],
            spare_buffer: Vec::new(),
        };

        osc.update_voice_unison_values(initial_spread);
        osc
    }

    fn ensure_scratch_buffers(&mut self, size: usize) {
        let resize_if_needed = |buf: &mut Vec<f32>, default_val: f32| {
            if buf.len() < size {
                buf.resize(size, default_val);
            }
        };

        resize_if_needed(&mut self.mod_scratch_add, 0.0);
        resize_if_needed(&mut self.mod_scratch_mult, 1.0);
        resize_if_needed(&mut self.gate_buffer, 0.0);
        resize_if_needed(&mut self.scratch_freq, self.frequency);
        resize_if_needed(&mut self.scratch_phase_mod, 0.0);
        resize_if_needed(&mut self.scratch_gain_mod, self.smoothed_gain);
        resize_if_needed(
            &mut self.scratch_feedback_mod,
            self.smoothed_feedback_amount,
        );
        resize_if_needed(&mut self.scratch_mod_index, self.smoothed_phase_mod_amount);
        resize_if_needed(
            &mut self.scratch_wavetable_index,
            self.smoothed_wavetable_index,
        );
        resize_if_needed(&mut self.scratch_detune_mod, 0.0);
        resize_if_needed(&mut self.global_freq_buffer, self.frequency);
        resize_if_needed(&mut self.voice_phase, 0.0);
        for buf in [&mut self.voice_freq, &mut self.voice_wave] {
            if buf.len() < LANES * size {
                buf.resize(LANES * size, 0.0);
            }
        }
    }

    pub fn set_current_wavetable(&mut self, collection_name: &str) {
        self.collection_name = collection_name.to_string();
    }

    pub fn update_params(&mut self, params: &WavetableOscillatorStateUpdate) {
        set_finite(&mut self.target_gain, params.gain);
        set_finite(&mut self.target_feedback_amount, params.feedback_amount);
        set_finite(&mut self.target_phase_mod_amount, params.phase_mod_amount);
        set_finite(&mut self.target_detune, params.detune);

        let max_spread_cents = 100.0;
        let spread = self.target_spread;
        set_finite(
            &mut self.target_spread,
            params.spread.clamp(0.0, max_spread_cents),
        );
        self.follow_spread |= self.last_settings.is_some() && spread != self.target_spread;

        set_finite(&mut self.target_wavetable_index, params.wavetable_index);
        self.hard_sync = params.hard_sync;
        self.active = params.active;

        let new_voice_count = params.unison_voices.clamp(1, MAX_UNISON_VOICES as u32) as usize;
        if new_voice_count != self.unison_voices {
            self.unison_voices = new_voice_count;
            self.voice_phases.resize(new_voice_count, 0.0);
            self.voice_last_outputs.resize(new_voice_count, 0.0);
            self.update_voice_unison_values(self.target_spread);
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

    fn update_voice_unison_values(&mut self, spread_cents: f32) {
        self.offsets_spread = spread_cents;
        let n = self.unison_voices;
        let half = spread_cents / 2.0;

        self.voice_weights.resize(n, 1.0);
        self.voice_offsets.resize(n, 0.0);

        if n > 1 {
            for (i, offset) in self.voice_offsets.iter_mut().enumerate() {
                let norm = (i as f32 / (n - 1) as f32) * 2.0 - 1.0;
                *offset = (norm * half) / 100.0;
            }
        }
    }

    /// Renders the `L` unison voices from `first` on in the classic quality into
    /// `voice_wave`, a block each, with the frequency before their detune in
    /// `scratch_freq` and the phase modulation in cycles in `scratch_phase_mod`.
    /// Voices that feed back take turns (each sample waits for the one before), so
    /// they run side by side; the others go one by one, four samples at a time.
    fn render_voices<const L: usize>(
        &mut self,
        first: usize,
        collection: &WavetableMorphCollection,
        size: usize,
        block: &ClassicBlock,
    ) {
        let voices = first..first + L;
        for (v, freq) in voices.clone().zip(self.voice_freq.chunks_exact_mut(size)) {
            let offset = self.voice_offsets[v];
            let mut known = (f32::NAN, 1.0);
            for ((f, &base), &detune) in freq
                .iter_mut()
                .zip(&self.scratch_freq[..size])
                .zip(&self.scratch_detune_mod[..size])
            {
                if detune != known.0 {
                    known = (detune, self.semitone_ratio.powf(offset + detune));
                }
                *f = base * block.base_detune * known.1;
            }
        }
        let gate = &self.gate_buffer[..size];
        let bend = &self.scratch_phase_mod[..size];
        let starts = |i: usize| {
            let before = if i == 0 {
                block.gate_before
            } else {
                gate[i - 1]
            };
            block.restarts && gate[i] > 0.0 && before <= 0.0
        };
        let freq = &self.voice_freq[..L * size];
        let wave = &mut self.voice_wave[..L * size];
        let mut phase: [f32; L] = std::array::from_fn(|k| self.voice_phases[first + k]);
        if block.feeds_back || L > 1 {
            let mut reader = PairReader::new(collection);
            let mut last: [f32; L] = std::array::from_fn(|k| self.voice_last_outputs[first + k]);
            for i in 0..size {
                if starts(i) {
                    phase = [0.0; L];
                }
                let hz: [f32; L] = std::array::from_fn(|k| freq[k * size + i]);
                let mut at = [0.0; L];
                for k in 0..L {
                    phase[k] = wrap01(phase[k] + hz[k] * self.sample_rate_recip);
                    let fed = (last[k] * self.scratch_feedback_mod[i]) / self.feedback_divisor;
                    at[k] = wrap01(phase[k] + bend[i] + fed);
                }
                last = reader.read(&self.morph, hz, [i; L], at);
                for k in 0..L {
                    wave[k * size + i] = last[k];
                }
            }
        } else {
            let look = &mut self.voice_phase[..size];
            for i in 0..size {
                if starts(i) {
                    phase = [0.0; L];
                }
                phase[0] = wrap01(phase[0] + freq[i] * self.sample_rate_recip);
                look[i] = wrap01(phase[0] + bend[i]);
            }
            lookup_block(collection, &self.morph, freq, look, wave);
        }
        for (k, v) in voices.enumerate() {
            // A frequency or a modulation that was no number must not stay.
            let kept = |x: f32| if x.is_finite() { x } else { 0.0 };
            self.voice_phases[v] = kept(phase[k]);
            self.voice_last_outputs[v] = kept(wave[(k + 1) * size - 1]);
        }
    }

    pub fn process<'a>(
        &mut self,
        inputs: &Inputs<'a>,
        outputs: &mut Outputs<'_>,
        buffer_size: usize,
    ) {
        // inactive → clear and return
        if !self.active {
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput0) {
                buf[..buffer_size].fill(0.0);
            }
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput1) {
                buf[..buffer_size].fill(0.0);
            }
            return;
        }

        self.ensure_scratch_buffers(buffer_size);

        // Check that we have at least one output
        let has_out0 = outputs.contains_key(&PortId::AudioOutput0);
        let has_out1 = outputs.contains_key(&PortId::AudioOutput1);
        if (!has_out0 && !has_out1) || buffer_size == 0 {
            return;
        }

        // — Parameter smoothing —
        let alpha = (self.smoothing_coeff * buffer_size as f32).min(1.0);
        self.smoothed_gain += alpha * (self.target_gain - self.smoothed_gain);
        self.smoothed_feedback_amount +=
            alpha * (self.target_feedback_amount - self.smoothed_feedback_amount);
        self.smoothed_phase_mod_amount +=
            alpha * (self.target_phase_mod_amount - self.smoothed_phase_mod_amount);
        let spread_before = self.smoothed_spread;
        self.smoothed_spread += alpha * (self.target_spread - self.smoothed_spread);
        self.smoothed_wavetable_index +=
            alpha * (self.target_wavetable_index - self.smoothed_wavetable_index);

        if (self.smoothed_spread - spread_before).abs() > 0.5
            || (self.follow_spread && self.smoothed_spread != self.offsets_spread)
        {
            self.update_voice_unison_values(self.smoothed_spread);
        }

        // — Per‑port modulation helper —
        let settings = [
            self.target_gain,
            self.target_feedback_amount,
            self.target_phase_mod_amount,
            self.target_wavetable_index,
        ];
        let before = self.last_settings.replace(settings).unwrap_or(settings);
        let from = |i: usize, range: f32| {
            // Blocks too short to take a setting over at once smooth it already.
            let whole = alpha >= 1.0;
            whole.then(|| glide_from(before[i], settings[i], range))?
        };
        let mut process_mod_input =
            |port: PortId, from: Option<f32>, base: f32, target: &mut [f32]| {
                let target = &mut target[..buffer_size];
                if let Some(from) = from {
                    glide(target, from, base);
                }
                let Some(srcs) = inputs.get(&port).filter(|s| !s.is_empty()) else {
                    if from.is_none() {
                        target.fill(base);
                    }
                    return;
                };
                Self::accumulate_modulations_inplace(
                    buffer_size,
                    Some(srcs),
                    &mut self.mod_scratch_add,
                    &mut self.mod_scratch_mult,
                );
                if from.is_some() {
                    let moved = self.mod_scratch_add.iter().zip(&self.mod_scratch_mult);
                    for (t, (add, mult)) in target.iter_mut().zip(moved) {
                        *t = (*t + add) * mult;
                    }
                    return;
                }
                Self::combine_modulation_inplace(
                    target,
                    buffer_size,
                    base,
                    &self.mod_scratch_add,
                    &self.mod_scratch_mult,
                );
            };

        process_mod_input(PortId::PhaseMod, None, 0.0, &mut self.scratch_phase_mod);
        process_mod_input(
            PortId::GainMod,
            from(0, 1.0),
            self.smoothed_gain,
            &mut self.scratch_gain_mod,
        );
        process_mod_input(
            PortId::FeedbackMod,
            from(1, 1.0),
            self.smoothed_feedback_amount,
            &mut self.scratch_feedback_mod,
        );
        process_mod_input(
            PortId::ModIndex,
            from(2, 30.0),
            self.smoothed_phase_mod_amount,
            &mut self.scratch_mod_index,
        );
        process_mod_input(
            PortId::WavetableIndex,
            from(3, 1.0),
            self.smoothed_wavetable_index,
            &mut self.scratch_wavetable_index,
        );
        process_mod_input(PortId::DetuneMod, None, 0.0, &mut self.scratch_detune_mod);

        // — Gate / hard‑sync —
        self.gate_buffer[..buffer_size].fill(0.0);
        if let Some(gates) = inputs.get(&PortId::GlobalGate) {
            for src in gates {
                Self::apply_add(
                    src.buffer,
                    &mut self.gate_buffer[..buffer_size],
                    src.amount,
                    src.transformation,
                );
            }
        }

        // — Frequency‑mod scratch —
        self.mod_scratch_add[..buffer_size].fill(0.0);
        self.mod_scratch_mult[..buffer_size].fill(1.0);
        if let Some(freqs) = inputs.get(&PortId::FrequencyMod) {
            if !freqs.is_empty() {
                Self::accumulate_modulations_inplace(
                    buffer_size,
                    Some(freqs),
                    &mut self.mod_scratch_add,
                    &mut self.mod_scratch_mult,
                );
            }
        }

        // — Global frequency input —
        if let Some(glob) = inputs.get(&PortId::GlobalFrequency) {
            if !glob.is_empty() && !glob[0].buffer.is_empty() {
                let src = &glob[0].buffer;
                let n = src.len().min(buffer_size);
                self.global_freq_buffer[..n].copy_from_slice(&src[..n]);
                if n < buffer_size {
                    let last = src[n - 1];
                    self.global_freq_buffer[n..buffer_size].fill(last);
                }
                Self::combine_modulation_inplace_varying_base(
                    &mut self.scratch_freq[..buffer_size],
                    buffer_size,
                    &self.global_freq_buffer,
                    &self.mod_scratch_add,
                    &self.mod_scratch_mult,
                );
            } else {
                Self::combine_modulation_inplace(
                    &mut self.scratch_freq[..buffer_size],
                    buffer_size,
                    self.frequency,
                    &self.mod_scratch_add,
                    &self.mod_scratch_mult,
                );
            }
        } else {
            Self::combine_modulation_inplace(
                &mut self.scratch_freq[..buffer_size],
                buffer_size,
                self.frequency,
                &self.mod_scratch_add,
                &self.mod_scratch_mult,
            );
        }

        // Gracefully handle missing wavetable (output silence until it's loaded)
        let collection = {
            let bank_ref = self.wavetable_bank.borrow();
            bank_ref.get_collection(&self.collection_name)
        };
        let Some(collection) = collection.filter(|c| c.num_tables() > 0) else {
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput0) {
                buf[..buffer_size].fill(0.0);
            }
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput1) {
                buf[..buffer_size].fill(0.0);
            }
            return;
        };

        // The phase modulation in cycles, before a voice's own phase.
        for (pm, index) in self.scratch_phase_mod[..buffer_size]
            .iter_mut()
            .zip(&self.scratch_mod_index)
        {
            *pm = (*pm * index) * self.two_pi_recip;
        }

        let [out0, out1] = outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let mut spare = std::mem::take(&mut self.spare_buffer);
        if (out0.is_none() || out1.is_none()) && spare.len() < buffer_size {
            spare.resize(buffer_size, 0.0);
        }
        let (left, right) = match (out0, out1) {
            (Some(l), Some(r)) => (&mut l[..], &mut r[..]),
            (Some(l), None) => (&mut l[..], &mut spare[..]),
            (None, Some(r)) => (&mut spare[..], &mut r[..]),
            (None, None) => return,
        };
        let (left, right) = (&mut left[..buffer_size], &mut right[..buffer_size]);
        if self.tone.quality != 0 {
            let modulated = |port: PortId| inputs.get(&port).is_some_and(|s| !s.is_empty());
            self.render_clean(&collection, modulated, left, right);
        } else {
            self.render_classic(&collection, left, right);
        }
        self.spare_buffer = spare;
    }

    fn render_classic(
        &mut self,
        collection: &WavetableMorphCollection,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let size = left.len();
        // A table of one frame has nowhere to morph to (and `clamp` panics for max < min).
        let max_wt_index = (collection.num_tables() as f32 - 1.0001).max(0.0);
        let index = self.scratch_wavetable_index[..size].iter();
        self.morph.fill(
            index.map(|w| w.clamp(0.0, max_wt_index)),
            collection.num_tables(),
        );
        let gate = &self.gate_buffer[..size];
        let opens = |i: usize| gate[i] > 0.0 && (i == 0 || gate[i - 1] <= 0.0);
        let block = ClassicBlock {
            base_detune: self.cent_ratio.powf(self.target_detune),
            feeds_back: self.scratch_feedback_mod[..size].iter().any(|f| *f != 0.0),
            restarts: self.hard_sync && (0..size).any(opens),
            gate_before: self.last_gate_value,
        };
        self.last_gate_value = gate[size - 1];

        if self.unison_voices == 1 {
            self.render_voices::<1>(0, collection, size, &block);
            let wave = self.voice_wave.iter().zip(&self.scratch_gain_mod);
            for ((l, r), (wave, gain)) in left.iter_mut().zip(right).zip(wave) {
                *l = wave * gain;
                *r = *l;
            }
            return;
        }

        left.fill(0.0);
        right.fill(0.0);
        let mut first = 0;
        while first < self.unison_voices {
            let voices = if block.feeds_back && first + LANES <= self.unison_voices {
                self.render_voices::<LANES>(first, collection, size, &block);
                LANES
            } else {
                self.render_voices::<1>(first, collection, size, &block);
                1
            };
            for (k, wave) in self.voice_wave.chunks_exact(size).take(voices).enumerate() {
                let v = first + k;
                let (gain_l, gain_r) =
                    pan_gains(v, self.unison_voices as f32, self.tone.unison_width);
                let weight = self.voice_weights[v];
                for ((l, r), s) in left.iter_mut().zip(&mut *right).zip(wave) {
                    *l += s * weight * gain_l;
                    *r += s * weight * gain_r;
                }
            }
            first += voices;
        }
        let total_weight: f32 = self.voice_weights.iter().sum();
        let norm_weight = if total_weight == 0.0 {
            1.0
        } else {
            1.0 / total_weight
        };
        for ((l, r), gain) in left.iter_mut().zip(right).zip(&self.scratch_gain_mod) {
            *l = *l * norm_weight * gain;
            *r = *r * norm_weight * gain;
        }
    }

    fn render_clean(
        &mut self,
        collection: &WavetableMorphCollection,
        modulated: impl Fn(PortId) -> bool,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let size = left.len();
        let index = self.scratch_wavetable_index[..size].iter();
        self.morph.fill(index.copied(), collection.num_tables());
        self.clean.place(
            self.unison_voices,
            self.smoothed_spread,
            self.tone.unison_width,
        );
        let controls = Controls {
            freq: &self.scratch_freq[..size],
            tuning: self.cent_ratio.powf(self.target_detune),
            detune: modulated(PortId::DetuneMod).then_some(&self.scratch_detune_mod[..size]),
            phase: modulated(PortId::PhaseMod).then_some(&self.scratch_phase_mod[..size]),
            feedback: &self.scratch_feedback_mod[..size],
            sync: self.hard_sync.then_some(&self.gate_buffer[..size]),
            gain: &self.scratch_gain_mod[..size],
        };
        let waves = CleanMorph::new(collection, &self.morph, 1.0 / self.sample_rate_recip);
        self.clean.render(&waves, &controls, left, right);
    }

    /// Back to the start of a note. Settings stay.
    pub fn reset(&mut self) {
        self.clean.reset();
        self.last_gate_value = 0.0;
        for ph in &mut self.voice_phases {
            *ph = 0.0;
        }
        for out in &mut self.voice_last_outputs {
            *out = 0.0;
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
        "Wavetable Oscillator"
    }
    fn node_type(&self) -> &str {
        "wavetable_oscillator"
    }
}

impl AudioNode for WavetableOscillator {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::GlobalFrequency, false),
            (PortId::FrequencyMod, false),
            (PortId::PhaseMod, false),
            (PortId::ModIndex, false),
            (PortId::WavetableIndex, false),
            (PortId::GainMod, false),
            (PortId::FeedbackMod, false),
            (PortId::DetuneMod, false),
            (PortId::GlobalGate, false),
            (PortId::AudioOutput0, true),
            (PortId::AudioOutput1, true),
        ]
        .iter()
        .cloned()
        .collect()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // call our internal process()
        self.process(inputs, outputs, buffer_size);
    }

    fn is_endless(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.reset();
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self.as_any_mut()
    }
    fn as_any(&self) -> &dyn Any {
        self.as_any()
    }
    fn is_active(&self) -> bool {
        self.is_active()
    }
    fn set_active(&mut self, active: bool) {
        self.set_active(active)
    }
    fn name(&self) -> &'static str {
        WavetableOscillator::name(self)
    }
    fn node_type(&self) -> &str {
        self.node_type()
    }
}
