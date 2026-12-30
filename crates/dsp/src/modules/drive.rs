//! Saturation: tape, tube or clipping, for a track or a whole song.
//!
//! The curves are the shaper's ([`super::shaper`]): averaged between each two samples, at
//! twice the rate, so that bright sounds do not fold back. Around them:
//!
//! - Tape: the smooth curve, with the highs turned up in front of it and down again behind
//!   it by the exact inverse, so that they give way first.
//! - Tube: the smooth curve off its centre, which gives even harmonics too, and a high-pass
//!   for the offset that makes.
//! - Clip: a straight line that ends, for drums and for a master.
//!
//! The level stays put: a sine that peaks at -13 dBFS,
//! comes out as loud as it went in, whatever the drive. The dry sound waits for the shaped
//! one, so the two add up without a hole.

use std::sync::OnceLock;

use super::shaper::{hard, soft, tone_coef, Halfband, CHUNK};
use super::{kit, Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const KIND: usize = 1;
const DRIVE: usize = 2;
const TONE: usize = 3;
const MIX: usize = 4;
const LEVEL: usize = 5;

const MOST_DRIVE: f32 = 30.0;
/// How long the half-band filters remember, up and down.
const FILTERS: usize = 3 * LATENCY;
/// The peak of the sine that keeps its level: -13 dBFS. A chain brings the peaks of a track to
/// -8, but most of a track is softer than its peaks: with a sine of -8 as the measure, voices,
/// chords and guitars got up to 1.8 LU louder at 9 dB of drive and up to 7 at 20. With this one
/// it is 1 at the most and 2.5.
const MEASURE: f32 = 0.223_872_11;
/// Where on its curve the tube rests.
const BIAS: f32 = 0.35;
/// The tape's highs in front of the curve: +8 dB from the first of these on.
const SHELF_HZ: [f32; 2] = [4_000.0, 10_047.546];
/// The averages of the curve dull the treble by 1.1 dB at 15 kHz, whatever is played. This
/// feedback lifts it by as much, to 0.1 dB up to there.
const LIFT: f32 = 0.1;

/// Frames between two steps of the settings while they move.
const TICK: usize = 32;
/// How long a setting takes to cover 63 % of a step.
const GLIDE_SECONDS: f32 = 0.015;
/// How long one kind takes to fade into another.
const FADE_SECONDS: f32 = 0.02;

/// How late the shaped sound is.
const LATENCY: usize = Halfband::DELAY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Tape,
    Tube,
    Clip,
}

const KINDS: [Kind; 3] = [Kind::Tape, Kind::Tube, Kind::Clip];

/// The make-up gain by the drive, one number a dB.
const STEPS: usize = MOST_DRIVE as usize + 1;
type Levels = [[f32; STEPS]; KINDS.len()];

/// The gains that give the sine its level back.
fn levels() -> &'static Levels {
    static LEVELS: OnceLock<Levels> = OnceLock::new();
    LEVELS.get_or_init(|| {
        const POINTS: usize = 256;
        let sine: [f32; POINTS] =
            std::array::from_fn(|i| MEASURE * kit::sin_cycle((i as f32 + 0.5) / POINTS as f32));
        let level = |x: &[f32; POINTS]| {
            let mean = x.iter().sum::<f32>() / POINTS as f32;
            let power = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>();
            (power / POINTS as f32).sqrt()
        };
        KINDS.map(|kind| {
            std::array::from_fn(|db| {
                let gain = kit::db_gain(db as f32);
                let out = sine.map(|x| match kind {
                    Kind::Tape => soft(gain * x, gain * x),
                    Kind::Tube => soft(gain * x + BIAS, gain * x + BIAS),
                    Kind::Clip => hard(gain * x, gain * x),
                });
                level(&sine) / level(&out)
            })
        })
    })
}

fn makeup(kind: Kind, db: f32) -> f32 {
    let line = &levels()[kind as usize];
    let at = db.max(0.0).min(MOST_DRIVE);
    let i = (at as usize).min(STEPS - 2);
    line[i] + (at - i as f32) * (line[i + 1] - line[i])
}

/// A number that goes to its next value in a straight line.
#[derive(Clone, Copy, Default)]
struct Line {
    at: f32,
    slope: f32,
}

impl Line {
    fn head_for(&mut self, to: f32) {
        self.slope = (to - self.at) * (1.0 / TICK as f32);
    }

