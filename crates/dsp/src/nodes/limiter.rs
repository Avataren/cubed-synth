use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;
use std::any::Any;

use super::effect_kit::{ramp_frames, sane_level, Handover, Ramp, CHUNK};
use crate::traits::{AudioNode, PortId, StereoEffect};

// --- Helper Functions ---
#[inline(always)]
fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db * 0.05) // 0.05 is 1/20
}

#[inline(always)]
fn calculate_smooth_coeff(time_ms: f32, sample_rate: f32) -> f32 {
    if time_ms <= 0.0 || sample_rate <= 0.0 {
        return 1.0; // Instantaneous change
    }
    // Calculate time constant in samples
    let time_samples = time_ms * 0.001 * sample_rate;
    if time_samples < 1.0 {
        return 1.0; // Effectively instantaneous if time is less than one sample
    }
    // Standard one-pole smoothing coefficient formula
    (-1.0 / time_samples).exp()
}

/// Taps of the true-peak detector's filters, one for each quarter of a sample.
const TAPS: usize = 12;
/// How far behind its newest sample it looks, in samples.
const BEHIND: usize = TAPS / 2;

/// The brick wall: no sample of its output is over the ceiling, and with `true_peak`
/// what a converter draws between the samples is not either.
///
/// The gain each sample needs is known when the sample comes in, `delay` samples
/// before it goes out. The lowest of those gains over the wait, let go slowly and
/// averaged twice, is at or below what the sample needs by the time it leaves, and it
/// gets there without a corner. So nothing passes and nothing clicks, whatever comes.
struct Brick {
    delay: usize,
    half: usize,
    lines: [Vec<f32>; 2],
    at: usize,
    release: f32,
    /// The interpolator's three filters, and the inputs it still needs.
    taps: [[f32; TAPS]; 3],
    recent: [[f32; TAPS - 1 + CHUNK]; 2],
    /// No sum over the taps is more than this times the loudest input.
    reach: f32,
    /// The falling gains of the wait: the first is the lowest.
    queue: Vec<(u32, f32)>,
    first: usize,
    queued: usize,
    time: u32,
    /// The lowest gain, let go twice.
    held: [f32; 2],
    /// The two averages, over `half` gains each.
    windows: [Vec<f32>; 2],
    sums: [f64; 2],
    window_at: usize,
    /// How long every gain has been 1.
    rested: usize,
}

impl Brick {
    /// `lookahead`: how long the sound waits, in samples; at least 12.
    fn new(lookahead: usize) -> Self {
        let delay = lookahead.max(BEHIND + 6);
        let half = (delay + 2 - BEHIND) / 2;
        let taps = Self::quarters();
        let sums = taps.iter().map(|t| t.iter().map(|h| h.abs()).sum::<f32>());
        Self {
            delay,
            half,
            lines: [vec![0.0; delay], vec![0.0; delay]],
            at: 0,
            release: 0.0,
            reach: sums.fold(1.0, f32::max),
            taps,
            recent: [[0.0; TAPS - 1 + CHUNK]; 2],
            queue: vec![(0, 1.0); (delay + 2).next_power_of_two()],
            first: 0,
            queued: 0,
            time: 0,
            held: [1.0; 2],
            windows: [vec![1.0; half], vec![1.0; half]],
            sums: [half as f64; 2],
            window_at: 0,
            rested: usize::MAX,
        }
    }

    /// A sinc in a Kaiser window (beta 6) at 1/4, 1/2 and 3/4 of a sample past the
    /// middle.
    fn quarters() -> [[f32; TAPS]; 3] {
        let bessel = |x: f64| {
            let (mut sum, mut term) = (1.0, 1.0);
            for k in 1..30 {
                term *= (x / 2.0 / k as f64).powi(2);
                sum += term;
            }
            sum
        };
        [0.25, 0.5, 0.75].map(|quarter| {
            let row: [f64; TAPS] = std::array::from_fn(|k| {
                let x = k as f64 - (BEHIND as f64 - 1.0) - quarter;
                let window = 1.0 - (x / BEHIND as f64).powi(2);
                let window = bessel(6.0 * window.max(0.0).sqrt()) / bessel(6.0);
                let x = std::f64::consts::PI * x;
                window * x.sin() / x
            });
            let sum: f64 = row.iter().sum();
            row.map(|h| (h / sum) as f32)
        })
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(|line| line.fill(0.0));
        self.recent = [[0.0; TAPS - 1 + CHUNK]; 2];
        self.rest();
    }

