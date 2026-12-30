//! Saturation: tape, tube or clipping, at twice the rate.
//!
//! Not built yet: the sound goes through as it is.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

pub struct Drive;

impl EffectModule for Drive {
    const SPEC: NodeSpec = NodeSpec::module(
        "drive",
        "Saturation",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration("kind", "Kind", &["Tape", "Tube", "Clip"], 0).glides(),
            ParamSpec::float("drive", "Drive", 0.0, 30.0, 9.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("tone", "Tone", 1_000.0, 20_000.0, 20_000.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 1.0).glides(),
            ParamSpec::float("level", "Level", -18.0, 18.0, 0.0)
                .unit("dB")
                .glides(),
        ],
    );

    fn new(_ctx: &Context) -> Self {
        Drive
    }

    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn render(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    fn reset(&mut self) {}

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
