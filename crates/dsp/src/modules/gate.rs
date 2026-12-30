//! A gate: what is quieter than the threshold is turned down.
//!
//! Not built yet: the sound goes through as it is.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

pub struct Gate;

impl EffectModule for Gate {
    const SPEC: NodeSpec = NodeSpec::module(
        "gate",
        "Gate",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("threshold_db", "Threshold", -80.0, 0.0, -38.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("ratio", "Ratio", 1.0, 20.0, 3.0)
                .log()
                .glides(),
            ParamSpec::float("range_db", "Range", 0.0, 80.0, 24.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("attack_ms", "Attack", 0.1, 50.0, 1.0)
                .unit("ms")
                .log()
                .glides(),
            ParamSpec::float("hold_ms", "Hold", 0.0, 500.0, 40.0)
                .unit("ms")
                .glides(),
            ParamSpec::float("release_ms", "Release", 5.0, 2_000.0, 120.0)
                .unit("ms")
                .log()
                .glides(),
            // What it hears: everything, or only what is between these two (off at the ends).
            ParamSpec::float("key_low_hz", "Hears above", 20.0, 1_000.0, 20.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("key_high_hz", "Hears below", 60.0, 20_000.0, 20_000.0)
                .unit("Hz")
                .log()
                .glides(),
        ],
    );

    fn new(_ctx: &Context) -> Self {
        Gate
    }

    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn render(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    fn reset(&mut self) {}

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
