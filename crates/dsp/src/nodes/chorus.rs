use crate::traits::{Inputs, Outputs};
use cubed_simd::fast::Bounded;
use rustc_hash::FxHashMap;
use std::any::Any;
use std::f32::consts::{PI, TAU};

// Parameter Clamp Constants
const MIN_ALPHA: f32 = 0.9;
const MAX_ALPHA: f32 = 0.99999;
const MIN_FEEDBACK: f32 = -0.98;
const MAX_FEEDBACK: f32 = 0.98;
const MIN_MIX: f32 = 0.0;
const MAX_MIX: f32 = 1.0;

// Assuming these paths are correct for your project
use super::chorus_clean::{Clean, Settings};
use super::effect_kit::{ramp_frames, Handover, Ramp, CHUNK};
use crate::traits::{AudioNode, PortId, StereoEffect};

struct FeedbackFilter {
    state: f32,
    alpha: f32, // coefficient between 0 and 1, where smaller values mean more low-pass effect
}

impl FeedbackFilter {
    fn new(alpha: f32) -> Self {
        Self { state: 0.0, alpha }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        // Simple one-pole filter: y[n] = (1 - alpha) * input + alpha * y[n - 1]
        self.state = (1.0 - self.alpha) * input + self.alpha * self.state;

        // SAFETY: Clamp state to prevent unbounded growth and check for NaN
        const MAX_STATE: f32 = 100.0;
        self.state = if self.state.is_finite() {
            self.state.clamp(-MAX_STATE, MAX_STATE)
        } else {
            0.0
        };

        self.state
    }

    fn reset(&mut self) {
        self.state = 0.0;
    }
}

/// Taps of the oversampling filters.
const TAPS: usize = 31;
/// Input samples a filter keeps between blocks.
const HIST: usize = TAPS - 1;

/// One 31-tap filter of the oversampler, run a block at a time: the block sits
/// behind the last `HIST` inputs, so every output reads a straight run of them.
///
/// The taps meet the samples as they always have here: the newest sample at
/// tap 0, then the oldest to the second newest at taps 1 to 30; and the
/// products are summed in four interleaved partial sums of 28 and then the last
/// three, so the output is the per-sample filter's, bit for bit.
#[derive(Clone)]
struct FirFilter {
    c: [f32; TAPS],
    /// `HIST` past inputs, then the block.
    line: Vec<f32>,
}

impl FirFilter {
    fn new(coefficients: Vec<f32>) -> Self {
        let mut c = [0.0; TAPS];
        c.copy_from_slice(&coefficients);
        Self {
            c,
            line: vec![0.0; HIST + 128 * OVERSAMPLE],
        }
    }

    fn reset(&mut self) {
        self.line.fill(0.0);
    }

    /// Puts the block behind the history.
    #[inline(always)]
    fn load(&mut self, input: &[f32]) {
        let need = HIST + input.len();
        if self.line.len() < need {
            self.line.resize(need, 0.0);
        }
        self.line[HIST..need].copy_from_slice(input);
    }

    /// Keeps the last `HIST` samples for the next block.
    #[inline(always)]
    fn keep(&mut self, len: usize) {
        self.line.copy_within(len..len + HIST, 0);
    }

    /// `W` outputs in a row, from the one whose newest input is `line[at]`.
    #[inline(always)]
    fn at<const W: usize>(line: &[f32], c: &[f32; TAPS], at: usize) -> [f32; W] {
        let w = &line[at - HIST..at + W];
        let mut acc = [[0f32; W]; 4];
        for i in 0..W {
            acc[0][i] += w[HIST + i] * c[0];
        }
        for j in 1..28 {
            let run = &w[j - 1..j - 1 + W];
            let sum = &mut acc[j % 4];
            for i in 0..W {
                sum[i] += run[i] * c[j];
            }
        }
        let mut out = [0f32; W];
        for i in 0..W {
            out[i] = acc[0][i] + acc[1][i] + acc[2][i] + acc[3][i];
        }
        for j in 28..TAPS {
            let run = &w[j - 1..j - 1 + W];
            for i in 0..W {
                out[i] += run[i] * c[j];
            }
        }
        out
    }

    /// Every output of the block.
    fn dense(&mut self, input: &[f32], out: &mut [f32]) {
        self.load(input);
        let n = input.len();
        let whole = n - n % 8;
        for (k, o) in out[..whole].chunks_exact_mut(8).enumerate() {
            o.copy_from_slice(&Self::at::<8>(&self.line, &self.c, HIST + k * 8));
        }
        for i in whole..n {
            out[i] = Self::at::<1>(&self.line, &self.c, HIST + i)[0];
        }
        self.keep(n);
    }

    /// Every `OVERSAMPLE`th output of the block, from the first.
    fn decimate(&mut self, input: &[f32], out: &mut [f32]) {
        self.load(input);
        let c = &self.c;
        for (k, o) in out.iter_mut().enumerate() {
            let at = HIST + k * OVERSAMPLE;
            let w = &self.line[at - HIST..at + 1];
            let mut acc = [
                0.0 + w[HIST] * c[0],
                0.0 + w[0] * c[1],
                0.0 + w[1] * c[2],
                0.0 + w[2] * c[3],
            ];
            for (x, c) in w[3..27].chunks_exact(4).zip(c[4..28].chunks_exact(4)) {
                for l in 0..4 {
                    acc[l] += x[l] * c[l];
                }
            }
            let mut sum = acc[0] + acc[1] + acc[2] + acc[3];
            sum += w[27] * c[28];
            sum += w[28] * c[29];
            sum += w[29] * c[30];
            *o = sum;
        }
        self.keep(input.len());
    }

