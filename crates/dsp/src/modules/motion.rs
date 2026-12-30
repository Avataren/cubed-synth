//! Chorus, string ensemble, dimension, flanger and phaser: what moving delays
//! and moving notches do to a sound.
//!
//! The dry sound goes through as it came, sample for sample; only the copies are
//! filtered and delayed. A delay that moves is read between samples, and a plain
//! interpolation dulls the highs there and makes them flutter. So the lines are
//! kept at twice the rate (the samples in between come from a half-band filter
//! once, when they are written) and read through a six-point polynomial, which
//! leaves a stray tone 80 dB under a 10 kHz one.

use cubed_simd::f32x4;

use super::kit::{self, sin_cycle, time_coef};
use super::lines::{self, frac, kaiser, sinc, Ramp, Ring, SincLine, CHUNK, COUNT, TRACE};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const MODE: usize = 1;
const RATE: usize = 2;
const DEPTH: usize = 3;
const DELAY: usize = 4;
const FEEDBACK: usize = 5;
const STAGES: usize = 6;
const CENTRE: usize = 7;
const SPREAD: usize = 8;
const TONE: usize = 9;
const MIX: usize = 10;
const PARAMS: usize = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// One copy a side whose delay rises and falls in a line, the right side's
    /// against the left's (the chorus of a Juno).
    Chorus,
    /// Three copies a side a third of a turn apart, each moved by a slow wave and
    /// a fast one (the string machines of the seventies).
    Ensemble,
    /// Two copies in opposite motion, each side taking the other's turned round
    /// above the bass: wide, with hardly any motion to hear.
    Dimension,
    /// A copy so close that its notches are heard, and heard to move.
    Flanger,
    /// Notches from a chain of all-passes: as many as it has pairs of stages,
    /// spread out in octaves, not in Hz as a delay's.
    Phaser,
}

const MODES: [Mode; 5] = [
    Mode::Chorus,
    Mode::Ensemble,
    Mode::Dimension,
    Mode::Flanger,
    Mode::Phaser,
];
impl Mode {
    /// Whether it reads the lines at twice the rate.
    fn copies(self) -> bool {
        matches!(self, Mode::Chorus | Mode::Ensemble | Mode::Dimension)
    }
}

const STAGE_COUNTS: [usize; 4] = [4, 6, 8, 12];
const MAX_STAGES: usize = 12;
const MAX_DELAY_MS: f32 = 20.0;
/// How far a tap may wander beyond the delay setting.
const MAX_SWING_MS: f32 = 6.0;

// ---------------------------------------------------------------------------
// Delay lines

/// The taps of the half-band filter, and how late the samples in between are.
const HALF_TAPS: usize = 24;
const HALF_LATE: usize = HALF_TAPS / 2;
/// The shortest delay a tap can have, in samples.
const NEAREST: f32 = HALF_LATE as f32 + 2.0;

/// The filter's first half (it is symmetric): a windowed sinc between two
/// samples.
fn half_band() -> [f32; HALF_LATE] {
    let mut taps = [0.0; HALF_LATE];
    for (k, tap) in taps.iter_mut().enumerate() {
        let x = HALF_LATE as f64 - 0.5 - k as f64;
        *tap = (sinc(x) * kaiser(x / HALF_LATE as f64, 6.5)) as f32;
    }
    let sum: f32 = taps.iter().sum();
    taps.map(|tap| 0.5 * tap / sum)
}

/// A delay line at twice the rate, as two: the samples, and what lies between
/// each and the next.
struct Line {
    samples: Ring,
    between: Ring,
    taps: [f32; HALF_LATE],
}

impl Line {
    fn new(longest: usize) -> Line {
        Line {
            samples: Ring::new(longest),
            between: Ring::new(longest),
            taps: half_band(),
        }
    }

    fn write(&mut self, x: &[f32]) {
        let n = x.len().min(CHUNK);
        self.samples.put(&x[..n]);
        let around = self.samples.run(HALF_TAPS - 1, n + HALF_TAPS - 1);
        let mut between = [0.0f32; CHUNK];
        for (group, taps) in self.taps.chunks_exact(4).enumerate() {
            let k = 4 * group;
            let old = &around[k..k + n + 3];
            let new = &around[HALF_TAPS - 4 - k..HALF_TAPS - 1 - k + n];
            for (i, y) in between[..n].iter_mut().enumerate() {
                *y += taps[0] * (old[i] + new[i + 3])
                    + taps[1] * (old[i + 1] + new[i + 2])
                    + taps[2] * (old[i + 2] + new[i + 1])
                    + taps[3] * (old[i + 3] + new[i]);
            }
        }
        self.between.put(&between[..n]);
        self.samples.advance(n);
        self.between.advance(n);
    }

