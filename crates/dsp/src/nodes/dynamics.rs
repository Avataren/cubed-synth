//! What the effects that follow a level share: how loud a sound is, the curve that makes a
//! reduction of it, a gain that moves without a zipper, and what narrows the sound they listen
//! to.

use super::effect_kit::{ramp_frames, Ramp, CHUNK};
use super::svf::Svf;
use crate::modules::kit::db_gain;

/// How often a level is looked at, in samples. The gain moves in straight lines between.
pub(crate) const STEP: usize = 8;
/// How long a level stays up after a peak: the half wave of 50 Hz. Letting go sooner would turn
/// a bass note's own wave into gain wobble, which is distortion.
const HOLD_SECONDS: f32 = 0.010;
/// The floor of a level.
pub(crate) const FLOOR_DB: f32 = -120.0;
/// Where the loud parts of a track lie once the input of its chain is set, less 2 dB. What a
/// compressor takes from a sound of this level is what it takes from the loudness: within
/// 0.4 dB for six songs and a voice at ratios up to 3, 0.85 dB at 6.
const LOUD_DB: f32 = -10.0;

/// `20 log10(level)`, error under 1e-4 dB; `FLOOR_DB` for silence.
#[inline]
pub(crate) fn level_db(level: f32) -> f32 {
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

/// The coefficient of a one-pole that takes a step of [`STEP`] samples: what is left of the way
/// after it, 63 % of the way being done in `ms`.
pub(crate) fn step_coef(ms: f32, sample_rate: f32) -> f32 {
    (-1.0 / (ms.max(0.01) * 0.001 * (sample_rate / STEP as f32))).exp()
}

/// The curve of a compressor.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Curve {
    pub threshold_db: f32,
    pub ratio: f32,
    /// The bend at the threshold is this wide.
    pub knee_db: f32,
}

impl Curve {
    /// How far a sound of this level is turned down.
    #[inline(always)]
    pub fn reduction(&self, level_db: f32) -> f32 {
        // (A knee of nothing would be nothing divided by nothing.)
        let knee = self.knee_db.max(1e-3);
        let over = level_db - self.threshold_db;
        let bend = (over + knee * 0.5).clamp(0.0, knee);
        let over = bend * bend / (2.0 * knee) + (over - knee * 0.5).max(0.0);
        over * (1.0 - 1.0 / self.ratio)
    }

    /// What this curve takes from the loudness of a sound at the level a chain is made for. It
    /// depends on the settings alone: a make-up that followed the sound would undo the work.
    pub fn make_up(&self) -> f32 {
        self.reduction(LOUD_DB)
    }
}

/// The peak of each step, held.
#[derive(Clone, Debug)]
pub(crate) struct Hold {
    /// The peaks of this half of the time and of the last one.
    peaks: [f32; 2],
    left: u32,
    steps: u32,
}

impl Hold {
    pub fn new(sample_rate: f32) -> Hold {
        Hold {
            peaks: [0.0; 2],
            left: 0,
            steps: ((HOLD_SECONDS * 0.5 * sample_rate / STEP as f32).ceil() as u32).max(1),
        }
    }

    pub fn reset(&mut self) {
        (self.peaks, self.left) = ([0.0; 2], 0);
    }

    /// The level after a step with this peak.
    #[inline]
    pub fn step(&mut self, peak: f32) -> f32 {
        if self.left == 0 {
            self.peaks = [0.0, self.peaks[0]];
            self.left = self.steps;
        }
        self.left -= 1;
        self.peaks[0] = self.peaks[0].max(peak);
        self.peaks[0].max(self.peaks[1])
    }

    /// The steps of one half of the time.
    pub fn steps(&self) -> u32 {
        self.steps
    }

    /// So many steps of silence.
    pub fn skip(&mut self, steps: usize) {
        let first = steps.min(2 * self.steps as usize);
        for _ in 0..first {
            self.step(0.0);
        }
        // Nothing is left in it: only its place in the time moves on.
        self.pass((steps - first) as u32 % self.steps);
    }

    fn pass(&mut self, steps: u32) {
        self.left = (self.left + self.steps - steps) % self.steps;
    }

    fn is_empty(&self) -> bool {
        self.peaks == [0.0; 2]
    }
}

/// A gain in straight lines of [`STEP`] samples, and the peak of the step under way.
#[derive(Clone, Debug)]
pub(crate) struct GainLine {
    peak: f32,
    /// The samples the step has.
    count: usize,
    /// The gain at the start of the step, and what each sample adds.
    gain: f32,
    slope: f32,
}

impl GainLine {
    pub fn new() -> GainLine {
        GainLine {
            peak: 0.0,
            count: 0,
            gain: 1.0,
            slope: 0.0,
        }
    }

    /// At 1, and staying there.
    #[inline(always)]
    pub fn at_rest(&self) -> bool {
        self.gain == 1.0 && self.slope == 0.0
    }