    /// The block with three zeros put after each sample, filtered: a quarter
    /// of the taps meet a sample at each output, the rest meet the zeros.
    /// `line` holds the samples without the zeros, `UP_HIST` of history first.
    fn stuffed(&mut self, input: &[f32], out: &mut [f32]) {
        const UP_HIST: usize = 7;
        let n = input.len();
        if self.line.len() < UP_HIST + n {
            self.line.resize(UP_HIST + n, 0.0);
        }
        self.line[UP_HIST..UP_HIST + n].copy_from_slice(input);
        let c = &self.c;
        for (i, o) in out[..n * 4].chunks_exact_mut(4).enumerate() {
            let w: &[f32; 8] = self.line[i..i + 8].try_into().unwrap();
            // Per output: the taps of its samples, oldest first; the newest
            // sample last (first for output 0, whose tap 0 it meets).
            let mut acc = [0f32; 4];
            for m in 0..6 {
                acc[0] += w[m] * c[3 + 4 * m];
                acc[1] += w[m] * c[2 + 4 * m];
                acc[2] += w[m] * c[1 + 4 * m];
                acc[3] += w[m + 1] * c[4 + 4 * m];
            }
            acc[0] += w[6] * c[27];
            acc[1] += w[6] * c[26];
            acc[2] += w[6] * c[25];
            o[0] = (0.0 + w[7] * c[0]) + acc[0];
            o[1] = acc[1] + w[7] * c[30];
            o[2] = acc[2] + w[7] * c[29];
            o[3] = acc[3] + w[7] * c[28];
        }
        self.line.copy_within(n..n + UP_HIST, 0);
    }
}

/// `x.rem_euclid(m)` for the `x` in `0..2m` a phase takes one step at a time.
#[inline(always)]
fn wrap(x: f32, m: f32) -> f32 {
    if (0.0..m).contains(&x) {
        x
    } else if (m..2.0 * m).contains(&x) {
        x - m
    } else {
        x.rem_euclid(m)
    }
}

fn generate_fir_coeffs(
    num_taps: usize,
    cutoff_normalized: f32,
    window: fn(usize, usize) -> f32,
) -> Vec<f32> {
    assert!(num_taps > 0, "Number of taps must be positive.");
    assert!(
        !num_taps.is_multiple_of(2),
        "Use an odd number of taps for a Type 1 linear phase FIR (zero delay at center)."
    );
    assert!(
        cutoff_normalized > 0.0 && cutoff_normalized < 0.5,
        "Normalized cutoff must be between 0 and 0.5"
    );
    let mut coeffs = vec![0.0; num_taps];
    let center = (num_taps / 2) as isize;
    let mut sum = 0.0;
    for i in 0..num_taps {
        let n = i as isize - center;
        let val = if n == 0 {
            2.0 * cutoff_normalized
        } else {
            (TAU * cutoff_normalized * n as f32).sin() / (PI * n as f32)
        };
        let win_val = window(i, num_taps);
        coeffs[i] = val * win_val;
        sum += coeffs[i];
    }
    if sum.abs() > 1e-6 {
        let inv_sum = 1.0 / sum;
        for c in coeffs.iter_mut() {
            *c *= inv_sum;
        }
    } else {
        eprintln!("Warning: FIR filter coefficient sum is near zero. Check parameters. Setting center tap to 1.");
        coeffs.fill(0.0);
        if num_taps > 0 {
            coeffs[center as usize] = 1.0;
        }
    }
    coeffs
}

fn blackman_window(n: usize, num_taps: usize) -> f32 {
    if num_taps <= 1 {
        return 1.0;
    }
    let m = (num_taps - 1) as f32;
    let nn = n as f32;
    0.42 - 0.5 * (TAU * nn / m).cos() + 0.08 * (2.0 * TAU * nn / m).cos()
}

#[derive(Clone, Copy, Debug)]
struct DcBlocker {
    x_prev: f32,
    y_prev: f32,
    alpha: f32,
}

const DENORMAL_PREVENTION: f32 = 1.0e-20;

impl DcBlocker {
    fn new(alpha: f32) -> Self {
        Self {
            x_prev: 0.0,
            y_prev: 0.0,
            alpha: alpha.clamp(MIN_ALPHA, MAX_ALPHA),
        }
    }

    #[inline(always)]
    fn process(&mut self, input: f32) -> f32 {
        let output = input - self.x_prev + self.alpha * self.y_prev;
        self.x_prev = input;
        // Add tiny value to prevent denormals
        self.y_prev = output + DENORMAL_PREVENTION;

        // SAFETY: Check for NaN or Inf and reset if detected
        if !output.is_finite() {
            self.x_prev = 0.0;
            self.y_prev = 0.0;
            return 0.0;
        }

        output
    }

    fn reset(&mut self) {
        self.x_prev = 0.0;
        self.y_prev = 0.0;
    }
}

fn dc_blocker_alpha(cutoff_hz: f32, sample_rate: f32) -> f32 {
    if cutoff_hz <= 0.0 || sample_rate <= 0.0 {
        return 1.0;
    }
    let rc = 1.0 / (TAU * cutoff_hz);
    let dt = 1.0 / sample_rate;
    rc / (rc + dt)
}

#[inline(always)]
fn smooth_parameter(current: f32, target: f32, coefficient: f32) -> f32 {
    current * coefficient + target * (1.0 - coefficient)
}

const OVERSAMPLE: usize = 4;
const INTERPOLATION_MARGIN: usize = 3;
const DC_BLOCKER_CUTOFF_HZ: f32 = 10.0;
/// How long a new stereo phase takes to get (63 % of) there.
const PHASE_GLIDE_SECONDS: f32 = 0.05;
/// Below this mix the output does not show what the line still holds.
const HIDDEN: f32 = 1e-3;