    /// Adds `gain` times what lies `delay` samples back (at least `NEAREST`),
    /// `slope` more with every sample, for each of the samples written last.
    #[inline(always)]
    fn read(&self, delay: f32, slope: f32, gain: f32, out: &mut [f32]) {
        let n = out.len().min(CHUNK);
        let (delay, slope) = (2.0 * delay, 2.0 * slope);
        let mut i = 0;
        while i < n {
            let whole = (delay + slope * i as f32) as i32;
            let mut end = n;
            if slope != 0.0 {
                let edge = if slope > 0.0 { whole + 1 } else { whole } as f32;
                end = (((edge - delay) / slope) as usize + 1).max(i + 1).min(n);
            }
            let m = end - i;
            // At twice the rate, a run steps over every other sample: over one of
            // the two rings only.
            let at = |ahead: i32| {
                let back = 2 * (n - i) as i32 + whole - ahead;
                if back & 1 == 0 {
                    self.samples.run((back / 2) as usize, m)
                } else {
                    let back = (back + 1) / 2 - HALF_LATE as i32;
                    self.between.run(back as usize, m)
                }
            };
            let (n2, n1, x0) = (&at(2)[..m], &at(1)[..m], &at(0)[..m]);
            let (x1, x2, x3) = (&at(-1)[..m], &at(-2)[..m], &at(-3)[..m]);
            let from = delay - whole as f32;
            let (out, count) = (&mut out[i..end][..m], &COUNT[i..end][..m]);
            for j in 0..m {
                let t = from + slope * count[j];
                // Lagrange's polynomial through six samples, by powers of `t`.
                let (n2, n1, x0, x1, x2, x3) = (n2[j], n1[j], x0[j], x1[j], x2[j], x3[j]);
                let c1 = (1.0 / 20.0) * n2 - 0.5 * n1 - (1.0 / 3.0) * x0 + x1 - 0.25 * x2
                    + (1.0 / 30.0) * x3;
                let c2 = (2.0 / 3.0) * (n1 + x1) - 1.25 * x0 - (1.0 / 24.0) * (n2 + x2);
                let c3 = (5.0 / 12.0) * x0 - (7.0 / 12.0) * x1 + (7.0 / 24.0) * x2
                    - (1.0 / 24.0) * (n2 + n1 + x3);
                let c4 = 0.25 * x0 - (1.0 / 6.0) * (n1 + x1) + (1.0 / 24.0) * (n2 + x2);
                let c5 =
                    (1.0 / 120.0) * (x3 - n2) + (1.0 / 24.0) * (n1 - x2) + (1.0 / 12.0) * (x1 - x0);
                out[j] += gain * (((((c5 * t + c4) * t + c3) * t + c2) * t + c1) * t + x0);
            }
            i = end;
        }
    }

    fn clear(&mut self) {
        self.samples.clear();
        self.between.clear();
    }
}

/// The chain of all-passes, both sides at once (as the first two lanes).
struct Phaser {
    /// The last input of the chain, then the output of every stage.
    y: [f32x4; MAX_STAGES + 1],
    /// The high-pass of what is fed back.
    low: f32x4,
}

impl Phaser {
    /// `N` stages over a run. `c` is the stages' coefficient and moves by
    /// `step`; `g` is the high-pass's gain.
    ///
    /// Every stage is `y = c * u + s` with `s` known from the sample before, so
    /// the whole chain is a gain and a sum, and the loop around it can be solved
    /// for its input: the feedback comes without a delay of a sample, and the
    /// peaks sit where the notches say they should.
    #[inline(always)]
    fn run<const N: usize>(
        &mut self,
        x: &mut [[f32; CHUNK]; 2],
        n: usize,
        c: [[f32; 2]; 2],
        feedback: (f32, f32),
        g: f32,
    ) {
        let v = f32x4::splat;
        let both = |x: [f32; 2]| f32x4::from_array([x[0], x[1], 0.0, 0.0]);
        let (mut c, step) = (both(c[0]), both(c[1]));
        let g = v(g);
        let mut y: [f32x4; MAX_STAGES + 1] = self.y;
        let mut low = self.low;
        let [left, right] = x;
        for i in 0..n {
            let mut sums = [v(0.0); MAX_STAGES];
            let mut gains = [v(0.0); MAX_STAGES];
            let (mut sum, mut gain) = (v(0.0), c);
            for k in 0..N {
                sum = c * sum + (y[k] - c * y[k + 1]);
                sums[k] = sum;
                gains[k] = gain;
                gain *= c;
            }
            let f = v(feedback.0 + feedback.1 * i as f32) * g;
            let input = f32x4::from_array([left[i], right[i], 0.0, 0.0]);
            let input = input + v(TRACE) + f * (sum - low);
            let input = input / (v(1.0) - f * gains[N - 1]);
            y[0] = input;
            for k in 0..N {
                y[k + 1] = sums[k] + gains[k] * input;
            }
            // Trapezoidal: `g * (y - low)` is what passed.
            let high = g * (y[N] - low);
            low += (y[N] - high - low) * v(2.0);
            [left[i], right[i], ..] = y[N].to_array();
            c += step;
        }
        self.y = y;
        self.low = low;
    }

