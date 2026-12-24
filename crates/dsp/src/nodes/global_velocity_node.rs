#![allow(clippy::manual_clamp)] // `clamp` keeps a NaN

use crate::traits::{Inputs, Outputs};
use std::any::Any;

use crate::impulse_generator::fill_seed;
use crate::{AudioNode, PortId};
use rustc_hash::FxHashMap;

/// `response`: the velocity to the power of one over the sensitivity, as patches
/// have always had it. More sensitivity evens the notes out, and none mutes them.
pub const RESPONSE_CLASSIC: u8 = 0;
/// `response`: the velocity to the power of the sensitivity, so the sensitivity
/// scales its decibels. 0 ignores the velocity, 1 is the velocity itself, as in the
/// classic response, and 2 is the curve General MIDI recommends.
pub const RESPONSE_NATURAL: u8 = 1;

pub struct GlobalVelocityNode {
    base_velocity: Vec<f32>,
    /// `base_velocity` is one value throughout.
    constant: bool,
    /// The velocity the last block ended with: the old note's, until a new one
    /// begins within a block.
    last_velocity: f32,
    sensitivity: f32,
    response: u8,
    /// Interpolation factor between the sensitivity-adjusted base value and the random value.
    /// 0.0 means use only the sensitivity-adjusted value; 1.0 means fully using the random value.
    randomize: f32,
    /// Precomputed random numbers (each in [0, 1]).
    random_numbers: Vec<f32>,
    /// Index into the random_numbers vector.
    random_index: usize,
    /// The current random value, updated on gate events.
    current_random_value: f32,
    /// Holds the previous gate value to detect rising edges.
    prev_gate_value: f32,
    /// The block's summed gate, kept so the audio thread never allocates it.
    gate_buffer: Vec<f32>,
}

impl GlobalVelocityNode {
    /// The random bytes a new node draws: 1024 numbers of four.
    pub(crate) const SEED_BYTES: usize = 4096;

    pub fn new(initial_freq: f32, buffer_size: usize) -> Self {
        // Precompute 1024 random numbers.
        let num_random = Self::SEED_BYTES / 4;
        let mut random_numbers = vec![0f32; num_random];
        // 4 bytes per f32.
        let mut buf = vec![0u8; Self::SEED_BYTES];
        fill_seed(&mut buf).expect("Fallback for random number generation failed");
        for i in 0..num_random {
            let start = i * 4;
            let bytes = [buf[start], buf[start + 1], buf[start + 2], buf[start + 3]];
            let num = u32::from_le_bytes(bytes);
            random_numbers[i] = (num as f32) / (u32::MAX as f32);
        }

        Self {
            base_velocity: vec![initial_freq; buffer_size],
            constant: true,
            last_velocity: initial_freq,
            sensitivity: 1.0,
            response: RESPONSE_CLASSIC,
            randomize: 0.0, // default: no randomization
            random_numbers,
            random_index: 0,
            // Initialize with the first random number.
            current_random_value: 0.0,
            prev_gate_value: 0.0,
            gate_buffer: vec![0.0; buffer_size],
        }
    }

    pub fn set_velocity(&mut self, velocity: &[f32]) {
        self.constant = velocity.len() != self.base_velocity.len() || velocity.len() == 1;
        if velocity.len() == 1 {
            self.base_velocity.fill(velocity[0]);
        } else if velocity.len() == self.base_velocity.len() {
            self.base_velocity.copy_from_slice(velocity);
        } else {
            self.base_velocity.fill(velocity[0]);
        }
    }

    pub fn set_sensitivity(&mut self, sensitivity: f32) {
        self.sensitivity = sensitivity;
    }

    /// [`RESPONSE_CLASSIC`] or [`RESPONSE_NATURAL`].
    pub fn set_response(&mut self, response: u8) {
        self.response = response;
    }

    /// Sets the randomization amount (0.0 to 1.0).
    pub fn set_randomize(&mut self, randomize: f32) {
        self.randomize = randomize.clamp(0.0, 1.0);
    }

