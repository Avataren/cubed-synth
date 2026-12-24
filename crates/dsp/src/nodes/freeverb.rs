use super::copy_input;
use super::effect_kit::{held, ramp_frames, Ramp};
use crate::traits::{AudioNode, PortId, StereoEffect};
use crate::traits::{Inputs, Outputs};
use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;
use rustc_hash::FxHashMap;
use std::any::Any;

/// Combs that run side by side.
const LANES: usize = 4;
/// The most samples handled in one go.
const CHUNK: usize = 128;
/// The rate the damping is meant for when it is `rate_free`.
const HOME_RATE: f32 = 48_000.0;
/// The longest a `rate_free` room rings: at a feedback of 1 anything steady in the
/// input would pile up for ever.
const MAX_ROOM: f32 = 0.998;
/// Below this wet level the output does not show what still rings.
const HIDDEN: f32 = 1e-3;

/// A comb's feedback and its damping, one-pole coefficient: numbers that stand
/// still, or a value per sample while they move.
#[derive(Clone, Copy)]
enum Loss<'a> {
    Still(f32, f32),
    Moving(&'a [f32], &'a [f32]),
}

/// Four comb filters with a one-pole lowpass in the feedback loop, side by side.
struct Combs {
    buffers: [Vec<f32>; LANES],
    index: [usize; LANES],
    /// The low-passes' memory.
    store: f32x4,
}

impl Combs {
    fn new(delays: [usize; LANES]) -> Self {
        Self {
            buffers: delays.map(|n| vec![0.0; n.max(1)]),
            index: [0; LANES],
            store: f32x4::splat(0.0),
        }
    }

    fn longest(&self) -> usize {
        self.buffers.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// Adds the four combs' outputs for `input` to `out`.
    #[inline(always)]
    fn run(&mut self, input: &[f32], out: &mut [f32], loss: Loss<'_>) {
        let mut at = 0;
        while at < input.len() {
            // As far as no buffer wraps.
            let mut n = input.len() - at;
            for (buffer, index) in self.buffers.iter().zip(self.index) {
                n = n.min(buffer.len() - index);
            }
            let (x, sum) = (&input[at..at + n], &mut out[at..at + n]);
            match loss {
                Loss::Still(feedback, damp) => self.straight(x, sum, |_| (feedback, damp)),
                Loss::Moving(feedback, damp) => {
                    let (feedback, damp) = (&feedback[at..at + n], &damp[at..at + n]);
                    self.straight(x, sum, |i| (feedback[i], damp[i]));
                }
            }
            for (buffer, index) in self.buffers.iter().zip(&mut self.index) {
                *index += n;
                if *index == buffer.len() {
                    *index = 0;
                }
            }
            at += n;
        }
    }

    #[inline(always)]
    fn straight(&mut self, input: &[f32], out: &mut [f32], loss: impl Fn(usize) -> (f32, f32)) {
        let n = input.len();
        let [b0, b1, b2, b3] = &mut self.buffers;
        let [i0, i1, i2, i3] = self.index;
        let (b0, b1) = (&mut b0[i0..i0 + n], &mut b1[i1..i1 + n]);
        let (b2, b3) = (&mut b2[i2..i2 + n], &mut b3[i3..i3 + n]);
        let mut store = self.store;
        for i in 0..n {
            let (feedback, damp) = loss(i);
            let output = f32x4::from_array([b0[i], b1[i], b2[i], b3[i]]);
            // One-pole lowpass for internal damping.
            store = output * f32x4::splat(1.0 - damp) + store * f32x4::splat(damp);
            // Write back new input plus feedback.
            let back = f32x4::splat(input[i]) + store * f32x4::splat(feedback);
            [b0[i], b1[i], b2[i], b3[i]] = back.to_array();
            out[i] += output.reduce_sum();
        }
        self.store = store;
    }

    fn reset(&mut self) {
        for buffer in &mut self.buffers {
            buffer.fill(0.0);
        }
        self.index = [0; LANES];
        self.store = f32x4::splat(0.0);
    }
}

/// A single allpass filter.
struct AllpassFilter {
    buffer: Vec<f32>,
    index: usize,
    feedback: f32, // Typically 0.5 in Freeverb.
}

impl AllpassFilter {
    fn new(delay_samples: usize, feedback: f32) -> Self {
        Self {
            buffer: vec![0.0; delay_samples.max(1)],
            index: 0,
            feedback,
        }
    }

