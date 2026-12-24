use crate::traits::{Inputs, Outputs};
use std::any::Any;

use rustc_hash::FxHashMap;

use super::oversample::StereoOversample2;
use super::{copy_input, BlockGlide};
use crate::modules::kit;
use crate::traits::{AudioNode, PortId, StereoEffect};

/// Frames worked on at once.
const FRAMES: usize = 128;
/// Below this it is as good as linear; above, a square wave.
const DRIVE: (f32, f32) = (0.0001, 64.0);

/// A saturation node implementing soft clipping using tanh.
pub struct Saturation {
    enabled: bool,
    /// Determines the amount of saturation. Higher values result in more saturation.
    drive: BlockGlide,
    /// Mix amount: 0.0 = fully dry, 1.0 = fully saturated (wet).
    mix: BlockGlide,
    /// Runs at twice the sample rate: what the curve adds above half the rate is
    /// taken out instead of folding back into the sound.
    oversampled: bool,
    oversampler: StereoOversample2,
}

impl Saturation {
    /// Creates a new Saturation node.
    ///
    /// * `drive` - The drive amount for the saturation effect.
    /// * `mix` - The mix amount (0.0 = fully dry, 1.0 = fully saturated).
    pub fn new(drive: f32, mix: f32) -> Self {
        let mut saturation = Self {
            enabled: true,
            drive: BlockGlide::new(1.0),
            mix: BlockGlide::new(0.0),
            oversampled: false,
            oversampler: StereoOversample2::new(),
        };
        saturation.set_drive(drive);
        saturation.set_mix(mix);
        saturation
    }

    /// Sets the drive amount. (Its sign makes no difference.)
    pub fn set_drive(&mut self, drive: f32) {
        if !drive.is_nan() {
            self.drive.set(drive.abs().clamp(DRIVE.0, DRIVE.1));
        }
    }

    /// Sets the mix amount (0.0 = fully dry, 1.0 = fully saturated).
    pub fn set_mix(&mut self, mix: f32) {
        if !mix.is_nan() {
            self.mix.set(mix.clamp(0.0, 1.0));
        }
    }

    /// Runs at twice the rate from a `factor` of 2 on: the same curve and level
    /// without the aliasing.
    pub fn set_oversampling(&mut self, factor: u32) {
        if (factor >= 2) != self.oversampled {
            self.oversampled = factor >= 2;
            self.oversampler.reset();
        }
    }
}

/// The settings over a block, each a start and a step per frame.
#[derive(Clone, Copy)]
struct Curve {
    drive: (f32, f32),
    dry: (f32, f32),
    /// What keeps a full-scale input at full scale: 1 / tanh(drive).
    level: (f32, f32),
}

impl Curve {
    /// Drive, dry share and wet gain at a frame.
    #[inline(always)]
    fn at(&self, i: usize) -> (f32, f32, f32) {
        let at = |(from, step): (f32, f32)| from + step * (i + 1) as f32;
        let dry = at(self.dry);
        (at(self.drive), dry, at(self.level) * (1.0 - dry))
    }
}

impl StereoEffect for Saturation {
    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.chunks_mut(FRAMES).zip(right.chunks_mut(FRAMES)) {
            let frames = left.len();
            let (drive, drive_step) = self.drive.next(frames);
            let (mix, mix_step) = self.mix.next(frames);
            let steady = drive_step == 0.0 && mix_step == 0.0;
            if steady && !self.oversampled {
                // y = tanh(x * drive) / tanh(drive)
                let norm = drive.tanh();
                let dry = 1.0 - mix;
                for x in left.iter_mut().chain(right) {
                    *x = *x * dry + (*x * drive).tanh() / norm * mix;
                }
                continue;
            }

            let level = 1.0 / drive.tanh();
            let level_after = 1.0 / self.drive.target().tanh();
            let curve = Curve {
                drive: (drive, drive_step),
                dry: (1.0 - mix, -mix_step),
                level: (level, (level_after - level) / frames as f32),
            };
            if !self.oversampled {
                for (i, (l, r)) in left.iter_mut().zip(right).enumerate() {
                    let (drive, dry, wet) = curve.at(i);
                    *l = *l * dry + (*l * drive).tanh() * wet;
                    *r = *r * dry + (*r * drive).tanh() * wet;
                }
                continue;
            }
            // The dry sound takes the same way, so that the two stay in step.
            let mut wide = [0.0; 4 * FRAMES];
            self.oversampler.up(left, right, &mut wide);
            for (i, frame) in wide.chunks_exact_mut(4).enumerate().take(frames) {
                let (drive, dry, wet) = curve.at(i);
                for x in frame {
                    *x = *x * dry + kit::tanh(*x * drive) * wet;
                }
            }
            self.oversampler.down(&wide, left, right);
        }
    }

    fn memory_samples(&self) -> Option<usize> {
        // The half-band filters ring for a while (their slowest all-pass falls to
        // -180 dB in that time); the curve itself has no memory.
        Some(if self.oversampled { 512 } else { 0 })
    }
}

impl AudioNode for Saturation {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        let mut ports = FxHashMap::default();
        // Stereo inputs (each a vector of ModulationSource):
        ports.insert(PortId::AudioInput0, false); // Left input
        ports.insert(PortId::AudioInput1, false); // Right input

        // Stereo outputs:
        ports.insert(PortId::AudioOutput0, true); // Left output
        ports.insert(PortId::AudioOutput1, true); // Right output

        ports
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // Extract the input buffers from the first modulation source for each channel.
        let left_in = inputs.get(&PortId::AudioInput0).unwrap()[0].buffer;
        let right_in = inputs.get(&PortId::AudioInput1).unwrap()[0].buffer;

        let outs = outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let [Some(out_left), Some(out_right)] = outs else {
            panic!("Missing stereo output buffers");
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
        self.oversampler.reset();
        self.drive.snap();
        self.mix.snap();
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
        // An engine says so with every edit: only a change starts it afresh.
        if active && !self.enabled {
            self.reset();
        }
        self.enabled = active;
    }

    fn name(&self) -> &'static str {
        "Saturation"
    }

    fn node_type(&self) -> &str {
        "saturation"
    }
}
