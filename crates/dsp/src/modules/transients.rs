//! More or less of the attack of every stroke, and of what rings after it.
//!
//! Not built yet: the sound goes through as it is.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

pub struct Transients;

impl EffectModule for Transients {
    const SPEC: NodeSpec = NodeSpec::module(
        "transients",
        "Transients",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("attack", "Attack", -100.0, 100.0, 0.0)
                .unit("%")
                .glides(),
            ParamSpec::float("sustain", "Sustain", -100.0, 100.0, 0.0)
                .unit("%")
                .glides(),
            ParamSpec::float("level", "Level", -18.0, 18.0, 0.0)
                .unit("dB")
                .glides(),
        ],
    );

    fn new(_ctx: &Context) -> Self {
        Transients
    }

    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn render(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    fn reset(&mut self) {}

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
