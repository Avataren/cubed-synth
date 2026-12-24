use crate::traits::{Inputs, Outputs};
use std::any::Any;

use rustc_hash::FxHashMap;

use super::{copy_input, BlockGlide};
use crate::traits::{AudioNode, PortId, StereoEffect};

/// An input below this (-106 dBFS) for a whole block is silence.
const QUIET: f32 = 5e-6;
/// The frames of silence after which the classic quantiser is shut.
const SHUT_AFTER: usize = 1024;

/// Simple stereo bitcrusher with sample-rate reduction.
pub struct Bitcrusher {
    enabled: bool,
    bits: u8,
    downsample_factor: usize,
    mix: BlockGlide,
    centered: bool,
    held_left: f32,
    held_right: f32,
    sample_hold_phase: usize,
    /// How far the crushed sound is let through: 0 once it has been silent a while.
    open: BlockGlide,
    quiet_for: usize,
}

impl Bitcrusher {
    pub fn new(bits: u8, downsample_factor: usize, mix: f32) -> Self {
        let mut crusher = Self {
            enabled: true,
            bits: 0,
            downsample_factor: 1,
            mix: BlockGlide::new(0.5),
            centered: false,
            held_left: 0.0,
            held_right: 0.0,
            sample_hold_phase: 0,
            open: BlockGlide::new(1.0),
            quiet_for: 0,
        };
        crusher.set_bits(bits);
        crusher.set_downsample_factor(downsample_factor);
        crusher.set_mix(mix);
        crusher
    }

    pub fn set_bits(&mut self, bits: u8) {
        // Clamp to a sane range to avoid overflow and NaNs in step calculation.
        let clamped = bits.clamp(1, 24);
        self.bits = clamped;
    }

    pub fn set_downsample_factor(&mut self, factor: usize) {
        self.downsample_factor = factor.clamp(1, 1024);
    }

    pub fn set_mix(&mut self, mix: f32) {
        if !mix.is_nan() {
            self.mix.set(mix.clamp(0.0, 1.0));
        }
    }

    /// Puts a step of the quantiser at zero: a quiet sound falls silent instead of
    /// buzzing one step high, the two halves of a wave are crushed alike, and
    /// nothing is added to silence. Patches from before there was a choice have no
    /// step at zero.
    pub fn set_centered(&mut self, centered: bool) {
        self.centered = centered;
    }

    fn quantize(sample: f32, step: f32) -> f32 {
        // Map [-1, 1] into quantized steps then return to [-1, 1]
        let normalized = ((sample + 1.0) / step).round();
        let quantized = normalized * step - 1.0;
        quantized.clamp(-1.0, 1.0)
    }

    /// `per_step` steps from 0 to 1.
    #[inline(always)]
    fn quantize_centered(sample: f32, per_step: f32) -> f32 {
        /// Adding it to a number under 2^22 rounds that to a whole one.
        const ROUND: f32 = 12_582_912.0;
        let sample = sample.max(-1.0).min(1.0);
        ((sample * per_step + ROUND) - ROUND) / per_step
    }

    /// Crushes a block with `crush`; `open` is how much of the crushed sound is let
    /// through, a start and a step per frame.
    #[inline(always)]
    fn run(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        open: (f32, f32),
        crush: impl Fn(f32) -> f32,
    ) {
        let factor = self.downsample_factor;
        let (mix, mix_step) = self.mix.next(left.len());
        let steady = mix_step == 0.0 && open == (1.0, 0.0);
        let mut phase = self.sample_hold_phase % factor;
        for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            if phase == 0 {
                self.held_left = crush(*l);
                self.held_right = crush(*r);
            }
            let (mix, wet) = if steady {
                (mix, mix)
            } else {
                let at = |(from, step): (f32, f32)| from + step * (i + 1) as f32;
                let mix = at((mix, mix_step));
                (mix, mix * at(open))
            };
            *l = *l * (1.0 - mix) + self.held_left * wet;
            *r = *r * (1.0 - mix) + self.held_right * wet;

            phase += 1;
            if phase >= factor {
                phase = 0;
            }
        }
        self.sample_hold_phase = phase;
    }
}

impl StereoEffect for Bitcrusher {
    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.centered {
            // From 22 bits on the steps are finer than what an f32 near 1 can tell.
            let per_step = (1u32 << (self.bits.clamp(1, 22) - 1)) as f32;
            self.run(left, right, (1.0, 0.0), |x| {
                Self::quantize_centered(x, per_step)
            });
            return;
        }
        let levels = (1u32 << self.bits.clamp(1, 24)) as f32;
        let step = 2.0 / (levels - 1.0);

        // This quantiser has no step at zero: silence would leave it as a constant,
        // and the end of a tail as a square wave one step high, for good. So a while of
        // silence shuts it, over a block, and sound opens it at once.
        let quiet = left.iter().chain(right.iter()).all(|s| s.abs() < QUIET);
        let shut = quiet && self.quiet_for >= SHUT_AFTER;
        self.quiet_for = if quiet {
            self.quiet_for.saturating_add(left.len())
        } else {
            0
        };
        self.open.set(if shut { 0.0 } else { 1.0 });
        let open = self.open.next(left.len());
        let open = if shut { open } else { (1.0, 0.0) };
        self.run(left, right, open, |x| Self::quantize(x, step));
    }

    fn memory_samples(&self) -> Option<usize> {
        // The sample that is held, and the time until silence shuts the quantiser.
        Some(self.downsample_factor + if self.centered { 0 } else { SHUT_AFTER })
    }

    fn skip(&mut self, samples: usize) {
        self.sample_hold_phase = (self.sample_hold_phase + samples) % self.downsample_factor;
    }
}

impl AudioNode for Bitcrusher {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        let mut ports = FxHashMap::default();
        ports.insert(PortId::AudioInput0, false);
        ports.insert(PortId::AudioInput1, false);
        ports.insert(PortId::AudioOutput0, true);
        ports.insert(PortId::AudioOutput1, true);
        ports
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        let left_in = inputs.get(&PortId::AudioInput0).unwrap()[0].buffer;
        let right_in = inputs.get(&PortId::AudioInput1).unwrap()[0].buffer;

        let outs = outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let [Some(out_left), Some(out_right)] = outs else {
            panic!("Missing stereo output buffers for Bitcrusher");
        };
        let out_left = &mut out_left[..buffer_size];
        let out_right = &mut out_right[..buffer_size];
        copy_input(out_left, left_in);
        copy_input(out_right, right_in);
        self.process_stereo(out_left, out_right);
    }

    fn as_stereo_effect(&mut self) -> Option<&mut dyn StereoEffect> {
        Some(self)
    }

    fn reset(&mut self) {
        self.sample_hold_phase = 0;
        self.held_left = 0.0;
        self.held_right = 0.0;
        self.mix.snap();
        self.open.set(1.0);
        self.open.snap();
        self.quiet_for = 0;
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_active(&self) -> bool {
        self.enabled
    }

    fn set_active(&mut self, active: bool) {
        self.enabled = active;
    }

    fn name(&self) -> &'static str {
        "Bitcrusher"
    }

    fn node_type(&self) -> &str {
        "bitcrusher"
    }
}