    /// Filters a run of samples in place.
    #[inline(always)]
    fn run(&mut self, io: &mut [f32]) {
        let mut at = 0;
        while at < io.len() {
            let n = (io.len() - at).min(self.buffer.len() - self.index);
            let line = &mut self.buffer[self.index..self.index + n];
            for (x, slot) in io[at..at + n].iter_mut().zip(line) {
                let (input, buffered) = (*x, *slot);
                *x = buffered - input;
                *slot = input + buffered * self.feedback;
            }
            self.index += n;
            if self.index == self.buffer.len() {
                self.index = 0;
            }
            at += n;
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
    }
}

/// One side of the reverb: eight combs next to each other, four allpasses in a row.
struct Side {
    combs: [Combs; 2],
    allpasses: [AllpassFilter; 4],
}

impl Side {
    /// `spread`: how much longer the combs are, in samples at 44.1 kHz.
    fn new(sample_rate: f32, spread: i32) -> Self {
        // The original Freeverb's delay lengths (for 44.1 kHz).
        const COMBS: [i32; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        const ALLPASSES: [i32; 4] = [556, 441, 341, 225];
        let scale = sample_rate / 44100.0;
        let samples = |t: i32| ((t as f32) * scale).round() as usize;
        let four =
            |from: usize| Combs::new(std::array::from_fn(|i| samples(COMBS[from + i] + spread)));
        Self {
            combs: [four(0), four(LANES)],
            allpasses: ALLPASSES.map(|t| AllpassFilter::new(samples(t), 0.5)),
        }
    }

    #[inline(always)]
    fn run(&mut self, input: &[f32], out: &mut [f32], loss: Loss<'_>) {
        // Fixed gain constant to scale down each channel.
        const FIXED_GAIN: f32 = 0.015;
        let mut scaled = [0.0f32; CHUNK];
        let scaled = &mut scaled[..input.len()];
        for (s, x) in scaled.iter_mut().zip(input) {
            *s = held(*x) * FIXED_GAIN;
        }
        out.fill(0.0);
        for combs in &mut self.combs {
            combs.run(scaled, out, loss);
        }
        for allpass in &mut self.allpasses {
            allpass.run(out);
        }
    }

    /// How long one sound stays in it if nothing feeds back.
    fn longest(&self) -> usize {
        self.combs.iter().map(Combs::longest).max().unwrap_or(0)
            + self.allpasses.iter().map(|a| a.buffer.len()).sum::<usize>()
    }

    fn reset(&mut self) {
        self.combs.iter_mut().for_each(Combs::reset);
        self.allpasses.iter_mut().for_each(AllpassFilter::reset);
    }
}

/// The Freeverb reverb node.
pub struct Freeverb {
    enabled: bool,
    sample_rate: f32,

    // Parameters
    room_size: f32, // 0..1; controls comb filter feedback.
    damp: f32,      // 0..1; dampening inside comb filters.
    wet: f32,       // Wet mix level.
    width: f32,     // Stereo width (0 = narrow, 1 = wide).
    /// The damping is the same to the ear at every sample rate.
    rate_free: bool,

    sides: [Side; 2],

    // The settings as they are heard.
    feedback: Ramp,
    damping: Ramp,
    dry: Ramp,
    wet1: Ramp,
    wet2: Ramp,
    /// It has sounded since it was reset: a new setting may not jump.
    running: bool,
}

impl Freeverb {
    /// Create a new Freeverb node.
    ///
    /// * `sample_rate` - Audio sample rate in Hz.
    /// * `room_size` - 0 to 1 value controlling reverb time.
    /// * `damp` - 0 to 1 value controlling lowpass damping.
    /// * `wet` - Processed (wet) level.
    /// * `dry` - Unprocessed (dry) level.
    /// * `width` - Stereo width (0 = narrow, 1 = wide).
    pub fn new(
        sample_rate: f32,
        room_size: f32,
        damp: f32,
        wet: f32,
        dry: f32,
        width: f32,
    ) -> Self {
        let still = Ramp::new(0.0);
        let mut reverb = Self {
            enabled: true,
            sample_rate,
            room_size: 0.0,
            damp: 0.0,
            wet: 0.0,
            width: 0.0,
            rate_free: false,
            // Right channel: slightly longer delays for stereo.
            sides: [Side::new(sample_rate, 0), Side::new(sample_rate, 23)],
            feedback: still,
            damping: still,
            dry: still,
            wet1: still,
            wet2: still,
            running: false,
        };
        reverb.set_room_size(room_size);
        reverb.set_damp(damp);
        reverb.set_wet(wet);
        reverb.set_dry(dry);
        reverb.set_width(width);
        reverb
    }