    /// Every gain 1.
    fn rest(&mut self) {
        self.queued = 0;
        self.held = [1.0; 2];
        self.windows.iter_mut().for_each(|w| w.fill(1.0));
        self.sums = [self.half as f64; 2];
        self.rested = usize::MAX;
    }

    /// Whether every gain is 1 and stays so without a louder sample.
    fn resting(&self) -> bool {
        self.rested > self.delay + 2 * self.half
    }

    /// Raises `peaks` to the magnitude `taps` see between the samples of `window`.
    #[inline(always)]
    fn between(window: &[f32], taps: &[f32; TAPS], peaks: &mut [f32]) {
        let n = peaks.len();
        let x: [&[f32]; TAPS] = std::array::from_fn(|k| &window[k..k + n]);
        for (i, peak) in peaks.iter_mut().enumerate() {
            let pair = |k: usize| x[k][i] * taps[k] + x[k + 1][i] * taps[k + 1];
            let y = (pair(0) + pair(2)) + (pair(4) + pair(6)) + (pair(8) + pair(10));
            let y = y.abs();
            *peak = if y > *peak { y } else { *peak };
        }
    }

    /// The peak of a chunk's samples, or a bound of it that is under the ceiling.
    #[inline(always)]
    fn peaks(&mut self, io: [&[f32]; 2], true_peak: bool, ceiling: f32, peaks: &mut [f32]) {
        let n = peaks.len();
        peaks.fill(0.0);
        for (recent, x) in self.recent.iter_mut().zip(io) {
            recent[TAPS - 1..TAPS - 1 + n].copy_from_slice(x);
            for (peak, x) in peaks.iter_mut().zip(x) {
                *peak = peak.max(x.abs());
            }
            let window = &recent[..TAPS - 1 + n];
            let loudest = window.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            // Far below the ceiling nothing between the samples can reach it.
            if true_peak && loudest * self.reach > ceiling {
                // A filter at a time over the whole run, which goes four abreast.
                for taps in &self.taps {
                    Self::between(window, taps, peaks);
                }
            }
            recent.copy_within(n..n + TAPS - 1, 0);
        }
    }

    /// The gain for the sample that leaves when one comes in that needs `gain`.
    #[inline(always)]
    fn gain(&mut self, gain: f32) -> f32 {
        // The lowest gain of the last `delay + 1` samples: one that is not below a
        // later one can never be it again.
        let mask = self.queue.len() - 1;
        while self.queued > 0 && self.queue[(self.first + self.queued - 1) & mask].1 >= gain {
            self.queued -= 1;
        }
        let expired = |(since, _): (u32, f32)| self.time.wrapping_sub(since) > self.delay as u32;
        if self.queued > 0 && expired(self.queue[self.first & mask]) {
            self.first = (self.first + 1) & mask;
            self.queued -= 1;
        }
        self.queue[(self.first + self.queued) & mask] = (self.time, gain);
        self.queued += 1;
        self.time = self.time.wrapping_add(1);
        let mut next = self.queue[self.first & mask].1;

        for held in &mut self.held {
            *held = if next < *held {
                next
            } else {
                next + (*held - next) * self.release
            };
            // It would never quite get there.
            if *held > 1.0 - 1e-6 {
                *held = 1.0;
            }
            next = *held;
        }
        self.rested = if next == 1.0 {
            self.rested.saturating_add(1)
        } else {
            0
        };
        // Sums of single-precision numbers in double precision do not drift.
        for (window, sum) in self.windows.iter_mut().zip(&mut self.sums) {
            *sum += next as f64 - window[self.window_at] as f64;
            window[self.window_at] = next;
            next = (*sum / self.half as f64) as f32;
        }
        self.window_at += 1;
        if self.window_at == self.half {
            self.window_at = 0;
        }
        next.min(1.0)
    }

