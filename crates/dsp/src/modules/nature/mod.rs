//! What goes on out of doors, each as its own physics has it: a fire, rain, thunder,
//! wind, the sea and a brook.
//!
//! Two things tell them from filtered noise, and all six models are made of them:
//!
//! - A bed of noise in twelve bands at each side ([`parts::Bed`]). A recording's bands swell
//!   and thin each by itself; one hiss whose level goes up and down is a machine's.
//! - Events ([`parts::Grains`], [`parts::Shocks`]): a snap of wood, a drop, a bubble, a piece
//!   of lightning. They come by chance, most of them small and few of them large, and stand
//!   out from the bed by as much as they do in recordings.
//!
//! The levels, how fast they move and how often something happens were set by the statistics
//! of some two hundred recordings (the spectrum, the spread, skew and tail of each band's
//! envelope, how fast it moves, how alike two bands move).
//!
//! `amount` is how much of it there is, `detail` and `character` are the model's own (see
//! [`models::Models`]), `distance` is the air between. It begins with the note. Thunder ends
//! by itself; the others go on for as long as the voice does.

mod models;
mod parts;

use self::models::{Knobs, Models, THUNDER};
use super::kit::{self, Edge, Gate, Lane};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const MODEL: usize = 1;
const AMOUNT: usize = 2;
const DETAIL: usize = 3;
const CHARACTER: usize = 4;
const DISTANCE: usize = 5;
const WIDTH: usize = 6;
const GAIN: usize = 7;

/// So that each is about as loud as the others at a gain of 0.5.
const LEVEL: [f32; 6] = [0.36, 0.56, 0.72, 0.62, 0.44, 2.2];

pub struct Nature {
    amount: Lane,
    detail: Lane,
    character: Lane,
    distance: Lane,
    gain: Lane,
    gate: Gate,
    kind: usize,
    models: Models,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl VoiceModule for Nature {
    const SPEC: NodeSpec = NodeSpec::module(
        "nature",
        "Nature",
        Category::Generator,
        &[
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::ParamMod1, "Amount"),
            modulated(PortId::ParamMod2, "Detail"),
            modulated(PortId::ParamMod3, "Character"),
            modulated(PortId::ParamMod4, "Distance"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration(
                "model",
                "Model",
                &["Fire", "Rain", "Thunder", "Wind", "Sea", "Brook"],
                0,
            ),
            ParamSpec::float("amount", "Amount", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod1),
            ParamSpec::float("detail", "Detail", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod2),
            ParamSpec::float("character", "Character", 0.0, 1.0, 0.3)
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("distance", "Distance", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.8),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let mut models = Models::new(ctx.sample_rate, ctx.seed);
        models.set_width(0.8);
        Nature {
            amount: lane(AMOUNT),
            detail: lane(DETAIL),
            character: lane(CHARACTER),
            distance: lane(DISTANCE),
            gain: lane(GAIN),
            gate: Gate::default(),
            kind: 0,
            models,
            left: vec![0.0; ctx.block_size],
            right: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            // (Another model begins with the next note, or where this one is.)
            MODEL => self.kind = (value as usize).min(LEVEL.len() - 1),
            AMOUNT => self.amount.set(value),
            DETAIL => self.detail.set(value),
            CHARACTER => self.character.set(value),
            DISTANCE => self.distance.set(value),
            WIDTH => self.models.set_width(value),
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let amount = self.amount.fill(inputs, frames);
        let detail = self.detail.fill(inputs, frames);
        let character = self.character.fill(inputs, frames);
        let distance = self.distance.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let at = |i: usize| Knobs {
            amount: amount[i],
            detail: detail[i],
            character: character[i],
            distance: distance[i],
        };
        let (kind, models) = (self.kind, &mut self.models);
        let level = LEVEL[kind];
        let mut from = 0;
        while from < frames {
            let edge = self.gate.next(inputs, PortId::CombinedGate, from, frames);
            let to = edge.map_or(frames, |(i, _)| i);
            for i in from..to {
                let (l, r) = if models.playing {
                    models.frame(kind, || at(i))
                } else {
                    (0.0, 0.0)
                };
                self.left[i] = l;
                self.right[i] = r;
            }
            from = to;
            if let Some((i, edge)) = edge {
                if edge == Edge::On {
                    models.start(kind, kit::velocity(inputs, i), &at(i));
                }
                // The edge's own frame, so that the search goes on after it.
                let (l, r) = if models.playing {
                    models.frame(kind, || at(i))
                } else {
                    (0.0, 0.0)
                };
                self.left[i] = l;
                self.right[i] = r;
                from = i + 1;
            }
        }
        models.flush();
        for (port, side) in [
            (PortId::AudioOutput0, &self.left),
            (PortId::AudioOutput1, &self.right),
        ] {
            if let Some(target) = outputs.get_mut(&port) {
                for i in 0..frames {
                    target[i] = ceiling(side[i] * level) * gain[i];
                }
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.models.stop();
    }

    fn keeps_sounding(&self) -> bool {
        self.kind == THUNDER && self.models.playing
    }

    fn is_endless(&self) -> bool {
        self.kind != THUNDER
    }
}

/// Leaves what is below 1 alone and bends the rest under 1.8: the loudest snap of a minute
/// is louder than the others, not a click in the speaker.
#[inline(always)]
fn ceiling(x: f32) -> f32 {
    let over = (x.abs() - 1.0).max(0.0);
    let bent = over / (1.0 + over * (1.0 / 0.8));
    (x.abs().min(1.0) + bent).copysign(x)
}