    fn hold(&mut self, at: f32) {
        *self = Line { at, slope: 0.0 };
    }

    #[inline(always)]
    fn frame(self, i: usize) -> f32 {
        self.at + self.slope * (i + 1) as f32
    }

    fn pass(&mut self, frames: usize) {
        self.at += self.slope * frames as f32;
    }
}

/// The one-pole filters around the curve.
#[derive(Clone, Copy)]
struct Shelf {
    /// Of the shelf in front: its gain, its zero and its pole.
    gain: f32,
    zero: f32,
    pole: f32,
    /// What a 10 Hz high-pass keeps.
    dc_keep: f32,
}

impl Shelf {
    fn new(rate: f32) -> Shelf {
        // Zero and pole where a sampled decay has them; 1 at 0 Hz.
        let [zero, pole] = SHELF_HZ.map(|hz| (-std::f32::consts::TAU * hz / rate).exp());
        Shelf {
            gain: (1.0 - pole) / (1.0 - zero),
            zero,
            pole,
            dc_keep: 1.0 - kit::one_pole(10.0, rate),
        }
    }
}

/// One side of one kind.
#[derive(Clone)]
struct Side {
    /// The last frame in and out of the shelf in front, and of the one behind.
    before: [f32; 2],
    after: [f32; 2],
    rate: Halfband,
    /// The last input of the curve.
    last: f32,
    lifted: f32,
    dc: [f32; 2],
}

impl Side {
    fn new() -> Side {
        Side {
            before: [0.0; 2],
            after: [0.0; 2],
            rate: Halfband::new(),
            last: 0.0,
            lifted: 0.0,
            dc: [0.0; 2],
        }
    }

    fn silence(&mut self) {
        self.rate.reset();
        self.before = [0.0; 2];
        self.after = [0.0; 2];
        self.last = 0.0;
        self.lifted = 0.0;
        self.dc = [0.0; 2];
    }

    /// `x` through the curve of `kind`, into `out`: at most [`CHUNK`] frames.
    #[inline(always)]
    fn run(&mut self, kind: Kind, shelf: &Shelf, x: &[f32], gain: Line, out: &mut [f32]) {
        let n = x.len();
        let mut into = [0.0f32; CHUNK];
        let into = &mut into[..n];
        if kind == Kind::Tape {
            let [mut x1, mut y1] = self.before;
            for (y, x) in into.iter_mut().zip(x) {
                y1 = shelf.gain * (x - shelf.zero * x1) + shelf.pole * y1 + 1e-20;
                x1 = *x;
                *y = y1;
            }
            self.before = [x1, y1];
        } else {
            into.copy_from_slice(x);
        }
        for (i, x) in into.iter_mut().enumerate() {
            *x *= gain.frame(i);
        }
        let (mut even, mut odd) = ([0.0f32; CHUNK], [0.0f32; CHUNK + 1]);
        let (even, odd) = (&mut even[..n], &mut odd[..=n]);
        self.rate.up(into, even, &mut odd[1..]);
        if kind == Kind::Tube {
            for (a, b) in even.iter_mut().zip(&mut odd[1..]) {
                *a += BIAS;
                *b += BIAS;
            }
            // (The curve's input at rest.)
            odd[0] = self.last + BIAS;
            self.last = odd[n] - BIAS;
        } else {
            odd[0] = self.last;
            self.last = odd[n];
        }
        // A function per curve, so that each gets a loop without branches.
        #[inline(always)]
        fn each(
            even: &[f32],
            odd: &[f32],
            rest: f32,
            out: [&mut [f32]; 2],
            curve: impl Fn(f32, f32) -> f32,
        ) {
            let n = even.len();
            let (before, after) = (&odd[..n], &odd[1..=n]);
            let [out0, out1] = out;
            let (out0, out1) = (&mut out0[..n], &mut out1[..n]);
            for i in 0..n {
                out0[i] = curve(before[i], even[i]) - rest;
            }
            for i in 0..n {
                out1[i] = curve(even[i], after[i]) - rest;
            }
        }
        let (mut wet0, mut wet1) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
        let (wet0, wet1) = (&mut wet0[..n], &mut wet1[..n]);
        match kind {
            Kind::Tape => each(even, odd, 0.0, [&mut *wet0, &mut *wet1], soft),
            Kind::Tube => each(even, odd, soft(BIAS, BIAS), [&mut *wet0, &mut *wet1], soft),
            Kind::Clip => each(even, odd, 0.0, [&mut *wet0, &mut *wet1], hard),
        }
        self.rate.down(wet0, wet1, out);
        if kind == Kind::Tape {
            let [mut y1, mut x1] = self.after;
            let back = 1.0 / shelf.gain;
            for y in out.iter_mut() {
                x1 = back * (*y - shelf.pole * y1) + shelf.zero * x1 + 1e-20;
                y1 = *y;
                *y = x1;
            }
            self.after = [y1, x1];
        }
        let mut lifted = self.lifted;
        for y in out.iter_mut() {
            lifted = (1.0 + LIFT) * *y - LIFT * lifted;
            *y = lifted;
        }
        self.lifted = lifted;
        if kind == Kind::Tube {
            let [mut before, mut high] = self.dc;
            for y in out.iter_mut() {
                high = (*y - before + 1e-20) + shelf.dc_keep * high;
                before = *y;
                *y = high;
            }
            self.dc = [before, high];
        }
        kit::flush(std::slice::from_mut(&mut self.lifted));
    }
}

