use crate::traits::{Inputs, Outputs};
use once_cell::sync::Lazy;
use rustc_hash::FxHashMap;
use std::any::Any;

use crate::traits::{AudioNode, PortId};

/// `mode`: a one-pole towards the new pitch in hertz, as patches have always had it:
/// up takes half as long as down, and the last few cents take five times the time.
pub const GLIDE_CLASSIC: u8 = 0;
/// `mode`: a straight line in cents that arrives after the time that is set, however
/// far it goes.
pub const GLIDE_FIXED_TIME: u8 = 1;
/// `mode`: a straight line in cents that takes the time that is set per octave.
pub const GLIDE_FIXED_RATE: u8 = 2;

/// A step in the pitch by more than this ratio (30 cents) from one sample to the next
/// is a new note; a bend or a vibrato on the way in moves by less, and passes as it is.
const NEW_NOTE: f32 = 0.0175;

pub struct Glide {
    sample_rate: f32,
    glide_time: f32,
    alpha: f32,
    current: f32,
    active: bool,
    last_gate_value: f32,
    initialized: bool,
    /// [`GLIDE_CLASSIC`], [`GLIDE_FIXED_TIME`] or [`GLIDE_FIXED_RATE`].
    mode: u8,
    /// Only a note played while the last one is held glides.
    legato: bool,
    /// The straight glides: the pitch at the input last, and how far the output is
    /// from it, as so many samples of so many octaves each.
    last_input: f32,
    samples_left: u32,
    octaves_per_sample: f64,
}

static PORT_MAP: Lazy<FxHashMap<PortId, bool>> = Lazy::new(|| {
    [
        (PortId::AudioInput0, false),
        (PortId::CombinedGate, false),
        (PortId::AudioOutput0, true),
    ]
    .into_iter()
    .collect()
});

impl Glide {
    pub fn new(sample_rate: f32, glide_time: f32) -> Self {
        let sample_rate = sample_rate.max(1.0);
        let glide_time = glide_time.max(0.0);

        let alpha = Self::time_to_alpha(sample_rate, glide_time);

        Self {
            sample_rate,
            glide_time,
            alpha,
            current: 0.0,
            active: true,
            last_gate_value: 0.0,
            initialized: false,
            mode: GLIDE_CLASSIC,
            legato: true,
            last_input: 0.0,
            samples_left: 0,
            octaves_per_sample: 0.0,
        }
    }

    /// Whether it is on and takes any time.
    pub fn slides(&self) -> bool {
        self.active && self.glide_time > 0.0
    }