    /// At most `CHUNK` samples.
    fn run(&mut self, left: &mut [f32], right: &mut [f32], true_peak: bool, ceiling: &mut Ramp) {
        let n = left.len();
        let mut peaks = [0.0f32; CHUNK];
        let peaks = &mut peaks[..n];
        let lowest = ceiling.value().min(ceiling.target());
        self.peaks([&*left, &*right], true_peak, lowest, peaks);
        let loudest = peaks.iter().fold(0.0f32, |m, p| m.max(*p));
        if self.resting() && loudest <= lowest {
            // Nothing to do but wait.
            ceiling.skip(n as u32);
            for (line, io) in self.lines.iter_mut().zip([left, right]) {
                let mut at = self.at;
                for x in io {
                    std::mem::swap(x, &mut line[at]);
                    at = if at + 1 == line.len() { 0 } else { at + 1 };
                }
            }
            self.at = (self.at + n) % self.delay;
            return;
        }
        if self.resting() {
            self.rest();
            self.rested = 0;
        }
        for i in 0..n {
            let ceiling = ceiling.next();
            let peak = peaks[i];
            // A hair more than needed, for what the averages round.
            let gain = self.gain(if peak > ceiling {
                ceiling * 0.999_99 / peak
            } else {
                1.0
            });
            for (line, x) in self.lines.iter_mut().zip([&mut left[i], &mut right[i]]) {
                let out = std::mem::replace(&mut line[self.at], *x);
                *x = out * gain;
            }
            self.at = if self.at + 1 == self.delay {
                0
            } else {
                self.at + 1
            };
        }
    }

    /// Time that passes in silence, the lines being empty.
    fn skip(&mut self, samples: usize) {
        self.at = (self.at + samples) % self.delay;
        if !self.resting() {
            for _ in 0..samples {
                self.gain(1.0);
            }
        }
    }
}

// --- Limiter Struct Definition ---

/// What a [`Limiter`] promises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimiterMode {
    /// A fast gain that follows the level: a sudden sound passes up to 2 dB over the
    /// threshold.
    Classic,
    /// No sample over the threshold.
    Brickwall,
    /// Nor anything between the samples, where a converter or an encoder would clip.
    TruePeak,
}

impl LimiterMode {
    /// The mode a patch stores as `index`; the classic one for any other number.
    pub fn from_index(index: i32) -> LimiterMode {
        match index {
            1 => LimiterMode::Brickwall,
            2 => LimiterMode::TruePeak,
            _ => LimiterMode::Classic,
        }
    }
}

pub struct Limiter {
    enabled: bool,
    sample_rate: f32,

    // --- Parameters (Targets) ---
    target_threshold_db: f32,
    target_attack_ms: f32,
    target_release_ms: f32,
    target_stereo_link: bool, // Apply same gain reduction to L/R?

    // --- Parameters (Internal/Smoothed) ---
    threshold: Ramp,
    attack_coeff: f32,  // Coefficient for envelope attack
    release_coeff: f32, // Coefficient for envelope release

    // --- State Variables ---
    envelope_l: f32, // Current detected envelope level (linear)
    envelope_r: f32,
    gain_reduction_l: f32, // Current gain reduction factor applied (linear, <= 1.0)
    gain_reduction_r: f32,

    // --- Lookahead ---
    lookahead_buffer_l: Vec<f32>,
    lookahead_buffer_r: Vec<f32>,
    lookahead_write_index: usize,
    lookahead_read_delay: usize, // How many samples behind write index to read

    // --- The other algorithm ---
    brick: Brick,
    true_peak: bool,
    /// Whether the brick wall plays.
    mode: Handover,
    /// It has sounded since it was reset: a new setting may not jump.
    running: bool,
}

impl Limiter {
    /// How many frames the sound waits.
    pub fn look_ahead_frames(lookahead_ms: f32, sample_rate: f32) -> usize {
        (lookahead_ms * 0.001 * sample_rate).ceil() as usize
    }

