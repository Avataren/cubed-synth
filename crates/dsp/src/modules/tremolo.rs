//! A level that goes up and down, on the beat or at a rate of its own; with the sides apart it pans.
//!
//! Not built yet: the sound goes through as it is.

use super::{Context, EffectModule};
use crate::beat::{EIGHTH, NOTE_VALUES};
use crate::catalog::{Category, NodeSpec, ParamSpec};

pub struct Tremolo;

impl EffectModule for Tremolo {
    const SPEC: NodeSpec = NodeSpec::module(
        "tremolo",
        "Tremolo",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::boolean("tempo_sync", "Sync to the tempo", true).glides(),
            ParamSpec::enumeration("division", "Note", NOTE_VALUES, EIGHTH).glides(),
            ParamSpec::float("rate", "Rate", 0.1, 20.0, 5.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("depth", "Depth", 0.0, 1.0, 0.5).glides(),
            // From a wave to a chop.
            ParamSpec::float("shape", "Shape", 0.0, 1.0, 0.0).glides(),
            ParamSpec::float("spread", "Left and right", 0.0, 180.0, 0.0)
                .unit("deg")
                .glides(),
        ],
    );

    fn new(_ctx: &Context) -> Self {
        Tremolo
    }

    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn render(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    fn reset(&mut self) {}

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
