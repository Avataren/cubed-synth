use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;
use std::any::Any;

use super::copy_input;
use super::dynamics::{level_db, step_coef, Curve, Heard, SmoothGain};
use super::effect_kit::{ramp_frames, sane_level, Handover, Ramp, CHUNK};
use crate::traits::{AudioNode, PortId, StereoEffect};

/// The smooth one's knee unless somebody sets it.
const KNEE_DB: f32 = 6.0;

/// Stereo compressor with peak detection and wet/dry mix; one gain for both sides, so
/// the image stands still.
///
/// The classic one follows the level itself with attack and release, and the gain is
/// what the curve makes of that. So its release ends the sooner the louder it was, the
/// attack is short of its time at high ratios, and on a bass note the gain moves with
/// the wave. The smooth one works out the gain in dB first and gives that its attack
/// and release, from a level that is held between the peaks, round a soft knee.
///
/// Either can listen to another sound than the one it turns down
/// ([`process_keyed`](StereoEffect::process_keyed)), and to a part of it only.
pub struct Compressor {
    active: bool,
    threshold_db: Ramp,
    ratio: Ramp,
    knee_db: Ramp,
    attack_coeff: f32,
    release_coeff: f32,
    /// The gain behind it: what is asked for, in dB, and with it what the curve takes from the
    /// loudness if `auto_gain` is on.
    makeup_db: f32,
    auto_gain: bool,
    makeup_gain: Ramp,
    mix: Ramp,
    /// What it listens to.
    heard: Heard,
    envelope: f32,
    /// The highest envelope of the block.
    highest: f32,
    /// No level below this can be over the threshold.
    skip_level: f32,
    sample_rate: f32,
    smooth: SmoothGain,
    /// Whether the smooth one plays.
    mode: Handover,
    /// It has sounded since it was reset: a new setting may not jump.
    running: bool,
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
            knee_db: Ramp::new(KNEE_DB),
            attack_coeff: 0.0,
            release_coeff: 0.0,
            makeup_db: makeup_gain_db,
            auto_gain: false,
            makeup_gain: Ramp::new(Self::db_to_linear(makeup_gain_db)),
            mix: Ramp::new(mix.clamp(0.0, 1.0)),
            heard: Heard::new(sample_rate),
            envelope: 0.0,
            highest: 0.0,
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
        self.update_makeup();
    }

    /// A little below the threshold, so that rounding cannot put a level on the other
    /// side of it than the logarithm does. Of the two ends of a ramp the lower.
    fn update_skip_level(&mut self) {
        let threshold = self.threshold_db.value().min(self.threshold_db.target());
        self.skip_level = Self::db_to_linear(threshold - 0.01);
    }

    pub fn set_ratio(&mut self, ratio: f32) {
        self.ratio.set(ratio.max(1.0), self.ramp());
        self.update_makeup();
    }

    /// How wide the smooth one's bend at the threshold is.
    pub fn set_knee_db(&mut self, knee_db: f32) {
        self.knee_db.set(knee_db.max(0.0), self.ramp());
        self.update_makeup();
    }

    pub fn set_attack_ms(&mut self, attack_ms: f32) {
        if attack_ms.is_finite() {
            self.attack_coeff = Self::time_to_coeff(attack_ms, self.sample_rate);
            self.smooth.attack = step_coef(attack_ms, self.sample_rate);
        }
    }

    pub fn set_release_ms(&mut self, release_ms: f32) {
        if release_ms.is_finite() {
            self.release_coeff = Self::time_to_coeff(release_ms, self.sample_rate);
            self.smooth.release = step_coef(release_ms, self.sample_rate);
        }
    }

    pub fn set_makeup_gain_db(&mut self, makeup_gain_db: f32) {
        if makeup_gain_db.is_finite() {
            self.makeup_db = makeup_gain_db;
            self.update_makeup();
        }
    }

    /// Adds to the make up what the curve takes from a track at the level a chain is made for
    /// (see [`Curve::make_up`]).
    pub fn set_auto_gain(&mut self, auto_gain: bool) {
        self.auto_gain = auto_gain;
        self.update_makeup();
    }

    fn update_makeup(&mut self) {
        let mut db = self.makeup_db;
        if self.auto_gain {
            let curve = Curve {
                threshold_db: self.threshold_db.target(),
                ratio: self.ratio.target(),
                // The classic one has a corner there.
                knee_db: if self.mode.wanted() {
                    self.knee_db.target()
                } else {
                    0.0
                },
            };
            db += curve.make_up();
        }
        self.makeup_gain.set(Self::db_to_linear(db), self.ramp());
    }

    /// It hears nothing under this; 20 Hz is off.
    pub fn set_key_low_hz(&mut self, hz: f32) {
        self.heard.filter.set_low_hz(hz);
    }

    /// It hears nothing over this; 20 kHz is off.
    pub fn set_key_high_hz(&mut self, hz: f32) {
        self.heard.filter.set_high_hz(hz);
    }

    pub fn set_mix(&mut self, mix: f32) {
        self.mix.set(mix.clamp(0.0, 1.0), self.ramp());
    }

    /// Chooses the smooth compressor: see [`Compressor`].
    pub fn set_smooth(&mut self, smooth: bool) {
        self.mode.set(smooth, self.running);
        self.update_makeup();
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
    /// threshold, ratio, knee, makeup and mix. It listens to `heard`.
    #[inline(always)]
    fn stretch(
        &mut self,
        smooth: bool,
        [left, right]: [&mut [f32]; 2],
        heard: [&[f32]; 2],
        mut set: impl FnMut() -> [f32; 5],
    ) {
        let heard = heard[0].iter().zip(heard[1]);
        for ((l, r), (heard_l, heard_r)) in left.iter_mut().zip(right.iter_mut()).zip(heard) {
            let [threshold_db, ratio, knee_db, makeup_gain, mix] = set();
            let dry_mix = 1.0 - mix;
            let dry_l = *l;
            let dry_r = *r;
            let detector = heard_l.abs().max(heard_r.abs());
            let gain = if smooth {
                let curve = Curve {
                    threshold_db,
                    ratio,
                    knee_db,
                };
                self.smooth.next(detector, &curve) * makeup_gain
            } else {
                self.envelope = self.update_envelope(self.envelope, detector);
                if self.envelope > self.highest {
                    self.highest = self.envelope;
                }
                let skip = self.skip_level;
                Self::compute_gain(self.envelope, skip, threshold_db, ratio, makeup_gain)
            };

            let wet_l = dry_l * gain;
            let wet_r = dry_r * gain;

            *l = dry_l * dry_mix + wet_l * mix;
            *r = dry_r * dry_mix + wet_r * mix;
        }
    }

    /// Runs one of the two on at most [`CHUNK`] samples; `ramps` are the settings, in
    /// `stretch`'s order.
    fn play(
        &mut self,
        smooth: bool,
        ramps: &mut [Ramp; 5],
        left: &mut [f32],
        right: &mut [f32],
        heard: [&[f32]; 2],
    ) {
        match (ramps.iter().any(Ramp::moving), smooth) {
            (true, _) => self.stretch(smooth, [left, right], heard, || {
                ramps.each_mut().map(Ramp::next)
            }),
            (false, true) => {
                let [threshold_db, ratio, knee_db, makeup_gain, mix] = ramps.map(|r| r.value());
                let curve = Curve {
                    threshold_db,
                    ratio,
                    knee_db,
                };
                let mut gains = [0.0; CHUNK];
                let gains = &mut gains[..left.len()];
                self.smooth.run(heard[0], heard[1], &curve, gains);
                for ((l, r), gain) in left.iter_mut().zip(right).zip(gains) {
                    // As much of the sound as is not taken by the mix.
                    let gain = (1.0 - mix) + *gain * makeup_gain * mix;
                    (*l, *r) = (*l * gain, *r * gain);
                }
            }
            (false, false) => {
                let still = ramps.map(|r| r.value());
                self.stretch(false, [left, right], heard, || still);
            }
        }
    }

    fn ramps(&self) -> [Ramp; 5] {
        [
            self.threshold_db,
            self.ratio,
            self.knee_db,
            self.makeup_gain,
            self.mix,
        ]
    }

    fn set_ramps(&mut self, ramps: [Ramp; 5]) {
        [
            self.threshold_db,
            self.ratio,
            self.knee_db,
            self.makeup_gain,
            self.mix,
        ] = ramps;
    }

    /// The settings that stand now, for time that passes in silence.
    fn curve(&self) -> Curve {
        Curve {
            threshold_db: self.threshold_db.value(),
            ratio: self.ratio.value(),
            knee_db: self.knee_db.value(),
        }
    }

    /// One block; without a `key` it listens to the block itself.
    fn block(&mut self, left: &mut [f32], right: &mut [f32], key: Option<[&[f32]; 2]>) {
        self.running = true;
        self.smooth.start_block();
        self.highest = self.envelope;
        let mut ramps = self.ramps();
        if self.mode.starts() {
            if self.mode.wanted() {
                self.smooth.reset();
            } else {
                self.envelope = 0.0;
            }
        }
        let mut mode = self.mode;
        let mut at = 0;
        while at < left.len() {
            let to = (at + CHUNK).min(left.len());
            let (left, right) = (&mut left[at..to], &mut right[at..to]);
            let mut heard = [[0.0; CHUNK]; 2];
            let key = key.map(|key| key.map(|side| &side[at..to]));
            let heard = self
                .heard
                .take(key.unwrap_or([&*left, &*right]), &mut heard);
            if let Some(smooth) = mode.alone() {
                self.play(smooth, &mut ramps, left, right, heard);
            } else {
                let from = ramps;
                mode.run(left, right, |smooth, left, right| {
                    ramps = from;
                    self.play(smooth, &mut ramps, left, right, heard);
                });
            }
            self.heard.monitor.sound(left, right, heard);
            at = to;
        }
        self.mode = mode;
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
        if !self.smooth.is_sound() {
            self.smooth.reset();
        }
    }
}

