//! A de-esser: the highs of a voice are turned down while an s is louder in them than the rest.
//!
//! Not built yet: the sound goes through as it is.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

pub struct DeEsser;

impl EffectModule for DeEsser {
    const SPEC: NodeSpec = NodeSpec::module(
        "de_esser",
        "De-esser",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("freq", "Above", 2_000.0, 12_000.0, 5_500.0)
                .unit("Hz")
                .log()
                .glides(),
            // The s against the whole.
            ParamSpec::float("threshold_db", "Threshold", -30.0, 0.0, -10.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("range_db", "Range", 0.0, 18.0, 8.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("release_ms", "Release", 10.0, 300.0, 50.0)
                .unit("ms")
                .log()
                .glides(),
        ],
    );

    fn new(_ctx: &Context) -> Self {
        DeEsser
    }

    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn render(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    fn reset(&mut self) {}

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