    /// What comes out for one velocity: the response, then the random part.
    #[inline(always)]
    fn respond(&self, velocity: f32, exponent: Option<f32>) -> f32 {
        let adjusted = match exponent {
            Some(exponent) => velocity.powf(exponent),
            None => velocity,
        };
        let mixed = (1.0 - self.randomize) * adjusted + self.randomize * self.current_random_value;
        // `max` first: a NaN from the host becomes 0.
        mixed.max(0.0).min(1.0)
    }

    /// The power the velocity is raised to, if it is not itself.
    fn exponent(&self) -> Option<f32> {
        if (self.sensitivity - 1.0).abs() < 1e-5 {
            None
        } else if self.response == RESPONSE_CLASSIC {
            Some(1.0 / self.sensitivity)
        } else {
            Some(self.sensitivity.max(0.0))
        }
    }

    /// Processes a segment of the buffer [start, end), in which no note begins.
    fn process_segment(&self, start: usize, end: usize, output: &mut [f32]) {
        let exponent = self.exponent();
        let output = &mut output[start..end];
        if self.constant {
            output.fill(self.respond(self.base_velocity[start], exponent));
            return;
        }
        for (o, velocity) in output.iter_mut().zip(&self.base_velocity[start..end]) {
            *o = self.respond(*velocity, exponent);
        }
    }
}

impl AudioNode for GlobalVelocityNode {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        let mut ports = FxHashMap::default();
        ports.insert(PortId::AudioOutput0, true);
        // Declare a gate port. The false value indicates it isn't an audio output.
        ports.insert(PortId::GlobalGate, false);
        ports
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        let output = outputs
            .get_mut(&PortId::AudioOutput0)
            .expect("Expected AudioOutput0 output port");

        // Build the gate buffer from all gate sources.
        let mut gate_buffer = std::mem::take(&mut self.gate_buffer);
        gate_buffer.clear();
        gate_buffer.resize(buffer_size, 0.0);
        if let Some(sources) = inputs.get(&PortId::GlobalGate) {
            for source in sources {
                for (dest, &src) in gate_buffer.iter_mut().zip(source.buffer.iter()) {
                    *dest += src * source.amount;
                }
            }
        }

        let rnd_len = self.random_numbers.len();

        // Process the buffer in segments where the random value remains constant:
        // mostly one, when the gate stays as it is.
        let was_on = self.prev_gate_value > 0.5;
        let steady = gate_buffer
            .iter()
            .fold(true, |same, gate| same & ((*gate > 0.5) == was_on));
        let edges = if steady { 0 } else { buffer_size };
        let mut seg_start = 0;
        let mut first_note = self.constant;
        for i in 0..edges {
            let gate_val = gate_buffer[i];
            let gate_on = gate_val > 0.5;
            let prev_gate_on = self.prev_gate_value > 0.5;
            // Rising edge: current gate is on, previous was off.
            if gate_on && !prev_gate_on {
                // Process the segment since the last random value update.
                if seg_start < i {
                    if first_note {
                        // The host's velocity is this note's: what sounds until here is
                        // the last one's.
                        let last = self.respond(self.last_velocity, self.exponent());
                        output[seg_start..i].fill(last);
                    } else {
                        self.process_segment(seg_start, i, output);
                    }
                }
                first_note = false;
                // Update the random value.
                self.random_index = (self.random_index + 1) % rnd_len;
                self.current_random_value = self.random_numbers[self.random_index];
                seg_start = i;
            }
            self.prev_gate_value = gate_val;
        }
        // Process any remaining samples.
        if seg_start < buffer_size {
            self.process_segment(seg_start, buffer_size, output);
        }
        if let Some(last) = self.base_velocity[..buffer_size].last() {
            self.last_velocity = *last;
        }
        self.gate_buffer = gate_buffer;
    }

    fn reset(&mut self) {}
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is_active(&self) -> bool {
        true
    }
    fn set_active(&mut self, _active: bool) {}
    fn name(&self) -> &'static str {
        "Global Velocity"
    }
    fn node_type(&self) -> &str {
        "global_velocity"
    }
}