/// Whether a setting moves enough from one block to the next to be heard as a step.
/// One that stands still wanders by its rounding.
#[inline]
fn moves(from: f32, to: f32) -> bool {
    (to - from).abs() > 1e-5 * from.abs().max(to.abs())
}

pub struct Chorus {
    enabled: bool,
    internal_sample_rate: f32,
    inv_internal_sample_rate: f32,
    delay_buffer_left: Vec<f32>,
    delay_buffer_right: Vec<f32>,
    upsample_stage1_left: Vec<f32>,
    upsample_stage1_right: Vec<f32>,
    upsampled_input_left: Vec<f32>,
    upsampled_input_right: Vec<f32>,
    processed_oversampled_left: Vec<f32>,
    processed_oversampled_right: Vec<f32>,
    write_index: usize,
    max_delay_samples: usize,
    max_safe_read_delay: f32,
    lfo_phase_left: f32,
    lfo_phase_right: f32,
    target_base_delay_samples: f32,
    target_depth_samples: f32,
    target_lfo_rate_hz: f32,
    target_feedback: f32,
    target_mix: f32,
    target_lfo_stereo_phase_offset_rad: f32,
    current_base_delay_samples: f32,
    current_depth_samples: f32,
    current_lfo_phase_increment: f32,
    current_feedback: f32,
    current_mix: f32,
    param_smooth_coeff: f32,
    upsample_filter1_left: FirFilter,
    upsample_filter1_right: FirFilter,
    upsample_filter2_left: FirFilter,
    upsample_filter2_right: FirFilter,
    downsample_filter1_left: FirFilter,
    downsample_filter1_right: FirFilter,
    downsample_filter2_left: FirFilter,
    downsample_filter2_right: FirFilter,
    output_dc_blocker_l: DcBlocker,
    output_dc_blocker_r: DcBlocker,
    scratch_downsample_stage: Vec<f32>,
    scratch_downsampled: Vec<f32>,
    scratch_final_left: Vec<f32>,
    scratch_final_right: Vec<f32>,
    feedback_filter_l: FeedbackFilter,
    feedback_filter_r: FeedbackFilter,
    target_feedback_filter_cutoff: f32,
    current_feedback_filter_cutoff: f32,
    /// The settings the last sample had, in the order delay, depth, feedback, mix.
    heard: [f32; 4],
    /// How far the right side's phase still has to go to its new place.
    phase_to_go: f32,
    /// The other algorithm, and which of the two plays.
    clean: Clean,
    clean_mix: Ramp,
    mode: Handover,
    /// It has sounded since it was reset: a new setting may not jump.
    running: bool,
}

impl Chorus {
    #[inline]
    fn ensure_len(buf: &mut Vec<f32>, len: usize) {
        if buf.len() < len {
            buf.resize(len, 0.0);
        }
    }

    fn ensure_buffer_capacity(&mut self, buffer_size: usize) {
        let oversampled = buffer_size * OVERSAMPLE;

        Self::ensure_len(&mut self.upsample_stage1_left, oversampled);
        Self::ensure_len(&mut self.upsample_stage1_right, oversampled);
        Self::ensure_len(&mut self.upsampled_input_left, oversampled);
        Self::ensure_len(&mut self.upsampled_input_right, oversampled);
        Self::ensure_len(&mut self.processed_oversampled_left, oversampled);
        Self::ensure_len(&mut self.processed_oversampled_right, oversampled);
        Self::ensure_len(&mut self.scratch_downsample_stage, oversampled);
        Self::ensure_len(&mut self.scratch_downsampled, oversampled);
        Self::ensure_len(&mut self.scratch_final_left, buffer_size);
        Self::ensure_len(&mut self.scratch_final_right, buffer_size);
    }