    /// Whether the numbers in it are numbers.
    pub fn is_sound(&self) -> bool {
        self.gain.is_finite()
    }

    /// The steps that end within so many samples of silence (at least one sample).
    pub fn skip(&mut self, samples: usize) -> usize {
        self.peak = 0.0;
        let at = self.count + samples - 1;
        self.count = at % STEP + 1;
        at / STEP
    }

    /// Stands at a gain of `db` at once, for a time when nothing sounds.
    pub fn jump(&mut self, db: f32) {
        (self.gain, self.slope) = (db_gain(db), 0.0);
        if db == 0.0 {
            self.gain = 1.0;
        }
    }

    /// Ends the step: the next one goes to a gain of `db`. At 0 dB it comes to exactly 1.
    #[inline]
    fn aim(&mut self, db: f32) {
        (self.peak, self.count) = (0.0, 0);
        self.gain += self.slope * STEP as f32;
        self.slope = (db_gain(db) - self.gain) / STEP as f32;
        if db == 0.0 && self.slope.abs() < 1e-7 {
            (self.gain, self.slope) = (1.0, 0.0);
        }
    }

    /// The gain for a sample of this level. `step` is asked at the end of each step: it gets the
    /// peak and says what the gain shall be, in dB.
    #[inline(always)]
    pub fn next(&mut self, level: f32, mut step: impl FnMut(f32) -> f32) -> f32 {
        if self.count == STEP {
            self.aim(step(self.peak));
        }
        self.count += 1;
        if level > self.peak {
            self.peak = level;
        }
        self.gain + self.slope * self.count as f32
    }

    /// The gains for a run of samples: what [`next`](Self::next) gives, faster.
    #[inline(always)]
    pub fn run(
        &mut self,
        left: &[f32],
        right: &[f32],
        gains: &mut [f32],
        mut step: impl FnMut(f32) -> f32,
    ) {
        let mut at = 0;
        while at < gains.len() {
            if self.count == STEP {
                self.aim(step(self.peak));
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
}

/// The smooth compressor's gain: a held level, the curve round its knee, and the attack and the
/// release on what the curve makes of it, in dB.
#[derive(Clone, Debug)]
pub(crate) struct SmoothGain {
    /// The coefficients of one step.
    pub attack: f32,
    pub release: f32,
    hold: Hold,
    line: GainLine,
    follow: Follow,
    /// The most it has turned down since the block began, in dB.
    pub most: f32,
}

/// The reduction in dB: let go slowly, then followed by the attack.
#[derive(Clone, Copy, Debug, Default)]
struct Follow {
    release_db: f32,
    db: f32,
}

impl Follow {
    #[inline(always)]
    fn step(&mut self, wanted: f32, attack: f32, release: f32) -> f32 {
        let released = wanted + release * (self.release_db - wanted);
        self.release_db = released.max(wanted);
        self.db = self.release_db + attack * (self.db - self.release_db);
        if !(self.db > 1e-6 || self.release_db > 1e-6) {
            // At rest (or no number): exactly no reduction.
            (self.db, self.release_db) = (0.0, 0.0);
        }
        self.db
    }
}

impl SmoothGain {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            attack: 0.0,
            release: 0.0,
            hold: Hold::new(sample_rate),
            line: GainLine::new(),
            follow: Follow::default(),
            most: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.hold.reset();
        self.line = GainLine::new();
        self.follow = Follow::default();
        self.most = 0.0;
    }

    /// Begins to look for the most it turns down.
    pub fn start_block(&mut self) {
        self.most = self.follow.db;
    }

    pub fn is_sound(&self) -> bool {
        self.line.is_sound()
    }

    /// The gain for a sample of this level.
    #[inline(always)]
    pub fn next(&mut self, level: f32, curve: &Curve) -> f32 {
        let Self {
            attack,
            release,
            hold,
            line,
            follow,
            most,
        } = self;
        line.next(level, |peak| {
            let wanted = curve.reduction(level_db(hold.step(peak)));
            let db = follow.step(wanted, *attack, *release);
            *most = most.max(db);
            -db
        })
    }

    /// The gains for a run of samples: what [`next`](Self::next) gives, faster.
    pub fn run(&mut self, left: &[f32], right: &[f32], curve: &Curve, gains: &mut [f32]) {
        let Self {
            attack,
            release,
            hold,
            line,
            follow,
            most,
        } = self;
        line.run(left, right, gains, |peak| {
            let wanted = curve.reduction(level_db(hold.step(peak)));
            let db = follow.step(wanted, *attack, *release);
            *most = most.max(db);
            -db
        });
    }

    /// Time that passes in silence.
    pub fn skip(&mut self, samples: usize, curve: &Curve) {
        let resting =
            self.line.at_rest() && self.line.peak == 0.0 && self.hold.is_empty() && samples > 0;
        if !resting {
            for _ in 0..samples {
                self.next(0.0, curve);
            }
            return;
        }
        // Only the places in the step and in the hold move on.
        let steps = self.line.skip(samples);
        self.hold.pass(steps as u32 % self.hold.steps);
    }
}

/// Narrows the sound an effect listens to: only what is above one frequency and below another,
/// 12 dB an octave. So a compressor does not pump with the bass, or hears only the kick of a
/// drum kit.
#[derive(Clone, Debug)]
pub(crate) struct KeyFilter {
    sample_rate: f32,
    low: Option<f32>,
    high: Option<f32>,
    filters: [Svf<2>; 2],
}

impl KeyFilter {
    /// At or under this the low end is open, at or over that the high one.
    pub const LOW_OFF: f32 = 20.0;
    pub const HIGH_OFF: f32 = 20_000.0;

    pub fn new(sample_rate: f32) -> KeyFilter {
        KeyFilter {
            sample_rate,
            low: None,
            high: None,
            filters: [Svf::new(); 2],
        }
    }

    pub fn is_open(&self) -> bool {
        self.low.is_none() && self.high.is_none()
    }

    pub fn reset(&mut self) {
        self.filters.iter_mut().for_each(Svf::reset);
    }

    fn tune(&mut self, which: usize, hz: Option<f32>) {
        match hz {
            Some(hz) => self.filters[which].tune(hz, std::f32::consts::SQRT_2, self.sample_rate),
            None => self.filters[which].reset(),
        }
    }

    pub fn set_low_hz(&mut self, hz: f32) {
        if hz.is_finite() {
            self.low = (hz > Self::LOW_OFF).then_some(hz);
            self.tune(0, self.low);
        }
    }

    pub fn set_high_hz(&mut self, hz: f32) {
        if hz.is_finite() {
            self.high = (hz < Self::HIGH_OFF).then_some(hz);
            self.tune(1, self.high);
        }
    }

    pub fn run(&mut self, left: &mut [f32], right: &mut [f32]) {
        let [low, high] = &mut self.filters;
        if self.low.is_some() {
            for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                [*l, *r] = low.high_pass([*l, *r]);
            }
            low.flush();
        }
        if self.high.is_some() {
            for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                [*l, *r] = high.next([*l, *r]).low;
            }
            high.flush();
        }
    }
}

