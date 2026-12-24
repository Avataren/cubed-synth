use crate::traits::{Inputs, Outputs};
use std::any::Any;

use rustc_hash::FxHashMap;

// Import necessary types
use crate::graph::ModulationProcessor;
use crate::traits::{AudioNode, PortId};

/// Where the pan is when nothing moves it.
const CENTRE: f32 = 0.5;

/// One side of the output: the input times the gain times the side's share of the
/// pan, each 1 and the centre where nothing moves it. This is where a voice leaves
/// its graph, so what is no number ends here: in an effect it would go round for ever.
fn mix_side(input: &[f32], gains: Option<&[f32]>, pan: Option<&[f32]>, out: &mut [f32]) {
    let centre = CENTRE.sqrt();
    match (gains, pan) {
        (Some(gains), Some(pan)) => {
            for (((o, x), gain), pan) in out.iter_mut().zip(input).zip(gains).zip(pan) {
                *o = x * gain * pan;
            }
        }
        (Some(gains), None) => {
            for ((o, x), gain) in out.iter_mut().zip(input).zip(gains) {
                *o = x * gain * centre;
            }
        }
        (None, Some(pan)) => {
            for ((o, x), pan) in out.iter_mut().zip(input).zip(pan) {
                *o = x * pan;
            }
        }
        (None, None) => {
            for (o, x) in out.iter_mut().zip(input) {
                *o = x * centre;
            }
        }
    }
    // The exponent of an infinity and of a NaN is all ones. Integers, so that it
    // vectorizes: a few nanoseconds a block.
    const EXPONENT: u32 = 0x7F80_0000;
    let broken = |x: f32| x.to_bits() & EXPONENT == EXPONENT;
    if out.iter().fold(false, |any, x| any | broken(*x)) {
        for x in out.iter_mut().filter(|x| broken(**x)) {
            *x = 0.0;
        }
    }
}

/// A simple stereo mixer node with gain and panning control.
/// It takes a mono audio input and applies gain and panning to produce stereo output.
///
/// With something at the second input the sound is stereo: the first input is its
/// left side, the second its right, and pan is the balance between them.
pub struct Mixer {
    enabled: bool, // From AudioNode trait
    // base_gain: f32,
    // base_pan: f32,

    // === Scratch Buffers ===
    audio_in_buffer: Vec<f32>,
    right_in_buffer: Vec<f32>,
    scratch_gain_add: Vec<f32>,
    scratch_gain_mult: Vec<f32>,
    scratch_pan_add: Vec<f32>,
    scratch_pan_mult: Vec<f32>,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        let initial_capacity = 128;
        Self {
            enabled: true,
            // base_gain: 1.0,
            // base_pan: 0.0,
            audio_in_buffer: vec![0.0; initial_capacity],
            right_in_buffer: vec![0.0; initial_capacity],
            scratch_gain_add: vec![0.0; initial_capacity],
            scratch_gain_mult: vec![1.0; initial_capacity],
            scratch_pan_add: vec![0.0; initial_capacity],
            scratch_pan_mult: vec![1.0; initial_capacity],
        }
    }

    /// Ensure all scratch buffers have at least `size` capacity.
    fn ensure_buffers(&mut self, size: usize) {
        let resize_if_needed = |buf: &mut Vec<f32>, default_val: f32| {
            if buf.len() < size {
                buf.resize(size, default_val);
            }
        };
        resize_if_needed(&mut self.audio_in_buffer, 0.0);
        resize_if_needed(&mut self.right_in_buffer, 0.0);
        resize_if_needed(&mut self.scratch_gain_add, 0.0);
        resize_if_needed(&mut self.scratch_gain_mult, 1.0);
        resize_if_needed(&mut self.scratch_pan_add, 0.0);
        resize_if_needed(&mut self.scratch_pan_mult, 1.0);
    }

    // --- Optional Parameter Setters ---
    // pub fn set_base_gain(&mut self, gain: f32) { self.base_gain = gain.max(0.0); }
    // pub fn set_base_pan(&mut self, pan: f32) { self.base_pan = pan.clamp(-1.0, 1.0); }
}

// Implement the modulation processor trait
impl ModulationProcessor for Mixer {}

