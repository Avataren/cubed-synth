//! An echo: a tape machine's, that darkens, warms and wavers with every round, or
//! a digital one that repeats what it heard.
//!
//! On tape the time between the heads is a length of tape over its speed, and
//! everything a real machine does follows from that: a new time is a motor that
//! runs up or down and bends the pitch of what is on the tape until it is there,
//! and wow and flutter are a speed that is never quite even. The round trip ends
//! in the tape's saturation, so a feedback above 1 swells into a drone and no
//! further.
//!
//! With `tempo_sync` the time is a note value at the song's tempo, whatever `time` says; one that is
//! longer than the tape is halved until it fits. A new tempo is a new time, and is gone to as any is:
//! by the motor, or in a digital echo by a cross-fade.

use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::kit::{self, sin_cycle, time_coef};
use super::lines::{self, Ramp, SincLine, CHUNK, COUNT};
use super::{Context, EffectModule};
use crate::beat::{echo_seconds, Beat, DEFAULT_BPM, DOTTED_EIGHTH, NOTE_VALUES};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const MODE: usize = 1;
const TIME: usize = 2;
const RIGHT_TIME: usize = 3;
const FEEDBACK: usize = 4;
const PING_PONG: usize = 5;
const LOW_CUT: usize = 6;
const HIGH_CUT: usize = 7;
const WOW: usize = 8;
const DRIVE: usize = 9;
const MIX: usize = 10;
const TEMPO_SYNC: usize = 11;
const DIVISION: usize = 12;
const PARAMS: usize = 13;

const MAX_MS: f32 = 2000.0;
const OPEN: f32 = 20_000.0;

/// The speed's unevenness at full wow: how often, and how much of the speed. Two
/// slow waves of the reels, two quick ones of the capstan; their times have no
/// common multiple, so no two rounds are alike.
const WAVES: [(f32, f32); 4] = [(0.31, 0.0024), (0.73, 0.0036), (6.3, 0.0018), (9.1, 0.0009)];

/// The all-passes of the half-band filter (as in `kit::Oversample2`), a pair for
/// each step: one for either branch.
const HALF_BAND: [[f32; 2]; 4] = [
    [0.047_289_853, 0.172_780_6],
    [0.338_517_96, 0.506_977_7],
    [0.655_273_1, 0.776_489_9],
    [0.874_512_6, 0.958_945_7],
];
/// How late the saturation is, in samples, where most of the sound is.
const SATURATION_LATE: f32 = 2.86;

/// The tape's saturation at twice the sample rate, so that its overtones do not
/// fold back: both sides at once, as the lanes of a vector (left, right; for each
/// the filter's two branches).
#[derive(Clone, Copy)]
struct Saturation {
    up: [f32x4; 5],
    down: [f32x4; 5],
}

impl Saturation {
    fn new() -> Saturation {
        Saturation {
            up: [f32x4::splat(0.0); 5],
            down: [f32x4::splat(0.0); 5],
        }
    }

    /// The chain of all-passes: a stage's last output is the next one's last
    /// input.
    #[inline(always)]
    fn branches(state: &mut [f32x4; 5], mut x: f32x4) -> f32x4 {
        for (k, [a, b]) in HALF_BAND.into_iter().enumerate() {
            let y = (x - state[k + 1]) * f32x4::from_array([a, b, a, b]) + state[k];
            state[k] = x;
            x = y;
        }
        state[4] = x;
        x
    }

    /// A run of both sides, `drive` more with every frame.
    #[inline(always)]
    fn run(&mut self, x: &mut [[f32; CHUNK]; 2], n: usize, drive: (f32, f32)) {
        let v = f32x4::splat;
        let (mut up, mut down) = (self.up, self.down);
        let [left, right] = x;
        for (i, (l, r)) in left.iter_mut().zip(right).take(n).enumerate() {
            let x = Self::branches(&mut up, f32x4::from_array([*l, *l, *r, *r]));
            // `tanh(drive * x) / drive`: small sounds pass as they are. (The
            // fraction is `kit::tanh`'s.)
            let drive = v(drive.0 + drive.1 * i as f32);
            let x = (x * drive).simd_max(v(-4.97)).simd_min(v(4.97));
            let x2 = x * x;
            let num = x * (v(135_135.0) + x2 * (v(17_325.0) + x2 * (v(378.0) + x2)));
            let den = v(135_135.0) + x2 * (v(62_370.0) + x2 * (v(3_150.0) + x2 * v(28.0)));
            let [a, b, c, d] = (num / (den * drive)).to_array();
            // The later of the two samples goes through the first branch.
            let x = Self::branches(&mut down, f32x4::from_array([b, a, d, c]));
            let [a, b, c, d] = x.to_array();
            *l = 0.5 * (a + b);
            *r = 0.5 * (c + d);
        }
        (self.up, self.down) = (up, down);
    }

