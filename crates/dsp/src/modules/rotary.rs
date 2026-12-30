//! A Leslie rotary speaker: an amplifier that growls, a crossover, a treble horn
//! and a bass drum that turn against each other at speeds of their own, and two
//! microphones in front.
//!
//! What turns is heard three ways at once. The horn's mouth comes nearer and goes
//! away (a radius of 18 cm: 38 cents up and down at full speed, by Doppler), it
//! turns its loud side to the microphone and its back, and its treble beams far
//! more than its lows. The drum scoops the woofer's sound round, which moves its
//! level but hardly its pitch, and does nothing below what its size can steer.
//! (Julius Smith and others, "Doppler Simulation and the Leslie", DAFx 2002;
//! Jorge Herrera and others, "Discrete Time Emulation of the Leslie Speaker",
//! AES 2009.)
//!
//! The rotors are heavy: a change of speed takes the horn about a second and the
//! drum several, and that swelling between slow and fast is played like a note.

use super::kit::{self, sin_cycle, DelayLine};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const SPEED: usize = 1;
const HORN_SLOW: usize = 2;
const HORN_FAST: usize = 3;
const DRUM_RATIO: usize = 4;
const INERTIA: usize = 5;
const DRIVE: usize = 6;
const DEPTH: usize = 7;
const MIC_ANGLE: usize = 8;
const BALANCE: usize = 9;
const TONE: usize = 10;
const MIX: usize = 11;

const STOP: usize = 0;
const FAST: usize = 2;

/// Frames between two steps of the settings and the rotors' speeds, which go in
/// straight lines in between.
const TICK: usize = 32;
const GLIDE_SECONDS: f32 = 0.015;

const CROSSOVER_HZ: f32 = 800.0;
/// The horn's radius over the speed of sound.
const HORN_SECONDS: f32 = 0.18 / 343.0;
/// The drum's, whose scoop is a softer edge.
const DRUM_SECONDS: f32 = 0.05 / 343.0;
/// How far away both are kept: a little more than the horn's radius.
const AWAY_SECONDS: f32 = 0.0006;
/// The horn's back reaches the microphone by way of the cabinet's wall.
const REFLECTION_SECONDS: f32 = 0.0019;
const REFLECTION: f32 = 0.1;

/// How the level follows a rotor's angle, in dB: this times the cosine towards the
/// microphone, and an offset that keeps the mean power of a turn. (A decibel
/// scale gives the narrow loud lobe and wide quiet back of a real horn.)
const BROAD: [f32; 2] = [3.0, -0.5];
/// ... and that of the horn's treble, from here up.
const BEAM: [f32; 2] = [6.5, -2.2];
const BEAM_HZ: f32 = 1_800.0;
/// Under this the drum is too small to steer the sound.
const DRUM_STEERS_HZ: f32 = 150.0;

/// Seconds in which a rotor covers 63 % of a change, up and down. The horn is
/// light plastic; the drum is dragged up by a small motor and runs down by itself.
const HORN_TIMES: [f32; 2] = [0.3, 0.45];
const DRUM_TIMES: [f32; 2] = [2.0, 1.4];

/// The level the amplifier leaves as it is.
const DRIVE_REFERENCE: f32 = 0.35;

/// A second order state variable filter (Andrew Simper's), for its low-pass and
/// its high-pass.
#[derive(Clone, Copy, Default)]
struct Svf {
    g: f32,
    k: f32,
    a: f32,
    s: [f32; 2],
}

impl Svf {
    fn tune(&mut self, hz: f32, k: f32, rate: f32) {
        self.g = (std::f32::consts::PI * hz.min(0.45 * rate) / rate).tan();
        self.k = k;
        self.a = 1.0 / (1.0 + self.g * (self.g + k));
    }

    /// The low-pass and the high-pass.
    #[inline(always)]
    fn next(&mut self, x: f32) -> (f32, f32) {
        let [s1, s2] = self.s;
        let band = self.a * (s1 + self.g * (x - s2));
        let low = s2 + self.g * band;
        self.s = [2.0 * band - s1, 2.0 * low - s2];
        (low, x - self.k * band - low)
    }
}

/// A setting on its way: a straight line over each tick.
#[derive(Clone, Copy)]
struct Ramp {
    target: f32,
    at: f32,
    step: f32,
}

impl Ramp {
    fn new(value: f32) -> Ramp {
        Ramp {
            target: value,
            at: value,
            step: 0.0,
        }
    }

    fn snap(&mut self) {
        self.at = self.target;
        self.step = 0.0;
    }