impl AudioNode for Mixer {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::AudioInput0, false), // Mono audio input
            (PortId::GainMod, false),     // Modulation for gain
            (PortId::StereoPan, false),   // Modulation for pan
            (PortId::AudioInput1, false), // Right side, when the sound is stereo
            (PortId::ParamMod1, false),   // Moves the pan from where it is, 0 for nothing
            (PortId::AudioOutput0, true), // Left audio output
            (PortId::AudioOutput1, true), // Right audio output
        ]
        .iter()
        .cloned()
        .collect()
    }

    fn process<'a>(
        &mut self,
        inputs: &Inputs<'a>,
        outputs: &mut Outputs<'_>, // Still takes mutable FxHashMap
        buffer_size: usize,
    ) {
        // --- 0) Early exit and Buffer Preparation ---
        if !self.enabled {
            // Important: Still need to potentially zero output buffers if they exist
            if let Some(out_l) = outputs.get_mut(&PortId::AudioOutput0) {
                out_l[..buffer_size].fill(0.0);
            }
            if let Some(out_r) = outputs.get_mut(&PortId::AudioOutput1) {
                out_r[..buffer_size].fill(0.0);
            }
            return;
        }

        // Ensure all internal buffers are sized correctly
        self.ensure_buffers(buffer_size);

        // Check if there's anywhere to write the final output
        let has_output_l = outputs.contains_key(&PortId::AudioOutput0);
        let has_output_r = outputs.contains_key(&PortId::AudioOutput1);
        if !has_output_l && !has_output_r {
            return; // Nothing to do if no output buffers requested
        }

        // --- 1) Process Inputs ---
        // (Input processing remains the same)
        self.audio_in_buffer[..buffer_size].fill(0.0);
        if let Some(audio_sources) = inputs.get(&PortId::AudioInput0) {
            for source in audio_sources {
                Self::apply_add(
                    source.buffer,
                    &mut self.audio_in_buffer[..buffer_size],
                    source.amount,
                    source.transformation,
                );
            }
        }

        // The input mixed, or its left side when there is a right one.
        let right_in = match inputs.get(&PortId::AudioInput1) {
            Some(sources) if !sources.is_empty() => {
                self.right_in_buffer[..buffer_size].fill(0.0);
                for source in sources {
                    Self::apply_add(
                        source.buffer,
                        &mut self.right_in_buffer[..buffer_size],
                        source.amount,
                        source.transformation,
                    );
                }
                &self.right_in_buffer
            }
            _ => &self.audio_in_buffer,
        };

        let process_mod_input =
            |port_id: PortId, target_add: &mut [f32], target_mult: &mut [f32]| {
                let sources = inputs.get(&port_id);
                if !sources.is_some_and(|s| !s.is_empty()) {
                    return false;
                }
                Self::accumulate_modulations_inplace(buffer_size, sources, target_add, target_mult);
                true
            };

        let base_gain = 1.0;
        let base_pan = 0.0;
        let gain_moves = process_mod_input(
            PortId::GainMod,
            &mut self.scratch_gain_add,
            &mut self.scratch_gain_mult,
        );
        let mut pan_moves = process_mod_input(
            PortId::StereoPan,
            &mut self.scratch_pan_add,
            &mut self.scratch_pan_mult,
        );
        if let Some(sources) = inputs.get(&PortId::ParamMod1).filter(|s| !s.is_empty()) {
            if !pan_moves {
                self.scratch_pan_add[..buffer_size].fill(CENTRE);
                self.scratch_pan_mult[..buffer_size].fill(1.0);
                pan_moves = true;
            }
            // On the additive part, so it is an offset from the centre unless
            // something else sets the pan.
            for source in sources {
                Self::apply_add(
                    source.buffer,
                    &mut self.scratch_pan_add[..buffer_size],
                    source.amount,
                    source.transformation,
                );
            }
        }

        // --- 2) Gain and pan, as factors per sample ---
        if gain_moves {
            let gains = self
                .scratch_gain_add
                .iter_mut()
                .zip(&self.scratch_gain_mult);
            for (gain, mult) in gains.take(buffer_size) {
                *gain = ((base_gain + *gain) * mult).max(0.0);
            }
        }
        if pan_moves {
            // Treat StereoPan as 0..1 where 0 = left, 0.5 = center, 1 = right. The
            // two buffers then hold the gains of the right and the left.
            let pans = self
                .scratch_pan_add
                .iter_mut()
                .zip(&mut self.scratch_pan_mult);
            for (pan, mult) in pans.take(buffer_size) {
                let at = ((base_pan + *pan) * *mult).clamp(0.0, 1.0);
                *pan = at.sqrt();
                *mult = (1.0 - at).sqrt();
            }
        }
        let gains = gain_moves.then_some(&self.scratch_gain_add[..buffer_size]);
        let (pan_l, pan_r) = if pan_moves {
            (
                Some(&self.scratch_pan_mult[..buffer_size]),
                Some(&self.scratch_pan_add[..buffer_size]),
            )
        } else {
            (None, None)
        };

        // --- 3) The two sides ---
        if let Some(out_l) = outputs.get_mut(&PortId::AudioOutput0) {
            mix_side(
                &self.audio_in_buffer,
                gains,
                pan_l,
                &mut out_l[..buffer_size],
            );
        }
        if let Some(out_r) = outputs.get_mut(&PortId::AudioOutput1) {
            mix_side(right_in, gains, pan_r, &mut out_r[..buffer_size]);
        }
    } // End of process fn

    fn reset(&mut self) {
        // No internal state requiring reset
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_active(&self) -> bool {
        self.enabled
    }

    fn set_active(&mut self, active: bool) {
        self.enabled = active;
    }

    fn name(&self) -> &'static str {
        "Mixer"
    }

    fn node_type(&self) -> &str {
        "mixer"
    }
}