    fn reset(&mut self) {
        self.y = [f32x4::splat(0.0); MAX_STAGES + 1];
        self.low = f32x4::splat(0.0);
    }
}

pub struct Motion {
    /// What is louder in the input is an accident. Not a setting: it stays when the rest is reset.
    loudest: f32,
    rate: f32,
    settings: [f32; PARAMS],
    started: bool,
    pos: usize,

    mode: Mode,
    stages: usize,
    /// How far the wet sound is faded out for a change of mode.
    duck: Ramp,
    /// The chunks until a new mode is let in.
    hold: f32,

    phase: f32,
    fast: f32,
    /// Every tap's delay in samples (or the phaser's coefficients).
    taps: [Ramp; 6],
    speed: Ramp,
    depth: Ramp,
    delay: Ramp,
    centre: Ramp,
    spread: Ramp,
    feedback: Ramp,
    dry: Ramp,
    wet: Ramp,
    tone: Ramp,
    smooth: f32,
    glide: f32,

    lines: [Line; 2],
    short: [SincLine; 2],
    phaser: Phaser,
    /// Per side: the wet sound's low-pass, the dimension's bass, the flanger's
    /// loop (a low-pass and a high-pass).
    toned: [f32; 2],
    bass: [f32; 2],
    loops: [[f32; 2]; 2],
    bass_coef: f32,
    loop_coefs: [f32; 2],
    bottom: f32,
    silence: usize,
}

const TONE_OPEN: f32 = 20_000.0;

impl EffectModule for Motion {
    const SPEC: NodeSpec = NodeSpec::module(
        "motion",
        "Motion",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration(
                "mode",
                "Mode",
                &["Chorus", "Ensemble", "Dimension", "Flanger", "Phaser"],
                0,
            ),
            ParamSpec::float("rate", "Rate", 0.02, 10.0, 0.6)
                .unit("Hz")
                .log(),
            ParamSpec::float("depth", "Depth", 0.0, 1.0, 0.5),
            ParamSpec::float("delay", "Delay", 0.5, MAX_DELAY_MS as f64, 6.0)
                .unit("ms")
                .log(),
            ParamSpec::float("feedback", "Feedback", -0.95, 0.95, 0.0),
            ParamSpec::enumeration("stages", "Stages", &["4", "6", "8", "12"], 1),
            ParamSpec::float("centre", "Centre", 100.0, 4000.0, 800.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("spread", "Spread", 0.0, 1.0, 1.0),
            ParamSpec::float("tone", "Tone", 1000.0, TONE_OPEN as f64, TONE_OPEN as f64)
                .unit("Hz")
                .log(),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 0.5),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate;
        let longest = ((MAX_DELAY_MS + MAX_SWING_MS) * 0.001 * rate) as usize + 8;
        let ramp = Ramp::default();
        Motion {
            loudest: lines::LOUDEST,
            rate,
            settings: std::array::from_fn(|i| Self::SPEC.params[i].default as f32),
            started: false,
            pos: 0,
            mode: Mode::Chorus,
            stages: 6,
            duck: ramp,
            hold: 0.0,
            phase: 0.0,
            fast: 0.0,
            taps: [ramp; 6],
            speed: ramp,
            depth: ramp,
            delay: ramp,
            centre: ramp,
            spread: ramp,
            feedback: ramp,
            dry: ramp,
            wet: ramp,
            tone: ramp,
            smooth: time_coef(0.012, rate / CHUNK as f32),
            glide: time_coef(0.08, rate / CHUNK as f32),
            lines: std::array::from_fn(|_| Line::new(longest)),
            short: std::array::from_fn(|_| SincLine::new(longest)),
            phaser: Phaser {
                y: [f32x4::splat(0.0); MAX_STAGES + 1],
                low: f32x4::splat(0.0),
            },
            toned: [0.0; 2],
            bass: [0.0; 2],
            loops: [[0.0; 2]; 2],
            bass_coef: kit::one_pole(250.0, rate),
            loop_coefs: [kit::one_pole(9000.0, rate), kit::one_pole(60.0, rate)],
            bottom: 1.0 / (1.0 + (std::f32::consts::PI * 120.0 / rate).tan()),
            silence: 0,
        }
    }