    fn tick(&mut self, part: f32) {
        let way = self.target - self.at;
        if way.abs() < 1e-5 {
            self.snap();
        } else {
            self.step = way * part * (1.0 / TICK as f32);
        }
    }

    #[inline(always)]
    fn value(&self, i: usize) -> f32 {
        self.at + self.step * i as f32
    }
}

/// Something heavy that turns.
#[derive(Clone, Copy, Debug, Default)]
struct Rotor {
    /// Turns a second, and turns: 0 faces the middle between the microphones.
    speed: f32,
    angle: f32,
}

impl Rotor {
    /// A tick on. `times` up and down, in seconds; no target is the brake.
    fn turn(&mut self, target: Option<f32>, times: [f32; 2], dt: f32) {
        self.angle = (self.angle + self.speed * dt).rem_euclid(1.0);
        let (goal, time) = match target {
            Some(speed) if speed > self.speed => (speed, times[0]),
            Some(speed) => (speed, times[1]),
            // It comes to rest facing the front, as soft as a spring can be
            // without swinging back.
            None => {
                let ahead = 0.5 - (self.angle + 0.5).rem_euclid(1.0);
                (ahead * 0.25 / times[1], times[1])
            }
        };
        self.speed += (goal - self.speed) * (dt / time).min(1.0);
    }
}

/// How the sound gets from the rotors to a microphone, as it is at one moment.
#[derive(Clone, Copy, Default)]
struct Path {
    /// Delays in frames: of the horn, of its back by way of the wall, of the drum.
    horn: f32,
    wall: f32,
    drum: f32,
    /// Gains: of the horn's lows, its treble, its back, and of the drum.
    broad: f32,
    beam: f32,
    back: f32,
    scoop: f32,
}

impl Path {
    /// Each part as `f` makes it of this path's and `other`'s.
    fn with(self, other: Path, f: impl Fn(f32, f32) -> f32) -> Path {
        Path {
            horn: f(self.horn, other.horn),
            wall: f(self.wall, other.wall),
            drum: f(self.drum, other.drum),
            broad: f(self.broad, other.broad),
            beam: f(self.beam, other.beam),
            back: f(self.back, other.back),
            scoop: f(self.scoop, other.scoop),
        }
    }
}

pub struct Rotary {
    /// What is louder in the input is an accident. Not a setting: it stays when the rest is reset.
    loudest: f32,
    rate: f32,
    dt: f32,
    part: f32,
    mode: usize,
    horn_speeds: [f32; 2],
    drum_ratio: f32,
    inertia: f32,
    drive: Ramp,
    depth: Ramp,
    mic: Ramp,
    balance: Ramp,
    /// In octaves above 1 Hz.
    tone: Ramp,
    mix: Ramp,

    horn: Rotor,
    drum: Rotor,
    /// To the left and the right microphone, at the tick's start, and how it goes
    /// on per frame.
    paths: [Path; 2],
    path_steps: [Path; 2],
    /// The amplifier's last input.
    last: f32,
    /// A high-pass behind it, what came in last and went out: driven, a sound that is
    /// not alike up and down has a mean, and no loudspeaker plays that.
    coupling: [f32; 2],
    keep: f32,
    split: Svf,
    low: Svf,
    high: Svf,
    driver: Svf,
    horn_line: DelayLine,
    drum_line: DelayLine,
    beam: f32,
    beam_low: [f32; 2],
    steer: f32,
    drum_low: [f32; 2],
    left: usize,
    fresh: bool,
    /// Frames since something came in.
    quiet: usize,
}

type Run = [f32; TICK];

/// `x / sqrt(1 + x^2)` as its mean between two samples, which takes most of its
/// aliasing away: the difference of its integral over the step, solved for the
/// step so that nothing cancels (Parker and others, "Reducing the Aliasing of
/// Nonlinear Waveshaping Using Continuous-Time Convolution", DAFx 2016).
#[inline(always)]
fn soft(a: f32, b: f32) -> f32 {
    (a + b) / ((1.0 + a * a).sqrt() + (1.0 + b * b).sqrt())
}

/// Where frame `i` of `n` frames just written reads, `delay + step * i` back from
/// itself: whole frames back from the last one, and the rest.
#[inline(always)]
fn places(line: &DelayLine, delay: f32, step: f32, n: usize) -> ([i32; TICK], Run) {
    let (mut whole, mut rest) = ([0i32; TICK], [0.0; TICK]);
    let first = delay + (n - 1) as f32;
    let longest = line.max_delay();
    for i in 0..TICK {
        let back = (first + (step - 1.0) * i as f32).max(1.0).min(longest);
        // SAFETY: `max` and `min` made it a small positive number.
        let w = unsafe { back.to_int_unchecked::<i32>() };
        whole[i] = w;
        rest[i] = back - w as f32;
    }
    (whole, rest)
}