impl StereoEffect for Compressor {
    fn memory_samples(&self) -> Option<usize> {
        // Silence in is silence out at once; only the gain goes on, in `skip`.
        let moving = self.ramps().iter().any(Ramp::moving) || self.heard.monitor.changing();
        let busy = self.mode.alone().is_none() || moving;
        Some(if busy { usize::MAX } else { 0 })
    }

    fn skip(&mut self, samples: usize) {
        self.heard.filter.reset();
        if self.mode.alone() == Some(true) {
            let curve = self.curve();
            self.smooth.skip(samples, &curve);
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
        self.block(&mut left[..n], &mut right[..n], None);
    }

    fn process_keyed(&mut self, left: &mut [f32], right: &mut [f32], key: (&[f32], &[f32])) {
        let n = left.len().min(right.len());
        let n = n.min(key.0.len()).min(key.1.len());
        let key = [&key.0[..n], &key.1[..n]];
        self.block(&mut left[..n], &mut right[..n], Some(key));
    }

    fn reduction_db(&self) -> f32 {
        if self.mode.wanted() {
            return self.smooth.most;
        }
        let curve = Curve {
            knee_db: 0.0,
            ..self.curve()
        };
        curve.reduction(level_db(self.highest))
    }

    fn listen(&mut self, on: bool) {
        self.heard.monitor.listen(on, self.running);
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
        self.highest = 0.0;
        self.smooth.reset();
        self.heard.reset();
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