/// Lets what an effect listens to be heard instead of what it makes, for somebody who wants to
/// know what sets it off.
#[derive(Clone, Debug)]
pub(crate) struct Monitor {
    /// How much of it is in the output.
    share: Ramp,
    frames: u32,
}

impl Monitor {
    pub fn new(sample_rate: f32) -> Monitor {
        Monitor {
            share: Ramp::new(0.0),
            frames: ramp_frames(sample_rate),
        }
    }

    pub fn reset(&mut self) {
        self.share.snap();
    }

    /// Whether the output is on its way to it or back.
    pub fn changing(&self) -> bool {
        self.share.moving()
    }

    /// Fades it in or out; at once if the effect does not `sound`.
    pub fn listen(&mut self, on: bool, sound: bool) {
        let frames = if sound { self.frames } else { 0 };
        self.share.set(on as u8 as f32, frames);
    }

    /// Makes the output of what was heard as far as somebody listens to it.
    pub fn sound(&mut self, left: &mut [f32], right: &mut [f32], heard: [&[f32]; 2]) {
        if !self.share.moving() && self.share.value() == 0.0 {
            return;
        }
        let heard = heard[0].iter().zip(heard[1]);
        for ((l, r), (heard_l, heard_r)) in left.iter_mut().zip(right).zip(heard) {
            let share = self.share.next();
            *l += (heard_l - *l) * share;
            *r += (heard_r - *r) * share;
        }
    }
}

/// What an effect listens to: its own sound or another one, as its filters leave it.
#[derive(Clone, Debug)]
pub(crate) struct Heard {
    pub filter: KeyFilter,
    pub monitor: Monitor,
}

impl Heard {
    pub fn new(sample_rate: f32) -> Heard {
        Heard {
            filter: KeyFilter::new(sample_rate),
            monitor: Monitor::new(sample_rate),
        }
    }

    pub fn reset(&mut self) {
        self.filter.reset();
        self.monitor.reset();
    }

    /// Copies and filters what there is to listen to, at most [`CHUNK`] samples.
    pub fn take<'a>(
        &mut self,
        from: [&[f32]; 2],
        into: &'a mut [[f32; CHUNK]; 2],
    ) -> [&'a [f32]; 2] {
        let frames = from[0].len();
        let [left, right] = into;
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        left.copy_from_slice(from[0]);
        right.copy_from_slice(from[1]);
        if !self.filter.is_open() {
            self.filter.run(left, right);
        }
        [left, right]
    }
}