    fn ramp(&self) -> u32 {
        if self.running {
            ramp_frames(self.sample_rate)
        } else {
            0
        }
    }

    /// Adjust the room size (affecting comb filter feedback).
    pub fn set_room_size(&mut self, room_size: f32) {
        if room_size.is_finite() {
            self.room_size = room_size.clamp(0.0, 1.0);
            self.update_loss();
        }
    }

    /// Adjust the damping.
    pub fn set_damp(&mut self, damp: f32) {
        if damp.is_finite() {
            self.damp = damp.clamp(0.0, 1.0);
            self.update_loss();
        }
    }

    /// Makes the damping mean the same at every sample rate: what it is at 48 kHz.
    /// Without it, a device at 96 kHz plays a brighter and longer reverb. It also
    /// keeps the largest room from ringing for ever.
    pub fn set_rate_free(&mut self, rate_free: bool) {
        if rate_free != self.rate_free {
            self.rate_free = rate_free;
            self.update_loss();
        }
    }

    fn update_loss(&mut self) {
        let (mut feedback, mut damp) = (self.room_size, self.damp);
        if self.rate_free {
            feedback = feedback.min(MAX_ROOM);
            // The same time constant in seconds.
            damp = damp.powf(HOME_RATE / self.sample_rate);
        }
        let frames = self.ramp();
        self.feedback.set(feedback, frames);
        self.damping.set(damp, frames);
    }

    /// Adjust the wet mix.
    pub fn set_wet(&mut self, wet: f32) {
        if wet.is_finite() {
            self.wet = wet.clamp(0.0, 1.0);
            self.update_wet_mix();
        }
    }

    /// Adjust the dry mix.
    pub fn set_dry(&mut self, dry: f32) {
        self.dry.set(dry.clamp(0.0, 1.0), self.ramp());
    }

    /// Adjust the stereo width.
    pub fn set_width(&mut self, width: f32) {
        if width.is_finite() {
            self.width = width.clamp(0.0, 1.0);
            self.update_wet_mix();
        }
    }

    fn update_wet_mix(&mut self) {
        let frames = self.ramp();
        let (wet, width) = (self.wet, self.width);
        self.wet1.set(wet * (width / 2.0 + 0.5), frames);
        self.wet2.set(wet * (0.5 - width / 2.0), frames);
    }

    /// The settings a new value is on its way for.
    fn moving(&self) -> bool {
        [self.feedback, self.damping, self.dry, self.wet1, self.wet2]
            .iter()
            .any(Ramp::moving)
    }

    /// Reset all filters.
    pub fn reset_filters(&mut self) {
        // Untouched buffers are clean, and most reverbs of a synth never sound.
        if self.running {
            self.sides.iter_mut().for_each(Side::reset);
        }
        self.running = false;
        for ramp in [
            &mut self.feedback,
            &mut self.damping,
            &mut self.dry,
            &mut self.wet1,
            &mut self.wet2,
        ] {
            ramp.snap();
        }
    }

