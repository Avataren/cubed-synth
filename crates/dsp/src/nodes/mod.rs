pub mod analog_oscillator;
pub mod arpeggiator;
pub(crate) mod bandlimited;
pub mod bitcrusher;
pub mod chorus;
mod chorus_clean;
pub mod compressor;
pub mod convolver;
pub mod delay;
pub(crate) mod dynamics;
pub(crate) mod effect_kit;
pub mod envelope;
pub mod eq;
pub mod filter_collection;
pub mod freeverb;
pub mod gate_mixer;
pub mod glide;
pub mod global_frequency_node;
pub mod global_velocity_node;
pub mod lfo;
pub mod limiter;
pub mod mixer;
pub mod morph_wavetable;
pub mod noise_generator;
mod oversample;
mod partitioned;
pub(crate) mod sample_head;
pub mod sampler;
pub mod saturation;
pub(crate) mod svf;
mod true_peak;
pub mod unison;
pub mod wavetable;
pub mod wavetable_oscillator;

pub use analog_oscillator::*;
pub use arpeggiator::*;
pub use bitcrusher::*;
pub use chorus::*;
pub use compressor::*;
pub use convolver::*;
pub use delay::*;
pub use envelope::*;
pub use filter_collection::*;
pub use freeverb::*;
pub use gate_mixer::*;
pub use glide::*;
pub use global_frequency_node::*;
pub use global_velocity_node::*;
pub use lfo::*;
pub use limiter::*;
pub use mixer::*;
pub use noise_generator::*;
pub use sampler::*;
pub use saturation::*;
pub use true_peak::TruePeak;
pub use unison::{OscillatorState, OscillatorTone};
pub use wavetable::*;
pub use wavetable_oscillator::*;

/// Copies `input` into `output` and zeroes the rest of `output`: how an effect's
/// port-map `process` hands its input to `StereoEffect::process_stereo`, which
/// then works on the output buffers in place.
pub(crate) fn copy_input(output: &mut [f32], input: &[f32]) {
    let len = input.len().min(output.len());
    output[..len].copy_from_slice(&input[..len]);
    output[len..].fill(0.0);
}

/// A setting that glides to where it is set over the next block, a step a frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockGlide {
    now: f32,
    target: f32,
    /// A block was played with it: before that a new setting applies at once.
    played: bool,
}

impl BlockGlide {
    pub fn new(value: f32) -> BlockGlide {
        BlockGlide {
            now: value,
            target: value,
            played: false,
        }
    }

    pub fn set(&mut self, target: f32) {
        self.target = target;
        if !self.played {
            self.now = target;
        }
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// Nothing is playing: be there.
    pub fn snap(&mut self) {
        self.now = self.target;
        self.played = false;
    }

    /// Goes a block on: where it starts, and the step per frame (0 when it has
    /// arrived).
    pub fn next(&mut self, frames: usize) -> (f32, f32) {
        let from = self.now;
        self.now = self.target;
        self.played = true;
        (from, (self.target - from) / frames.max(1) as f32)
    }
}
