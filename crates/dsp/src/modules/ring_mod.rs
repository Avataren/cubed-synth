//! One sound times another: ring modulation, amplitude modulation, or a gain
//! that a control signal drives.

use super::kit::{self, Lane};
use super::{Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const MODE: usize = 1;
const DEPTH: usize = 2;
const GAIN: usize = 3;

pub struct RingMod {
    amplitude: bool,
    depth: Lane,
    gain: Lane,
    carrier: Vec<f32>,
}

impl VoiceModule for RingMod {
    const SPEC: NodeSpec = NodeSpec::module(
        "ring_mod",
        "Ring modulator",
        Category::Filter,
        &[
            audio_in(PortId::AudioInput0, "In"),
            audio_in(PortId::AudioInput1, "Carrier"),
            modulated(PortId::ParamMod1, "Depth"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[audio_out(PortId::AudioOutput0, "Out")],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("mode", "Mode", &["Ring", "Amplitude"], 0),
            ParamSpec::float("depth", "Depth", 0.0, 1.0, 1.0).modulated_by(PortId::ParamMod1),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 1.0).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        RingMod {
            amplitude: false,
            depth: Lane::of(&Self::SPEC, DEPTH, ctx),
            gain: Lane::of(&Self::SPEC, GAIN, ctx),
            carrier: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            MODE => self.amplitude = value != 0.0,
            DEPTH => self.depth.set(value),
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let Some(out) = outputs.get_mut(&PortId::AudioOutput0) else {
            return;
        };
        let out = &mut out[..frames];
        kit::mix_input(inputs, PortId::AudioInput0, out);
        let carrier = &mut self.carrier[..frames];
        kit::mix_input(inputs, PortId::AudioInput1, carrier);
        let depth = self.depth.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        // Depth crossfades from the input alone to the product; amplitude
        // modulation lifts the carrier to 0..1 first.
        let (scale, lift) = if self.amplitude {
            (0.5, 0.5)
        } else {
            (1.0, 0.0)
        };
        for i in 0..frames {
            let product = carrier[i] * scale + lift;
            out[i] *= gain[i] * (1.0 + depth[i] * (product - 1.0));
        }
    }

    fn reset(&mut self) {
        self.depth.snap();
        self.gain.snap();
    }

    fn bypass(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        super::pass_through(inputs, PortId::AudioInput0, outputs, frames);
    }
}