/// [`DelayLine::cubic`] for a run of frames whose delay goes in a straight line.
fn cubic_run(line: &DelayLine, delay: f32, step: f32, n: usize) -> Run {
    let (whole, f) = places(line, delay, step, n);
    let (mut ym, mut y0, mut y1, mut y2) = ([0.0; TICK], [0.0; TICK], [0.0; TICK], [0.0; TICK]);
    for i in 0..n.min(TICK) {
        let at = whole[i] as usize;
        ym[i] = line.tap(at - 1);
        y0[i] = line.tap(at);
        y1[i] = line.tap(at + 1);
        y2[i] = line.tap(at + 2);
    }
    let mut out: Run = [0.0; TICK];
    for i in 0..TICK {
        let c1 = 0.5 * (y1[i] - ym[i]);
        let c2 = ym[i] - 2.5 * y0[i] + 2.0 * y1[i] - 0.5 * y2[i];
        let c3 = 0.5 * (y2[i] - ym[i]) + 1.5 * (y0[i] - y1[i]);
        out[i] = ((c3 * f[i] + c2) * f[i] + c1) * f[i] + y0[i];
    }
    out
}

/// ... and [`DelayLine::linear`]: for the bass, and for what a wall has dulled.
fn linear_run(line: &DelayLine, delay: f32, step: f32, n: usize) -> Run {
    let (whole, f) = places(line, delay, step, n);
    let (mut y0, mut y1) = ([0.0; TICK], [0.0; TICK]);
    for i in 0..n.min(TICK) {
        let at = whole[i] as usize;
        y0[i] = line.tap(at);
        y1[i] = line.tap(at + 1);
    }
    let mut out: Run = [0.0; TICK];
    for i in 0..TICK {
        out[i] = y0[i] + f[i] * (y1[i] - y0[i]);
    }
    out
}

impl Rotary {
    fn snap(&mut self) {
        for ramp in self.ramps() {
            ramp.snap();
        }
        let (horn, drum) = self.speeds();
        self.horn.speed = horn.unwrap_or(0.0);
        self.drum.speed = drum.unwrap_or(0.0);
        self.tune_driver();
        self.path_steps = [Path::default(); 2];
        self.paths = self.paths_at(0.0);
    }

    /// The paths with the rotors `seconds` further on than their angles.
    fn paths_at(&self, seconds: f32) -> [Path; 2] {
        let horn = self.horn.angle + self.horn.speed * seconds;
        let drum = self.drum.angle + self.drum.speed * seconds;
        [-0.5, 0.5].map(|side| {
            let mic = side * self.mic.at;
            // How far each points at the microphone. (A cosine is a sine a quarter
            // turn on.) The drum turns the other way.
            let c = sin_cycle(horn + mic + 0.25);
            let d = sin_cycle(mic - drum + 0.25);
            let depth = self.depth.at;
            let level = |[swing, mean]: [f32; 2], c: f32| kit::db_gain(depth * (swing * c + mean));
            let nearer = HORN_SECONDS * depth * c;
            Path {
                horn: self.rate * (AWAY_SECONDS - nearer),
                wall: self.rate * (AWAY_SECONDS + REFLECTION_SECONDS + nearer),
                drum: self.rate * (AWAY_SECONDS - DRUM_SECONDS * depth * d),
                broad: level(BROAD, c),
                beam: level(BEAM, c),
                back: REFLECTION * depth * level(BEAM, -c),
                scoop: level(BROAD, d),
            }
        })
    }

    fn ramps(&mut self) -> [&mut Ramp; 6] {
        [
            &mut self.drive,
            &mut self.depth,
            &mut self.mic,
            &mut self.balance,
            &mut self.tone,
            &mut self.mix,
        ]
    }

    /// Where the horn and the drum are going.
    fn speeds(&self) -> (Option<f32>, Option<f32>) {
        let horn = match self.mode {
            STOP => return (None, None),
            FAST => self.horn_speeds[1],
            _ => self.horn_speeds[0],
        };
        (Some(horn), Some(horn * self.drum_ratio))
    }

    fn tune_driver(&mut self) {
        self.driver.tune(self.tone.at.exp2(), 1.0, self.rate);
    }

