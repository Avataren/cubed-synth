use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;
use std::any::Any;

use super::copy_input;
use super::effect_kit::{ramp_frames, sane_level, Handover, Ramp, CHUNK};
use crate::modules::kit::db_gain;
use crate::traits::{AudioNode, PortId, StereoEffect};

/// How often the smooth compressor looks at the level, in samples. Its gain moves in
/// straight lines between.
const STEP: usize = 8;
/// How long the smooth one's level stays up after a peak: the half wave of 50 Hz.
/// Letting go sooner would turn a bass note's own wave into gain wobble, which is
/// distortion.
const HOLD_SECONDS: f32 = 0.010;
/// The bend at the threshold is this wide.
const KNEE_DB: f32 = 6.0;
/// The detector's floor.
const FLOOR_DB: f32 = -120.0;

/// Stereo compressor with peak detection and wet/dry mix; one gain for both sides, so
/// the image stands still.
///
/// The classic one follows the level itself with attack and release, and the gain is
/// what the curve makes of that. So its release ends the sooner the louder it was, the
/// attack is short of its time at high ratios, and on a bass note the gain moves with
/// the wave. The smooth one works out the gain in dB first and gives that its attack
/// and release, from a level that is held between the peaks, round a soft knee.
pub struct Compressor {
    active: bool,
    threshold_db: Ramp,
    ratio: Ramp,
    attack_coeff: f32,
    release_coeff: f32,
    makeup_gain: Ramp,
    mix: Ramp,
    envelope: f32,
    /// No level below this can be over the threshold.
    skip_level: f32,
    sample_rate: f32,
    smooth: SmoothGain,
    /// Whether the smooth one plays.
    mode: Handover,
    /// It has sounded since it was reset: a new setting may not jump.
    running: bool,
}

/// The smooth compressor's gain.
struct SmoothGain {
    /// The coefficients of one step.
    attack: f32,
    release: f32,
    /// The peak of the step under way, and the samples it has.
    peak: f32,
    count: usize,
    /// The peaks of this half of the hold and of the last one.
    hold: [f32; 2],
    hold_left: u32,
    hold_steps: u32,
    /// The reduction in dB: let go slowly, then followed by the attack.
    release_db: f32,
    db: f32,
    /// The gain at the start of the step under way, and what each sample adds.
    gain: f32,
    slope: f32,
}

impl SmoothGain {
    fn new(sample_rate: f32) -> Self {
        Self {
            attack: 0.0,
            release: 0.0,
            peak: 0.0,
            count: 0,
            hold: [0.0; 2],
            hold_left: 0,
            hold_steps: ((HOLD_SECONDS * 0.5 * sample_rate / STEP as f32).ceil() as u32).max(1),
            release_db: 0.0,
            db: 0.0,
            gain: 1.0,
            slope: 0.0,
        }
    }

    fn reset(&mut self) {
        *self = Self {
            attack: self.attack,
            release: self.release,
            hold_steps: self.hold_steps,
            ..Self::new(1.0)
        };
    }

    /// The next step's gain, from the peak of the last one.
    #[inline]
    fn step(&mut self, threshold_db: f32, ratio: f32) {
        if self.hold_left == 0 {
            self.hold = [0.0, self.hold[0]];
            self.hold_left = self.hold_steps;
        }
        self.hold_left -= 1;
        self.hold[0] = self.hold[0].max(self.peak);
        self.peak = 0.0;
        self.count = 0;
        let level = self.hold[0].max(self.hold[1]);

        let over = level_db(level) - threshold_db;
        let bend = (over + KNEE_DB * 0.5).clamp(0.0, KNEE_DB);
        let over = bend * bend / (2.0 * KNEE_DB) + (over - KNEE_DB * 0.5).max(0.0);
        let wanted = over * (1.0 - 1.0 / ratio);

        let released = wanted + self.release * (self.release_db - wanted);
        self.release_db = released.max(wanted);
        self.db = self.release_db + self.attack * (self.db - self.release_db);
        if !(self.db > 1e-6 || self.release_db > 1e-6) {
            // At rest (or no number): exactly no reduction.
            (self.db, self.release_db) = (0.0, 0.0);
        }
        self.gain += self.slope * STEP as f32;
        self.slope = (db_gain(-self.db) - self.gain) / STEP as f32;
        if self.db == 0.0 && self.slope.abs() < 1e-7 {
            (self.gain, self.slope) = (1.0, 0.0);
        }
    }

