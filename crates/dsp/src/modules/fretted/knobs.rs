//! Settings that move while a note sounds, looked at every [`TICK`](super::line::TICK) frames:
//! hands are not faster, and what lies between goes in straight lines.

use crate::catalog::{Curve, ParamSpec};
use crate::graph::ModulationType;
use crate::modules::kit::{exp2, time_coef};
use crate::traits::{Inputs, PortId};

/// One setting, smoothed, moved by what its input brings: on its position in the range, as
/// everywhere (see [`Lane`](crate::modules::kit::Lane)).
pub struct Knob {
    param: &'static ParamSpec,
    /// The position wanted and the position now.
    target: f32,
    current: f32,
    primed: bool,
    follow: f32,
    octaves: f32,
    /// The value at a position worked out before.
    known: (f32, f32),
}

impl Knob {
    pub fn new(param: &'static ParamSpec, ticks: f32) -> Knob {
        let at = param.position(param.default as f32);
        Knob {
            param,
            target: at,
            current: at,
            primed: false,
            follow: time_coef(0.005, ticks),
            octaves: (param.max / param.min).log2() as f32,
            known: (at, param.default as f32),
        }
    }

    pub fn set(&mut self, value: f32) {
        self.target = self.param.position(value);
        if !self.primed {
            self.current = self.target;
        }
    }

    /// Jumps to the setting, as do the ones that come before the next look.
    pub fn snap(&mut self) {
        self.current = self.target;
        self.primed = false;
    }

    /// One look further on.
    pub fn step(&mut self) {
        self.primed = true;
        let far = self.target - self.current;
        self.current = if far.abs() < 1e-4 {
            self.target
        } else {
            self.current + self.follow * far
        };
    }

    /// The value at `frame` of the block.
    pub fn at(&mut self, inputs: &Inputs<'_>, frame: usize) -> f32 {
        let port = self.param.modulated_by;
        let at = port.map_or(self.current, |port| {
            moved(self.current, inputs, port, frame)
        });
        if at != self.known.0 {
            let (min, max) = (self.param.min as f32, self.param.max as f32);
            let value = match self.param.curve {
                Curve::Linear => min + at * (max - min),
                Curve::Log => min * exp2(at * self.octaves),
            };
            self.known = (at, value);
        }
        self.known.1
    }
}

/// A position with what comes in at `port`: `(setting + add) * mul`, the engine's rule.
fn moved(at: f32, inputs: &Inputs<'_>, port: PortId, frame: usize) -> f32 {
    let (mut add, mut mul) = (0.0, 1.0);
    for source in inputs.get(&port).unwrap_or(&[]) {
        let x = source.buffer.get(frame).copied().unwrap_or(0.0);
        let x = source.transformation.apply(x) * source.amount;
        match source.mod_type {
            ModulationType::Additive => add += x,
            ModulationType::VCA => mul *= x,
            ModulationType::Bipolar => mul *= 1.0 + x,
        }
    }
    // `max` first: a NaN becomes 0.
    ((at + add) * mul).max(0.0).min(1.0)
}