    fn lift(&mut self) {
        self.loudest = lines::LOUDEST * kit::LIFT;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if let Some(setting) = self.settings.get_mut(index) {
            *setting = value;
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut at = 0;
        while at < left.len() {
            if self.pos == 0 {
                self.control();
            }
            let n = (CHUNK - self.pos).min(left.len() - at);
            self.chunk(&mut left[at..at + n], &mut right[at..at + n]);
            self.pos = (self.pos + n) % CHUNK;
            at += n;
        }
    }

    /// It notices by itself when nothing rings any more, and then only its
    /// movement goes on.
    fn memory_samples(&self) -> Option<usize> {
        None
    }

    fn reset(&mut self) {
        self.clear();
        self.started = false;
        self.pos = 0;
        self.hold = 0.0;
        self.phase = 0.0;
        self.fast = 0.0;
        self.silence = 0;
    }
}

/// A line up from -1 to 1 and down again, as `sin_cycle` runs.
fn triangle(phase: f32) -> f32 {
    let x = phase + 0.25;
    let x = x - x.floor();
    1.0 - 4.0 * (x - 0.5).abs()
}

impl Motion {
    fn clear(&mut self) {
        self.lines.iter_mut().for_each(Line::clear);
        self.short.iter_mut().for_each(SincLine::clear);
        self.phaser.reset();
        self.toned = [0.0; 2];
        self.bass = [0.0; 2];
        self.loops = [[0.0; 2]; 2];
    }

    /// Moves everything on by a chunk.
    fn control(&mut self) {
        let s = self.settings;
        let mode = MODES[(s[MODE] as usize).min(MODES.len() - 1)];
        let stages = match mode {
            Mode::Phaser => STAGE_COUNTS[(s[STAGES] as usize).min(STAGE_COUNTS.len() - 1)],
            _ => self.stages,
        };
        let feedback = match mode {
            Mode::Flanger | Mode::Phaser => s[FEEDBACK],
            _ => 0.0,
        };
        self.depth.target = s[DEPTH];
        // In octaves, so that they glide evenly.
        self.speed.target = s[RATE].log2();
        self.delay.target = (s[DELAY] * 0.001 * self.rate).log2();
        self.centre.target = s[CENTRE].log2();
        self.spread.target = s[SPREAD];
        self.feedback.target = feedback;
        self.tone.target = if s[TONE] >= TONE_OPEN {
            1.0
        } else {
            kit::one_pole(s[TONE], self.rate)
        };
        let turn = s[MIX] * std::f32::consts::FRAC_PI_2;
        self.dry.target = turn.cos();
        // A loop is louder by what comes round.
        let level = (1.0 - feedback * feedback).sqrt();
        self.wet.target = if s[MIX] > 0.0 {
            level * turn.sin()
        } else {
            0.0
        };

        let start = !self.started;
        if start {
            self.started = true;
            self.mode = mode;
            self.stages = stages;
            self.duck.to = 1.0;
            for ramp in self.slow() {
                ramp.snap();
            }
        }
        // Another mode comes in when the old one has faded out, and is heard once
        // its lines are full.
        let mut fresh = start;
        self.duck.from = self.duck.to;
        let step = CHUNK as f32 / (0.01 * self.rate);
        if (self.mode, self.stages) != (mode, stages) {
            self.duck.to = (self.duck.to - step).max(0.0);
            if self.duck.from == 0.0 {
                if !(self.mode.copies() && mode.copies()) {
                    self.clear();
                    self.hold = (MAX_DELAY_MS + MAX_SWING_MS) * 0.001 * self.rate / CHUNK as f32;
                }
                self.mode = mode;
                self.stages = stages;
                fresh = true;
            }
        } else if self.hold > 0.0 {
            self.hold -= 1.0;
        } else {
            self.duck.to = (self.duck.to + step).min(1.0);
        }
        let (smooth, glide) = (self.smooth, self.glide);
        for ramp in self.slow() {
            ramp.advance(smooth);
        }
        // The delay bends the pitch while it moves: gently.
        self.delay.to = self.delay.from + glide * (self.delay.target - self.delay.from);

        let turns = CHUNK as f32 / self.rate;
        let speed = kit::exp2(self.speed.to);
        self.phase = frac(self.phase + speed * turns);
        self.fast = frac(self.fast + (10.0 * speed).min(8.0) * turns);
        for i in 0..self.taps.len() {
            let to = self.tap(i);
            let tap = &mut self.taps[i];
            tap.from = if fresh { to } else { tap.to };
            tap.to = to;
        }
        kit::flush(&mut self.toned);
        kit::flush(&mut self.bass);
        kit::flush(self.loops.as_flattened_mut());
        for y in &mut self.phaser.y {
            kit::flush(y.as_mut_array());
        }
        kit::flush(self.phaser.low.as_mut_array());
    }

    /// The numbers that follow the settings.
    fn slow(&mut self) -> [&mut Ramp; 9] {
        [
            &mut self.speed,
            &mut self.depth,
            &mut self.delay,
            &mut self.centre,
            &mut self.spread,
            &mut self.feedback,
            &mut self.dry,
            &mut self.wet,
            &mut self.tone,
        ]
    }