    /// The gain for a sample of this level.
    #[inline(always)]
    fn next(&mut self, level: f32, threshold_db: f32, ratio: f32) -> f32 {
        if self.count == STEP {
            self.step(threshold_db, ratio);
        }
        self.count += 1;
        if level > self.peak {
            self.peak = level;
        }
        self.gain + self.slope * self.count as f32
    }

    /// The gains for a run of samples: what [`next`](Self::next) gives, faster.
    fn run(
        &mut self,
        left: &[f32],
        right: &[f32],
        threshold_db: f32,
        ratio: f32,
        gains: &mut [f32],
    ) {
        let mut at = 0;
        while at < gains.len() {
            if self.count == STEP {
                self.step(threshold_db, ratio);
            }
            let n = (gains.len() - at).min(STEP - self.count);
            let sides = left[at..at + n].iter().zip(&right[at..at + n]);
            for (l, r) in sides {
                let level = l.abs().max(r.abs());
                if level > self.peak {
                    self.peak = level;
                }
            }
            for (i, gain) in gains[at..at + n].iter_mut().enumerate() {
                *gain = self.gain + self.slope * (self.count + i + 1) as i32 as f32;
            }
            self.count += n;
            at += n;
        }
    }

    /// Time that passes in silence.
    fn skip(&mut self, samples: usize, threshold_db: f32, ratio: f32) {
        let resting = self.gain == 1.0
            && self.slope == 0.0
            && self.peak == 0.0
            && self.hold == [0.0; 2]
            && samples > 0;
        if !resting {
            for _ in 0..samples {
                self.next(0.0, threshold_db, ratio);
            }
            return;
        }
        // Only the places in the step and in the hold move on.
        let at = self.count + samples - 1;
        self.count = at % STEP + 1;
        let steps = (at / STEP) as u32 % self.hold_steps;
        self.hold_left = (self.hold_left + self.hold_steps - steps) % self.hold_steps;
    }
}

/// `20 log10(level)`, error under 1e-4 dB; `FLOOR_DB` for silence.
#[inline]
fn level_db(level: f32) -> f32 {
    if level.is_nan() || level <= 1e-6 {
        return FLOOR_DB;
    }
    let bits = level.min(1e30).to_bits() as i32;
    // The mantissa from sqrt(1/2) to sqrt(2), and the odd series of the logarithm.
    let exponent = (bits - 0x3f35_04f3) >> 23;
    let mantissa = f32::from_bits((bits - (exponent << 23)) as u32);
    let t = (mantissa - 1.0) / (mantissa + 1.0);
    let t2 = t * t;
    let series = t * (2.0 + t2 * (2.0 / 3.0 + t2 * (2.0 / 5.0 + t2 * (2.0 / 7.0))));
    20.0 * std::f32::consts::LOG10_2 * exponent as f32 + 20.0 * std::f32::consts::LOG10_E * series
}

impl Compressor {
    pub fn new(
        sample_rate: f32,
        threshold_db: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_gain_db: f32,
        mix: f32,
    ) -> Self {
        let mut compressor = Self {
            active: true,
            threshold_db: Ramp::new(threshold_db),
            ratio: Ramp::new(ratio.max(1.0)),
            attack_coeff: 0.0,
            release_coeff: 0.0,
            makeup_gain: Ramp::new(Self::db_to_linear(makeup_gain_db)),
            mix: Ramp::new(mix.clamp(0.0, 1.0)),
            envelope: 0.0,
            skip_level: 0.0,
            sample_rate,
            smooth: SmoothGain::new(sample_rate),
            mode: Handover::new(false, sample_rate, 0.02),
            running: false,
        };
        compressor.set_attack_ms(attack_ms);
        compressor.set_release_ms(release_ms);
        compressor.update_skip_level();
        compressor
    }

    #[inline]
    fn time_to_coeff(time_ms: f32, sample_rate: f32) -> f32 {
        let clamped = time_ms.max(0.01);
        (-1.0 / (clamped * 0.001 * sample_rate)).exp()
    }