    fn time_to_alpha(sample_rate: f32, time_sec: f32) -> f32 {
        if time_sec <= 0.0 {
            1.0
        } else {
            let tau_samples = (time_sec * sample_rate).max(1.0);
            1.0 - (-1.0 / tau_samples).exp()
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate.max(1.0);
        self.alpha = Self::time_to_alpha(self.sample_rate, self.glide_time);
    }

    pub fn set_time(&mut self, glide_time: f32) {
        self.glide_time = glide_time.max(0.0);
        self.alpha = Self::time_to_alpha(self.sample_rate, self.glide_time);
    }

    /// How it glides (see the constants), and whether only a note played while the
    /// last one is held does.
    pub fn set_mode(&mut self, mode: u8, legato: bool) {
        self.legato = legato;
        if (mode == GLIDE_CLASSIC) != (self.mode == GLIDE_CLASSIC) {
            self.samples_left = 0;
        }
        self.mode = mode;
    }

    /// The straight glides. The input passes with everything that moves it (a bend, a
    /// vibrato); a new note adds the way back to the last one's pitch on top, which
    /// then goes to nothing.
    fn process_straight(&mut self, input: &[f32], gate: Option<&[f32]>, output: &mut [f32]) {
        let n = input.len().min(output.len());
        let (input, output) = (&input[..n], &mut output[..n]);
        let Some((&first, &last)) = input.first().zip(input.last()) else {
            return;
        };
        if !self.initialized {
            self.last_input = first;
            self.samples_left = 0;
            self.initialized = true;
        }
        let is_step = |from: f32, to: f32| (to - from).abs() > from * NEW_NOTE;
        let steps = input
            .windows(2)
            .fold(is_step(self.last_input, first), |any, w| {
                any | is_step(w[0], w[1])
            });
        // The gate's edges matter only to a glide that they cut short.
        let edges = self.legato && (steps || self.samples_left > 0);
        if !steps && !edges {
            self.run_straight(input, output);
        } else {
            let mut start = 0;
            let mut from = self.last_input;
            let mut open = self.last_gate_value > 0.5;
            for i in 0..n {
                let to = input[i];
                let held = open;
                open = gate.is_none_or(|g| g.get(i).is_some_and(|g| *g > 0.5));
                let detached = self.legato && !held;
                if (detached && open && self.samples_left > 0) || is_step(from, to) {
                    self.run_straight(&input[start..i], &mut output[start..i]);
                    start = i;
                    if detached {
                        self.samples_left = 0;
                    } else {
                        self.start_from(from, to);
                    }
                }
                from = to;
            }
            self.run_straight(&input[start..], &mut output[start..]);
        }
        self.last_input = last;
        self.current = output[n - 1];
        self.last_gate_value = match gate {
            Some(gate) => gate.last().copied().unwrap_or(0.0),
            None => 1.0,
        };
    }

    /// A note begins: from where the output is, seen from the new pitch.
    fn start_from(&mut self, from: f32, to: f32) {
        let interval = (from as f64 / to as f64).log2();
        let octaves = self.octaves_per_sample * self.samples_left as f64 + interval;
        let way = match self.mode {
            GLIDE_FIXED_RATE => octaves.abs(),
            _ => 1.0,
        };
        let samples = (self.glide_time as f64 * self.sample_rate as f64 * way).round();
        // False for a pitch of 0 or no number, too.
        if samples >= 1.0 && octaves.is_finite() {
            self.samples_left = samples.min(u32::MAX as f64) as u32;
            self.octaves_per_sample = octaves / self.samples_left as f64;
        } else {
            self.samples_left = 0;
        }
    }

    /// A run of samples in which no note begins.
    fn run_straight(&mut self, input: &[f32], output: &mut [f32]) {
        let moving = input.len().min(self.samples_left as usize);
        if moving > 0 {
            // The ratio falls by the same factor every sample; from the distance
            // again in every run, so nothing adds up.
            let mut ratio = (self.octaves_per_sample * self.samples_left as f64).exp2();
            let factor = (-self.octaves_per_sample).exp2();
            for (out, hz) in output.iter_mut().zip(input).take(moving) {
                *out = (*hz as f64 * ratio) as f32;
                ratio *= factor;
            }
            self.samples_left -= moving as u32;
        }
        output[moving..].copy_from_slice(&input[moving..]);
    }

    #[inline]
    fn next_value(&mut self, target: f32) -> f32 {
        let delta = target - self.current;
        self.current += self.alpha * delta;
        self.current
    }
}

impl AudioNode for Glide {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        PORT_MAP.clone()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        let input = inputs
            .get(&PortId::AudioInput0)
            .and_then(|sources| sources.first())
            .map(|src| &src.buffer[..buffer_size])
            .unwrap_or(&[][..]);

        let output = match outputs.get_mut(&PortId::AudioOutput0) {
            Some(buf) => buf,
            None => return,
        };

        if !self.active {
            // Bypass: copy input through unchanged
            let len = input.len().min(buffer_size);
            output[..len].copy_from_slice(&input[..len]);
            if len < buffer_size {
                output[len..buffer_size].fill(self.current);
            }
            return;
        }

        // Optional gate input (CombinedGate) - used to disable glide when gate is off
        // and to avoid sliding after note releases.
        let gate_buffer = inputs
            .get(&PortId::CombinedGate)
            .and_then(|sources| sources.first())
            .map(|src| &src.buffer[..buffer_size]);

