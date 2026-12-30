//! Three compressors, for the lows, the middle and the highs of a whole song.
//!
//! Not built yet: the sound goes through as it is.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

pub struct Bands;

impl EffectModule for Bands {
    const SPEC: NodeSpec = NodeSpec::module(
        "bands",
        "Bands",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("low_hz", "Low to", 60.0, 500.0, 160.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("high_hz", "High from", 1_500.0, 10_000.0, 3_500.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("low_threshold", "Low threshold", -60.0, 0.0, -16.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid_threshold", "Middle threshold", -60.0, 0.0, -18.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("high_threshold", "High threshold", -60.0, 0.0, -28.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("low_gain", "Low gain", -9.0, 9.0, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid_gain", "Middle gain", -9.0, 9.0, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("high_gain", "High gain", -9.0, 9.0, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("ratio", "Ratio", 1.0, 10.0, 2.0)
                .log()
                .glides(),
            ParamSpec::float("attack_ms", "Attack", 0.5, 100.0, 15.0)
                .unit("ms")
                .log()
                .glides(),
            ParamSpec::float("release_ms", "Release", 20.0, 1_000.0, 150.0)
                .unit("ms")
                .log()
                .glides(),
        ],
    );

    fn new(_ctx: &Context) -> Self {
        Bands
    }

    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn render(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    fn reset(&mut self) {}

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