    pub fn new(
        sample_rate: f32,
        max_base_delay_ms: f32,
        base_delay_ms: f32,
        depth_ms: f32,
        lfo_rate_hz: f32,
        feedback: f32,
        mix: f32,
        stereo_phase_offset_deg: f32,
    ) -> Self {
        assert!(sample_rate > 0.0, "Sample rate must be positive");
        let internal_sample_rate = sample_rate * OVERSAMPLE as f32;
        let inv_internal_sample_rate = 1.0 / internal_sample_rate;

        let max_modulated_delay_ms = max_base_delay_ms + 20.0;
        let required_samples_for_delay =
            (max_modulated_delay_ms / 1000.0 * internal_sample_rate).ceil() as usize;
        let max_delay_samples = required_samples_for_delay + INTERPOLATION_MARGIN;
        let max_safe_read_delay = (max_delay_samples - INTERPOLATION_MARGIN) as f32;

        let initial_base_delay_samples =
            (base_delay_ms / 1000.0 * internal_sample_rate).at_least(0.0);
        let initial_depth_samples = (depth_ms / 1000.0 * internal_sample_rate * 0.5).abs();
        let initial_lfo_rate_hz = lfo_rate_hz.at_least(0.0);
        let initial_lfo_phase_increment = TAU * initial_lfo_rate_hz * inv_internal_sample_rate;
        let initial_feedback = feedback.clamp(MIN_FEEDBACK, MAX_FEEDBACK);
        let initial_mix = mix.clamp(MIN_MIX, MAX_MIX);
        let initial_lfo_stereo_phase_offset_rad = stereo_phase_offset_deg.to_radians();

        let smoothing_time_ms = 0.1;
        let param_smooth_coeff = if internal_sample_rate > 0.0 {
            let smoothing_samples = smoothing_time_ms * 0.001 * internal_sample_rate;
            if smoothing_samples > 1.0 {
                (-1.0 / smoothing_samples).exp()
            } else {
                0.0
            }
        } else {
            0.0
        };

        let num_taps = 31;
        let normalized_cutoff = 0.5 / OVERSAMPLE as f32;
        let filter_cutoff = normalized_cutoff * 0.90;
        let base_coeffs = generate_fir_coeffs(num_taps, filter_cutoff, blackman_window);
        let mut up_coeffs = base_coeffs.clone();
        for c in up_coeffs.iter_mut() {
            *c *= 2.0;
        }
        let down_coeffs = base_coeffs;

        const INITIAL_CAPACITY: usize = 128;
        let initial_oversampled = INITIAL_CAPACITY * OVERSAMPLE;

        Self {
            enabled: true,
            internal_sample_rate,
            inv_internal_sample_rate,
            delay_buffer_left: vec![0.0; max_delay_samples],
            delay_buffer_right: vec![0.0; max_delay_samples],
            upsample_stage1_left: vec![0.0; initial_oversampled],
            upsample_stage1_right: vec![0.0; initial_oversampled],
            upsampled_input_left: vec![0.0; initial_oversampled],
            upsampled_input_right: vec![0.0; initial_oversampled],
            processed_oversampled_left: vec![0.0; initial_oversampled],
            processed_oversampled_right: vec![0.0; initial_oversampled],
            write_index: 0,
            max_delay_samples,
            max_safe_read_delay,
            target_base_delay_samples: initial_base_delay_samples,
            target_depth_samples: initial_depth_samples,
            target_lfo_rate_hz: initial_lfo_rate_hz,
            target_feedback: initial_feedback,
            target_mix: initial_mix,
            target_lfo_stereo_phase_offset_rad: initial_lfo_stereo_phase_offset_rad,
            current_base_delay_samples: initial_base_delay_samples,
            current_depth_samples: initial_depth_samples,
            current_lfo_phase_increment: initial_lfo_phase_increment,
            current_feedback: initial_feedback,
            current_mix: initial_mix,
            lfo_phase_left: 0.0,
            lfo_phase_right: initial_lfo_stereo_phase_offset_rad.rem_euclid(TAU),
            param_smooth_coeff,
            upsample_filter1_left: FirFilter::new(up_coeffs.clone()),
            upsample_filter1_right: FirFilter::new(up_coeffs.clone()),
            upsample_filter2_left: FirFilter::new(up_coeffs.clone()),
            upsample_filter2_right: FirFilter::new(up_coeffs.clone()),
            downsample_filter1_left: FirFilter::new(down_coeffs.clone()),
            downsample_filter1_right: FirFilter::new(down_coeffs.clone()),
            downsample_filter2_left: FirFilter::new(down_coeffs.clone()),
            downsample_filter2_right: FirFilter::new(down_coeffs),
            output_dc_blocker_l: DcBlocker::new(dc_blocker_alpha(
                DC_BLOCKER_CUTOFF_HZ,
                sample_rate,
            )),
            output_dc_blocker_r: DcBlocker::new(dc_blocker_alpha(
                DC_BLOCKER_CUTOFF_HZ,
                sample_rate,
            )),
            scratch_downsample_stage: vec![0.0; initial_oversampled],
            scratch_downsampled: vec![0.0; initial_oversampled],
            scratch_final_left: vec![0.0; INITIAL_CAPACITY],
            scratch_final_right: vec![0.0; INITIAL_CAPACITY],
            feedback_filter_l: FeedbackFilter::new(0.5),
            feedback_filter_r: FeedbackFilter::new(0.5),
            target_feedback_filter_cutoff: 10000.0,
            current_feedback_filter_cutoff: 10000.0,
            heard: [
                initial_base_delay_samples,
                initial_depth_samples,
                initial_feedback,
                initial_mix,
            ],
            phase_to_go: 0.0,
            clean: Clean::new(
                sample_rate,
                max_modulated_delay_ms,
                Settings {
                    delay: initial_base_delay_samples / OVERSAMPLE as f32,
                    depth: initial_depth_samples / OVERSAMPLE as f32,
                    rate_hz: initial_lfo_rate_hz,
                    feedback: initial_feedback,
                    cutoff_hz: 10000.0,
                    spread: initial_lfo_stereo_phase_offset_rad / TAU,
                },
            ),
            clean_mix: Ramp::new(initial_mix),
            mode: Handover::new(false, sample_rate, max_modulated_delay_ms * 0.001),
            running: false,
        }
    }

    fn ramp(&self) -> u32 {
        if self.running {
            ramp_frames(self.internal_sample_rate / OVERSAMPLE as f32)
        } else {
            0
        }
    }

    /// Tells the clean chorus the settings.
    fn update_clean(&mut self) {
        let settings = Settings {
            delay: self.target_base_delay_samples / OVERSAMPLE as f32,
            depth: self.target_depth_samples / OVERSAMPLE as f32,
            rate_hz: self.target_lfo_rate_hz,
            feedback: self.target_feedback,
            cutoff_hz: self.target_feedback_filter_cutoff,
            spread: self.target_lfo_stereo_phase_offset_rad / TAU,
        };
        self.clean.set(settings, self.ramp());
    }

    /// Which chorus plays. The classic one sends everything through its oversampling
    /// filters, the sound itself too, which takes 5 dB off at 15 kHz. The clean one
    /// leaves the sound alone and adds an echo that keeps its highs.
    pub fn set_clean(&mut self, clean: bool) {
        self.mode.set(clean, self.running);
    }