    /// At most `CHUNK` samples.
    fn chunk(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let mut reverb = [[0.0f32; CHUNK]; 2];
        let [reverb_l, reverb_r] = &mut reverb;
        let (reverb_l, reverb_r) = (&mut reverb_l[..n], &mut reverb_r[..n]);
        let mut lanes = [[0.0f32; CHUNK]; 2];
        let loss = if self.feedback.moving() || self.damping.moving() {
            let [feedback, damp] = &mut lanes;
            self.feedback.fill(&mut feedback[..n]);
            self.damping.fill(&mut damp[..n]);
            Loss::Moving(&feedback[..n], &damp[..n])
        } else {
            Loss::Still(self.feedback.value(), self.damping.value())
        };
        let [side_l, side_r] = &mut self.sides;
        side_l.run(left, reverb_l, loss);
        side_r.run(right, reverb_r, loss);

        // Phase decorrelation of the two sides.
        const PHASE_SHIFT: f32 = 0.02;
        for (l, r) in reverb_l.iter_mut().zip(reverb_r.iter_mut()) {
            *r += *l * PHASE_SHIFT;
            *l -= *r * PHASE_SHIFT;
        }

        let wet = reverb_l.iter().zip(reverb_r.iter());
        let io = left.iter_mut().zip(right).zip(wet);
        if self.dry.moving() || self.wet1.moving() || self.wet2.moving() {
            for ((l, r), (wet_l, wet_r)) in io {
                let (dry, wet1, wet2) = (self.dry.next(), self.wet1.next(), self.wet2.next());
                *l = *l * dry + wet1 * wet_l + wet2 * wet_r;
                *r = *r * dry + wet1 * wet_r + wet2 * wet_l;
            }
        } else {
            let (dry, wet1, wet2) = (self.dry.value(), self.wet1.value(), self.wet2.value());
            for ((l, r), (wet_l, wet_r)) in io {
                *l = *l * dry + wet1 * wet_l + wet2 * wet_r;
                *r = *r * dry + wet1 * wet_r + wet2 * wet_l;
            }
        }
    }
}

impl StereoEffect for Freeverb {
    fn memory_samples(&self) -> Option<usize> {
        let longest = self.sides.iter().map(Side::longest).max().unwrap_or(0);
        let hidden = self.wet1.value() < HIDDEN;
        if self.moving() || (hidden && self.feedback.value() > 0.999) {
            return Some(usize::MAX);
        }
        if !hidden {
            return Some(longest);
        }
        // It rings on although it is not heard, until it has died away.
        let rounds = (HIDDEN * 1e-6).ln() / self.feedback.value().max(0.5).ln();
        Some((rounds.ceil() as usize + 1) * longest)
    }

    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        self.running = true;
        for (left, right) in left[..n]
            .chunks_mut(CHUNK)
            .zip(right[..n].chunks_mut(CHUNK))
        {
            self.chunk(left, right);
        }
    }
}

impl AudioNode for Freeverb {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        let mut ports = FxHashMap::default();
        ports.insert(PortId::AudioInput0, false); // Left input
        ports.insert(PortId::AudioInput1, false); // Right input
        ports.insert(PortId::AudioOutput0, true); // Left output
        ports.insert(PortId::AudioOutput1, true); // Right output
        ports
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // Retrieve input buffers; if absent, use a zero buffer.
        let left_in = inputs
            .get(&PortId::AudioInput0)
            .and_then(|sources| sources.first())
            .map(|src| &src.buffer[..buffer_size])
            .unwrap_or_else(|| {
                static ZERO_BUFFER: [f32; 1024] = [0.0; 1024];
                &ZERO_BUFFER[..buffer_size.min(ZERO_BUFFER.len())]
            });
        let right_in = inputs
            .get(&PortId::AudioInput1)
            .and_then(|sources| sources.first())
            .map(|src| &src.buffer[..buffer_size])
            .unwrap_or_else(|| {
                static ZERO_BUFFER: [f32; 1024] = [0.0; 1024];
                &ZERO_BUFFER[..buffer_size.min(ZERO_BUFFER.len())]
            });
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
        self.reset_filters();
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
        // Not a reset: this comes with every edit, and would cut what still sounds.
        self.enabled = active;
    }

    fn name(&self) -> &'static str {
        "Reverb"
    }