    /// Where tap `i` is at the end of the chunk (even taps are the left side's):
    /// its delay in samples, or the phaser's coefficient.
    fn tap(&self, i: usize) -> f32 {
        let per_ms = 0.001 * self.rate;
        let right = (i % 2) as f32 * self.spread.to;
        let (depth, delay) = (self.depth.to, kit::exp2(self.delay.to));
        // A swing of `ms` around the delay, as far as the delay leaves room.
        let around = |ms: f32, wave: f32| {
            let room = delay - NEAREST;
            delay + wave * (ms * per_ms).min(room.max(0.0))
        };
        // The faster it goes, the more a swing bends the pitch: take some back.
        let calm = kit::exp2(0.5 * (0.8_f32.log2() - self.speed.to)).min(1.0);
        let samples = match self.mode {
            Mode::Chorus => around(3.6 * depth * calm, triangle(self.phase + 0.5 * right)),
            Mode::Ensemble => {
                let turn = (i / 2) as f32 / 3.0 + right / 6.0;
                let slow = sin_cycle(self.phase + turn);
                let fast = sin_cycle(self.fast + turn);
                around(4.3 * depth, 0.88 * slow + 0.12 * fast)
            }
            Mode::Dimension => around(2.4 * depth * calm, triangle(self.phase + 0.5 * right)),
            Mode::Flanger => {
                // From the delay setting down, four octaves at most.
                let wave = 0.5 + 0.5 * triangle(self.phase + 0.25 * right);
                delay * kit::exp2(-4.0 * depth * wave)
            }
            Mode::Phaser => {
                let wave = sin_cycle(self.phase + 0.25 * right);
                let hz = kit::exp2(self.centre.to + 2.0 * depth * wave);
                let tan = (std::f32::consts::PI * hz.min(0.45 * self.rate) / self.rate).tan();
                return (tan - 1.0) / (tan + 1.0);
            }
        };
        samples.max(if self.mode == Mode::Flanger {
            SincLine::NEAREST + 1.0
        } else {
            NEAREST
        })
    }

    /// Up to a chunk of frames, within the grid.
    fn chunk(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(CHUNK);
        let (left, right) = (&mut left[..n], &mut right[..n]);
        if lines::clean(left, right, self.loudest) {
            self.silence = 0;
        }
        let (dry, dry_step) = self.dry.at(self.pos);
        // Longer than any copy takes.
        if self.silence as f32 > 0.1 * self.rate {
            for i in 0..n {
                let dry = dry + dry_step * i as f32;
                left[i] *= dry;
                right[i] *= dry;
            }
            return;
        }

        let mut y = [[0.0f32; CHUNK]; 2];
        match self.mode {
            Mode::Chorus | Mode::Dimension => self.copies(left, right, &mut y, 1, 1.0),
            // Three copies, which have little in common.
            Mode::Ensemble => self.copies(left, right, &mut y, 3, 0.577_35),
            Mode::Flanger => self.flange(left, right, &mut y),
            Mode::Phaser => {
                y[0][..n].copy_from_slice(left);
                y[1][..n].copy_from_slice(right);
                let (l, r) = (self.taps[0].at(self.pos), self.taps[1].at(self.pos));
                let c = [[l.0, r.0], [l.1, r.1]];
                let (feedback, g) = (self.feedback.at(self.pos), self.bottom);
                match self.stages {
                    4 => self.phaser.run::<4>(&mut y, n, c, feedback, g),
                    6 => self.phaser.run::<6>(&mut y, n, c, feedback, g),
                    8 => self.phaser.run::<8>(&mut y, n, c, feedback, g),
                    _ => self.phaser.run::<12>(&mut y, n, c, feedback, g),
                }
            }
        }
        if self.mode == Mode::Dimension {
            // Each side takes the other's copy turned round, but not its bass:
            // enough to be wider than two copies alone, and little enough that
            // most of it is still there in mono.
            let [l, r] = &mut y;
            for i in 0..n {
                let (a, b) = (l[i], r[i]);
                self.bass[0] += self.bass_coef * (a - self.bass[0]);
                self.bass[1] += self.bass_coef * (b - self.bass[1]);
                l[i] = 0.944 * (a - 0.35 * (b - self.bass[1]));
                r[i] = 0.944 * (b - 0.35 * (a - self.bass[0]));
            }
        }
        let (tone, tone_step) = self.tone.at(self.pos);
        if tone < 1.0 || tone_step != 0.0 {
            for (y, low) in y.iter_mut().zip(&mut self.toned) {
                for (i, y) in y[..n].iter_mut().enumerate() {
                    *low += (tone + tone_step * i as f32) * (*y + TRACE - *low);
                    *y = *low;
                }
            }
        }
        let (wet, wet_step) = self.wet.at(self.pos);
        let (duck, duck_step) = self.duck.at(self.pos);
        if lines::audible(&y[0][..n]) | lines::audible(&y[1][..n]) {
            self.silence = 0;
        } else {
            self.silence += n;
        }
        for (x, y) in [left, right].into_iter().zip(&y) {
            for i in 0..n {
                let t = COUNT[i];
                let wet = (wet + wet_step * t) * (duck + duck_step * t);
                x[i] = (dry + dry_step * t) * x[i] + wet * y[i];
            }
        }
    }