    fn tick(&mut self) {
        let part = self.part;
        for ramp in self.ramps() {
            ramp.at += ramp.step * TICK as f32;
            ramp.tick(part);
        }
        if self.tone.step != 0.0 {
            self.tune_driver();
        }
        let (horn, drum) = self.speeds();
        let times = |t: [f32; 2]| t.map(|t| t * self.inertia);
        self.horn.turn(horn, times(HORN_TIMES), self.dt);
        self.drum.turn(drum, times(DRUM_TIMES), self.dt);
        // Straight on from where the last tick ended to where the rotors are at
        // the end of this one.
        let ends = self.paths_at(self.dt);
        for ((path, step), end) in self.paths.iter_mut().zip(&mut self.path_steps).zip(ends) {
            *path = path.with(*step, |at, step| at + step * TICK as f32);
            *step = end.with(*path, |end, at| (end - at) * (1.0 / TICK as f32));
        }
    }

    /// Some frames of a tick, from its frame `from` on.
    fn run(&mut self, left: &mut [f32], right: &mut [f32], from: usize) {
        let n = left.len().min(right.len()).min(TICK);
        let (left, right) = (&mut left[..n], &mut right[..n]);

        // The amplifier. (Loops that do not go sample by sample run over a whole
        // tick: a length the compiler knows makes the fastest code.)
        let mut input = [0.0; TICK + 1];
        input[0] = self.last;
        for i in 0..n {
            input[i + 1] = 0.5 * (left[i] + right[i]);
        }
        self.last = input[n];
        // Halved: at 0 dB it is as good as clean.
        let drive = 0.5 * kit::db_gain(self.drive.value(from));
        let drive_step = (0.5 * kit::db_gain(self.drive.value(from + n)) - drive) / n as f32;
        let mut sound: Run = [0.0; TICK];
        for i in 0..TICK {
            let d = drive + drive_step * i as f32;
            let u = d * DRIVE_REFERENCE;
            let level = (1.0 + u * u).sqrt() / d;
            sound[i] = soft(d * input[i], d * input[i + 1]) * level;
        }

        // The crossover, fourth order (Linkwitz and Riley): its halves add up to
        // the whole at every frequency.
        let [mut before, mut level] = self.coupling;
        for x in &sound[..n] {
            level = (*x - before) + self.keep * level;
            before = *x;
            let (low, high) = self.split.next(level);
            let (low, _) = self.low.next(low);
            let (_, high) = self.high.next(high);
            let (high, _) = self.driver.next(high);
            self.horn_line.write(high);
            self.drum_line.write(low);
        }
        self.coupling = [before, level];

        for (side, out) in [left, right].into_iter().enumerate() {
            let step = self.path_steps[side];
            let path = self.paths[side].with(step, |at, step| at + step * from as f32);
            let horn = cubic_run(&self.horn_line, path.horn, step.horn, n);
            let wall = linear_run(&self.horn_line, path.wall, step.wall, n);
            let drum = linear_run(&self.drum_line, path.drum, step.drum, n);
            let (mut horn_low, mut drum_low) = ([0.0; TICK], [0.0; TICK]);
            let (mut a, mut b) = (self.beam_low[side], self.drum_low[side]);
            for i in 0..n {
                a += self.beam * (horn[i] - a);
                b += self.steer * (drum[i] - b);
                horn_low[i] = a;
                drum_low[i] = b;
            }
            (self.beam_low[side], self.drum_low[side]) = (a, b);
            let mut wet: Run = [0.0; TICK];
            for i in 0..TICK {
                let t = i as f32;
                let broad = path.broad + step.broad * t;
                let beam = path.beam + step.beam * t;
                let back = path.back + step.back * t;
                let scoop = path.scoop + step.scoop * t;
                let horn = beam * horn[i] + (broad - beam) * horn_low[i] + back * wall[i];
                let drum = scoop * drum[i] + (1.0 - scoop) * drum_low[i];
                let balance = 2.0 * self.balance.value(from + i);
                wet[i] = horn * balance.min(1.0) + drum * (2.0 - balance).min(1.0);
            }
            for (i, (out, wet)) in out.iter_mut().zip(wet).enumerate() {
                *out += self.mix.value(from + i) * (wet - *out);
            }
        }
    }
}

