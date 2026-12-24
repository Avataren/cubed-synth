/// How long each of the two filters a moved macro goes through takes: for a step of a
/// controller, and for a jump over a good part of the range (a switch, a mute), which
/// is to be there at once.
const STEP_SECONDS: f64 = 0.008;
const JUMP_SECONDS: f64 = 0.0015;
/// A move this far or less is a step.
const STEP: f64 = 0.1;
/// Nearer than this a macro is where it was put.
const ARRIVED: f64 = 1e-5;

/// A macro on its way to where a knob or a controller put it.
///
/// They come in steps: a MIDI controller's are 1/127, some 10 to 20 ms apart. A line
/// from one to the next within a block still sounds like a staircase, so a move goes
/// through two one-pole filters, which rounds both ends of every step.
#[derive(Clone, Copy, Debug, Default)]
pub struct MacroSmoother {
    // In f32 the last steps would be rounded away before it arrives.
    first: f64,
    value: f64,
    target: f32,
    seconds: f64,
}

impl MacroSmoother {
    pub fn at(value: f32) -> Self {
        Self {
            first: value as f64,
            value: value as f64,
            target: value,
            seconds: STEP_SECONDS,
        }
    }

    /// Whether it is at `target`, where a lane is that value throughout.
    pub fn has_arrived(&self, target: f32) -> bool {
        self.value == target as f64 && self.first == target as f64
    }

    /// Writes the next samples of the way to `target` into `lane`.
    pub fn run(&mut self, target: f32, sample_rate: f32, lane: &mut [f32]) {
        let to = target as f64;
        if target != self.target {
            self.target = target;
            let far = (to - self.value).abs().max(STEP) / STEP;
            self.seconds = (STEP_SECONDS / far).max(JUMP_SECONDS);
        }
        // The first terms of 1 - e^(-x), for a step that is short in any case.
        let x = 1.0 / (self.seconds * sample_rate as f64);
        let step = (x - 0.5 * x * x).clamp(0.0, 1.0);
        for slot in lane {
            self.first += (to - self.first) * step;
            self.value += (self.first - self.value) * step;
            *slot = self.value as f32;
        }
        if (self.first - to).abs() < ARRIVED && (self.value - to).abs() < ARRIVED {
            *self = Self::at(target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far the lane bends from one sample to the next, at most, and the samples it
    /// takes to arrive.
    fn travel(from: f32, to: f32) -> (f32, usize) {
        let mut smoother = MacroSmoother::at(from);
        let mut lane = [0.0f32; 128];
        let (mut last, mut last_slope) = (from, 0.0f32);
        let (mut bend, mut taken) = (0.0f32, 0);
        while !smoother.has_arrived(to) {
            smoother.run(to, 48_000.0, &mut lane);
            for x in lane {
                let slope = x - last;
                assert!(slope >= -1e-7 && x <= to + 1e-6, "an overshoot");
                bend = bend.max((slope - last_slope).abs());
                (last, last_slope) = (x, slope);
            }
            taken += lane.len();
            assert!(taken < 48_000, "it never arrives");
        }
        (bend, taken)
    }

    #[test]
    fn a_step_is_rounded_and_a_jump_is_there_at_once() {
        // A line over a block would bend by 1/127/128 = 6e-5 at both ends.
        let (bend, taken) = travel(0.5, 0.5 + 1.0 / 127.0);
        assert!(bend < 1e-6, "bends by {bend}");
        assert!(taken < 7_200, "{taken} samples");
        let (_, taken) = travel(0.0, 1.0);
        assert!(taken < 1_200, "{taken} samples");
    }
}
