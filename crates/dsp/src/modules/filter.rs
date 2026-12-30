//! One filter with a resonance: low pass, high pass, band pass or notch.
//!
//! Not built yet: the sound goes through as it is.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

pub struct Filter;

impl EffectModule for Filter {
    const SPEC: NodeSpec = NodeSpec::module(
        "filter",
        "Filter",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration(
                "kind",
                "Kind",
                &["Low pass", "High pass", "Band pass", "Notch"],
                0,
            )
            .glides(),
            // dB an octave.
            ParamSpec::enumeration("slope", "Slope", &["12", "24"], 1).glides(),
            ParamSpec::float("cutoff", "Cutoff", 20.0, 20_000.0, 20_000.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("resonance", "Resonance", 0.0, 1.0, 0.0).glides(),
        ],
    );

    fn new(_ctx: &Context) -> Self {
        Filter
    }

    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn render(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    fn reset(&mut self) {}

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
