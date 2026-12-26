//! The two oscillators of a voice, at twice the host's rate, in segments.
//!
//! Every corner of a wave (a saw that falls back, a pulse that turns, an oscillator that the
//! other one starts anew) is put where it is between two samples and drawn as the step a
//! band-limited signal has there. The frequency and the pulse width may change with every
//! sample, so the other oscillator can move them as fast as it likes: what decides is a
//! comparison at the moment of the corner, as in the circuit.
//!
//! At twice the rate only what lies above 76 kHz (at 96) can fold back into the hearing
//! range, so a step of eight samples is enough.

use std::f64::consts::PI;
use std::sync::OnceLock;

use super::circuit::bent;

/// The most samples in a segment.
pub const INNER: usize = 32;
/// Samples a corner is spread over; the wave comes out half of them late.
const TAPS: usize = 8;
pub const LATE: usize = TAPS / 2;
/// Places between two samples that the table knows.
const PLACES: usize = 64;

/// What a unit step at a place between two samples adds to the plain step, sample by sample.
pub struct Corners([[f32; TAPS]; PLACES + 1]);

impl Corners {
    /// The one table there is. Built once, off the audio thread.
    pub fn shared() -> &'static Corners {
        static TABLE: OnceLock<Corners> = OnceLock::new();
        TABLE.get_or_init(Corners::new)
    }

    /// The integral of a sinc under a Kaiser window, less the step.
    fn new() -> Corners {
        const FINE: usize = 64;
        let half = LATE as f64;
        // The Bessel function of the window, by its series.
        let bessel = |x: f64| {
            let (mut sum, mut term) = (1.0, 1.0);
            for k in 1..30 {
                term *= (x / (2.0 * k as f64)).powi(2);
                sum += term;
            }
            sum
        };
        let beta = 7.0;
        let impulse = |t: f64| {
            let sinc = if t.abs() < 1e-9 {
                1.0
            } else {
                (PI * t).sin() / (PI * t)
            };
            let x = 1.0 - (t / half).powi(2);
            sinc * bessel(beta * x.max(0.0).sqrt()) / bessel(beta)
        };
        // The running sum on a grid that all places lie on.
        let steps = TAPS * PLACES;
        let fine = 1.0 / (PLACES * FINE) as f64;
        let mut sum = vec![0.0; steps + 1];
        for i in 0..steps {
            let from = i as f64 / PLACES as f64 - half;
            let area: f64 = (0..FINE)
                .map(|j| impulse(from + (j as f64 + 0.5) * fine) * fine)
                .sum();
            sum[i + 1] = sum[i] + area;
        }
        let all = sum[steps];
        let mut table = [[0.0; TAPS]; PLACES + 1];
        for (place, row) in table.iter_mut().enumerate() {
            for (tap, value) in row.iter_mut().enumerate() {
                // `place` is how long before the sample the corner was.
                let done = sum[tap * PLACES + place] / all;
                let plain = if tap >= LATE { 1.0 } else { 0.0 };
                *value = (done - plain) as f32;
            }
        }
        Corners(table)
    }

    /// Adds a step of `height`, `ago` of a sample before the one that `out[LATE]` is for.
    #[inline(always)]
    fn add(&self, out: &mut [f32], ago: f32, height: f32) {
        let at = ago.max(0.0).min(0.999_99) * PLACES as f32;
        let i = at as usize;
        let f = at - i as f32;
        let (Some(a), Some(b)) = (self.0.get(i), self.0.get(i + 1)) else {
            return;
        };
        for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
            *o += height * (a + f * (b - a));
        }
    }
}

/// How much of each wave goes into a sum, and the bend of the amplifier it goes through.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub saw: f32,
    pub pulse: f32,
    pub triangle: f32,
}

impl Shape {
    /// The sum at a place of the ramp. The bend is worked out here, on the plain wave: after the
    /// corners are drawn it would make overtones that fold back.
    #[inline(always)]
    pub fn at(&self, phase: f32, high: bool) -> f32 {
        self.with(phase, high, triangle(phase))
    }