    /// `voices` moving copies a side, each times `gain`.
    #[inline(always)]
    fn copies(
        &mut self,
        left: &[f32],
        right: &[f32],
        y: &mut [[f32; CHUNK]; 2],
        voices: usize,
        gain: f32,
    ) {
        for (side, x) in [left, right].into_iter().enumerate() {
            let line = &mut self.lines[side];
            line.write(x);
            for voice in 0..voices {
                let (delay, slope) = self.taps[2 * voice + side].at(self.pos);
                line.read(delay, slope, gain, &mut y[side][..x.len()]);
            }
        }
    }

    /// One copy a side in a loop.
    #[inline(always)]
    fn flange(&mut self, left: &[f32], right: &[f32], y: &mut [[f32; CHUNK]; 2]) {
        let (feedback, feedback_step) = self.feedback.at(self.pos);
        let [high, low] = self.loop_coefs;
        for (side, x) in [left, right].into_iter().enumerate() {
            let line = &mut self.short[side];
            let (delay, slope) = self.taps[side].at(self.pos);
            let [mut s1, mut s2] = self.loops[side];
            for (i, (x, y)) in x.iter().zip(&mut y[side]).enumerate() {
                let t = i as f32;
                // What comes round is a sample older than the line knows.
                let heard = line.read(delay + slope * t - 1.0);
                s1 += high * (heard - s1);
                s2 += low * (s1 - s2);
                line.write(x + TRACE + (feedback + feedback_step * t) * (s1 - s2));
                *y = heard;
            }
            self.loops[side] = [s1, s2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::lines::measure::*;
    use super::*;

    const CHORUS: f32 = 0.0;
    const ENSEMBLE: f32 = 1.0;
    const DIMENSION: f32 = 2.0;
    const FLANGER: f32 = 3.0;
    const PHASER: f32 = 4.0;
    const MODES: [f32; 5] = [CHORUS, ENSEMBLE, DIMENSION, FLANGER, PHASER];

    fn fold(x: &Stereo) -> Vec<f32> {
        x[0].iter().zip(&x[1]).map(|(l, r)| 0.5 * (l + r)).collect()
    }

    #[test]
    fn dry_is_untouched() {
        let x = [noise(20_000, 1, 0.9), noise(20_000, 2, 0.9)];
        for mode in MODES {
            let y = play::<Motion>(48_000.0, &[("mode", mode), ("mix", 0.0)], &x);
            assert_eq!(x, y, "mode {mode}");
        }
    }

    /// The moving copies are as bright as the sound they copy.
    #[test]
    fn the_highs_stay() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let x = noise(2 * rate as usize, 1, 0.5);
            let before = spectrum(&x, rate);
            for mode in [CHORUS, ENSEMBLE] {
                let settings = [("mode", mode), ("mix", 1.0)];
                let [l, r] = play::<Motion>(rate, &settings, &both(x.clone()));
                let after = [spectrum(&l, rate), spectrum(&r, rate)];
                let gain = |low: f64, high: f64| {
                    let sides = after.each_ref().map(|y| between(y, low, high));
                    db(0.5 * (sides[0] + sides[1]) / between(&before, low, high))
                };
                let middle = gain(500.0, 4000.0);
                for (low, high) in [(8000.0, 12_000.0), (15_000.0, 18_000.0)] {
                    let off = gain(low, high) - middle;
                    assert!(off.abs() < 0.6, "{rate}, mode {mode}, {low} Hz: {off} dB");
                }
            }
        }
    }

    /// No choice of mode is a jump in level, on its own or folded to mono.
    #[test]
    fn every_mode_is_as_loud_as_the_dry_sound_and_survives_mono() {
        let rate = 48_000.0;
        let x = both(noise(6 * 48_000, 1, 0.5));
        for mode in MODES {
            for mix in [0.5, 1.0] {
                let y = play::<Motion>(rate, &[("mode", mode), ("mix", mix)], &x);
                let level = db(0.5 * (power(&y[0]) + power(&y[1])) / power(&x[0]));
                // At half the copies add up with the dry sound in the bass.
                assert!((-1.5..2.0).contains(&level), "{mode}, {mix}: {level} dB");
                let mono = db(2.0 * power(&fold(&y)) / (power(&y[0]) + power(&y[1])));
                // The dimension's sides are in part each other's opposite.
                let least = if mode == DIMENSION && mix == 1.0 {
                    -7.5
                } else {
                    -3.0
                };
                assert!(mono > least, "{mode}, {mix}: {mono} dB in mono");
            }
        }
    }

    /// A string machine: three voices a third of a round apart, a slow and a
    /// quick swing of some cents, in tune in the middle, and wide.
    #[test]
    fn the_ensemble_swings_around_the_pitch() {
        let rate = 48_000.0;
        let x = both(sine(rate, 880.0, 8.0, 0.4));
        let [l, r] = play::<Motion>(rate, &[("mode", ENSEMBLE), ("mix", 1.0)], &x);
        let mut middle = 0.0;
        for side in [&l, &r] {
            let s = spectrum(&side[24_000..], rate);
            let (bins, width) = &s;
            let all = between(&s, 700.0, 1100.0);
            let from = (700.0 / width) as usize;
            let to = (1100.0 / width) as usize;
            let mean = (from..to).map(|k| bins[k] * k as f64).sum::<f64>() * width / all;
            let spread = (from..to)
                .map(|k| bins[k] * (k as f64 * width - mean).powi(2))
                .sum::<f64>();
            let spread = cents(880.0 + (spread / all).sqrt(), 880.0);
            assert!((5.0..25.0).contains(&spread), "spread {spread} cents");
            middle += 0.5 * cents(mean, 880.0);
        }
        // What one side is above the pitch the other is below it.
        assert!(middle.abs() < 0.5, "{middle} cents");
        // The level breathes but does not drop out.
        for (l, r) in l[24_000..].chunks(2400).zip(r[24_000..].chunks(2400)) {
            let level = db(0.5 * (power(l) + power(r)) / 0.08);
            assert!((-14.0..6.0).contains(&level), "{level} dB");
        }
    }

    /// Reading between the samples makes no tones of its own.
    #[test]
    fn a_moving_tone_has_no_strays() {
        let rate = 48_000.0;
        for (mode, most) in [
            (CHORUS, -60.0),
            (ENSEMBLE, -58.0),
            (FLANGER, -52.0),
            (PHASER, -90.0),
        ] {
            for hz in [1000.0, 5000.0, 10_000.0] {
                let settings = [("mode", mode), ("mix", 1.0)];
                let [y, _] = play::<Motion>(rate, &settings, &both(sine(rate, hz, 2.5, 0.5)));
                let y = spectrum(&y[24_000..], rate);
                let own = between(&y, hz - 400.0, hz + 400.0);
                let strays = between(&y, 20.0, hz - 400.0) + between(&y, hz + 400.0, 24_000.0);
                let strays = db(strays / own);
                assert!(strays < most, "mode {mode}, {hz} Hz: {strays} dB");
            }
        }
    }

    /// Standing still, a phaser of `n` stages has its notches where the chain
    /// has turned half a round: at `centre * tan((2 k - 1) pi / 2 n)`. A digital
    /// all-pass squeezes what is near the top of the spectrum a little, and is
    /// exact at the centre.
    #[test]
    fn the_phaser_notches_are_where_they_belong() {
        for rate in [44_100.0, 96_000.0] {
            for (index, stages) in [(0.0, 4), (1.0, 6), (2.0, 8), (3.0, 12)] {
                let settings = [
                    ("mode", PHASER),
                    ("depth", 0.0),
                    ("stages", index),
                    ("centre", 800.0),
                    ("feedback", 0.0),
                    ("spread", 0.0),
                    ("mix", 0.5),
                ];
                let y = play::<Motion>(rate, &settings, &both(click(rate, 1.0)));
                let y = response(&y[0], rate);
                for k in 0..stages / 2 {
                    let turn = (2 * k + 1) as f64 * std::f64::consts::PI / (2 * stages) as f64;
                    let analogue = 800.0 * turn.tan();
                    let half = std::f64::consts::PI / rate as f64;
                    let want = ((800.0 * half).tan() * turn.tan()).atan() / half;
                    let squeezed = cents(want, analogue);
                    assert!(squeezed.abs() < 110.0, "{analogue} Hz: {squeezed} cents");
                    let around = (want * 0.93 / y.1) as usize..(want * 1.07 / y.1) as usize;
                    let lowest = around.min_by(|a, b| y.0[*a].total_cmp(&y.0[*b]));
                    let lowest = lowest.expect("a range");
                    let off = cents(lowest as f64 * y.1, want);
                    assert!(off.abs() < 6.0, "{rate}, {stages}: {want} Hz off by {off}");
                    let depth = db(y.0[lowest]);
                    assert!(depth < -30.0, "{rate}, {stages}, {want} Hz: {depth} dB");
                }
                // Beyond the notches as much passes as the chain's turn there says.
                let half = std::f64::consts::PI / rate as f64;
                let turn = ((800.0 * half).tan() / (15_000.0 * half).tan()).atan();
                let want = db(2.0 * (stages as f64 * turn).cos().powi(2));
                let top = db(y.0[(15_000.0 / y.1).round() as usize]);
                assert!(
                    (top - want).abs() < 0.2,
                    "{rate}, {stages}: {top} for {want} dB"
                );
            }
        }
    }

    /// Standing still, a flanger is a comb: with a delay of 2 ms its notches are
    /// at the odd multiples of 250 Hz.
    #[test]
    fn the_flanger_is_a_comb() {
        for rate in [44_100.0, 96_000.0] {
            let settings = [
                ("mode", FLANGER),
                ("depth", 0.0),
                ("delay", 2.0),
                ("feedback", 0.0),
                ("spread", 0.0),
                ("mix", 0.5),
            ];
            let y = play::<Motion>(rate, &settings, &both(click(rate, 1.0)));
            let y = response(&y[0], rate);
            for k in [0, 1, 5, 20] {
                let hz = 250.0 + 500.0 * k as f64;
                let notch = db(y.0[(hz / y.1).round() as usize]);
                let top = db(y.0[((hz + 250.0) / y.1).round() as usize]);
                assert!(notch < -25.0, "{rate}, {hz} Hz: {notch} dB");
                assert!((2.0..3.3).contains(&top), "{rate}, {hz} Hz: {top} dB");
            }
        }
    }

    #[test]
    fn the_strongest_feedback_rings_and_ends() {
        let rate = 48_000.0;
        for mode in [FLANGER, PHASER] {
            for feedback in [-0.95, 0.95] {
                for (rate_hz, depth) in [(0.1, 1.0), (10.0, 1.0), (1.0, 0.0)] {
                    let settings = [
                        ("mode", mode),
                        ("feedback", feedback),
                        ("rate", rate_hz),
                        ("depth", depth),
                        ("stages", 3.0),
                        ("mix", 1.0),
                    ];
                    let mut motion = build::<Motion>(rate, &settings);
                    let loud = run(&mut motion, &both(noise(96_000, 1, 1.0)));
                    assert!(
                        peak(&loud[0]) < 6.0,
                        "{mode}, {feedback}: {}",
                        peak(&loud[0])
                    );
                    let after = run(&mut motion, &both(silent(48_000)));
                    let left = peak(&after[0][36_000..]);
                    assert!(left < 1e-3, "{mode}, {feedback}: {left} left");
                }
            }
        }
    }

    #[test]
    fn no_setting_clicks() {
        let rate = 48_000.0;
        let x = sine(rate, 220.0, 2.0, 0.5);
        let changes = [
            ("rate", 5.0),
            ("depth", 1.0),
            ("depth", 0.0),
            ("delay", 18.0),
            ("delay", 0.5),
            ("feedback", -0.8),
            ("stages", 3.0),
            ("centre", 3000.0),
            ("spread", 0.0),
            ("tone", 1000.0),
            ("mix", 0.0),
            ("mix", 1.0),
            ("mode", CHORUS),
            ("mode", ENSEMBLE),
            ("mode", FLANGER),
            ("mode", PHASER),
        ];
        for mode in MODES {
            for (key, value) in changes {
                let settings = [("mode", mode), ("feedback", 0.5)];
                let mut motion = build::<Motion>(rate, &settings);
                run(&mut motion, &both(x[..48_000].to_vec()));
                set(&mut motion, key, value);
                let [y, _] = run(&mut motion, &both(x[48_000..].to_vec()));
                let click = peak(&band(&y, rate, 4000.0, 20_000.0)[1000..40_000]);
                assert!(click < 0.004, "mode {mode}, {key} {value}: {click}");
            }
        }
    }

    #[test]
    fn a_reset_is_a_fresh_start() {
        for mode in MODES {
            for before in MODES {
                resets::<Motion>(&[("mode", before)], &[("mode", mode), ("feedback", 0.5)]);
            }
        }
    }

    /// The same swing at every sample rate.
    #[test]
    fn it_moves_the_same_at_every_rate() {
        let swing = |rate: f32, mode: f32| -> Vec<f64> {
            let x = both(sine(rate, 500.0, 3.0, 0.5));
            let [y, _] = play::<Motion>(rate, &[("mode", mode)], &x);
            let part = (0.05 * rate) as usize;
            y.chunks_exact(part).map(|y| power(y).sqrt()).collect()
        };
        for mode in MODES {
            let (a, b) = (swing(44_100.0, mode), swing(96_000.0, mode));
            // The first part is the start, before the lines are full.
            for (i, (a, b)) in a.iter().zip(&b).enumerate().skip(2) {
                assert!((a - b).abs() < 0.012, "mode {mode}, part {i}: {a} and {b}");
            }
        }
    }
}