/// One kind at work. There are two of them: a change of the kind fades from the old one to
/// the new.
struct Voice {
    kind: Kind,
    makeup: Line,
    sides: [Side; 2],
}

pub struct Drive {
    shelf: Shelf,
    rate: f32,
    glide: f32,
    kind: Kind,
    voices: [Voice; 2],
    /// Which of the two plays, and for how many frames the other is still there.
    playing: usize,
    fading: usize,
    fade_frames: usize,
    /// Drive in dB, tone in octaves, mix, level in dB.
    at: [f32; 4],
    target: [f32; 4],
    /// The same as the loops take them: the gain into the curve, the low-pass's
    /// coefficient, the mix, the gain behind it all.
    lines: [Line; 4],
    moving: bool,
    /// Frames to the next step of the settings while they move, on a grid of its own so
    /// that the block size does not matter.
    left: usize,
    dry: [[f32; LATENCY]; 2],
    low: [f32; 2],
    /// No sound has gone through yet: settings jump.
    fresh: bool,
}

impl Drive {
    fn numbers(&self) -> [f32; 4] {
        let [drive, tone, mix, level] = self.at;
        [
            kit::db_gain(drive),
            tone_coef(tone.exp2().min(20_000.0), self.rate),
            mix,
            kit::db_gain(level),
        ]
    }

    fn snap(&mut self) {
        self.at = self.target;
        self.moving = false;
        let numbers = self.numbers();
        for (line, to) in self.lines.iter_mut().zip(numbers) {
            line.hold(to);
        }
        for voice in &mut self.voices {
            voice.makeup.hold(makeup(voice.kind, self.at[0]));
        }
    }

    fn tick(&mut self) {
        if self.at == self.target {
            self.snap();
            return;
        }
        for (at, target) in self.at.iter_mut().zip(self.target) {
            *at += self.glide * (target - *at);
            if (target - *at).abs() < 1e-3 {
                *at = target;
            }
        }
        let numbers = self.numbers();
        for (line, to) in self.lines.iter_mut().zip(numbers) {
            line.head_for(to);
        }
        for voice in &mut self.voices {
            voice.makeup.head_for(makeup(voice.kind, self.at[0]));
        }
    }

    /// At most [`CHUNK`] frames, over which nothing turns.
    fn chunk(&mut self, side: usize, x: &mut [f32]) {
        let n = x.len();
        let [gain, tone, mix, level] = self.lines;
        let mut wet = [0.0f32; CHUNK];
        let wet = &mut wet[..n];
        let voice = &mut self.voices[self.playing];
        voice.sides[side].run(voice.kind, &self.shelf, x, gain, wet);
        for (i, y) in wet.iter_mut().enumerate() {
            *y *= voice.makeup.frame(i);
        }
        if self.fading > 0 {
            let mut old = [0.0f32; CHUNK];
            let old = &mut old[..n];
            let voice = &mut self.voices[self.playing ^ 1];
            voice.sides[side].run(voice.kind, &self.shelf, x, gain, old);
            let step = 1.0 / self.fade_frames as f32;
            for i in 0..n {
                let part = ((self.fading - i) as f32 * step).min(1.0);
                wet[i] += part * (old[i] * voice.makeup.frame(i) - wet[i]);
            }
        }
        let mut dry = [0.0f32; CHUNK + LATENCY];
        dry[..LATENCY].copy_from_slice(&self.dry[side]);
        dry[LATENCY..LATENCY + n].copy_from_slice(x);
        self.dry[side].copy_from_slice(&dry[n..n + LATENCY]);
        let mut low = self.low[side];
        for i in 0..n {
            let coef = tone.frame(i);
            low = (1.0 - coef) * low + coef * wet[i];
            x[i] = level.frame(i) * (dry[i] + mix.frame(i) * (low - dry[i]));
        }
        self.low[side] = low;
    }
}