    #[inline(always)]
    fn with(&self, phase: f32, high: bool, triangle: f32) -> f32 {
        let pulse = if high { self.pulse } else { 0.0 };
        bent(self.saw * phase + pulse + self.triangle * triangle)
    }
}

/// -1 at the start of the cycle, 1 in the middle.
#[inline(always)]
fn triangle(phase: f32) -> f32 {
    1.0 - 4.0 * (phase - 0.5).abs()
}

/// The mean of the triangle over a sample around `phase`: its corners need no more than that at
/// this rate.
#[inline(always)]
fn soft_triangle(phase: f32, step: f32) -> f32 {
    let to = phase + 0.5 * step;
    let to = if to >= 1.0 { to - 1.0 } else { to };
    let from = to - step;
    if from >= 0.0 && (from >= 0.5 || to <= 0.5) {
        return triangle(phase);
    }
    // The area under the triangle from the start of the cycle, before it as well.
    let area = |x: f32| {
        if x < 0.0 {
            -x - 2.0 * x * x
        } else if x < 0.5 {
            2.0 * x * x - x
        } else {
            3.0 * x - 2.0 * x * x - 1.0
        }
    };
    (area(to) - area(from)) / step
}

/// Later than any moment of a sample.
pub const NEVER: f32 = 2.0;

/// The sample a wave is in.
struct Span<'a> {
    corners: &'a Corners,
    out: &'a mut [f32],
    shape: Shape,
}

/// The ramp of an oscillator, 0 to 1, and the comparator that makes a pulse of it: up while
/// the ramp is under the pulse width.
#[derive(Clone, Copy, Debug)]
struct Ramp {
    phase: f32,
    high: bool,
}

/// What a ramp does between two moments of a sample: how fast it runs, and the pulse width at
/// both.
#[derive(Clone, Copy)]
struct Leg {
    from: f32,
    to: f32,
    step: f32,
    width: (f32, f32),
}

impl Leg {
    fn width_at(&self, t: f32) -> f32 {
        let long = self.to - self.from;
        if long > 0.0 {
            self.width.0 + (self.width.1 - self.width.0) * ((t - self.from) / long)
        } else {
            self.width.1
        }
    }
}

impl Ramp {
    /// The wave jumps to `to` at a moment, and the corner is drawn.
    #[inline(always)]
    fn jump(&mut self, span: &mut Span<'_>, at: f32, to: Ramp) {
        let height = span.shape.at(to.phase, to.high) - span.shape.at(self.phase, self.high);
        if height != 0.0 {
            span.corners.add(span.out, 1.0 - at, height);
        }
        *self = to;
    }

    /// The ramp goes up from one moment to another without falling back; the comparator may
    /// turn on the way. Returns when.
    #[inline(always)]
    fn climb(&mut self, span: &mut Span<'_>, leg: Leg) -> f32 {
        let to = self.phase + leg.step * (leg.to - leg.from);
        let after = to - leg.width.1;
        let mut turned = NEVER;
        if (after < 0.0) != self.high {
            let before = self.phase - leg.width.0;
            let part = (before / (before - after)).max(0.0).min(1.0);
            turned = leg.from + part * (leg.to - leg.from);
            self.phase += (to - self.phase) * part;
            let high = !self.high;
            self.jump(span, turned, Ramp { high, ..*self });
        }
        self.phase = to;
        turned
    }

    /// From a moment of the sample to another, once round at most. Returns when it fell back,
    /// and when the comparator turned otherwise.
    #[inline(always)]
    fn run(&mut self, span: &mut Span<'_>, leg: Leg) -> (f32, f32) {
        let to = self.phase + leg.step * (leg.to - leg.from);
        if to < 1.0 {
            return (NEVER, self.climb(span, leg));
        }
        let at = leg.from + (1.0 - self.phase) / leg.step;
        let at = at.max(leg.from).min(leg.to);
        let width = leg.width_at(at);
        let first = Leg {
            to: at,
            width: (leg.width.0, width),
            ..leg
        };
        let turned = self.climb(span, first);
        self.phase = 1.0;
        self.restart(span, at, width);
        let second = Leg {
            from: at,
            width: (width, leg.width.1),
            ..leg
        };
        self.climb(span, second);
        (at, turned)
    }

