//! Twice the sample rate for the nonlinear parts of the built-in nodes, two
//! channels at once: the kit's [`Oversample2`](crate::modules::kit::Oversample2),
//! the same filter, with its two branches times two channels in one vector.

use crate::modules::kit::{self, HALFBAND_COEFS};
use cubed_simd::f32x4;

/// The all-passes of one branch.
const STEPS: usize = HALFBAND_COEFS / 2;

#[derive(Clone, Copy)]
struct Halfband {
    x: [f32x4; STEPS],
    y: [f32x4; STEPS],
}

impl Halfband {
    const EMPTY: Halfband = Halfband {
        x: [f32x4::from_array([0.0; 4]); STEPS],
        y: [f32x4::from_array([0.0; 4]); STEPS],
    };

    /// One sample through the branches: left even, left odd, right even, right odd.
    #[inline(always)]
    fn step(&mut self, coefs: &[f32x4; STEPS], mut a: f32x4) -> f32x4 {
        for k in 0..STEPS {
            let out = (a - self.y[k]) * coefs[k] + self.x[k];
            self.x[k] = a;
            self.y[k] = out;
            a = out;
        }
        a
    }

    /// Without what has died away to a denormal, or is no number: once a block.
    fn flushed(mut self) -> Halfband {
        for held in self.x.iter_mut().chain(&mut self.y) {
            let mut lanes = held.to_array();
            kit::flush(&mut lanes);
            *held = f32x4::from_array(lanes);
        }
        self
    }
}

/// See the module. Both ways leave sound below 0.44 of the lower rate as it is
/// and hold it back by a few samples.
#[derive(Clone)]
pub(crate) struct StereoOversample2 {
    coefs: [f32x4; STEPS],
    up: Halfband,
    down: Halfband,
}

impl StereoOversample2 {
    /// Works out the filter, which takes a while: not for the audio thread.
    pub fn new() -> StereoOversample2 {
        let c = kit::halfband_coefs(kit::HALFBAND_TRANSITION).map(|c| c as f32);
        StereoOversample2 {
            coefs: std::array::from_fn(|k| {
                let (even, odd) = (c[2 * k], c[2 * k + 1]);
                f32x4::from_array([even, odd, even, odd])
            }),
            up: Halfband::EMPTY,
            down: Halfband::EMPTY,
        }
    }

    /// Doubles the rate of a block. `wide` gets four numbers a frame: left, the left
    /// half a sample later, right, the right after it.
    pub fn up(&mut self, left: &[f32], right: &[f32], wide: &mut [f32]) {
        let coefs = self.coefs;
        let mut state = self.up;
        for ((l, r), w) in left.iter().zip(right).zip(wide.chunks_exact_mut(4)) {
            let out = state.step(&coefs, f32x4::from_array([*l, *l, *r, *r]));
            w.copy_from_slice(&out.to_array());
        }
        self.up = state.flushed();
    }

    /// Halves it again.
    pub fn down(&mut self, wide: &[f32], left: &mut [f32], right: &mut [f32]) {
        let coefs = self.coefs;
        let mut state = self.down;
        for ((l, r), w) in left.iter_mut().zip(right).zip(wide.chunks_exact(4)) {
            let out = state.step(&coefs, f32x4::from_array([w[1], w[0], w[3], w[2]]));
            let [l0, l1, r0, r1] = out.to_array();
            *l = 0.5 * (l0 + l1);
            *r = 0.5 * (r0 + r1);
        }
        self.down = state.flushed();
    }

    pub fn reset(&mut self) {
        (self.up, self.down) = (Halfband::EMPTY, Halfband::EMPTY);
    }
}
