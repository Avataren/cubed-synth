//! What stands behind the coupling capacitor of a voice that nobody has heard yet.
//!
//! The oscillators of the instrument never stop, and a capacitor behind the filter takes away
//! what stands still in them before the volume lets anything through. A voice here begins with
//! its note, so it has to know what the capacitor would have taken away by now: with a wrong
//! figure the difference goes through the volume as a thump that lasts a seventh of a second.
//! The mean of the plain waves is not enough. Where oscillator B starts A anew, or moves its
//! pitch or its pulse width, A stays up for another part of the time than its knob says.

use super::super::kit;
use super::circuit::MIXED;
use super::oscillators::Shape;
use super::voice::{Controls, Moving};

/// Parts that a cycle of a wave is looked at in, and a cycle of oscillator B.
const PARTS: usize = 64;

/// The running sums of a wave over its cycle, for either side of the comparator.
struct Sums {
    high: [f32; PARTS + 1],
    low: [f32; PARTS + 1],
}

impl Sums {
    fn new(shape: Shape) -> Sums {
        let (mut high, mut low) = ([0.0; PARTS + 1], [0.0; PARTS + 1]);
        for i in 0..PARTS {
            let phase = (i as f32 + 0.5) / PARTS as f32;
            high[i + 1] = high[i] + shape.at(phase, true) / PARTS as f32;
            low[i + 1] = low[i] + shape.at(phase, false) / PARTS as f32;
        }
        Sums { high, low }
    }

    fn along(sums: &[f32; PARTS + 1], phase: f32) -> f32 {
        let at = phase.clamp(0.0, 1.0) * PARTS as f32;
        let i = (at as usize).min(PARTS - 1);
        sums[i] + (at - i as f32) * (sums[i + 1] - sums[i])
    }

    /// The area under the wave from the start of its cycle, whole cycles and all.
    fn area(&self, phase: f32, width: f32) -> f32 {
        let within = |phase: f32| {
            let up = Sums::along(&self.high, phase.min(width));
            let turned = width.max(0.0).min(phase);
            up + Sums::along(&self.low, phase) - Sums::along(&self.low, turned)
        };
        let whole = phase.floor();
        let rest = within(phase - whole);
        if whole > 0.0 {
            whole * within(1.0) + rest
        } else {
            rest
        }
    }

    fn mean(&self, width: f32) -> f32 {
        self.area(1.0, width)
    }
}

/// The mean of the mix that a capacitor has got used to, and the phase of A, at the moment when
/// B is at `phase`: for a voice at rest, its envelopes at 0, that has been tuned as in `now`
/// for ever. `ratio` is how fast B runs, in cycles of it to a time constant of the capacitor.
/// `volts` is what the bus of the poly mod has for a value of B's.
pub fn stands(
    c: &Controls,
    now: &Moving,
    phase: f32,
    ratio: f32,
    a_over_b: f32,
    volts: impl Fn(f32) -> f32,
) -> (f32, Option<f32>) {
    let bus: [f32; PARTS] = std::array::from_fn(|i| {
        let phase = (i as f32 + 0.5) / PARTS as f32;
        volts(c.bus_b.at(phase, phase < now.width_b))
    });
    let mut values = [0.0; PARTS];
    let mut found = None;
    if c.level_a > 0.0 {
        let sums = Sums::new(c.heard_a);
        let mut at = 0.0;
        for (i, value) in values.iter_mut().enumerate() {
            let width = now.width_a + bus[i] * c.to_width;
            let mean = if c.sync {
                let step = a_over_b * kit::exp2(bus[i] * c.to_pitch) / PARTS as f32;
                let to = at + step;
                let mean = (sums.area(to, width) - sums.area(at, width)) / step.max(1e-6);
                if i == ((phase * PARTS as f32) as usize).min(PARTS - 1) {
                    found = Some((at + step * (phase * PARTS as f32).fract()).fract());
                }
                at = to;
                mean
            } else {
                sums.mean(width)
            };
            *value = c.level_a * mean;
        }
    }
    if c.level_b > 0.0 {
        let sums = Sums::new(c.heard_b);
        let mut last = 0.0;
        for (i, value) in values.iter_mut().enumerate() {
            let to = sums.area((i + 1) as f32 / PARTS as f32, now.width_b);
            *value += c.level_b * (to - last) * PARTS as f32;
            last = to;
        }
    }
    // One time round from here to here, after which the capacitor has to be where it was.
    let keeps = (-1.0 / (ratio.max(1e-6) as f64 * PARTS as f64)).exp();
    let first = (phase * PARTS as f32) as usize;
    let mut held = 0.0;
    for i in 0..PARTS {
        held = held * keeps + values[(first + i) % PARTS] as f64 * (1.0 - keeps);
    }
    let held = held / (1.0 - keeps.powi(PARTS as i32));
    (MIXED * held as f32, found)
}
