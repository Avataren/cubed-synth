//! The end of a mastered song: a gain and a limiter that nothing gets past.
//!
//! Not built yet: the sound goes through as it is.

use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

pub struct Loudness;

impl EffectModule for Loudness {
    const SPEC: NodeSpec = NodeSpec::module(
        "loudness",
        "Loudness",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            // What the gain was found for. The sound does not use this.
            ParamSpec::float("target_lufs", "Loudness", -24.0, -6.0, -14.0)
                .unit("LUFS")
                .glides(),
            ParamSpec::float("ceiling_db", "Ceiling", -6.0, 0.0, -1.0)
                .unit("dB")
                .glides(),
            // The most the limiter may take when the gain is looked for; not used by the sound.
            ParamSpec::float("most_db", "At most", 0.0, 12.0, 6.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("release_ms", "Release", 20.0, 500.0, 120.0)
                .unit("ms")
                .log()
                .glides(),
            // Found by measuring the song, and saved with it.
            ParamSpec::float("gain_db", "Gain", -40.0, 40.0, 0.0)
                .unit("dB")
                .glides(),
        ],
    );

    fn new(_ctx: &Context) -> Self {
        Loudness
    }

    fn set_param(&mut self, _index: usize, _value: f32) {}

    fn render(&mut self, _left: &mut [f32], _right: &mut [f32]) {}

    fn reset(&mut self) {}

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