    fn flush(&mut self) {
        for s in self.up.iter_mut().chain(&mut self.down) {
            kit::flush(s.as_mut_array());
        }
    }
}

/// A playback head a side: how far behind the recording head it is.
#[derive(Clone, Copy, Default)]
struct Head {
    /// It follows the motor; otherwise it stands still, at whole samples.
    tape: bool,
    from: [f32; 2],
    to: [f32; 2],
}

/// What sets a side's time: how far apart the heads are in samples, and how fast
/// that changes.
#[derive(Clone, Copy, Default)]
struct Motor {
    time: f32,
    speed: f32,
}

/// The filters of the round trip, a low cut and a high cut of one pole each.
#[derive(Clone, Copy, Default)]
struct Filter {
    low: f32,
    x: f32,
    y: f32,
}

pub struct TapeDelay {
    /// What is louder in the input is an accident. Not a setting: it stays when the rest is reset.
    loudest: f32,
    rate: f32,
    settings: [f32; PARAMS],
    changed: bool,
    started: bool,
    pos: usize,

    lines: [SincLine; 2],
    filters: [Filter; 2],
    saturation: Saturation,

    motors: [Motor; 2],
    /// How much of a new speed, and of the way that is left, a chunk covers.
    inertia: [f32; 2],
    /// Where each of the waves of the speed is, and how strong they are.
    waves: [f32; WAVES.len()],
    wow: Ramp,

    /// The head that is heard, and the one that is faded in for a jump.
    head: Head,
    next: Option<Head>,
    fade: f32,
    fade_step: f32,

    feedback: Ramp,
    cross: Ramp,
    dry: Ramp,
    wet: Ramp,
    drive: Ramp,
    /// How much of the saturation is heard: none in a digital echo.
    warmth: Ramp,
    /// Low cut, and the high cut's three coefficients.
    coefs: [Ramp; 4],
    smooth: f32,

    silence: usize,
    /// Nothing was recorded since it was built or cleared.
    blank: bool,
    /// The song's beat from the next frame on, and its tempo now.
    beat: Beat,
    bpm: f64,
}