    #[inline]
    fn db_to_linear(db: f32) -> f32 {
        10.0_f32.powf(db * 0.05)
    }

    fn ramp(&self) -> u32 {
        if self.running {
            ramp_frames(self.sample_rate)
        } else {
            0
        }
    }

    pub fn set_threshold_db(&mut self, threshold_db: f32) {
        self.threshold_db.set(threshold_db, self.ramp());
        self.update_skip_level();
    }

    /// A little below the threshold, so that rounding cannot put a level on the other
    /// side of it than the logarithm does. Of the two ends of a ramp the lower.
    fn update_skip_level(&mut self) {
        let threshold = self.threshold_db.value().min(self.threshold_db.target());
        self.skip_level = Self::db_to_linear(threshold - 0.01);
    }

    pub fn set_ratio(&mut self, ratio: f32) {
        self.ratio.set(ratio.max(1.0), self.ramp());
    }

    pub fn set_attack_ms(&mut self, attack_ms: f32) {
        if attack_ms.is_finite() {
            self.attack_coeff = Self::time_to_coeff(attack_ms, self.sample_rate);
            self.smooth.attack = Self::time_to_coeff(attack_ms, self.sample_rate / STEP as f32);
        }
    }

    pub fn set_release_ms(&mut self, release_ms: f32) {
        if release_ms.is_finite() {
            self.release_coeff = Self::time_to_coeff(release_ms, self.sample_rate);
            self.smooth.release = Self::time_to_coeff(release_ms, self.sample_rate / STEP as f32);
        }
    }

    pub fn set_makeup_gain_db(&mut self, makeup_gain_db: f32) {
        self.makeup_gain
            .set(Self::db_to_linear(makeup_gain_db), self.ramp());
    }

    pub fn set_mix(&mut self, mix: f32) {
        self.mix.set(mix.clamp(0.0, 1.0), self.ramp());
    }

    /// Chooses the smooth compressor: see [`Compressor`].
    pub fn set_smooth(&mut self, smooth: bool) {
        self.mode.set(smooth, self.running);
    }

    #[inline(always)]
    fn compute_gain(
        level: f32,
        skip_level: f32,
        threshold_db: f32,
        ratio: f32,
        makeup_gain: f32,
    ) -> f32 {
        if level <= 1e-6 {
            return 1.0;
        }
        if level < skip_level {
            return makeup_gain;
        }

        let level_db = 20.0 * level.log10();
        if level_db <= threshold_db {
            return makeup_gain;
        }

        let compressed_db = threshold_db + (level_db - threshold_db) / ratio;
        let gain_db = compressed_db - level_db;
        Self::db_to_linear(gain_db) * makeup_gain
    }

    #[inline]
    fn update_envelope(&self, current: f32, input: f32) -> f32 {
        if input > current {
            input + self.attack_coeff * (current - input)
        } else {
            input + self.release_coeff * (current - input)
        }
    }

    /// Runs one of the two on a stretch over which `set` gives the settings:
    /// threshold, ratio, makeup and mix.
    #[inline(always)]
    fn stretch(
        &mut self,
        smooth: bool,
        left: &mut [f32],
        right: &mut [f32],
        mut set: impl FnMut() -> [f32; 4],
    ) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let [threshold_db, ratio, makeup_gain, mix] = set();
            let dry_mix = 1.0 - mix;
            let dry_l = *l;
            let dry_r = *r;
            let detector = dry_l.abs().max(dry_r.abs());
            let gain = if smooth {
                self.smooth.next(detector, threshold_db, ratio) * makeup_gain
            } else {
                self.envelope = self.update_envelope(self.envelope, detector);
                let skip = self.skip_level;
                Self::compute_gain(self.envelope, skip, threshold_db, ratio, makeup_gain)
            };

            let wet_l = dry_l * gain;
            let wet_r = dry_r * gain;

