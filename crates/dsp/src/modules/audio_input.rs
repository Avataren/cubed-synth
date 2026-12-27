//! What comes in from outside: a microphone, an instrument plugged in, a recording that a song
//! plays. The host hands the engine a block of it (`AudioEngine::set_input`), and the patch
//! goes on from here as from any other source: an amplifier, a filter, a vocoder.
//!
//! It is silent where nobody hands anything on. At the gain of 1 with both channels the samples
//! come out as they went in, to the bit.

use super::kit::{self, flat, Lane};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const GAIN: usize = 1;
const CHANNEL: usize = 2;

/// The most times the device's rate a voice runs at: it is handed as many blocks at once.
const MOST_BLOCKS: usize = 4;
/// How long a change of the channel takes, seconds.
const TURN: f32 = 0.005;

/// How much of the left and the right input is in the left and in the right output, for each
/// option. The sum is halved: what comes in the same on both sides stays as loud.
const CHANNELS: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 1.0],
    [1.0, 0.0, 1.0, 0.0],
    [0.0, 1.0, 0.0, 1.0],
    [0.5, 0.5, 0.5, 0.5],
];

pub struct AudioInput {
    gain: Lane,
    /// What was handed on, left then right, and how much of it there is and was played.
    heard: [Vec<f32>; 2],
    there: usize,
    played: usize,
    channel: usize,
    mix: [f32; 4],
    /// Frames until `mix` is what `channel` says.
    turning: usize,
    turn: usize,
    primed: bool,
}

impl AudioInput {
    fn target(&self) -> [f32; 4] {
        CHANNELS[self.channel.min(CHANNELS.len() - 1)]
    }
}

impl VoiceModule for AudioInput {
    const SPEC: NodeSpec = NodeSpec::module(
        "audio_input",
        "Audio input",
        Category::Generator,
        &[modulated(PortId::GainMod, "Gain")],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("gain", "Gain", 0.0, 4.0, 1.0).modulated_by(PortId::GainMod),
            ParamSpec::enumeration("channel", "Channel", &["Both", "Left", "Right", "Sum"], 0)
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let room = MOST_BLOCKS * ctx.block_size;
        AudioInput {
            gain: Lane::of(&Self::SPEC, GAIN, ctx),
            heard: [vec![0.0; room], vec![0.0; room]],
            there: 0,
            played: 0,
            channel: 0,
            mix: CHANNELS[0],
            turning: 0,
            turn: ((TURN * ctx.sample_rate) as usize).max(1),
            primed: false,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            GAIN => self.gain.set(value),
            CHANNEL => {
                self.channel = value as usize;
                if self.primed {
                    self.turning = self.turn;
                } else {
                    self.mix = self.target();
                }
            }
            _ => {}
        }
    }

    fn hear(&mut self, left: &[f32], right: &[f32]) {
        let frames = left.len().min(right.len()).min(self.heard[0].len());
        self.heard[0][..frames].copy_from_slice(&left[..frames]);
        self.heard[1][..frames].copy_from_slice(&right[..frames]);
        self.there = frames;
        self.played = 0;
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let gain = self.gain.fill(inputs, frames);
        let from = self.played;
        let sounding = frames.min(self.there - from);
        self.played += sounding;
        let left = &self.heard[0][from..from + sounding];
        let right = &self.heard[1][from..from + sounding];
        let target = CHANNELS[self.channel.min(CHANNELS.len() - 1)];
        // How the four parts of the mix move in each frame, and for how many.
        let turning = self.turning.min(frames);
        let step: [f32; 4] = std::array::from_fn(|k| match self.turning {
            0 => 0.0,
            n => (target[k] - self.mix[k]) / n as f32,
        });
        let outs = [PortId::AudioOutput0, PortId::AudioOutput1];
        for (side, port) in outs.into_iter().enumerate() {
            let Some(out) = outputs.get_mut(&port) else {
                continue;
            };
            let out = &mut out[..frames];
            let (out, rest) = out.split_at_mut(sounding);
            rest.fill(0.0);
            let (l, r) = (self.mix[2 * side], self.mix[2 * side + 1]);
            if turning > 0 {
                let (dl, dr) = (step[2 * side], step[2 * side + 1]);
                for (i, out) in out.iter_mut().enumerate() {
                    let t = (i + 1).min(turning) as f32;
                    *out = left[i] * (l + dl * t) + right[i] * (r + dr * t);
                }
            } else if (l, r) == (1.0, 0.0) {
                out.copy_from_slice(left);
            } else if (l, r) == (0.0, 1.0) {
                out.copy_from_slice(right);
            } else {
                for (i, out) in out.iter_mut().enumerate() {
                    *out = left[i] * l + right[i] * r;
                }
            }
            if flat(gain) != Some(1.0) {
                out.iter_mut().zip(gain).for_each(|(x, g)| *x *= g);
            }
            out.iter_mut().for_each(|x| *x = kit::sound(*x));
        }
        if turning > 0 {
            self.turning -= turning;
            for (k, part) in self.mix.iter_mut().enumerate() {
                *part += step[k] * turning as f32;
            }
            if self.turning == 0 {
                self.mix = target;
            }
        }
        self.primed = true;
    }

    fn reset(&mut self) {
        self.gain.snap();
        (self.there, self.played) = (0, 0);
        (self.mix, self.turning) = (self.target(), 0);
        self.primed = false;
    }

    fn bypass(&mut self, _inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        self.played = self.there.min(self.played + frames);
        super::silence(outputs, frames);
    }
}