    pub fn new(
        sample_rate: f32,
        threshold_db: f32, // E.g., -0.1 dBFS
        attack_ms: f32,    // E.g., 0.1 ms (very fast)
        release_ms: f32,   // E.g., 50.0 ms
        lookahead_ms: f32, // E.g., 1.5 ms
        stereo_link: bool, // E.g., true
    ) -> Self {
        assert!(sample_rate > 0.0, "Sample rate must be positive");
        assert!(attack_ms >= 0.0, "Attack time must be non-negative");
        assert!(release_ms > 0.0, "Release time must be positive"); // Release needs time to recover
        assert!(lookahead_ms >= 0.0, "Lookahead time must be non-negative");

        let attack_coeff = calculate_smooth_coeff(attack_ms, sample_rate);
        let release_coeff = calculate_smooth_coeff(release_ms, sample_rate);

        // Calculate lookahead buffer size and indices
        let lookahead_samples = Self::look_ahead_frames(lookahead_ms, sample_rate);
        let lookahead_buffer_size = if lookahead_samples > 0 {
            lookahead_samples + 1
        } else {
            1
        }; // Need at least size 1 even if no lookahead
        let lookahead_read_delay = lookahead_samples; // Read 'delay' samples behind write index

        let mut limiter = Self {
            enabled: true,
            sample_rate,
            target_threshold_db: threshold_db,
            target_attack_ms: attack_ms,
            target_release_ms: release_ms,
            target_stereo_link: stereo_link,
            threshold: Ramp::new(db_to_linear(threshold_db)),
            attack_coeff,
            release_coeff,
            envelope_l: 0.0, // Start envelope at 0
            envelope_r: 0.0,
            gain_reduction_l: 1.0, // Start with no gain reduction
            gain_reduction_r: 1.0,
            lookahead_buffer_l: vec![0.0; lookahead_buffer_size],
            lookahead_buffer_r: vec![0.0; lookahead_buffer_size],
            lookahead_write_index: 0,
            lookahead_read_delay,
            brick: Brick::new(lookahead_samples),
            true_peak: false,
            mode: Handover::new(false, sample_rate, 0.02),
            running: false,
        };
        limiter.set_release_ms(release_ms);
        limiter
    }

    // --- Parameter Setters ---
    /// The threshold, and the brick wall's ceiling. A setter takes no value that is no
    /// number: it would stay.
    pub fn set_threshold_db(&mut self, db: f32) {
        if db.is_finite() {
            self.target_threshold_db = db;
            let frames = if self.running {
                ramp_frames(self.sample_rate)
            } else {
                0
            };
            self.threshold.set(db_to_linear(db), frames);
        }
    }

    pub fn set_attack_ms(&mut self, ms: f32) {
        if ms.is_finite() {
            let safe_ms = ms.max(0.0); // Ensure non-negative
            self.target_attack_ms = safe_ms;
            self.attack_coeff = calculate_smooth_coeff(safe_ms, self.sample_rate);
        }
    }

    pub fn set_release_ms(&mut self, ms: f32) {
        if ms.is_finite() {
            let safe_ms = ms.max(f32::EPSILON * 1000.0); // Ensure positive
            self.target_release_ms = safe_ms;
            self.release_coeff = calculate_smooth_coeff(safe_ms, self.sample_rate);
            // It lets go twice in a row, so each time in half of it.
            self.brick.release = (-2.0 / (safe_ms * 0.001 * self.sample_rate)).exp();
        }
    }

    pub fn set_mode(&mut self, mode: LimiterMode) {
        if mode != LimiterMode::Classic {
            self.true_peak = mode == LimiterMode::TruePeak;
        }
        self.mode.set(mode != LimiterMode::Classic, self.running);
    }

    pub fn set_stereo_link(&mut self, link: bool) {
        self.target_stereo_link = link;
        // If unlinking, reset gains potentially? Or let them diverge naturally.
        // Let's let them diverge naturally for now. Reset on activation might be better.
    }

    // Note: Changing lookahead requires resizing buffers, which is complex.
    // Usually, lookahead is fixed after initialization or requires a full reset/recreation.
    // We'll omit a `set_lookahead_ms` for simplicity here. If needed, it would
    // call `reset_state` and reallocate/recalculate lookahead parameters.