impl EffectModule for Drive {
    const SPEC: NodeSpec = NodeSpec::module(
        "drive",
        "Saturation",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration("kind", "Kind", &["Tape", "Tube", "Clip"], 0).glides(),
            ParamSpec::float("drive", "Drive", 0.0, MOST_DRIVE as f64, 9.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("tone", "Tone", 1_000.0, 20_000.0, 20_000.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 1.0).glides(),
            ParamSpec::float("level", "Level", -18.0, 18.0, 0.0)
                .unit("dB")
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        levels();
        let voice = || Voice {
            kind: Kind::Tape,
            makeup: Line::default(),
            sides: [Side::new(), Side::new()],
        };
        Drive {
            shelf: Shelf::new(ctx.sample_rate),
            rate: ctx.sample_rate,
            glide: kit::time_coef(GLIDE_SECONDS, ctx.sample_rate / TICK as f32),
            kind: Kind::Tape,
            voices: [voice(), voice()],
            playing: 0,
            fading: 0,
            fade_frames: ((FADE_SECONDS * ctx.sample_rate) as usize).max(1),
            at: [0.0; 4],
            target: [0.0, 20_000f32.log2(), 1.0, 0.0],
            lines: [Line::default(); 4],
            moving: false,
            left: 0,
            dry: [[0.0; LATENCY]; 2],
            low: [0.0; 2],
            fresh: true,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            KIND => self.kind = KINDS[(value as usize).min(KINDS.len() - 1)],
            DRIVE => self.target[0] = value,
            TONE => self.target[1] = value.log2(),
            MIX => self.target[2] = value,
            LEVEL => self.target[3] = value,
            _ => return,
        }
        if self.fresh {
            self.voices[self.playing].kind = self.kind;
            self.snap();
        } else {
            self.moving = self.moving || self.at != self.target;
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.fresh = false;
        for side in [&mut *left, &mut *right] {
            for x in side {
                *x = kit::sound_under(*x, kit::GARBAGE * kit::LIFT);
            }
        }
        // A change of the kind waits for the one before it.
        if self.fading == 0 && self.voices[self.playing].kind != self.kind {
            self.playing ^= 1;
            let makeup = makeup(self.kind, self.at[0]);
            let voice = &mut self.voices[self.playing];
            voice.kind = self.kind;
            voice.makeup.hold(makeup);
            voice.sides.iter_mut().for_each(Side::silence);
            // It comes in once its filters are full: they begin with silence.
            self.fading = self.fade_frames + FILTERS;
        }
        let mut at = 0;
        while at < left.len() {
            let mut n = CHUNK.min(left.len() - at);
            if self.fading > 0 {
                n = n.min(self.fading);
            }
            if self.moving {
                if self.left == 0 {
                    self.left = TICK;
                    self.tick();
                }
                n = n.min(self.left);
                self.left -= n;
            } else {
                self.left = 0;
            }
            self.chunk(0, &mut left[at..at + n]);
            self.chunk(1, &mut right[at..at + n]);
            for line in &mut self.lines {
                line.pass(n);
            }
            for voice in &mut self.voices {
                voice.makeup.pass(n);
            }
            self.fading -= n.min(self.fading);
            at += n;
        }
        kit::flush(&mut self.low);
    }

    fn reset(&mut self) {
        for voice in &mut self.voices {
            voice.kind = self.kind;
            voice.sides.iter_mut().for_each(Side::silence);
        }
        self.fading = 0;
        self.snap();
        self.left = 0;
        self.dry = [[0.0; LATENCY]; 2];
        self.low = [0.0; 2];
        self.fresh = true;
    }

    fn memory_samples(&self) -> Option<usize> {
        Some(FILTERS)
    }
}

#[cfg(test)]
mod tests;
