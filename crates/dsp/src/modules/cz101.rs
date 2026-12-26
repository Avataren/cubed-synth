//! Phase distortion in two lines: the synthesis of the Casio CZ-101, CZ-1000 and their kin.
//!
//! A line is a cosine read at a bent speed ([`waves`]), with three envelopes of up to eight steps
//! for its pitch, how far it is bent and its level ([`steps`]). The second line plays the first
//! one's settings or its own, a little or a lot out of tune; it can be multiplied by the first,
//! or jump about in pitch 5000 times a second, which is the instrument's noise. There is no
//! filter: the bend is what opens and closes the sound.
//!
//! The settings are the numbers of the instrument's panel, so a tone is taken over one by one, and
//! the arithmetic is the chip's ([`waves`] and [`steps`] say where it is from). A clean tone is
//! worked out at twice the chip's 40 kHz and without its 2048 steps a cycle: the partials are the
//! same, but what lies between them (aliases, and the noise of the steps) is lower: with a bright
//! saw at C5 -80 dB of the whole where the chip has -52, and where it is worst, with a resonance
//! at C7, -45 where it has -13. With `grain` it is the chip's way, noise and all.
//!
//! What differs else: each note has a vibrato of its own where the instrument has one for all,
//! levels and depths move in lines of 0.2 ms, and the eight voices do not share a converter of
//! twelve bits.

mod converter;
mod panel;
mod steps;
#[cfg(test)]
mod tests;
mod voice;
mod waves;

use self::converter::Output;
use self::panel::*;
use self::voice::{Controls, Voice};
use super::kit::{self, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec};
use crate::traits::{Inputs, Outputs, PortId};

pub struct PhaseDistortion {
    voice: Voice,
    pitch: Pitch,
    /// The node's tuning in semitones, and its three settings.
    tuning: f32,
    detune: [f32; 3],
    /// Semitones by which another key is meant than the one that is played.
    transpose: f32,
    gate: Gate,
    second_cents: Lane,
    mod_depth: Lane,
    bright: Lane,
    time: Lane,
    width: Lane,
    gain: Lane,
    output: Output,
    /// Frames since the lines fell silent, up to when nothing is left.
    quiet: usize,
    settle: usize,
}

impl PhaseDistortion {
    fn tune(&mut self) {
        let [oct, semi, cents] = self.detune;
        self.tuning = 12.0 * oct + semi + 0.01 * cents;
        self.pitch.tune(self.tuning + self.transpose);
    }
}

impl VoiceModule for PhaseDistortion {
    const SPEC: NodeSpec = NodeSpec::module(
        "phase_distortion",
        "Phase distortion, two lines",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Brightness"),
            modulated(PortId::ParamMod2, "Second line cents"),
            modulated(PortId::ParamMod3, "Envelope time"),
            modulated(PortId::ParamMod4, "Modulation depth"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &PARAMS,
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        PhaseDistortion {
            voice: Voice::new(ctx.seed),
            pitch: Pitch::new(ctx),
            tuning: 0.0,
            detune: [0.0; 3],
            transpose: 0.0,
            gate: Gate::default(),
            second_cents: lane(SECOND_CENTS),
            mod_depth: lane(MOD_DEPTH),
            bright: lane(BRIGHT),
            time: lane(TIME),
            width: lane(WIDTH),
            gain: lane(GAIN),
            output: Output::new(ctx.sample_rate),
            quiet: usize::MAX,
            settle: (0.4 * ctx.sample_rate) as usize,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let voice = &mut self.voice;
        let on = value != 0.0;
        match index {
            LINES => voice.lines = value as usize,
            SECOND_SEMI => voice.second_semi = value,
            SECOND_CENTS => self.second_cents.set(value),
            RING => voice.ring = on,
            PITCH_MOD => voice.pitch_mod = value as usize,
            FIRST_SILENT => voice.first_silent = on,
            MOD_DEPTH => self.mod_depth.set(value),
            BRIGHT => self.bright.set(value),
            TIME => self.time.set(value),
            VEL_LEVEL => voice.vel_level = value,
            VEL_WAVE => voice.vel_wave = value,
            VIBRATO => voice.vibrato.wave = value as usize,
            13 => voice.vibrato.delay = value as u8,
            14 => voice.vibrato.rate = value as u8,
            15 => voice.vibrato.depth = value as u8,
            WIDTH => self.width.set(value),
            TRANSPOSE => {
                self.transpose = value;
                self.tune();
            }
            OCT | SEMI | CENTS => {
                self.detune[index - OCT] = value;
                self.tune();
            }
            GAIN => self.gain.set(value),
            GRAIN => voice.grain = on,
            _ if index >= FIRST_LINE => {
                let index = index - FIRST_LINE;
                if let Some(panel) = voice.panels.get_mut(index / PER_LINE) {
                    panel.set(index % PER_LINE, value);
                }
            }
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [Some(left), Some(right)] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1])
        else {
            return;
        };
        let hz = self
            .pitch
            .fill(inputs, frames.min(left.len()).min(right.len()));
        let frames = hz.len();
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let second_cents = self.second_cents.fill(inputs, frames);
        let mod_depth = self.mod_depth.fill(inputs, frames);
        let bright = self.bright.fill(inputs, frames);
        let time = self.time.fill(inputs, frames);
        let width = self.width.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let port = PortId::CombinedGate;

        let mut edge = self.gate.next(inputs, port, 0, frames);
        if edge.is_none() && self.quiet > self.settle {
            left.fill(0.0);
            right.fill(0.0);
            return;
        }
        for i in 0..frames {
            if let Some((_, turns)) = edge.filter(|(at, _)| *at == i) {
                match turns {
                    Edge::On => {
                        self.voice.note_on(kit::velocity(inputs, i));
                        self.quiet = 0;
                    }
                    Edge::Off => self.voice.note_off(),
                }
                edge = self.gate.next(inputs, port, i + 1, frames);
            }
            if self.quiet > self.settle {
                (left[i], right[i]) = (0.0, 0.0);
                continue;
            }
            let voice = &mut self.voice;
            while self.output.wants() {
                let n = voice.span();
                let key = 69.0 + 12.0 * (hz[i] * (1.0 / 440.0)).log2() - self.tuning;
                let made = voice.render(&Controls {
                    hz: hz[i],
                    key: key - steps::FIRST_KEY,
                    second_cents: second_cents[i],
                    mod_depth: mod_depth[i],
                    bright: bright[i],
                    time: time[i],
                    width: width[i],
                });
                self.output.push(&made, n, voice.is_wide());
            }
            [left[i], right[i]] = self.output.next(voice.grainy());

            if !self.voice.is_silent() {
                self.quiet = 0;
            } else {
                self.quiet += 1;
                if self.quiet > self.settle {
                    self.output.empty();
                }
            }
        }

        self.output.couple(left, right);
        if self.quiet > self.settle {
            self.output.rest();
        }
        for side in [left, right] {
            for (x, gain) in side.iter_mut().zip(gain) {
                *x *= gain;
            }
        }
    }

    fn reset(&mut self) {
        self.voice.reset();
        self.gate.reset();
        self.output.empty();
        self.output.rest();
        self.quiet = usize::MAX;
        for lane in [
            &mut self.second_cents,
            &mut self.mod_depth,
            &mut self.bright,
            &mut self.time,
            &mut self.width,
            &mut self.gain,
        ] {
            lane.snap();
        }
    }
}