            *l = dry_l * dry_mix + wet_l * mix;
            *r = dry_r * dry_mix + wet_r * mix;
        }
    }

    /// Runs one of the two; `ramps` are the settings, in `stretch`'s order.
    fn play(&mut self, smooth: bool, ramps: &mut [Ramp; 4], left: &mut [f32], right: &mut [f32]) {
        match (ramps.iter().any(Ramp::moving), smooth) {
            (true, _) => self.stretch(smooth, left, right, || ramps.each_mut().map(Ramp::next)),
            (false, true) => {
                let [threshold_db, ratio, makeup_gain, mix] = ramps.map(|r| r.value());
                let mut gains = [0.0; CHUNK];
                for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
                    let gains = &mut gains[..left.len()];
                    self.smooth.run(left, right, threshold_db, ratio, gains);
                    for ((l, r), gain) in left.iter_mut().zip(right).zip(gains) {
                        // As much of the sound as is not taken by the mix.
                        let gain = (1.0 - mix) + *gain * makeup_gain * mix;
                        (*l, *r) = (*l * gain, *r * gain);
                    }
                }
            }
            (false, false) => {
                let still = ramps.map(|r| r.value());
                self.stretch(false, left, right, || still);
            }
        }
    }

    fn ramps(&self) -> [Ramp; 4] {
        [self.threshold_db, self.ratio, self.makeup_gain, self.mix]
    }

    fn set_ramps(&mut self, ramps: [Ramp; 4]) {
        [self.threshold_db, self.ratio, self.makeup_gain, self.mix] = ramps;
    }
}

impl StereoEffect for Compressor {
    fn memory_samples(&self) -> Option<usize> {
        // Silence in is silence out at once; only the gain goes on, in `skip`.
        let busy = self.mode.alone().is_none() || self.ramps().iter().any(Ramp::moving);
        Some(if busy { usize::MAX } else { 0 })
    }

    fn skip(&mut self, samples: usize) {
        if self.mode.alone() == Some(true) {
            self.smooth
                .skip(samples, self.threshold_db.value(), self.ratio.value());
        } else if self.envelope != 0.0 {
            for _ in 0..samples {
                self.envelope *= self.release_coeff;
            }
            if self.envelope < 1e-30 {
                self.envelope = 0.0;
            }
        }
    }

    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let (left, right) = (&mut left[..n], &mut right[..n]);
        self.running = true;
        let mut ramps = self.ramps();
        if let Some(smooth) = self.mode.alone() {
            self.play(smooth, &mut ramps, left, right);
        } else {
            if self.mode.starts() {
                if self.mode.wanted() {
                    self.smooth.reset();
                } else {
                    self.envelope = 0.0;
                }
            }
            let mut mode = self.mode;
            for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
                let from = ramps;
                mode.run(left, right, |smooth, left, right| {
                    ramps = from;
                    self.play(smooth, &mut ramps, left, right);
                });
            }
            self.mode = mode;
        }
        let moved = self.threshold_db.moving();
        self.set_ramps(ramps);
        if moved {
            self.update_skip_level();
        }
        // A number that is none must not stay, nor one too small to matter.
        self.envelope = sane_level(self.envelope);
        if self.envelope < 1e-30 {
            self.envelope = 0.0;
        }
        if !self.smooth.gain.is_finite() {
            self.smooth.reset();
        }
    }
}

impl AudioNode for Compressor {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        let mut ports = FxHashMap::default();
        ports.insert(PortId::AudioInput0, false);
        ports.insert(PortId::AudioInput1, false);
        ports.insert(PortId::AudioOutput0, true);
        ports.insert(PortId::AudioOutput1, true);
        ports
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        if !self.should_process() {
            if let Some(out_left) = outputs.get_mut(&PortId::AudioOutput0) {
                out_left[..buffer_size].fill(0.0);
            }
            if let Some(out_right) = outputs.get_mut(&PortId::AudioOutput1) {
                out_right[..buffer_size].fill(0.0);
            }
            return;
        }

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
            return;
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
        self.envelope = 0.0;
        self.smooth.reset();
        self.mode.snap();
        self.running = false;
        let mut ramps = self.ramps();
        ramps.iter_mut().for_each(Ramp::snap);
        self.set_ramps(ramps);
        self.update_skip_level();
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn name(&self) -> &'static str {
        "Compressor"
    }

    fn node_type(&self) -> &str {
        "compressor"
    }
}