impl EffectModule for TapeDelay {
    const SPEC: NodeSpec = NodeSpec::module(
        "tape_delay",
        "Tape delay",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration("mode", "Mode", &["Tape", "Digital"], 0),
            ParamSpec::float("time", "Time", 1.0, MAX_MS as f64, 375.0)
                .unit("ms")
                .log(),
            ParamSpec::float("right_time", "Right time", 0.5, 1.0, 1.0).unit("x"),
            ParamSpec::float("feedback", "Feedback", 0.0, 1.1, 0.4),
            ParamSpec::float("ping_pong", "Ping-pong", 0.0, 1.0, 0.0),
            ParamSpec::float("low_cut", "Low cut", 20.0, 1000.0, 120.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("high_cut", "High cut", 1000.0, OPEN as f64, 6000.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("wow", "Wow", 0.0, 1.0, 0.25),
            ParamSpec::float("drive", "Drive", 0.0, 24.0, 6.0).unit("dB"),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 0.3),
            ParamSpec::boolean("tempo_sync", "Sync to the tempo", false).fresh(1.0),
            ParamSpec::enumeration(
                "division",
                "An echo comes after",
                NOTE_VALUES,
                DOTTED_EIGHTH,
            ),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate;
        let longest = (MAX_MS * 0.001 * rate) as usize + (0.005 * rate) as usize;
        let ramp = Ramp::default();
        TapeDelay {
            loudest: lines::LOUDEST,
            rate,
            settings: std::array::from_fn(|i| Self::SPEC.params[i].default as f32),
            changed: true,
            started: false,
            pos: 0,
            lines: std::array::from_fn(|_| SincLine::new(longest)),
            filters: Default::default(),
            saturation: Saturation::new(),
            motors: Default::default(),
            inertia: [0.01, 0.06].map(|seconds| time_coef(seconds, rate / CHUNK as f32)),
            waves: waves(),
            wow: ramp,
            head: Head::default(),
            next: None,
            fade: 0.0,
            fade_step: 1.0 / (0.03 * rate / CHUNK as f32).ceil(),
            feedback: ramp,
            cross: ramp,
            dry: ramp,
            wet: ramp,
            drive: ramp,
            warmth: ramp,
            coefs: [ramp; 4],
            smooth: time_coef(0.012, rate / CHUNK as f32),
            silence: 0,
            blank: true,
            beat: Beat::untold(rate),
            bpm: DEFAULT_BPM,
        }
    }

    fn lift(&mut self) {
        self.loudest = lines::LOUDEST * kit::LIFT;
    }

    fn beat(&mut self, beat: &Beat) {
        self.beat = *beat;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if let Some(setting) = self.settings.get_mut(index) {
            *setting = value;
            self.changed = true;
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut at = 0;
        while at < left.len() {
            if self.pos == 0 {
                self.bpm = self.beat.bpm(at);
                self.control();
            }
            let n = (CHUNK - self.pos).min(left.len() - at);
            self.chunk(&mut left[at..at + n], &mut right[at..at + n]);
            self.pos = (self.pos + n) % CHUNK;
            at += n;
        }
        self.beat = self.beat.after(at);
    }

    /// It notices by itself when nothing rings any more, and then only its
    /// movement goes on.
    fn memory_samples(&self) -> Option<usize> {
        None
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(SincLine::clear);
        self.filters = Default::default();
        self.saturation = Saturation::new();
        self.waves = waves();
        self.pos = 0;
        self.next = None;
        self.started = false;
        self.changed = true;
        self.silence = 0;
        self.blank = true;
    }
}

/// Where the waves of the speed are at the start.
fn waves() -> [f32; WAVES.len()] {
    std::array::from_fn(|i| lines::frac(i as f32 * 0.618_034))
}

/// The peaks of a part of a patch in a mix.
const USUAL: f32 = 0.3;

/// The saturation, linear up to `limit / 2` and never above `limit`.
#[inline(always)]
fn hold(x: f32, limit: f32) -> f32 {
    let knee = 0.5 * limit;
    let over = (x.abs() - knee).max(0.0);
    let held = x.abs() - over + knee * kit::tanh(over / knee);
    held.copysign(x)
}

/// How loud a digital echo can get: it is clean up to full scale.
const DIGITAL_LIMIT: f32 = 2.0;

impl TapeDelay {
    fn tape(&self) -> bool {
        self.settings[MODE] == 0.0
    }

    /// How far the heads are to be apart, in milliseconds.
    fn time(&self) -> f32 {
        if self.settings[TEMPO_SYNC] < 0.5 {
            return self.settings[TIME];
        }
        let division = self.settings[DIVISION] as usize;
        1_000.0 * echo_seconds(division, self.bpm, f64::from(MAX_MS) * 0.001) as f32
    }

    /// Whether nothing is left on the tape.
    fn is_empty(&self) -> bool {
        self.blank || self.silence as f32 > (MAX_MS + 100.0) * 0.001 * self.rate
    }

    fn apply(&mut self) {
        self.changed = false;
        let s = &self.settings;
        self.feedback.target = s[FEEDBACK];
        self.cross.target = s[PING_PONG];
        self.wow.target = s[WOW];
        // At 0 dB a full-scale peak is just rounded off.
        let drive = kit::db_gain(s[DRIVE] - 6.0);
        self.drive.target = drive;
        self.warmth.target = self.tape() as u8 as f32;
        // What the saturation takes from a sound of usual level is given back
        // after it, outside the round trip.
        let given = if self.tape() {
            drive * USUAL / kit::tanh(drive * USUAL)
        } else {
            1.0
        };
        let turn = s[MIX] * std::f32::consts::FRAC_PI_2;
        self.dry.target = turn.cos();
        self.wet.target = if s[MIX] > 0.0 {
            given * turn.sin()
        } else {
            0.0
        };
        self.coefs[0].target = kit::one_pole(s[LOW_CUT], self.rate);
        // One pole at the cut's frequency, and a zero that gives it the level an
        // analogue filter has at the top of the spectrum: the repeats darken at
        // the same pace at every sample rate.
        let (pole, top) = if s[HIGH_CUT] >= OPEN {
            (0.0, 1.0)
        } else {
            let half = 0.5 * self.rate;
            let ratio = half / s[HIGH_CUT];
            (
                1.0 - kit::one_pole(s[HIGH_CUT], self.rate),
                1.0 / (1.0 + ratio * ratio).sqrt(),
            )
        };
        self.coefs[1].target = 0.5 * ((1.0 - pole) + top * (1.0 + pole));
        self.coefs[2].target = 0.5 * ((1.0 - pole) - top * (1.0 + pole));
        self.coefs[3].target = pole;
    }

    fn ramps(&mut self) -> impl Iterator<Item = &mut Ramp> {
        [
            &mut self.feedback,
            &mut self.cross,
            &mut self.dry,
            &mut self.wet,
            &mut self.drive,
            &mut self.warmth,
            &mut self.wow,
        ]
        .into_iter()
        .chain(&mut self.coefs)
    }

    /// Moves everything on by a chunk.
    fn control(&mut self) {
        if self.changed {
            self.apply();
        }
        let start = !self.started;
        let tape = self.tape();
        let time = self.time();
        let want = [1.0, self.settings[RIGHT_TIME]].map(|ratio| ratio * time * 0.001 * self.rate);
        if start {
            self.started = true;
            self.ramps().for_each(Ramp::snap);
        }
        let smooth = self.smooth;
        self.ramps().for_each(|ramp| ramp.advance(smooth));

        // The motors. They land softly, and on the way they play the tape at most
        // an octave up or down.
        let chunk = CHUNK as f32;
        let [start_up, land] = self.inertia;
        // (A song that begins at another tempo finds the motors there already: nobody hears them run.)
        let unheard = self.settings[TEMPO_SYNC] >= 0.5 && self.is_empty();
        let idle = unheard || !(self.head.tape || self.next.is_some_and(|next| next.tape));
        for (motor, want) in self.motors.iter_mut().zip(want) {
            let far = want - motor.time;
            if start || idle || (far.abs() < 0.01 && motor.speed.abs() < 1e-5) {
                *motor = Motor {
                    time: want,
                    speed: 0.0,
                };
            } else {
                let speed = (far * land / chunk).max(-1.0).min(0.5);
                motor.speed += start_up * (speed - motor.speed);
                motor.time += motor.speed * chunk;
            }
        }

        for (at, (hz, _)) in self.waves.iter_mut().zip(WAVES) {
            *at = lines::frac(*at + hz * chunk / self.rate);
        }
        let rolling = self.motors.map(|motor| self.rolling(motor.time));
        let still = want.map(f32::round);

        let whole = Head {
            tape,
            from: if tape { rolling } else { still },
            to: if tape { rolling } else { still },
        };
        if start {
            self.head = whole;
        }
        // A jump: the old head is faded over into the new one.
        if self.next.is_some() {
            self.fade += self.fade_step;
            if self.fade > 1.0 + 0.5 * self.fade_step {
                if let Some(next) = self.next.take() {
                    self.head = next;
                }
            }
        }
        let moved = self.head.tape != tape || (!tape && self.head.to != still);
        if self.next.is_none() && moved {
            self.next = Some(whole);
            self.fade = self.fade_step;
        }
        for head in std::iter::once(&mut self.head).chain(&mut self.next) {
            head.from = head.to;
            if head.tape {
                head.to = rolling;
            }
        }
        for f in &mut self.filters {
            for state in [&mut f.low, &mut f.x, &mut f.y] {
                kit::flush(std::slice::from_mut(state));
            }
        }
        self.saturation.flush();
    }

    /// The delay a tape gives whose heads are `time` samples apart at an even
    /// speed: what the unevenness has moved it since the sound was recorded.
    fn rolling(&self, time: f32) -> f32 {
        let wow = self.wow.to;
        let mut delay = time;
        for ((hz, depth), at) in WAVES.iter().zip(&self.waves) {
            let far = depth * wow * self.rate / (std::f32::consts::TAU * hz);
            let then = at - hz * time / self.rate;
            delay -= far * (sin_cycle(*at) - sin_cycle(then));
        }
        delay
    }

    /// Up to a chunk of frames, within the grid.
    fn chunk(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(CHUNK);
        let (left, right) = (&mut left[..n], &mut right[..n]);
        if lines::clean(left, right, self.loudest) {
            self.silence = 0;
            self.blank = false;
        }
        let (dry, dry_step) = self.dry.at(self.pos);
        // Longer than the tape: there is nothing left on it.
        if self.silence as f32 > (MAX_MS + 100.0) * 0.001 * self.rate {
            for i in 0..n {
                let dry = dry + dry_step * i as f32;
                left[i] *= dry;
                right[i] *= dry;
            }
            return;
        }
        // In runs that end before the heads would hear what the run records.
        let heads = std::iter::once(&self.head).chain(&self.next);
        let nearest = heads
            .flat_map(|head| head.from.into_iter().chain(head.to))
            .fold(f32::INFINITY, f32::min);
        let run = ((nearest - SATURATION_LATE - SincLine::NEAREST) as usize).max(1);
        let mut audible = false;
        let mut at = 0;
        while at < n {
            let end = (at + run).min(n);
            audible |= self.run(&mut left[at..end], &mut right[at..end], self.pos + at);
            at = end;
        }
        if audible {
            self.silence = 0;
        } else {
            self.silence += n;
        }
    }

    /// A run from frame `pos` of the chunk on; whether an echo is heard in it.
    #[inline(always)]
    fn run(&mut self, left: &mut [f32], right: &mut [f32], pos: usize) -> bool {
        let n = left.len().min(right.len()).min(CHUNK);
        let mut heard = [[0.0f32; CHUNK]; 2];
        self.play(&mut heard, n, pos);
        let [low, b0, b1, a1] = self.coefs.map(|c| c.to);
        for (f, heard) in self.filters.iter_mut().zip(&mut heard) {
            let mut state = *f;
            for x in &mut heard[..n] {
                state.low += low * (*x - state.low);
                let high = *x - state.low;
                state.y = b0 * high + b1 * state.x + a1 * state.y;
                state.x = high;
                *x = state.y;
            }
            *f = state;
            // Nothing may be added against denormals here: with a feedback above
            // 1 the smallest offset would come round until it is a drone.
            kit::flush(&mut heard[..n]);
        }

        let (feedback, feedback_step) = self.feedback.at(pos);
        let (cross, cross_step) = self.cross.at(pos);
        let mut into = [[0.0f32; CHUNK]; 2];
        for i in 0..n {
            let t = COUNT[i];
            let (l, r) = (heard[0][i], heard[1][i]);
            let cross = cross + cross_step * t;
            let feedback = feedback + feedback_step * t;
            // Ping-pong: both sides go in on the left, and each side's echo comes
            // back on the other.
            let middle = 0.5 * (left[i] + right[i]);
            into[0][i] = left[i] + cross * (middle - left[i]) + feedback * (l + cross * (r - l));
            into[1][i] = right[i] - cross * right[i] + feedback * (r + cross * (l - r));
        }

        let mut warm = into;
        for x in &mut into {
            for x in &mut x[..n] {
                *x = hold(*x, DIGITAL_LIMIT);
            }
        }
        let (tape, tape_step) = self.warmth.at(pos);
        if (tape, tape_step) != (0.0, 0.0) {
            self.saturation.run(&mut warm, n, self.drive.at(pos));
            for (x, warm) in into.iter_mut().zip(&warm) {
                for i in 0..n {
                    x[i] += (tape + tape_step * COUNT[i]) * (warm[i] - x[i]);
                }
            }
        }
        for (line, x) in self.lines.iter_mut().zip(&into) {
            line.record(&x[..n]);
        }

        let (dry, dry_step) = self.dry.at(pos);
        let (wet, wet_step) = self.wet.at(pos);
        for (x, heard) in [left, right].into_iter().zip(&heard) {
            for i in 0..n {
                let (dry, wet) = (dry + dry_step * COUNT[i], wet + wet_step * COUNT[i]);
                x[i] = dry * x[i] + wet * heard[i];
            }
        }
        lines::audible(&heard[0][..n]) | lines::audible(&heard[1][..n])
    }

    /// What the heads play over a run.
    #[inline(always)]
    fn play(&self, out: &mut [[f32; CHUNK]; 2], n: usize, pos: usize) {
        for (side, out) in out.iter_mut().enumerate() {
            let out = &mut out[..n];
            self.listen(&self.head, side, out, pos);
            if let Some(next) = &self.next {
                let mut to = [0.0f32; CHUNK];
                self.listen(next, side, &mut to[..n], pos);
                let step = self.fade_step * (1.0 / CHUNK as f32);
                let from = self.fade - self.fade_step + step * pos as f32;
                for (i, x) in out.iter_mut().enumerate() {
                    *x += (from + step * COUNT[i]) * (to[i] - *x);
                }
            }
        }
    }

    #[inline(always)]
    fn listen(&self, head: &Head, side: usize, out: &mut [f32], pos: usize) {
        let line = &self.lines[side];
        // The line counts from its last sample, which is the one before this run,
        // and a frame later in the run looks as much further ahead.
        if head.tape {
            let step = (head.to[side] - head.from[side]) * (1.0 / CHUNK as f32);
            let from = head.from[side] + step * pos as f32 - 1.0 - SATURATION_LATE;
            for (i, x) in out.iter_mut().enumerate() {
                *x = line.read(from + (step - 1.0) * COUNT[i]);
            }
        } else {
            let from = head.to[side] as usize - 1;
            for (i, x) in out.iter_mut().enumerate() {
                *x = line.tap(from - i);
            }
        }
    }
}

#[cfg(test)]
mod in_time_tests;

#[cfg(test)]
mod tests;