    // The setters take no value that is no number: it would stay.
    pub fn set_base_delay_ms(&mut self, delay_ms: f32) {
        if delay_ms.is_finite() {
            self.target_base_delay_samples =
                (delay_ms * 0.001 * self.internal_sample_rate).at_least(0.0);
            self.update_clean();
        }
    }
    pub fn set_depth_ms(&mut self, depth_ms: f32) {
        if depth_ms.is_finite() {
            self.target_depth_samples = (depth_ms * 0.001 * self.internal_sample_rate * 0.5).abs();
            self.update_clean();
        }
    }
    pub fn set_rate_hz(&mut self, rate_hz: f32) {
        if rate_hz.is_finite() {
            self.target_lfo_rate_hz = rate_hz.at_least(0.0);
            self.update_clean();
        }
    }
    pub fn set_feedback(&mut self, feedback: f32) {
        if feedback.is_finite() {
            self.target_feedback = feedback.clamp(MIN_FEEDBACK, MAX_FEEDBACK);
            self.update_clean();
        }
    }
    pub fn set_mix(&mut self, mix: f32) {
        if mix.is_finite() {
            self.target_mix = mix.clamp(MIN_MIX, MAX_MIX);
            self.clean_mix.set(self.target_mix, self.ramp());
        }
    }
    pub fn set_stereo_phase_offset_deg(&mut self, offset_deg: f32) {
        let offset = offset_deg.to_radians();
        if !offset.is_finite() {
            return;
        }
        if self.running {
            // Jumping there would click: the right side drifts over, the short way.
            let turn = offset - self.target_lfo_stereo_phase_offset_rad;
            self.phase_to_go = (self.phase_to_go + turn + PI).rem_euclid(TAU) - PI;
        } else {
            self.lfo_phase_right = (self.lfo_phase_left + offset).rem_euclid(TAU);
            self.phase_to_go = 0.0;
        }
        self.target_lfo_stereo_phase_offset_rad = offset;
        self.update_clean();
    }
    pub fn set_feedback_filter_cutoff(&mut self, cutoff_hz: f32) {
        // You might want to clamp the cutoff between some reasonable min/max values.
        // Here we assume a minimum of 20 Hz and maximum of, say, 20000 Hz.
        if cutoff_hz.is_finite() {
            self.target_feedback_filter_cutoff = cutoff_hz.clamp(20.0, 20000.0);
            self.update_clean();
        }
    }
    /// Cubic interpolation for delay sample estimation.
    /// Uses four surrounding points for smooth interpolation.
    #[inline(always)]
    fn read_cubic_interpolated(
        buffer: &[f32],
        delay_samples: f32,
        write_index: usize,
        max_delay_samples: usize,
    ) -> f32 {
        let read_pos_float = wrap(
            write_index as f32 - delay_samples + max_delay_samples as f32,
            max_delay_samples as f32,
        );
        // The position is in the line, so truncating is its floor.
        let index_int = read_pos_float as i32 as usize;
        let t = read_pos_float - index_int as i32 as f32;
        let (p0, p1, p2, p3) = if index_int >= 1 && index_int + 2 < max_delay_samples {
            let w = &buffer[index_int - 1..index_int + 3];
            (w[0], w[1], w[2], w[3])
        } else {
            (
                buffer[(index_int + max_delay_samples - 1) % max_delay_samples],
                buffer[index_int],
                buffer[(index_int + 1) % max_delay_samples],
                buffer[(index_int + 2) % max_delay_samples],
            )
        };
        let t2 = t * t;
        let t3 = t2 * t;
        0.5 * ((2.0 * p1)
            + (-p0 + p2) * t
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
    }

    #[inline(always)]
    fn calculate_filter_alpha(cutoff: f32, sample_rate: f32) -> f32 {
        // A typical relationship is: alpha = exp(-2π * cutoff / sample_rate)
        (-2.0 * PI * cutoff / sample_rate).exp()
    }

    #[inline(never)]
    pub fn process_block(
        &mut self,
        inputs: &Inputs<'_>,
        outputs: &mut Outputs<'_>,
        buffer_size: usize,
    ) {
        if buffer_size == 0 {
            return;
        }

        // Obtain the output slices by temporarily removing them from the map.
        // (This pattern is safe because the hash map has only two entries.)
        let mut out_left = outputs.remove(&PortId::AudioOutput0);
        let mut out_right = outputs.remove(&PortId::AudioOutput1);
        if out_left.is_none() || out_right.is_none() {
            // If one output is missing, zero any present and reinsert if necessary.
            if let Some(out) = out_left.as_mut().or(out_right.as_mut()) {
                let fill_len = buffer_size.min(out.len());
                out[..fill_len].fill(0.0);
            }
            if let Some(o) = out_left.take() {
                outputs.insert(PortId::AudioOutput0, o);
            }
            if let Some(o) = out_right.take() {
                outputs.insert(PortId::AudioOutput1, o);
            }
            return;
        }
        // Now we have exclusive mutable access to both output slices.
        let out_left_slice: &mut [f32] = out_left.as_mut().unwrap();
        let out_right_slice: &mut [f32] = out_right.as_mut().unwrap();

        // Retrieve input buffers.
        let left_in_slice = match inputs.get(&PortId::AudioInput0).and_then(|v| v.first()) {
            Some(src) => src.buffer,
            None => {
                let fill_len = buffer_size
                    .min(out_left_slice.len())
                    .min(out_right_slice.len());
                if fill_len > 0 {
                    out_left_slice[..fill_len].fill(0.0);
                    out_right_slice[..fill_len].fill(0.0);
                }
                if fill_len < out_left_slice.len() {
                    out_left_slice[fill_len..].fill(0.0);
                }
                if fill_len < out_right_slice.len() {
                    out_right_slice[fill_len..].fill(0.0);
                }
                outputs.insert(PortId::AudioOutput0, out_left.unwrap());
                outputs.insert(PortId::AudioOutput1, out_right.unwrap());
                return;
            }
        };
        let right_in_slice = inputs
            .get(&PortId::AudioInput1)
            .and_then(|v| v.first())
            .map_or(left_in_slice, |s| s.buffer);

        // Disabled state: passthrough
        if !self.enabled {
            let proc_len = buffer_size
                .min(left_in_slice.len())
                .min(right_in_slice.len())
                .min(out_left_slice.len())
                .min(out_right_slice.len());

            out_left_slice[..proc_len].copy_from_slice(&left_in_slice[..proc_len]);
            out_right_slice[..proc_len].copy_from_slice(&right_in_slice[..proc_len]);

            if proc_len < out_left_slice.len() {
                out_left_slice[proc_len..].fill(0.0);
            }
            if proc_len < out_right_slice.len() {
                out_right_slice[proc_len..].fill(0.0);
            }
            outputs.insert(PortId::AudioOutput0, out_left.unwrap());
            outputs.insert(PortId::AudioOutput1, out_right.unwrap());
            return;
        }
        let process_len = buffer_size
            .min(left_in_slice.len())
            .min(right_in_slice.len())
            .min(out_left_slice.len())
            .min(out_right_slice.len());
        if process_len == 0 {
            let len_left = buffer_size.min(out_left_slice.len());
            out_left_slice[..len_left].fill(0.0);
            let len_right = buffer_size.min(out_right_slice.len());
            out_right_slice[..len_right].fill(0.0);
            outputs.insert(PortId::AudioOutput0, out_left.unwrap());
            outputs.insert(PortId::AudioOutput1, out_right.unwrap());
            return;
        }

        out_left_slice[..process_len].copy_from_slice(&left_in_slice[..process_len]);
        out_right_slice[..process_len].copy_from_slice(&right_in_slice[..process_len]);
        self.process_stereo(
            &mut out_left_slice[..process_len],
            &mut out_right_slice[..process_len],
        );
        if process_len < out_left_slice.len() {
            out_left_slice[process_len..].fill(0.0);
        }
        if process_len < out_right_slice.len() {
            out_right_slice[process_len..].fill(0.0);
        }

        // Finally, reinsert the output slices back into the outputs map.
        outputs.insert(PortId::AudioOutput0, out_left.unwrap());
        outputs.insert(PortId::AudioOutput1, out_right.unwrap());
    }

    pub fn reset_state(&mut self) {
        self.reset_classic();
        self.clean.reset();
        self.clean_mix.snap();
        self.mode.snap();
        self.running = false;
    }

    fn reset_classic(&mut self) {
        self.delay_buffer_left.fill(0.0);
        self.delay_buffer_right.fill(0.0);
        self.write_index = 0;
        self.lfo_phase_left = 0.0;
        self.lfo_phase_right = self.target_lfo_stereo_phase_offset_rad.rem_euclid(TAU);
        self.upsample_filter1_left.reset();
        self.upsample_filter1_right.reset();
        self.upsample_filter2_left.reset();
        self.upsample_filter2_right.reset();
        self.downsample_filter1_left.reset();
        self.downsample_filter1_right.reset();
        self.downsample_filter2_left.reset();
        self.downsample_filter2_right.reset();
        self.output_dc_blocker_l.reset();
        self.output_dc_blocker_r.reset();
        self.current_base_delay_samples = self.target_base_delay_samples;
        self.current_depth_samples = self.target_depth_samples;
        self.current_lfo_phase_increment =
            TAU * self.target_lfo_rate_hz * self.inv_internal_sample_rate;
        self.current_feedback = self.target_feedback;
        self.current_mix = self.target_mix;
        self.heard = self.current();
        self.phase_to_go = 0.0;
        self.upsample_stage1_left.fill(0.0);
        self.upsample_stage1_right.fill(0.0);
        self.upsampled_input_left.fill(0.0);
        self.upsampled_input_right.fill(0.0);
        self.processed_oversampled_left.fill(0.0);
        self.processed_oversampled_right.fill(0.0);
        self.feedback_filter_l.reset();
        self.feedback_filter_r.reset();
    }

    fn node_type_str(&self) -> &str {
        "chorus"
    }
    fn is_node_active(&self) -> bool {
        self.enabled
    }
    fn set_node_active(&mut self, active: bool) {
        // What was set before it ever sounded is where it starts, not where it goes.
        if active && !self.enabled && !self.running {
            self.reset_state();
        }
        self.enabled = active;
    }
    fn as_any_internal_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any_internal(&self) -> &dyn Any {
        self
    }
}

impl Chorus {
    /// The settings now, as in `heard`.
    fn current(&self) -> [f32; 4] {
        [
            self.current_base_delay_samples,
            self.current_depth_samples,
            self.current_feedback,
            self.current_mix,
        ]
    }

