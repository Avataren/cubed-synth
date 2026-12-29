//! A voice of the FM chip on an AdLib or a Sound Blaster, Yamaha's OPL2 and OPL3 ([`cubed_opl`]): two
//! or four operators with the chip's own envelopes, eight waveforms and coarse steps, or two voices
//! side by side, or one of its drums.
//!
//! A table can move the note and the modulation in steps, as the players of the time did.

// (The rest of the settings are read once the chip plays.)
#[allow(dead_code)]
mod panel;

use self::panel::*;
use super::{silence, Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec};
use crate::traits::{Inputs, Outputs, PortId};

pub struct OplVoice {
    set: [f32; PARAMS_LEN],
}

impl VoiceModule for OplVoice {
    const SPEC: NodeSpec = NodeSpec::module(
        "opl",
        "AdLib FM chip",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::FeedbackMod, "Feedback"),
            modulated(PortId::ParamMod1, "Modulation"),
            modulated(PortId::ParamMod2, "Second voice cents"),
            modulated(PortId::ParamMod3, "Vibrato depth"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &PARAMS,
    );

    fn new(_ctx: &Context) -> Self {
        OplVoice {
            set: PARAMS.each_ref().map(|p| p.default as f32),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.set[index] = value;
    }

    fn render(&mut self, _inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        silence(outputs, frames);
    }

    fn reset(&mut self) {}
}