        if input.is_empty() {
            output[..buffer_size].fill(self.current);
            if let Some(gates) = gate_buffer {
                if !gates.is_empty() {
                    self.last_gate_value = *gates.last().unwrap_or(&self.last_gate_value);
                }
            }
            return;
        }

        if self.mode != GLIDE_CLASSIC {
            let len = input.len().min(buffer_size);
            self.process_straight(input, gate_buffer, &mut output[..len]);
            output[len..buffer_size].fill(self.current);
            return;
        }
        self.last_input = input[input.len() - 1];

        // Notes that glide whether or not the last one is held do not need the gate.
        let gate_buffer = gate_buffer.filter(|_| self.legato);
        let gate_present = gate_buffer.is_some();
        let gate_now = gate_buffer.and_then(|g| g.first()).copied().unwrap_or(1.0);
        let gate_last_sample = gate_buffer
            .and_then(|g| g.last())
            .copied()
            .unwrap_or(gate_now);
        let was_open = if gate_present {
            self.last_gate_value > 0.5
        } else {
            true
        };
        let is_open = if gate_present { gate_now > 0.5 } else { true };

        // If the gate is closed, bypass glide and latch to the current input.
        if !is_open {
            let len = input.len().min(buffer_size);
            output[..len].copy_from_slice(&input[..len]);
            if len > 0 {
                self.current = input[len - 1];
                self.initialized = true;
            }
            if len < buffer_size {
                output[len..buffer_size].fill(self.current);
            }
            self.last_gate_value = if gate_present { gate_last_sample } else { 1.0 };
            return;
        }

        // On first activation or after a gate-off period, snap to the input
        // so portamento only engages while the gate stays high.
        if !was_open || !self.initialized {
            let len = input.len().min(buffer_size);
            output[..len].copy_from_slice(&input[..len]);
            if len > 0 {
                self.current = input[len - 1];
                self.initialized = true;
            }
            if len < buffer_size {
                output[len..buffer_size].fill(self.current);
            }
            self.last_gate_value = if gate_present { gate_last_sample } else { 1.0 };
            return;
        }

        let len = input.len().min(buffer_size);
        for i in 0..len {
            output[i] = self.next_value(input[i]);
        }
        // A pitch that is no number would stay in the one-pole: start over after it.
        self.initialized = self.current.is_finite();
        if len < buffer_size {
            output[len..buffer_size].fill(self.current);
        }
        self.last_gate_value = if gate_present { gate_last_sample } else { 1.0 };
    }

    fn reset(&mut self) {
        self.current = 0.0;
        self.last_gate_value = 0.0;
        self.initialized = false;
        self.samples_left = 0;
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_active(&self) -> bool {
        true
    }

    fn set_active(&mut self, active: bool) {
        self.active = active;
        if !active {
            self.reset();
        }
    }

    fn name(&self) -> &'static str {
        "Glide"
    }

    fn node_type(&self) -> &str {
        "glide"
    }