impl EffectModule for Rotary {
    const SPEC: NodeSpec = NodeSpec::module(
        "rotary",
        "Rotary speaker",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration("speed", "Speed", &["Stop", "Slow", "Fast"], 1).glides(),
            ParamSpec::float("horn_slow", "Slow", 0.2, 2.0, 0.8)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("horn_fast", "Fast", 3.0, 10.0, 6.7)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("drum_ratio", "Drum speed", 0.5, 1.2, 0.85)
                .unit("x")
                .glides(),
            ParamSpec::float("inertia", "Inertia", 0.1, 4.0, 1.0)
                .unit("x")
                .log()
                .glides(),
            ParamSpec::float("drive", "Drive", 0.0, 30.0, 6.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("depth", "Depth", 0.0, 1.0, 1.0).glides(),
            ParamSpec::float("mic_angle", "Microphone angle", 0.0, 180.0, 120.0)
                .unit("deg")
                .glides(),
            ParamSpec::float("balance", "Drum / horn", 0.0, 1.0, 0.5).glides(),
            ParamSpec::float("tone", "Horn tone", 2_000.0, 16_000.0, 7_000.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 1.0).glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let rate = ctx.sample_rate;
        let dt = TICK as f32 / rate;
        let butterworth = {
            let mut svf = Svf::default();
            svf.tune(CROSSOVER_HZ, std::f32::consts::SQRT_2, rate);
            svf
        };
        let longest = AWAY_SECONDS + REFLECTION_SECONDS + HORN_SECONDS;
        let line = DelayLine::new((longest * rate) as usize + TICK + 4);
        Rotary {
            loudest: kit::GARBAGE,
            rate,
            dt,
            part: kit::time_coef(GLIDE_SECONDS, 1.0 / dt),
            mode: 1,
            horn_speeds: [0.8, 6.7],
            drum_ratio: 0.85,
            inertia: 1.0,
            drive: Ramp::new(6.0),
            depth: Ramp::new(1.0),
            mic: Ramp::new(1.0 / 3.0),
            balance: Ramp::new(0.5),
            tone: Ramp::new(12.0),
            mix: Ramp::new(1.0),
            paths: [Path::default(); 2],
            path_steps: [Path::default(); 2],
            horn: Rotor::default(),
            // Not both at the front together.
            drum: Rotor {
                speed: 0.0,
                angle: 0.3,
            },
            last: 0.0,
            coupling: [0.0; 2],
            keep: 1.0 - kit::one_pole(8.0, rate),
            split: butterworth,
            low: butterworth,
            high: butterworth,
            driver: Svf::default(),
            horn_line: line.clone(),
            drum_line: line,
            beam: kit::one_pole(BEAM_HZ, rate),
            beam_low: [0.0; 2],
            steer: kit::one_pole(DRUM_STEERS_HZ, rate),
            drum_low: [0.0; 2],
            left: 0,
            fresh: true,
            quiet: 0,
        }
    }

    fn lift(&mut self) {
        self.loudest = kit::GARBAGE * kit::LIFT;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            SPEED => self.mode = value as usize,
            HORN_SLOW => self.horn_speeds[0] = value,
            HORN_FAST => self.horn_speeds[1] = value,
            DRUM_RATIO => self.drum_ratio = value,
            INERTIA => self.inertia = value,
            DRIVE => self.drive.target = value,
            DEPTH => self.depth.target = value,
            MIC_ANGLE => self.mic.target = value / 360.0,
            BALANCE => self.balance.target = value,
            TONE => self.tone.target = value.log2(),
            MIX => self.mix.target = value,
            _ => {}
        }
        if self.fresh {
            self.snap();
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.fresh = false;
        for x in left.iter_mut().chain(right.iter_mut()) {
            *x = kit::sound_under(*x, self.loudest);
        }
        // Long after the last sound only the rotors go on.
        let silent = left.iter().chain(right.iter()).all(|x| x.abs() < 1e-9);
        self.quiet = if silent {
            self.quiet.saturating_add(left.len())
        } else {
            0
        };
        let asleep = self.quiet > (0.3 * self.rate) as usize;
        let mut at = 0;
        while at < left.len() {
            if self.left == 0 {
                self.left = TICK;
                self.tick();
            }
            let n = self.left.min(left.len() - at);
            if !asleep {
                let from = TICK - self.left;
                self.run(&mut left[at..at + n], &mut right[at..at + n], from);
            }
            self.left -= n;
            at += n;
        }
        for svf in [
            &mut self.split,
            &mut self.low,
            &mut self.high,
            &mut self.driver,
        ] {
            kit::flush(&mut svf.s);
        }
        kit::flush(&mut self.coupling);
        kit::flush(&mut self.beam_low);
        kit::flush(&mut self.drum_low);
    }

    fn reset(&mut self) {
        for svf in [
            &mut self.split,
            &mut self.low,
            &mut self.high,
            &mut self.driver,
        ] {
            svf.s = [0.0; 2];
        }
        self.horn_line.clear();
        self.drum_line.clear();
        self.last = 0.0;
        self.coupling = [0.0; 2];
        self.beam_low = [0.0; 2];
        self.drum_low = [0.0; 2];
        self.horn.angle = 0.0;
        self.drum.angle = 0.3;
        self.left = 0;
        self.quiet = 0;
        self.fresh = true;
        self.snap();
    }

    fn memory_samples(&self) -> Option<usize> {
        // It sleeps by itself, its rotors turning.
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{EffectNode, ModuleNode};
    use crate::traits::StereoEffect;
    use std::f64::consts::TAU;

    fn node(rate: f32, settings: &[(&str, f32)]) -> EffectNode<Rotary> {
        let mut node = EffectNode::new(&Context {
            sample_rate: rate,
            block_size: 128,
            seed: 1,
        });
        settings
            .iter()
            .for_each(|(key, value)| set(&mut node, key, *value));
        node
    }

    fn set(node: &mut EffectNode<Rotary>, key: &str, value: f32) {
        node.set_param(Rotary::SPEC.param_index(key).expect(key), value);
    }

    fn run(node: &mut EffectNode<Rotary>, x: &[f32]) -> [Vec<f32>; 2] {
        let (mut left, mut right) = (x.to_vec(), x.to_vec());
        for (l, r) in left.chunks_mut(128).zip(right.chunks_mut(128)) {
            node.process_stereo(l, r);
        }
        [left, right]
    }

    fn sine(hz: f64, rate: f32, level: f64, seconds: f64) -> Vec<f32> {
        (0..(seconds * rate as f64) as usize)
            .map(|i| (level * (TAU * hz * i as f64 / rate as f64).sin()) as f32)
            .collect()
    }

    /// A tone's level and its pitch in cents, every 2 ms: its phase against a
    /// steady one, through a window of 8 ms.
    fn follow(x: &[f32], hz: f64, rate: f32) -> Vec<(f64, f64)> {
        let (hop, width) = ((0.002 * rate) as usize, (0.008 * rate) as usize);
        let mut last: Option<f64> = None;
        let mut track = Vec::new();
        for start in (0..x.len() - width).step_by(hop) {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, x) in x[start..start + width].iter().enumerate() {
                let window = 1.0 - (TAU * i as f64 / width as f64).cos();
                let (s, c) = (TAU * hz * (start + i) as f64 / rate as f64).sin_cos();
                re += window * *x as f64 * c;
                im -= window * *x as f64 * s;
            }
            let phase = im.atan2(re) / TAU;
            if let Some(last) = last {
                let turned = (phase - last + 0.5).rem_euclid(1.0) - 0.5;
                let bent = turned * rate as f64 / hop as f64;
                let level = 2.0 * (re * re + im * im).sqrt() / width as f64;
                track.push((level, 1200.0 * (1.0 + bent / hz).log2()));
            }
            last = Some(phase);
        }
        track
    }

    /// The least and the most of a list.
    fn range(x: impl Iterator<Item = f64>) -> (f64, f64) {
        x.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)))
    }

    #[test]
    fn a_driven_pulse_leaves_no_dc() {
        const PERIOD: usize = 400;
        let mut rotary = node(48_000.0, &[("drive", 30.0), ("depth", 0.0)]);
        let pulse: Vec<f32> = (0..51_200)
            .map(|i| if i % PERIOD < PERIOD / 5 { 0.6 } else { -0.15 })
            .collect();
        let [left, _] = run(&mut rotary, &pulse);
        let held = &left[31_200..];
        let mean = held.iter().sum::<f32>() / held.len() as f32;
        assert!(mean.abs() < 2e-3, "{mean}");
    }

    #[test]
    fn the_horn_bends_the_pitch_and_beats_as_much_as_a_real_one() {
        // By its radius a horn at 6.7 turns a second bends 38 cents either way,
        // and at 0.8 a second 4.5; its back's sound adds a little.
        for rate in [44_100.0, 96_000.0] {
            for (speed, cents) in [(2.0, 35.0..55.0), (1.0, 4.0..7.5)] {
                for (hz, swing) in [(2_000.0, 8.0..12.0), (5_000.0, 11.0..16.0)] {
                    let mut cabinet = node(rate, &[("speed", speed)]);
                    let out = run(&mut cabinet, &sine(hz, rate, 0.2, 3.0));
                    for x in out {
                        let track = follow(&x[rate as usize / 10..], hz, rate);
                        let (flat, sharp) = range(track.iter().map(|t| t.1));
                        assert!(
                            cents.contains(&sharp) && cents.contains(&-flat),
                            "{flat} {sharp}"
                        );
                        let (soft, loud) = range(track.iter().map(|t| t.0));
                        let db = 20.0 * (loud / soft).log10();
                        assert!(swing.contains(&db), "{hz} Hz swings {db} dB");
                    }
                }
            }
        }
    }

    #[test]
    fn the_bass_throbs_less_the_lower_it_is() {
        let swing = |hz: f64| {
            let out = run(
                &mut node(48_000.0, &[("speed", 2.0)]),
                &sine(hz, 48_000.0, 0.2, 2.0),
            );
            let track = follow(&out[0][4_800..], hz, 48_000.0);
            let (soft, loud) = range(track.iter().map(|t| t.0));
            20.0 * (loud / soft).log10()
        };
        let (low, high) = (swing(125.0), swing(375.0));
        assert!(
            (0.5..3.0).contains(&low) && (4.0..6.5).contains(&high),
            "{low} {high}"
        );
    }

    /// The turns the horn has made at each step of its beating, as (time, speed).
    fn turns(x: &[f32], hz: f64) -> Vec<(f64, f64)> {
        let track = follow(x, hz, 48_000.0);
        let level: Vec<f64> = track.iter().map(|t| t.0).collect();
        let loud = range(level.iter().copied()).1;
        let peaks: Vec<f64> = (1..level.len() - 1)
            .filter(|&i| level[i] > level[i - 1] && level[i] >= level[i + 1])
            .filter(|&i| level[i] > 0.8 * loud)
            .map(|i| i as f64 * 0.002)
            .collect();
        let pairs = peaks.windows(2);
        pairs.map(|w| (w[1], 1.0 / (w[1] - w[0]))).collect()
    }

    #[test]
    fn the_rotors_take_their_time_to_a_new_speed() {
        // The horn alone, at 2 kHz, and the drum, at 375 Hz.
        for (hz, fast, slow, early, late) in [
            (2_000.0, 6.7, 0.8, 0.3, 1.2),
            (375.0, 6.7 * 0.85, 0.8 * 0.85, 2.0, 6.5),
        ] {
            let mut cabinet = node(48_000.0, &[]);
            run(&mut cabinet, &sine(hz, 48_000.0, 0.2, 1.0));
            set(&mut cabinet, "speed", 2.0);
            let out = run(&mut cabinet, &sine(hz, 48_000.0, 0.2, 9.0));
            let speeds = turns(&out[0], hz);
            let near = speeds.iter().find(|(_, speed)| *speed > 0.9 * fast);
            let (time, _) = near.expect("it gets there");
            assert!((early..late).contains(time), "{hz}: up in {time} s");
            let (_, last) = speeds[speeds.len() - 1];
            assert!((last / fast - 1.0).abs() < 0.05, "{hz}: {last}");
            set(&mut cabinet, "speed", 1.0);
            let out = run(&mut cabinet, &sine(hz, 48_000.0, 0.2, 14.0));
            let speeds = turns(&out[0], hz);
            let (_, last) = speeds[speeds.len() - 1];
            assert!((last / slow - 1.0).abs() < 0.06, "{hz}: down to {last}");
        }
    }

    #[test]
    fn the_brake_leaves_it_facing_the_front() {
        for before in [0.7, 1.05, 1.31] {
            let mut cabinet = node(48_000.0, &[("speed", 2.0)]);
            run(&mut cabinet, &vec![0.0; (before * 48_000.0) as usize]);
            set(&mut cabinet, "speed", 0.0);
            run(&mut cabinet, &vec![0.0; 48_000 * 25]);
            let rotary = cabinet.module();
            for rotor in [rotary.horn, rotary.drum] {
                let off = (rotor.angle + 0.5).rem_euclid(1.0) - 0.5;
                assert!(off.abs() < 0.02 && rotor.speed.abs() < 0.01, "{rotor:?}");
            }
        }
    }

    /// A tone's level in the output, in dB of its level in the input.
    fn gain(settings: &[(&str, f32)], hz: f64) -> f64 {
        let x = sine(hz, 48_000.0, 0.1, 0.5);
        let out = &run(&mut node(48_000.0, settings), &x)[0][12_000..];
        let (mut re, mut im) = (0.0, 0.0);
        for (i, y) in out.iter().enumerate() {
            let (s, c) = (TAU * hz * i as f64 / 48_000.0).sin_cos();
            re += *y as f64 * c;
            im += *y as f64 * s;
        }
        20.0 * ((re * re + im * im).sqrt() * 2.0 / out.len() as f64 / 0.1).log10()
    }

    #[test]
    fn the_crossover_adds_up_to_the_whole() {
        let still = [("depth", 0.0), ("tone", 16_000.0), ("drive", 0.0)];
        let horn = [still[0], still[1], still[2], ("balance", 1.0)];
        let drum = [still[0], still[1], still[2], ("balance", 0.0)];
        for hz in [60.0, 300.0, 600.0, 800.0, 1_100.0, 2_000.0, 4_000.0] {
            let both = gain(&still, hz);
            assert!(both.abs() < 0.8, "{hz} Hz: {both} dB");
        }
        // Each side is 6 dB down where they meet, and 24 dB an octave after that.
        for side in [horn, drum] {
            let at = gain(&side, 800.0);
            assert!((at + 6.3).abs() < 0.6, "{at}");
        }
        assert!(gain(&horn, 200.0) < -45.0 && gain(&drum, 3_200.0) < -45.0);
    }

    #[test]
    fn the_growl_is_harmonics_not_aliases_and_keeps_its_level() {
        let rate = 48_000.0;
        for (drive, third) in [
            (0.0, -55.0..-40.0),
            (6.0, -42.0..-30.0),
            (20.0, -20.0..-12.0),
        ] {
            let settings = [("drive", drive), ("depth", 0.0), ("tone", 16_000.0)];
            // A whole number of cycles in the 4800 frames looked at.
            let x = sine(2_990.0, rate, 0.35, 0.5);
            let out = &run(&mut node(rate, &settings), &x)[0][19_200..];
            let line = |hz: usize| {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, y) in out.iter().enumerate() {
                    let (s, c) = (TAU * hz as f64 * i as f64 / rate as f64).sin_cos();
                    re += *y as f64 * c;
                    im += *y as f64 * s;
                }
                20.0 * ((re * re + im * im).sqrt() * 2.0 / out.len() as f64 / 0.35).log10()
            };
            assert!(line(2_990).abs() < 2.0, "{drive}: {}", line(2_990));
            let h3 = line(8_970) - line(2_990);
            assert!(third.contains(&h3), "{drive}: {h3}");
            // What folds back lands off the harmonics; under 6 kHz none is heard.
            let aliases = (10..6_000).step_by(10).filter(|hz| hz % 2_990 != 0);
            let worst = aliases.map(line).fold(f64::MIN, f64::max);
            assert!(worst < -75.0, "{drive}: {worst}");
        }
    }

    #[test]
    fn it_is_as_loud_as_what_goes_in() {
        let mut rng = kit::Rng::new(4);
        // Noise of the spectrum an organ has: falling 6 dB an octave from 400 Hz.
        let mut low = 0.0;
        let coef = kit::one_pole(400.0, 48_000.0);
        let x: Vec<f32> = (0..48_000 * 6)
            .map(|_| {
                low += coef * (rng.bipolar() - low);
                2.0 * low
            })
            .collect();
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        for speed in [0.0, 1.0, 2.0] {
            for depth in [0.0, 0.5, 1.0] {
                let settings = [("speed", speed), ("depth", depth)];
                for side in run(&mut node(48_000.0, &settings), &x) {
                    let db = 20.0 * (rms(&side[48_000..]) / rms(&x[48_000..])).log10();
                    assert!(db.abs() < 1.5, "speed {speed}, depth {depth}: {db} dB");
                }
            }
        }
    }

    #[test]
    fn it_wakes_from_its_sleep_as_it_was() {
        // Silence long enough to stop the sound, not the rotors.
        let tone = sine(1_000.0, 48_000.0, 0.3, 0.5);
        let mut slept = node(48_000.0, &[("speed", 2.0)]);
        let mut awake = node(48_000.0, &[("speed", 2.0)]);
        run(&mut slept, &vec![0.0; 48_000]);
        run(&mut awake, &vec![1e-8; 48_000]);
        let [a, b] = [&mut slept, &mut awake].map(|n| run(n, &tone));
        for (a, b) in a[0].iter().zip(&b[0]) {
            assert!((a - b).abs() < 1e-5, "{a} {b}");
        }
    }
}