    #[inline(always)]
    fn restart(&mut self, span: &mut Span<'_>, at: f32, width: f32) {
        let to = Ramp {
            phase: 0.0,
            high: width > 0.0,
        };
        self.jump(span, at, to);
    }
}

/// A wave under way: its ramp, and what is still to come of the corners behind.
#[derive(Clone, Debug)]
struct Wave {
    ramp: Ramp,
    /// The pulse width at the last sample, in cycles.
    width: f32,
    out: [f32; INNER + TAPS],
}

impl Wave {
    fn new() -> Wave {
        Wave {
            ramp: Ramp {
                phase: 0.0,
                high: true,
            },
            width: 0.5,
            out: [0.0; INNER + TAPS],
        }
    }

    /// Begins at `phase`, as if it had run for ever.
    fn start(&mut self, phase: f32, width: f32) {
        *self = Wave::new();
        self.width = width;
        self.ramp = Ramp {
            phase,
            high: phase < width,
        };
    }

    /// Whether nothing happens in a sample at whose end the ramp is at `to`.
    #[inline(always)]
    fn is_plain(&self, to: f32, width: f32) -> bool {
        to < 1.0 && (to < width) == self.ramp.high
    }
}

/// The first `n` samples, and what is left moves to the front.
#[inline(always)]
fn take(out: &mut [f32; INNER + TAPS], n: usize, into: &mut [f32; INNER]) {
    into[..n].copy_from_slice(&out[..n]);
    out.copy_within(n..n + TAPS, 0);
    out[TAPS..].fill(0.0);
}

/// What oscillator B does to the rest of the voice in a segment: its value on the bus of the
/// poly mod at the end of each sample, and where it jumps within one (the saw falls back, or
/// the pulse turns), the moment and the values on both sides.
pub struct Moves {
    pub ends: [f32; INNER],
    pub jumps: [f32; INNER],
    pub sides: [(f32, f32); INNER],
    /// Whether the jump is the start of a cycle, for the sync.
    pub wraps: [bool; INNER],
}

impl Moves {
    /// It stands still.
    pub const NONE: Moves = Moves {
        ends: [0.0; INNER],
        jumps: [NEVER; INNER],
        sides: [(0.0, 0.0); INNER],
        wraps: [false; INNER],
    };
}

/// Oscillator B: a source of sound, of modulation, and of the moments at which A begins anew.
#[derive(Clone, Debug)]
pub struct Second {
    wave: Wave,
    /// The bus with its corners drawn, for the filter.
    bus: [f32; INNER + TAPS],
}

impl Second {
    pub fn new() -> Second {
        Second {
            wave: Wave::new(),
            bus: [0.0; INNER + TAPS],
        }
    }

    pub fn start(&mut self, phase: f32, width: f32) {
        self.wave.start(phase, width);
        self.bus = [0.0; INNER + TAPS];
    }