    // --- MAIN PROCESS FUNCTION ---
    #[inline(never)]
    pub fn process_block<'a>(
        &mut self,
        inputs: &Inputs<'a>,
        outputs: &mut Outputs<'_>,
        buffer_size: usize,
    ) {
        if buffer_size == 0 {
            return;
        }

        // Borrow both outputs at once (non-overlapping)
        let [mut l_opt, mut r_opt] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);

        // Handle missing outputs with early returns (reborrow via as_deref_mut)
        if l_opt.is_none() && r_opt.is_none() {
            eprintln!("Limiter Error: Missing both outputs");
            return;
        }
        if let (Some(l), None) = (l_opt.as_deref_mut(), r_opt.as_deref_mut()) {
            eprintln!("Limiter Error: Missing AudioOutput1");
            let fill_len = buffer_size.min(l.len());
            l[..fill_len].fill(0.0);
            return;
        }
        if let (None, Some(r)) = (l_opt.as_deref_mut(), r_opt.as_deref_mut()) {
            eprintln!("Limiter Error: Missing AudioOutput0");
            let fill_len = buffer_size.min(r.len());
            r[..fill_len].fill(0.0);
            return;
        }

        // From here both exist; reborrow as &mut [f32] without moving
        let out_left_full: &mut [f32] = l_opt.unwrap();
        let out_right_full: &mut [f32] = r_opt.unwrap();

        // Inputs
        let left_source = match inputs.get(&PortId::AudioInput0).and_then(|v| v.first()) {
            Some(src) => src,
            None => {
                let fill_len = buffer_size
                    .min(out_left_full.len())
                    .min(out_right_full.len());
                if fill_len > 0 {
                    out_left_full[..fill_len].fill(0.0);
                    out_right_full[..fill_len].fill(0.0);
                }
                if fill_len < out_left_full.len() {
                    out_left_full[fill_len..].fill(0.0);
                }
                if fill_len < out_right_full.len() {
                    out_right_full[fill_len..].fill(0.0);
                }
                return;
            }
        };
        let left_in_slice = left_source.buffer;

        let right_in_slice = inputs
            .get(&PortId::AudioInput1)
            .and_then(|v| v.first())
            .map_or(left_in_slice, |s| s.buffer);

        // Work length
        let process_len = buffer_size
            .min(out_left_full.len())
            .min(out_right_full.len())
            .min(left_in_slice.len())
            .min(right_in_slice.len());

        // Disabled passthrough: copy in→out, zero tail if any
        if !self.enabled {
            if process_len > 0 {
                out_left_full[..process_len].copy_from_slice(&left_in_slice[..process_len]);
                out_right_full[..process_len].copy_from_slice(&right_in_slice[..process_len]);
            }
            if process_len < out_left_full.len() {
                out_left_full[process_len..].fill(0.0);
            }
            if process_len < out_right_full.len() {
                out_right_full[process_len..].fill(0.0);
            }
            return;
        }

        if process_len == 0 {
            // Nothing to do; zero up to requested buffer_size if there’s space
            let fill_l = buffer_size.min(out_left_full.len());
            let fill_r = buffer_size.min(out_right_full.len());
            if fill_l > 0 {
                out_left_full[..fill_l].fill(0.0);
            }
            if fill_r > 0 {
                out_right_full[..fill_r].fill(0.0);
            }
            return;
        }

        let (out_left, out_right) = (
            &mut out_left_full[..process_len],
            &mut out_right_full[..process_len],
        );
        out_left.copy_from_slice(&left_in_slice[..process_len]);
        out_right.copy_from_slice(&right_in_slice[..process_len]);
        self.process_stereo(out_left, out_right);

        // Zero any remaining tail past process_len
        if process_len < out_left_full.len() {
            out_left_full[process_len..].fill(0.0);
        }
        if process_len < out_right_full.len() {
            out_right_full[process_len..].fill(0.0);
        }
    }

    /// Resets the internal state of the Limiter node.
    pub fn reset_state(&mut self) {
        self.reset_classic();
        self.brick.reset();
        self.mode.snap();
        self.running = false;

        // Recalculate coefficients and linear threshold based on current targets
        self.attack_coeff = calculate_smooth_coeff(self.target_attack_ms, self.sample_rate);
        self.release_coeff = calculate_smooth_coeff(self.target_release_ms, self.sample_rate);
        self.threshold.snap();
        // Note: Lookahead samples/delay remain unchanged unless explicitly recalculated.
    }

    fn reset_classic(&mut self) {
        self.envelope_l = 0.0;
        self.envelope_r = 0.0;
        self.gain_reduction_l = 1.0;
        self.gain_reduction_r = 1.0;

        // Reset lookahead buffer state
        self.lookahead_buffer_l.fill(0.0);
        self.lookahead_buffer_r.fill(0.0);
        self.lookahead_write_index = 0;
    }

    // --- Methods required by AudioNode trait implementation below ---
    fn node_type_str(&self) -> &str {
        "limiter"
    }
    fn is_node_active(&self) -> bool {
        self.enabled
    }
    fn set_node_active(&mut self, active: bool) {
        self.enabled = active;
    }
    fn as_any_internal_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any_internal(&self) -> &dyn Any {
        self
    }
} // impl Limiter