    /// The settings a block further, and how much further the right side's phase
    /// goes per step than the left one's.
    fn smooth(&mut self, samples: usize) -> f32 {
        let coeff = self.param_smooth_coeff;
        self.current_base_delay_samples = smooth_parameter(
            self.current_base_delay_samples,
            self.target_base_delay_samples,
            coeff,
        );
        self.current_depth_samples =
            smooth_parameter(self.current_depth_samples, self.target_depth_samples, coeff);
        self.current_feedback =
            smooth_parameter(self.current_feedback, self.target_feedback, coeff);
        self.current_mix = smooth_parameter(self.current_mix, self.target_mix, coeff);
        let target_lfo_phase_increment =
            TAU * self.target_lfo_rate_hz * self.inv_internal_sample_rate;
        self.current_lfo_phase_increment = smooth_parameter(
            self.current_lfo_phase_increment,
            target_lfo_phase_increment,
            coeff,
        );

        self.current_feedback_filter_cutoff = smooth_parameter(
            self.current_feedback_filter_cutoff,
            self.target_feedback_filter_cutoff,
            self.param_smooth_coeff,
        );
        // Update the filter’s alpha for tone shaping.
        self.feedback_filter_l.alpha = Self::calculate_filter_alpha(
            self.current_feedback_filter_cutoff,
            self.internal_sample_rate,
        );
        self.feedback_filter_r.alpha = Self::calculate_filter_alpha(
            self.current_feedback_filter_cutoff,
            self.internal_sample_rate,
        );

        if self.phase_to_go == 0.0 {
            return 0.0;
        }
        let steps = (samples * OVERSAMPLE) as f32;
        let part = 1.0 - (-steps / (PHASE_GLIDE_SECONDS * self.internal_sample_rate)).exp();
        let turn = if self.phase_to_go.abs() < 1e-4 {
            self.phase_to_go
        } else {
            self.phase_to_go * part
        };
        self.phase_to_go -= turn;
        turn / steps
    }