    /// `n` samples: the waves `heard` in `mix`, band-limited and [`LATE`] samples late, and
    /// what they do as `bus` in `moves`, on time; the bus once more as `mix` in `filter`, if
    /// there is one. `steps` are cycles a sample.
    pub fn render(
        &mut self,
        corners: &Corners,
        (heard, bus): (Shape, Shape),
        (steps, widths): (&[f32; INNER], &[f32; INNER]),
        n: usize,
        mix: &mut [f32; INNER],
        moves: &mut Moves,
        filter: Option<&mut [f32; INNER]>,
    ) {
        let wave = &mut self.wave;
        for i in 0..n.min(INNER) {
            let (step, width) = (steps[i], widths[i]);
            let to = wave.ramp.phase + step;
            if wave.is_plain(to, width) {
                wave.ramp.phase = to;
            } else {
                let was = wave.ramp;
                let mut span = Span {
                    corners,
                    out: &mut wave.out[i..i + TAPS],
                    shape: heard,
                };
                let leg = Leg {
                    from: 0.0,
                    to: 1.0,
                    step,
                    width: (wave.width, width),
                };
                let (wrapped, turned) = wave.ramp.run(&mut span, leg);
                moves.wraps[i] = wrapped <= 1.0;
                if wrapped <= 1.0 {
                    let low = width <= 0.0;
                    // (A pulse of a whole cycle is up on both sides.)
                    let high = was.high && (turned > 1.0);
                    moves.jumps[i] = wrapped;
                    moves.sides[i] = (bus.at(1.0, high), bus.at(0.0, !low));
                } else if bus.pulse != 0.0 {
                    let phase = was.phase + step * turned;
                    moves.jumps[i] = turned;
                    moves.sides[i] = (bus.at(phase, was.high), bus.at(phase, !was.high));
                }
                if filter.is_some() {
                    let (before, after) = moves.sides[i];
                    let ago = 1.0 - moves.jumps[i];
                    corners.add(&mut self.bus[i..i + TAPS], ago, after - before);
                }
            }
            wave.width = width;
            let Ramp { phase, high } = wave.ramp;
            let bend = soft_triangle(phase, step);
            wave.out[i + LATE] += heard.with(phase, high, bend);
            moves.ends[i] = bus.at(phase, high);
        }
        take(&mut wave.out, n, mix);
        if let Some(filter) = filter {
            for (out, end) in self.bus[LATE..].iter_mut().zip(&moves.ends).take(n) {
                *out += end;
            }
            take(&mut self.bus, n, filter);
        }
    }
}

/// How fast oscillator A runs and how wide its pulse is, for each sample.
pub struct Course {
    pub steps: [f32; INNER],
    pub widths: [f32; INNER],
    /// The widths on both sides of a jump of B's.
    pub sides: [(f32, f32); INNER],
    /// The steps before and after it: a ramp that starts anew there goes on at the second.
    pub paces: [(f32, f32); INNER],
}

/// Oscillator A, which B may start anew.
#[derive(Clone, Debug)]
pub struct First(Wave);

impl First {
    pub fn new() -> First {
        First(Wave::new())
    }

    pub fn start(&mut self, phase: f32, width: f32) {
        self.0.start(phase, width);
    }

    /// `n` samples, band-limited and [`LATE`] samples late. `jumps` are the moments that split a
    /// sample ([`NEVER`] for one that is whole), `wraps` whether the ramp starts anew there.
    pub fn render(
        &mut self,
        corners: &Corners,
        heard: Shape,
        course: &Course,
        (jumps, wraps): (&[f32; INNER], &[bool; INNER]),
        n: usize,
        mix: &mut [f32; INNER],
    ) {
        let wave = &mut self.0;
        for i in 0..n.min(INNER) {
            let (step, width, jump) = (course.steps[i], course.widths[i], jumps[i]);
            let to = wave.ramp.phase + step;
            if jump > 1.0 && wave.is_plain(to, width) {
                wave.ramp.phase = to;
            } else {
                let mut span = Span {
                    corners,
                    out: &mut wave.out[i..i + TAPS],
                    shape: heard,
                };
                let mut leg = Leg {
                    from: 0.0,
                    to: 1.0,
                    step,
                    width: (wave.width, width),
                };
                if jump <= 1.0 {
                    let (before, after) = course.sides[i];
                    let paces = course.paces[i];
                    let first = Leg {
                        to: jump,
                        step: paces.0,
                        width: (wave.width, before),
                        ..leg
                    };
                    wave.ramp.run(&mut span, first);
                    if wraps[i] {
                        wave.ramp.restart(&mut span, jump, after);
                    } else {
                        let high = wave.ramp.phase < after;
                        let to = Ramp { high, ..wave.ramp };
                        wave.ramp.jump(&mut span, jump, to);
                    }
                    leg = Leg {
                        from: jump,
                        step: paces.1,
                        width: (after, width),
                        ..leg
                    };
                }
                wave.ramp.run(&mut span, leg);
            }
            wave.width = width;
            let Ramp { phase, high } = wave.ramp;
            wave.out[i + LATE] += heard.at(phase, high);
        }
        take(&mut wave.out, n, mix);
    }
}
