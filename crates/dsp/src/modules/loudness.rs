//! The end of a mastered song: a gain and a limiter that nothing gets past.
//!
//! The gain is found beforehand by measuring the whole song (`cubed_mixer::loudness`) and is
//! a setting like the others. So a song is the same every time it plays, and in its export.

use super::kit::db_gain;
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};
use crate::chain_effects::LOOK_AHEAD_MS;
use crate::nodes::effect_kit::{Ramp, CHUNK};
use crate::nodes::{Limiter, LimiterMode};
use crate::traits::{AudioNode, StereoEffect};

const CEILING: usize = 2;
const RELEASE: usize = 4;
const GAIN: usize = 5;

/// How long the gain takes to a new value: it may be 20 dB away.
const GLIDE_SECONDS: f32 = 0.2;

pub struct Loudness {
    /// In dB.
    gain: Ramp,
    glide: u32,
    limiter: Limiter,
    /// It has sounded since it was reset: a new gain may not jump.
    running: bool,
}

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
            ParamSpec::float("most_db", "Limiter max", 0.0, 12.0, 6.0)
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

    fn new(ctx: &Context) -> Self {
        let mut limiter = Limiter::new(ctx.sample_rate, -1.0, 0.1, 120.0, LOOK_AHEAD_MS, true);
        limiter.set_mode(LimiterMode::Finest);
        Loudness {
            gain: Ramp::new(0.0),
            glide: (GLIDE_SECONDS * ctx.sample_rate) as u32,
            limiter,
            running: false,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            CEILING => self.limiter.set_threshold_db(value),
            RELEASE => self.limiter.set_release_ms(value),
            GAIN => {
                let frames = if self.running { self.glide } else { 0 };
                self.gain.set(value, frames);
            }
            _ => {}
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.running = true;
        if self.gain.moving() {
            let mut gains = [0.0; CHUNK];
            for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
                let gains = &mut gains[..left.len()];
                self.gain.fill(gains);
                for ((l, r), gain) in left.iter_mut().zip(right).zip(gains) {
                    let gain = db_gain(*gain);
                    (*l, *r) = (*l * gain, *r * gain);
                }
            }
        } else if self.gain.value() != 0.0 {
            let gain = db_gain(self.gain.value());
            for x in left.iter_mut().chain(right.iter_mut()) {
                *x *= gain;
            }
        }
        self.limiter.process_stereo(left, right);
    }

    fn reduction_db(&self) -> f32 {
        self.limiter.reduction_db()
    }

    fn reset(&mut self) {
        self.gain.snap();
        self.limiter.reset();
        self.running = false;
    }

    fn memory_samples(&self) -> Option<usize> {
        if self.gain.moving() {
            return Some(usize::MAX);
        }
        self.limiter.memory_samples()
    }

    fn skip(&mut self, samples: usize) {
        self.limiter.skip(samples);
    }
}