    fn node_type(&self) -> &str {
        "freeverb"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::traits::{AudioNode, PortId};
    use crate::PortMap;

    /// Test Freeverb when only the dry signal is active.
    #[test]
    fn test_freeverb_dry_only() {
        // Using a common sample rate.
        let sample_rate = 44100.0;
        // For a dry-only test: wet = 0, dry = 1.
        let room_size = 0.5;
        let damp = 0.5;
        let wet = 0.0;
        let dry = 1.0;
        let width = 0.5;

        let mut freeverb = Freeverb::new(sample_rate, room_size, damp, wet, dry, width);

        let buffer_size = 1024;
        // Create constant input buffers.
        let input_left = vec![1.0; buffer_size];
        let input_right = vec![1.0; buffer_size];

        let mut output_left = vec![0.0; buffer_size];
        let mut output_right = vec![0.0; buffer_size];

        // Build input modulation sources.
        let mut inputs: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs.insert(
            PortId::AudioInput0,
            vec![ModulationSource {
                buffer: &input_left,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        inputs.insert(
            PortId::AudioInput1,
            vec![ModulationSource {
                buffer: &input_right,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );

        // Create outputs map inside a scoped block so that the mutable borrows don't last longer than needed.
        {
            let mut outputs = Outputs::default();
            outputs.insert(PortId::AudioOutput0, output_left.as_mut_slice());
            outputs.insert(PortId::AudioOutput1, output_right.as_mut_slice());

            // Process one block.
            freeverb.process(&inputs.as_inputs(), &mut outputs, buffer_size);
        }

        // With wet=0 and dry=1, the processed output should equal the input exactly.
        for (i, sample) in output_left.iter().enumerate() {
            assert!(
                (sample - 1.0).abs() < 1e-6,
                "Left channel sample {} expected 1.0 but got {}",
                i,
                sample
            );
        }
        for (i, sample) in output_right.iter().enumerate() {
            assert!(
                (sample - 1.0).abs() < 1e-6,
                "Right channel sample {} expected 1.0 but got {}",
                i,
                sample
            );
        }
    }

    /// Test Freeverb with wet-only mode and multiple processing blocks to allow delay buffers to warm up.
    #[test]
    fn test_freeverb_wet_only_warmup() {
        let sample_rate = 44100.0;
        // Using a wet-only configuration (dry = 0, wet = 1)
        let room_size = 0.5;
        let damp = 0.5;
        let wet = 1.0;
        let dry = 0.0;
        let width = 0.5;

        let mut freeverb = Freeverb::new(sample_rate, room_size, damp, wet, dry, width);

        let buffer_size = 1024;
        // Constant input of ones.
        let input_left = vec![1.0; buffer_size];
        let input_right = vec![1.0; buffer_size];

        let mut output_left = vec![0.0; buffer_size];
        let mut output_right = vec![0.0; buffer_size];

        let mut inputs: PortMap<Vec<ModulationSource>> = PortMap::default();
        inputs.insert(
            PortId::AudioInput0,
            vec![ModulationSource {
                buffer: &input_left,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );
        inputs.insert(
            PortId::AudioInput1,
            vec![ModulationSource {
                buffer: &input_right,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }],
        );

        let num_blocks = 10;
        let mut accumulated_left = Vec::new();
        let mut accumulated_right = Vec::new();

        // For each processing block, create a fresh outputs map so the mutable borrow is limited.
        for _ in 0..num_blocks {
            {
                let mut outputs = Outputs::default();
                outputs.insert(PortId::AudioOutput0, output_left.as_mut_slice());
                outputs.insert(PortId::AudioOutput1, output_right.as_mut_slice());
                freeverb.process(&inputs.as_inputs(), &mut outputs, buffer_size);
            }
            // Now it is safe to borrow the output buffers immutably.
            accumulated_left.extend_from_slice(&output_left);
            accumulated_right.extend_from_slice(&output_right);
        }

        // With dry=0 and wet=1, after warming up the reverb chain should produce a nonzero sum.
        let left_sum: f32 = accumulated_left.iter().sum();
        let right_sum: f32 = accumulated_right.iter().sum();

        assert!(
            left_sum.abs() > 0.0,
            "Expected nonzero sum on left channel reverb, got {}",
            left_sum
        );
        assert!(
            right_sum.abs() > 0.0,
            "Expected nonzero sum on right channel reverb, got {}",
            right_sum
        );
    }

    /// Test the comb filter's warm-up behavior in isolation.
    #[test]
    fn test_comb_filter_warmup() {
        let delay_samples = 100;
        let feedback = 0.5;
        let damp = 0.5;
        let mut combs = Combs::new([delay_samples; LANES]);
        let mut process = |input: f32| {
            let mut out = [0.0];
            combs.run(&[input], &mut out, Loss::Still(feedback, damp));
            out[0]
        };

        // For the first delay_samples calls the buffer (initialized with zeros) returns 0.
        for i in 0..delay_samples {
            let output = process(1.0);
            assert!(
                (output - 0.0).abs() < 1e-6,
                "Comb filter at sample {} expected 0 but got {}",
                i,
                output
            );
        }
        // After the initial delay, the filter state should be nontrivial.
        let output = process(1.0);
        assert_eq!(output, 4.0, "four combs give the first sample back");
    }

    /// Test the allpass filter's response in isolation.
    /// Test the allpass filter's response in isolation.
    #[test]
    fn test_allpass_filter_response() {
        let delay_samples = 50;
        let feedback = 0.5;
        let mut allpass = AllpassFilter::new(delay_samples, feedback);
        let mut process = |input: f32| {
            let mut io = [input];
            allpass.run(&mut io);
            io[0]
        };

        // For the first delay_samples calls, the allpass filter outputs -1 (since each element is initially 0).
        for i in 0..delay_samples {
            let output = process(1.0);
            assert!(
                (output + 1.0).abs() < 1e-6,
                "Allpass filter at sample {} expected -1 but got {}",
                i,
                output
            );
        }
        // After a full cycle, the buffer has been warmed up:
        // At this point, the index wraps around. Now the output should be 1.0 (stored in the buffer)
        // minus the input 1.0, i.e. 0.
        let output = process(1.0);
        assert!(
            (output - 0.0).abs() < 1e-6,
            "Allpass filter at sample {} expected 0 but got {}",
            delay_samples,
            output
        );
    }
}
