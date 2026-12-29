//! The sound chip of the Commodore 64, a whole one for every note: three oscillators, the envelope
//! and the filter of a 6581 or an 8580 ([`cubed_sid`]), played by an instrument.
//!
//! An instrument is a small program, as the players of that computer had it: what it changes, it
//! changes once a frame, 50 times a second. The wave table says which waveform sounds at which note,
//! row by row; two more tables move the pulse width and the cutoff ([`cubed_sid::instrument`]). The
//! knobs beside them are read once a frame too, so a macro or an LFO on the pulse width moves it as
//! an instrument of the time would. With `pitch_steps` off the pitch alone goes on between the
//! frames. A key that comes up is heard at once, not with the next frame.
//!
//! The chip knows no velocity: how hard a key is struck is a gain behind it (`velocity`: the level
//! is that of the velocity to the power of twice the setting, 6 dB down at half of it as it comes)
//! and how far the filter is open (`vel_cutoff`: [`voice::TOUCH`] octaves from nothing to all).
//!
//! What it leaves out of a real chip: the noise of its volume register and of the other voices
//! that come through the filter; and it plays any pitch the register can hold, the rest an octave
//! or more lower. (Its highest is 3849 Hz, a little under B-7.)

#[cfg(test)]
mod note_tests;
mod panel;
mod settings;
#[cfg(test)]
mod tests;
mod voice;

use self::panel::*;
use self::voice::{Around, Core};
use super::kit::{self, Edge, Gate, Lane, Pitch};
use super::{silence, Context, VoiceModule};
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec};
use crate::traits::{Inputs, Note, Outputs, PortId};
use cubed_sid::instrument::REGISTERS;

/// The parameters with a control input, in the order of [`Around::lanes`].
const LANES: [usize; 4] = [PULSE, CUTOFF, RESONANCE, VIBRATO_DEPTH];

pub struct SidVoice {
    set: [f32; PARAMS_LEN],
    lanes: [Lane; LANES.len()],
    gain: Lane,
    pitch: Pitch,
    gate: Gate,
    core: Core,
    /// What moves the third oscillator, and the sound from outside.
    third: [Vec<f32>; 2],
    outside: Vec<f32>,
    sound: Vec<f32>,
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

    fn new(ctx: &Context) -> Self {
        SidVoice {
            set: PARAMS.each_ref().map(|p| p.default as f32),
            lanes: LANES.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            gain: Lane::of(&Self::SPEC, GAIN, ctx),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            core: Core::new(ctx),
            third: [0.0, 1.0].map(|x| vec![x; ctx.block_size]),
            outside: vec![0.0; ctx.block_size],
            sound: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.set[index] = value;
        if let Some(lane) = LANES.iter().position(|l| *l == index) {
            self.lanes[lane].set(value);
        }
        match index {
            GAIN => self.gain.set(value),
            OCT | SEMI | CENTS => {
                let set = &self.set;
                self.pitch
                    .tune(12.0 * set[OCT] + set[SEMI] + 0.01 * set[CENTS]);
            }
            _ => self.core.set(index, &self.set),
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        self.core.beat = note.beat;
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.sound.len());
        let port = PortId::CombinedGate;
        let mut edge = self.gate.next(inputs, port, 0, frames);

        let connected = kit::connected(inputs, PortId::AudioInput0);
        if connected {
            let outside = &mut self.outside[..frames];
            kit::mix_input(inputs, PortId::AudioInput0, outside);
            let level = self.set[INPUT];
            for x in outside.iter_mut() {
                *x = kit::sound(*x) * level;
            }
        }
        let outside = connected.then_some(&self.outside[..frames]);
        let wakes = outside.is_some_and(|x| x.iter().any(|x| *x != 0.0));
        if !self.core.runs() && !wakes {
            // Nobody hears a key come up, but it may go down again in this block.
            while let Some((i, Edge::Off)) = edge {
                self.core.key_up();
                edge = self.gate.next(inputs, port, i + 1, frames);
            }
            if edge.is_none() {
                silence(outputs, frames);
                return;
            }
            // What was set while it was silent is there at once.
            self.lanes.iter_mut().for_each(Lane::snap);
            self.gain.snap();
        }

        let [add, mul] = &mut self.third;
        let (add, mul) = (&mut add[..frames], &mut mul[..frames]);
        let around = Around {
            lanes: self.lanes.each_mut().map(|lane| lane.fill(inputs, frames)),
            hz: self.pitch.fill(inputs, frames),
            third: kit::modulation(inputs, PortId::ParamMod2, add, mul).then_some((add, mul)),
            outside,
        };
        let sound = &mut self.sound[..frames];
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            self.core.run(&around, at, &mut sound[at..to]);
            at = to;
            match edge {
                Some((i, Edge::On)) => self.core.key_down(kit::velocity(inputs, i)),
                Some((_, Edge::Off)) => self.core.key_up(),
                None => break,
            }
            edge = self.gate.next(inputs, port, at + 1, frames);
        }

        let gain = self.gain.fill(inputs, frames);
        sound.iter_mut().zip(gain).for_each(|(x, gain)| *x *= gain);
        for port in [PortId::AudioOutput0, PortId::AudioOutput1] {
            if let Some(out) = outputs.get_mut(&port) {
                out[..frames].copy_from_slice(sound);
            }
        }
    }

    fn keeps_sounding(&self) -> bool {
        self.core.sounds()
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.silence();
        self.lanes.iter_mut().for_each(Lane::snap);
        self.gain.snap();
    }
}

/// What the node writes to its chip in each of some frames, all registers as they stand then: of a key
/// of `hz`, struck as hard as can be, that comes up before frame `held`. The settings are the given
/// ones and else what they are by themselves. (For comparing an instrument with what it was made
/// from.)
pub fn registers(set: &[(&str, f32)], hz: f32, held: usize, frames: usize) -> Vec<[u8; REGISTERS]> {
    let mut all = PARAMS.each_ref().map(|p| p.default as f32);
    for (index, param) in PARAMS.iter().enumerate() {
        if let Some((_, value)) = set.iter().rev().find(|(key, _)| *key == param.key) {
            all[index] = *value;
        }
    }
    let ctx = Context {
        sample_rate: 48_000.0,
        block_size: 1,
        seed: 1,
    };
    let mut core = Core::new(&ctx);
    (0..PARAMS_LEN).for_each(|index| core.set(index, &all));
    let set = LANES.map(|index| [all[index]]);
    let around = Around {
        lanes: set.each_ref().map(|value| &value[..]),
        hz: &[hz],
        third: None,
        outside: None,
    };
    core.key_down(1.0);
    (0..frames)
        .map(|frame| {
            if frame == held {
                core.key_up();
            }
            core.frame(&around)
        })
        .collect()
}