impl Limiter {
    /// The classic limiter's gains one silent sample on.
    #[inline(always)]
    fn let_go(value: f32, target: f32, release: f32) -> f32 {
        target * (1.0 - release) + value * release
    }

    fn skip_classic(&mut self, samples: usize) {
        let release = self.release_coeff;
        let threshold = self.threshold.value();
        for _ in 0..samples {
            let was = (self.envelope_l, self.envelope_r);
            let gains = (self.gain_reduction_l, self.gain_reduction_r);
            let envelope = |e: f32| Self::let_go(e, 0.0, release) + f32::EPSILON * 0.1;
            (self.envelope_l, self.envelope_r) = (envelope(was.0), envelope(was.1));
            let wanted = |e: f32| (threshold / e).min(1.0);
            let (l, r) = if self.target_stereo_link {
                let g = wanted(self.envelope_l.max(self.envelope_r));
                (g, g)
            } else {
                (wanted(self.envelope_l), wanted(self.envelope_r))
            };
            let gain = |gain: f32, to: f32| {
                let c = if to < gain {
                    self.attack_coeff
                } else {
                    release
                };
                Self::let_go(gain, to, c).min(1.0)
            };
            self.gain_reduction_l = gain(gains.0, l);
            self.gain_reduction_r = gain(gains.1, r);
            // Nothing moves any more: nor will it.
            if (self.envelope_l, self.envelope_r) == was
                && (self.gain_reduction_l, self.gain_reduction_r) == gains
            {
                break;
            }
        }
        self.lookahead_write_index =
            (self.lookahead_write_index + samples) % self.lookahead_buffer_l.len();
    }

    fn classic(&mut self, left: &mut [f32], right: &mut [f32], threshold: &mut Ramp) {
        let process_len = left.len().min(right.len());

        // --- Core limiter state pulled into locals ---
        let attack_c = self.attack_coeff;
        let release_c = self.release_coeff;
        let stereo_link = self.target_stereo_link;

        let mut envelope_l = self.envelope_l;
        let mut envelope_r = self.envelope_r;
        let mut gain_reduction_l = self.gain_reduction_l;
        let mut gain_reduction_r = self.gain_reduction_r;

        let lookahead_buf_l = &mut self.lookahead_buffer_l;
        let lookahead_buf_r = &mut self.lookahead_buffer_r;
        let lookahead_buf_len = lookahead_buf_l.len();
        let mut write_idx = self.lookahead_write_index;
        let read_delay = self.lookahead_read_delay;
        let has_lookahead = read_delay > 0 && lookahead_buf_len > 1;

        for i in 0..process_len {
            let threshold_lin = threshold.next();
            let input_l = left[i];
            let input_r = right[i];

            // Lookahead
            let (delayed_l, delayed_r) = if has_lookahead {
                let read_idx = (write_idx + lookahead_buf_len - read_delay) % lookahead_buf_len;
                let dl = lookahead_buf_l[read_idx];
                let dr = lookahead_buf_r[read_idx];
                lookahead_buf_l[write_idx] = input_l;
                lookahead_buf_r[write_idx] = input_r;
                write_idx = (write_idx + 1) % lookahead_buf_len;
                (dl, dr)
            } else {
                (input_l, input_r)
            };

            // Peak envelope
            let peak_l = input_l.abs();
            let peak_r = input_r.abs();

            if peak_l > envelope_l {
                envelope_l = peak_l * (1.0 - attack_c) + envelope_l * attack_c;
            } else {
                envelope_l = peak_l * (1.0 - release_c) + envelope_l * release_c;
            }
            envelope_l += f32::EPSILON * 0.1;

            if peak_r > envelope_r {
                envelope_r = peak_r * (1.0 - attack_c) + envelope_r * attack_c;
            } else {
                envelope_r = peak_r * (1.0 - release_c) + envelope_r * release_c;
            }
            envelope_r += f32::EPSILON * 0.1;

            // Target gain(s)
            let (target_gain_l, target_gain_r) = if stereo_link {
                let max_env = envelope_l.max(envelope_r);
                if max_env > threshold_lin {
                    let g = (threshold_lin / max_env).min(1.0);
                    (g, g)
                } else {
                    (1.0, 1.0)
                }
            } else {
                let gl = if envelope_l > threshold_lin {
                    (threshold_lin / envelope_l).min(1.0)
                } else {
                    1.0
                };
                let gr = if envelope_r > threshold_lin {
                    (threshold_lin / envelope_r).min(1.0)
                } else {
                    1.0
                };
                (gl, gr)
            };

            // Smooth gain
            if target_gain_l < gain_reduction_l {
                gain_reduction_l = target_gain_l * (1.0 - attack_c) + gain_reduction_l * attack_c;
            } else {
                gain_reduction_l = target_gain_l * (1.0 - release_c) + gain_reduction_l * release_c;
            }
            if target_gain_r < gain_reduction_r {
                gain_reduction_r = target_gain_r * (1.0 - attack_c) + gain_reduction_r * attack_c;
            } else {
                gain_reduction_r = target_gain_r * (1.0 - release_c) + gain_reduction_r * release_c;
            }

            gain_reduction_l = gain_reduction_l.min(1.0);
            gain_reduction_r = gain_reduction_r.min(1.0);

            // Apply
            left[i] = delayed_l * gain_reduction_l;
            right[i] = delayed_r * gain_reduction_r;
        }

        // Write back state
        self.envelope_l = envelope_l;
        self.envelope_r = envelope_r;
        self.gain_reduction_l = gain_reduction_l;
        self.gain_reduction_r = gain_reduction_r;
        if has_lookahead {
            self.lookahead_write_index = write_idx;
        }
    }