    fn skip_classic(&mut self, samples: usize) {
        let turn = self.smooth(samples);
        self.heard = self.current();
        // Step by step, as the running effect does: the sum of this many small
        // steps in an f32 is not their product.
        let steps = samples * OVERSAMPLE;
        let inc = self.current_lfo_phase_increment;
        let (mut left, mut right) = (self.lfo_phase_left, self.lfo_phase_right);
        for _ in 0..steps {
            left = wrap(left + inc, TAU);
            right = wrap(right + inc + turn, TAU);
        }
        (self.lfo_phase_left, self.lfo_phase_right) = (left, right);
        self.write_index = (self.write_index + steps) % self.max_delay_samples;
    }

    fn classic(&mut self, left: &mut [f32], right: &mut [f32]) {
        let process_len = left.len().min(right.len());
        if process_len == 0 {
            return;
        }
        self.ensure_buffer_capacity(process_len);
        let turn = self.smooth(process_len);

        // UPSAMPLING (multipass FIR cascaded)
        let internal_buffer_len = process_len * OVERSAMPLE;
        let n = internal_buffer_len;
        self.upsample_filter1_left
            .stuffed(&left[..process_len], &mut self.upsample_stage1_left[..n]);
        self.upsample_filter1_right
            .stuffed(&right[..process_len], &mut self.upsample_stage1_right[..n]);
        self.upsample_filter2_left.dense(
            &self.upsample_stage1_left[..n],
            &mut self.upsampled_input_left[..n],
        );
        self.upsample_filter2_right.dense(
            &self.upsample_stage1_right[..n],
            &mut self.upsampled_input_right[..n],
        );

        // CORE CHORUS PROCESSING (in oversampled domain)
        {
            let mut lfo_phase_left = self.lfo_phase_left;
            let mut lfo_phase_right = self.lfo_phase_right;
            let phase_inc = self.current_lfo_phase_increment;
            let now = self.current();
            let [base_delay, mut depth, mut feedback, mix] = now;
            // A setting that changes does so sample by sample; in a step a block it
            // would buzz.
            let moving = now
                .iter()
                .zip(self.heard)
                .any(|(to, from)| moves(from, *to));
            let from = std::mem::replace(&mut self.heard, now);
            let mut dry_level = 1.0 - mix;
            let mut wet_level = mix;
            let max_delay_samples = self.max_delay_samples;
            let max_safe_read_delay = self.max_safe_read_delay;
            let mut current_write_index = self.write_index;
            let delay_buf_l = &mut self.delay_buffer_left;
            let delay_buf_r = &mut self.delay_buffer_right;
            const MIN_DELAY_SAMPLES_CUBIC: f32 = 2.0;
            let effective_base = |base_delay: f32, depth: f32| {
                let min_target_delay = base_delay - depth;
                if min_target_delay < MIN_DELAY_SAMPLES_CUBIC {
                    base_delay + (MIN_DELAY_SAMPLES_CUBIC - min_target_delay)
                } else {
                    base_delay
                }
            };
            let mut effective_base_delay = effective_base(base_delay, depth);

            for i in 0..internal_buffer_len {
                if moving {
                    let part = (i + 1) as f32 / internal_buffer_len as f32;
                    let at = |k: usize| from[k] + (now[k] - from[k]) * part;
                    (depth, feedback) = (at(1), at(2));
                    effective_base_delay = effective_base(at(0), depth);
                    wet_level = at(3);
                    dry_level = 1.0 - wet_level;
                }
                let lfo_val_left = lfo_phase_left.sin();
                let lfo_val_right = lfo_phase_right.sin();
                let target_delay_l = effective_base_delay + lfo_val_left * depth;
                let target_delay_r = effective_base_delay + lfo_val_right * depth;
                let delay_smpls_left = target_delay_l.at_most(max_safe_read_delay).at_least(0.0);
                let delay_smpls_right = target_delay_r.at_most(max_safe_read_delay).at_least(0.0);
                // Read the delayed values
                let delayed_left = Self::read_cubic_interpolated(
                    delay_buf_l,
                    delay_smpls_left,
                    current_write_index,
                    max_delay_samples,
                );
                let delayed_right = Self::read_cubic_interpolated(
                    delay_buf_r,
                    delay_smpls_right,
                    current_write_index,
                    max_delay_samples,
                );

                // SAFETY: Check for NaN or Inf in delayed signals
                let delayed_left = if delayed_left.is_finite() {
                    delayed_left
                } else {
                    0.0
                };
                let delayed_right = if delayed_right.is_finite() {
                    delayed_right
                } else {
                    0.0
                };

                // Process through the feedback filter
                let filtered_left = self.feedback_filter_l.process(delayed_left);
                let filtered_right = self.feedback_filter_r.process(delayed_right);

                // SAFETY: Check for NaN or Inf in filtered signals
                let filtered_left = if filtered_left.is_finite() {
                    filtered_left
                } else {
                    0.0
                };
                let filtered_right = if filtered_right.is_finite() {
                    filtered_right
                } else {
                    0.0
                };

                // Compute the feedback terms using the filtered signals
                let feedback_term_l = feedback * filtered_left;
                let feedback_term_r = feedback * filtered_right;
                let current_input_l = self.upsampled_input_left[i];
                let current_input_r = self.upsampled_input_right[i];
                let write_val_left = current_input_l + feedback_term_l;
                let write_val_right = current_input_r + feedback_term_r;

                // SAFETY: Clamp values to prevent unbounded growth
                const MAX_SAMPLE_VALUE: f32 = 10.0; // Allow some headroom beyond [-1, 1]
                let write_val_left = write_val_left.clamp(-MAX_SAMPLE_VALUE, MAX_SAMPLE_VALUE);
                let write_val_right = write_val_right.clamp(-MAX_SAMPLE_VALUE, MAX_SAMPLE_VALUE);

                delay_buf_l[current_write_index] = write_val_left;
                delay_buf_r[current_write_index] = write_val_right;
                self.processed_oversampled_left[i] =
                    current_input_l * dry_level + delayed_left * wet_level;
                self.processed_oversampled_right[i] =
                    current_input_r * dry_level + delayed_right * wet_level;
                lfo_phase_left = wrap(lfo_phase_left + phase_inc, TAU);
                lfo_phase_right = wrap(lfo_phase_right + phase_inc + turn, TAU);
                current_write_index += 1;
                if current_write_index >= max_delay_samples {
                    current_write_index = 0;
                }
            }
            self.lfo_phase_left = lfo_phase_left;
            self.lfo_phase_right = lfo_phase_right;
            self.write_index = current_write_index;
        }

        // DOWNSAMPLING (multipass FIR cascaded): the second pass only makes the
        // samples that are kept.
        self.downsample_filter1_left.dense(
            &self.processed_oversampled_left[..n],
            &mut self.scratch_downsample_stage[..n],
        );
        self.downsample_filter1_right.dense(
            &self.processed_oversampled_right[..n],
            &mut self.scratch_downsampled[..n],
        );
        let final_left = &mut self.scratch_final_left;
        let final_right = &mut self.scratch_final_right;
        self.downsample_filter2_left.decimate(
            &self.scratch_downsample_stage[..n],
            &mut final_left[..process_len],
        );
        self.downsample_filter2_right.decimate(
            &self.scratch_downsampled[..n],
            &mut final_right[..process_len],
        );

        // Apply DC blockers in place on the scratch final buffers.
        for i in 0..process_len {
            final_left[i] = self.output_dc_blocker_l.process(final_left[i]);
            final_right[i] = self.output_dc_blocker_r.process(final_right[i]);
        }

        // Copy from our scratch final buffers into the block, in place.
        left[..process_len].copy_from_slice(&final_left[..process_len]);
        right[..process_len].copy_from_slice(&final_right[..process_len]);
    }
}

impl StereoEffect for Chorus {
    fn memory_samples(&self) -> Option<usize> {
        let line = self.max_delay_samples / OVERSAMPLE + 2 * TAPS;
        let Some(clean) = self.mode.alone() else {
            return Some(usize::MAX);
        };
        let mix = if clean {
            self.clean_mix.value()
        } else {
            self.current_mix
        };
        if mix >= HIDDEN {
            return Some(line);
        }
        // It goes round on although it is not heard, until it has died away.
        let feedback = self.target_feedback.abs().at_least(1e-9);
        let rounds = (HIDDEN * 1e-6).ln() / feedback.ln();
        Some((rounds.ceil() as usize + 1) * line)
    }

