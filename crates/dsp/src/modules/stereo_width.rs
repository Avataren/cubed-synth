//! Stereo width by mid and side, with the bass kept in the middle.

use super::kit::{one_pole, Glide};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const WIDTH: usize = 1;
const BASS_MONO: usize = 2;

pub struct StereoWidth {
    sample_rate: f32,
    width: Glide,
    /// The side signal's high-pass, two poles.
    coef: f32,
    low: [f32; 2],
}

impl EffectModule for StereoWidth {
    const SPEC: NodeSpec = NodeSpec::module(
        "stereo_width",
        "Stereo width",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("width", "Width", 0.0, 2.0, 1.0),
            ParamSpec::float("bassMono", "Mono below", 0.0, 500.0, 0.0).unit("Hz"),
        ],
    );

    fn new(ctx: &Context) -> Self {
        StereoWidth {
            sample_rate: ctx.sample_rate,
            width: Glide::new(1.0, 0.01, ctx.sample_rate),
            coef: 0.0,
            low: [0.0; 2],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            WIDTH => self.width.set(value),
            BASS_MONO => self.coef = one_pole(value, self.sample_rate),
            _ => {}
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right) {
            let mid = 0.5 * (*l + *r);
            let mut side = 0.5 * (*l - *r);
            for low in &mut self.low {
                *low += self.coef * (side - *low);
                side -= *low;
            }
            side *= self.width.next();
            *l = mid + side;
            *r = mid - side;
        }
        super::kit::flush(&mut self.low);
    }

    fn reset(&mut self) {
        self.low = [0.0; 2];
        self.width.snap();
    }

    fn memory_samples(&self) -> Option<usize> {
        Some(1)
    }
}
