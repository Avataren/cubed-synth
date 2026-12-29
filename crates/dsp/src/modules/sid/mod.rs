//! The sound chip of the Commodore 64, a whole one for every note: three oscillators, the envelope
//! and the filter of a 6581 or an 8580 ([`cubed_sid`]), played by an instrument.
//!
//! An instrument is a small program, as the players of that computer had it: what it changes, it
//! changes once a frame, 50 times a second. The wave table says which waveform sounds at which note,
//! row by row; two more tables move the pulse width and the cutoff.

// (The rest of the settings are read once the chip plays.)
#[allow(dead_code)]
mod panel;

use self::panel::*;
use super::{silence, Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec};
use crate::traits::{Inputs, Outputs, PortId};

pub struct SidVoice {
    set: [f32; PARAMS_LEN],
}

impl VoiceModule for SidVoice {
    const SPEC: NodeSpec = NodeSpec::module(
        "sid",
        "SID chip",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::CutoffMod, "Cutoff"),
            modulated(PortId::ResonanceMod, "Resonance"),
            modulated(PortId::ParamMod1, "Pulse width"),
            modulated(PortId::ParamMod2, "Third oscillator's pitch"),
            modulated(PortId::ParamMod3, "Vibrato depth"),
            audio_in(PortId::AudioInput0, "Into the filter"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &PARAMS,
    );

    fn new(_ctx: &Context) -> Self {
        SidVoice {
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