    fn skip(&mut self, samples: usize) {
        if self.mode.alone() == Some(true) {
            self.clean_mix.snap();
            self.clean.skip(samples);
        } else {
            self.skip_classic(samples);
        }
    }

    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let (left, right) = (&mut left[..n], &mut right[..n]);
        self.running = true;
        match self.mode.alone() {
            Some(false) => return self.classic(left, right),
            Some(true) => return self.clean.run(left, right, &mut self.clean_mix),
            None => {}
        }
        if self.mode.starts() {
            if self.mode.wanted() {
                self.clean.reset();
                self.clean_mix.snap();
            } else {
                self.reset_classic();
            }
        }
        let mut mode = self.mode;
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            mode.run(left, right, |clean, left, right| {
                if clean {
                    self.clean.run(left, right, &mut self.clean_mix);
                } else {
                    self.classic(left, right);
                }
            });
        }
        self.mode = mode;
    }
}

impl AudioNode for Chorus {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        FxHashMap::from_iter([
            (PortId::AudioInput0, false),
            (PortId::AudioInput1, false),
            (PortId::AudioOutput0, true),
            (PortId::AudioOutput1, true),
        ])
    }

    fn process(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        self.process_block(inputs, outputs, buffer_size);
    }

    fn reset(&mut self) {
        self.reset_state();
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self.as_any_internal_mut()
    }
    fn as_any(&self) -> &dyn Any {
        self.as_any_internal()
    }
    fn is_active(&self) -> bool {
        self.is_node_active()
    }
    fn set_active(&mut self, active: bool) {
        self.set_node_active(active);
    }
    fn name(&self) -> &'static str {
        "Chorus"
    }
    fn node_type(&self) -> &str {
        self.node_type_str()
    }
    fn as_stereo_effect(&mut self) -> Option<&mut dyn StereoEffect> {
        Some(self)
    }
}