    /// Runs one of the two on at most `CHUNK` samples.
    fn play(&mut self, brick: bool, left: &mut [f32], right: &mut [f32], threshold: &mut Ramp) {
        if brick {
            self.brick.run(left, right, self.true_peak, threshold);
        } else {
            self.classic(left, right, threshold);
        }
    }
}

impl StereoEffect for Limiter {
    fn memory_samples(&self) -> Option<usize> {
        if self.mode.alone().is_none() || self.threshold.moving() {
            return Some(usize::MAX);
        }
        Some(self.lookahead_read_delay.max(self.brick.delay) + TAPS)
    }

    fn skip(&mut self, samples: usize) {
        if self.mode.alone() == Some(true) {
            self.brick.skip(samples);
        } else {
            self.skip_classic(samples);
        }
    }

    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let (left, right) = (&mut left[..n], &mut right[..n]);
        self.running = true;
        let mut threshold = self.threshold;
        if self.mode.alone() == Some(false) {
            self.classic(left, right, &mut threshold);
        } else {
            if self.mode.starts() {
                // Whichever starts has an empty line and no gain to let go of.
                if self.mode.wanted() {
                    self.brick.reset();
                } else {
                    self.reset_classic();
                }
            }
            let mut mode = self.mode;
            for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
                if mode.alone().is_some() {
                    self.play(true, left, right, &mut threshold);
                    continue;
                }
                let from = threshold;
                mode.run(left, right, |brick, left, right| {
                    threshold = from;
                    self.play(brick, left, right, &mut threshold);
                });
            }
            self.mode = mode;
        }
        self.threshold = threshold;
        // A number that is none must not stay: every later sample would be none too.
        self.envelope_l = sane_level(self.envelope_l);
        self.envelope_r = sane_level(self.envelope_r);
        if !(self.gain_reduction_l + self.gain_reduction_r).is_finite() {
            (self.gain_reduction_l, self.gain_reduction_r) = (1.0, 1.0);
        }
    }
}

// --- AudioNode Trait Implementation ---
impl AudioNode for Limiter {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        FxHashMap::from_iter([
            (PortId::AudioInput0, false),
            (PortId::AudioInput1, false),
            (PortId::AudioOutput0, true),
            (PortId::AudioOutput1, true),
        ])
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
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
        "Limiter"
    }
    fn node_type(&self) -> &str {
        self.node_type_str()
    }
    fn as_stereo_effect(&mut self) -> Option<&mut dyn StereoEffect> {
        Some(self)
    }
}