    fn should_process(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ModulationSource;
    use crate::graph::{ModulationTransformation, ModulationType};
    use crate::PortMap;

    #[test]
    fn glide_zero_time_is_passthrough() {
        let sample_rate = 48_000.0;
        let mut node = Glide::new(sample_rate, 0.0);
        const BUFFER_SIZE: usize = 16;

        let input: Vec<f32> = (0..BUFFER_SIZE).map(|i| i as f32).collect();

        let mut inputs: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs.insert(
            PortId::AudioInput0,
            vec![ModulationSource {
                buffer: &input,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        inputs.insert(
            PortId::CombinedGate,
            vec![ModulationSource {
                buffer: &[1.0; BUFFER_SIZE],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );

        let mut out_buf = vec![0.0; BUFFER_SIZE];
        let mut outputs: Outputs<'_> = Outputs::default();
        outputs.insert(PortId::AudioOutput0, &mut out_buf[..]);

        node.process(&inputs.as_inputs(), &mut outputs, BUFFER_SIZE);

        assert_eq!(out_buf, input);
    }

    #[test]
    fn glide_smooths_step_input() {
        let sample_rate = 10.0;
        let glide_time = 0.5;
        let mut node = Glide::new(sample_rate, glide_time);
        const BUFFER_SIZE: usize = 8;

        let input = vec![1.0; BUFFER_SIZE];

        let mut inputs: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs.insert(
            PortId::AudioInput0,
            vec![ModulationSource {
                buffer: &input,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        inputs.insert(
            PortId::CombinedGate,
            vec![ModulationSource {
                buffer: &[1.0; BUFFER_SIZE],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );

        let mut out_buf = vec![0.0; BUFFER_SIZE];
        let mut outputs: Outputs<'_> = Outputs::default();
        outputs.insert(PortId::AudioOutput0, &mut out_buf[..]);

        let mut gate_off_buf = [0.0; BUFFER_SIZE];
        let mut gate_off_outputs: Outputs<'_> = Outputs::default();
        gate_off_outputs.insert(PortId::AudioOutput0, &mut gate_off_buf[..]);
        node.process(&inputs.as_inputs(), &mut gate_off_outputs, BUFFER_SIZE);

        node.process(&inputs.as_inputs(), &mut outputs, BUFFER_SIZE);

        assert_eq!(out_buf, input);
    }

    #[test]
    fn glide_stops_sliding_when_gate_is_off() {
        let sample_rate = 10.0;
        let mut node = Glide::new(sample_rate, 0.5);
        const BUFFER_SIZE: usize = 4;

        // Block 1: initialize with gate on and steady input
        let mut inputs: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs.insert(
            PortId::AudioInput0,
            vec![ModulationSource {
                buffer: &[1.0; BUFFER_SIZE],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        inputs.insert(
            PortId::CombinedGate,
            vec![ModulationSource {
                buffer: &[1.0; BUFFER_SIZE],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        let mut out_buf = [0.0; BUFFER_SIZE];
        let mut outputs: Outputs<'_> = Outputs::default();
        outputs.insert(PortId::AudioOutput0, &mut out_buf[..]);
        node.process(&inputs.as_inputs(), &mut outputs, BUFFER_SIZE);

        // Block 2: gate still on, target drops to 0 -> should glide (not jump)
        let mut inputs2: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs2.insert(
            PortId::AudioInput0,
            vec![ModulationSource {
                buffer: &[0.0; BUFFER_SIZE],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        inputs2.insert(
            PortId::CombinedGate,
            vec![ModulationSource {
                buffer: &[1.0; BUFFER_SIZE],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        let mut out_buf2 = [0.0; BUFFER_SIZE];
        let mut outputs2: Outputs<'_> = Outputs::default();
        outputs2.insert(PortId::AudioOutput0, &mut out_buf2[..]);
        node.process(&inputs2.as_inputs(), &mut outputs2, BUFFER_SIZE);
        assert!(out_buf2[0] < 1.0 && out_buf2[0] > 0.0);

        // Block 3: gate off, new target 0.5 should be passed through without glide
        let mut inputs3: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs3.insert(
            PortId::AudioInput0,
            vec![ModulationSource {
                buffer: &[0.5; BUFFER_SIZE],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        inputs3.insert(
            PortId::CombinedGate,
            vec![ModulationSource {
                buffer: &[0.0; BUFFER_SIZE],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        let mut out_buf3 = vec![0.0; BUFFER_SIZE];
        let mut outputs3: Outputs<'_> = Outputs::default();
        outputs3.insert(PortId::AudioOutput0, &mut out_buf3[..]);
        node.process(&inputs3.as_inputs(), &mut outputs3, BUFFER_SIZE);

        for sample in out_buf3 {
            assert!((sample - 0.5).abs() < 1e-6);
        }
    }
}
