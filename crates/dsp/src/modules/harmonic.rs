//! A sum of up to 64 sines, in three forms: the nine drawbars of a tonewheel organ, a
//! spectrum that is shaped as a whole, and the ranks of a pipe organ.
//!
//! **Drawbars** are a Hammond B3's. Its 91 wheels turn all the time and a key
//! closes nine contacts, one a drawbar. All there is to its sound follows from
//! that. The pitches are the gears' own, so the fifth and the third above a note
//! are tempered and beat with its harmonics. The wheels end at 5.9 kHz, where a
//! drawbar takes the wheel an octave below (foldback), as the lowest octave of the
//! 16' takes the one above. The contacts close one after the other, wherever their
//! wheel is just then, and chatter: the key click. A little of the wheels next to
//! the right ones comes along. The percussion is the wheel of the second or third
//! harmonic once more, dying away.
//!
//! **Spectrum** has the partials 1 to 64 and moves them in ways that a filter
//! cannot: odd against even, a comb that travels in partials rather than in Hz,
//! octaves that are stretched, each partial with a life of its own (shimmer), an
//! attack and a decay that depend on the partial.
//!
//! **Pipes** has a rank of flue pipes on each drawbar ([`super::pipes`] says how they
//! sound). Tilt and even to odd are those of a pipe at middle C, the attack is how long it
//! takes to speak, the key click is its chiff and the leakage the wind that is heard.
//!
//! No partial is ever made that is too high to be heard, so nothing aliases at any
//! pitch, bend or modulation.

use super::kit::{self, Edge, Gate, Lane, Pitch, Rng};
use super::pipes::{overblown, Pipe, RANK, RANKS};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const LANES: usize = 64;
type Lanes = [f32; LANES];

/// Frames between two looks at settings and envelopes. In between amplitudes move
/// in straight lines.
const SEGMENT: usize = 32;
/// The same while a spectrum comes or goes quickly, and while contacts move.
const NEAR: usize = 16;
const CLOSE: usize = 4;

// ---------------------------------------------------------------------------
// The tonewheel organ

/// Drawbars from 16' to 1', in the first lanes; what leaks has the next.
const BARS: usize = 9;
const WHEEL_LANES: usize = 16;
/// Where the drawbars are, in semitones above the key's own pitch.
const STOPS: [i32; BARS] = [-12, 7, 0, 12, 19, 24, 28, 31, 36];
/// The wheels that are heard through others: the drawbar, and how many semitones
/// from it.
const LEAKS: [(usize, i32); WHEEL_LANES - BARS] =
    [(2, 1), (2, -1), (3, 1), (4, -1), (0, 1), (5, 1), (8, -1)];
/// The drawbars whose wheels the percussion plays, second and third harmonic.
const STRUCK: [usize; 2] = [3, 4];
const LAST_BAR: usize = BARS - 1;

const WHEELS: usize = 91;
/// The MIDI note of a wheel is this much above its number: wheel 1 is C1.
const FIRST_KEY: i32 = 23;
/// The lowest wheel of the manuals; the twelve below are the pedals'.
const MANUAL: i32 = 13;

/// How far each wheel is from equal temperament, as a ratio. A motor of 20 turns a
/// second drives twelve pairs of gears; a wheel has 2, 4, ... 128 teeth, and the
/// seven at the top 192 on the gears of the note a fifth below.
fn wheel_tuning() -> [f32; WHEELS] {
    const GEARS: [(f64, f64); 12] = [
        (85.0, 104.0),
        (71.0, 82.0),
        (67.0, 73.0),
        (105.0, 108.0),
        (103.0, 100.0),
        (84.0, 77.0),
        (74.0, 64.0),
        (98.0, 80.0),
        (96.0, 74.0),
        (88.0, 64.0),
        (67.0, 46.0),
        (108.0, 70.0),
    ];
    std::array::from_fn(|i| {
        let ((a, b), teeth) = if i < 84 {
            (GEARS[i % 12], (2 << (i / 12)) as f64)
        } else {
            (GEARS[i - 84 + 5], 192.0)
        };
        let equal = 440.0 * ((i as f64 + 24.0 - 69.0) / 12.0).exp2();
        (20.0 * a / b * teeth / equal) as f32
    })
}

/// The wheel a drawbar plays for the key whose own wheel is `key`.
fn wheel(key: i32, stop: i32) -> i32 {
    let mut wheel = key + stop;
    // (Beyond the organ's five octaves a key still has its own pitch.)
    while wheel > key.max(WHEELS as i32) {
        wheel -= 12;
    }
    while wheel < key.min(MANUAL) {
        wheel += 12;
    }
    wheel
}

/// The amplitude of a drawbar, 0 to 8: 3 dB a step.
fn drawn(bar: f32) -> f32 {
    kit::exp2((bar - 8.0) * 0.5) * bar.min(1.0)
}

// ---------------------------------------------------------------------------
// The sines

/// An amplitude per lane that moves in a straight line through a segment.
#[derive(Clone)]
struct Ramps {
    now: Lanes,
    to: Lanes,
    step: Lanes,
}

impl Ramps {
    const ZERO: Ramps = Ramps {
        now: [0.0; LANES],
        to: [0.0; LANES],
        step: [0.0; LANES],
    };

    /// Heads for `to`, a segment away.
    #[inline(always)]
    fn aim(&mut self, per_frame: f32) {
        for k in 0..LANES {
            self.step[k] = (self.to[k] - self.now[k]) * per_frame;
        }
    }

    #[inline(always)]
    fn pass(&mut self, frames: f32, ended: bool) {
        if ended {
            self.now = self.to;
        } else {
            for k in 0..LANES {
                self.now[k] += self.step[k] * frames;
            }
        }
    }
}

/// Frames through which a pitch that moves gently is taken as steady.
const PIECE: usize = 8;
/// Lanes that are worked out side by side.
const GROUP: usize = 8;
type Group = [f32; GROUP];

fn group(lanes: &Lanes, at: usize) -> Group {
    std::array::from_fn(|j| lanes[(at + j) % LANES])
}

#[inline(always)]
fn together(x: &Group) -> f32 {
    let [a, b, c, d, e, f, g, h] = *x;
    ((a + e) + (b + f)) + ((c + g) + (d + h))
}

/// A group of sines over a segment, with what each is worth on the two sides.
struct Sines {
    phase: Group,
    ratio: Group,
    gain: [Group; 2],
    slope: [Group; 2],
}

impl Sines {
    fn sound(&self, wide: bool) -> bool {
        let used = |x: &[Group; 2]| {
            x[0].iter()
                .chain(&x[1][..if wide { GROUP } else { 0 }])
                .any(|v| *v != 0.0)
        };
        used(&self.gain) || used(&self.slope)
    }

    /// Each sine is a point that is turned by the same angle at every frame, for a
    /// third of the work. `steps` has the note's cycles a frame for every
    /// [`PIECE`] frames, or once for all.
    #[inline(always)]
    fn turned<const WIDE: bool>(&self, steps: &[f32], left: &mut [Group], right: &mut [Group]) {
        let (mut sin, mut cos) = ([0.0; GROUP], [0.0; GROUP]);
        for j in 0..GROUP {
            sin[j] = kit::sin_cycle(self.phase[j]);
            cos[j] = kit::sin_cycle(self.phase[j] + 0.25);
        }
        let [mut a, mut b] = self.gain;
        let frames = if steps.len() > 1 { PIECE } else { SEGMENT };
        let pieces = left.chunks_mut(frames).zip(right.chunks_mut(frames));
        for ((left, right), step) in pieces.zip(steps) {
            let (mut up, mut along) = ([0.0; GROUP], [0.0; GROUP]);
            for j in 0..GROUP {
                up[j] = kit::sin_cycle(self.ratio[j] * step);
                along[j] = kit::sin_cycle(self.ratio[j] * step + 0.25);
            }
            for (left, right) in left.iter_mut().zip(right) {
                for j in 0..GROUP {
                    left[j] += sin[j] * a[j];
                    a[j] += self.slope[0][j];
                    if WIDE {
                        right[j] += sin[j] * b[j];
                        b[j] += self.slope[1][j];
                    }
                    let next = sin[j] * along[j] + cos[j] * up[j];
                    cos[j] = cos[j] * along[j] - sin[j] * up[j];
                    sin[j] = next;
                }
            }
        }
    }

    /// At any pitch, `turn` cycles into the segment.
    #[inline(always)]
    fn each<const WIDE: bool>(&self, turn: &[f32], left: &mut [Group], right: &mut [Group]) {
        let [mut a, mut b] = self.gain;
        for ((left, right), turn) in left.iter_mut().zip(right).zip(turn) {
            for j in 0..GROUP {
                let wave = kit::sin_cycle(self.phase[j] + self.ratio[j] * turn);
                left[j] += wave * a[j];
                a[j] += self.slope[0][j];
                if WIDE {
                    right[j] += wave * b[j];
                    b[j] += self.slope[1][j];
                }
            }
        }
    }
}

/// Settings and what modulates them, at one frame.
#[derive(Clone, Copy, PartialEq, Default)]
struct Controls {
    hz: f32,
    partials: f32,
    /// In octaves of amplitude an octave.
    tilt: f32,
    odd_even: f32,
    comb_depth: f32,
    comb_rate: f32,
    comb_phase: f32,
    stretch: f32,
    shimmer: f32,
    width: f32,
    leak: f32,
    /// The tilt is for the drawbars as well.
    tilted: bool,
}

/// What the sines are.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Drawbars,
    Spectrum,
    Pipes,
}

#[derive(Clone, Copy)]
struct Times {
    /// How long a contact takes, 0.1 to 4 ms.
    contact: f32,
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
    damping: f32,
    bloom: f32,
    percussion: f32,
}

struct Bank {
    frame: f32,
    /// Where partials start to fade and over how many Hz.
    audible: f32,
    vanish: f32,
    rng: Rng,
    tuning: [f32; WHEELS],
    /// log2 of each partial's number.
    octaves: Lanes,

    form: Form,
    /// The form to change to once the sound is down, and how far down it is.
    next: Form,
    duck: f32,

    bars: [f32; BARS],
    /// The drawbar the percussion is on, and how loud it is, 0 to 1.
    struck: Option<usize>,
    struck_level: f32,
    times: Times,
    /// What the velocity makes of the level, and where that is going.
    loud: f32,
    loud_to: f32,

    /// The key down (or no gate at all).
    held: bool,
    /// The next segment is a note's first: settings jump to where they are.
    fresh: bool,
    /// What the segment before had, and whether anything still glides.
    last: Controls,
    moved: bool,
    /// Envelopes are on their way, and one so fast that it takes short segments.
    busy: bool,
    fast: bool,

    /// Per lane: cycles, cycles per cycle of the note, and its share of the sound.
    phase: Lanes,
    ratio: Lanes,
    gain: Lanes,
    /// The highest ratio there is.
    top: f32,
    /// How far its contact is closed (or its attack has come), and how far it has
    /// decayed since.
    level: Lanes,
    fade: Lanes,
    /// One over seconds: how fast it comes, and how much faster it goes than the
    /// first. Both follow from `times`, once they are `timed`.
    rise: Lanes,
    damped: Lanes,
    timed: bool,
    /// Each drawbar's wheel next to the key's own, how much of the contact there is
    /// while it changes wheels, when its contact moves and for how long it has been
    /// closed.
    key: i32,
    turning: bool,
    offset: [i32; WHEEL_LANES],
    swap: [f32; WHEEL_LANES],
    wait: [f32; BARS],
    since: [f32; BARS],
    chatter: [(f32, f32); BARS],
    /// The percussion's envelope.
    strike: f32,

    pipes: [Pipe; RANKS],
    chiff: f32,

    comb_at: f32,
    sway: Lanes,
    sway_rate: Lanes,
    /// Where a lane stands from left to right, -1 to 1.
    place: Lanes,

    sides: [Ramps; 2],
    /// Frames of the segment that are done, and its length.
    at: usize,
    length: usize,
}

/// The RMS of three full drawbars, and of any spectrum.
const ORGAN: f32 = 0.28;
const LOUD: f32 = 0.3;
/// Where a partial starts to fade, and over how many Hz. Nobody hears it there
/// next to the others.
const AUDIBLE: f32 = 17_000.0;
const FADE: f32 = 2_500.0;
/// Where a tilt of the drawbars turns, in Hz.
const TURN: f32 = 500.0;
/// 60 dB, in octaves of amplitude.
const SIXTY: f32 = 9.966;
/// 100 dB down is the end.
const NOTHING: f32 = 1e-5;

/// `x^2` with its sign: fine steps in the middle.
fn squared(x: f32) -> f32 {
    x * x.abs()
}

fn log2(x: f32) -> f32 {
    let bits = x.max(1e-30).to_bits();
    let whole = (bits >> 23) as i32 - 127;
    let part = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000);
    let t = (part - std::f32::consts::SQRT_2) / (part + std::f32::consts::SQRT_2);
    let t2 = t * t;
    whole as f32 + 0.5 + t * (2.885_390_1 + t2 * (0.961_796_7 + t2 * 0.590_64))
}

/// Where each partial's slow turn begins, how fast it goes next to the others, and
/// the chance that the notes have from there on.
fn shuffled(seed: u64) -> (Lanes, Lanes, Rng) {
    let mut rng = Rng::new(seed);
    let sway = std::array::from_fn(|_| rng.unit());
    let rate = std::array::from_fn(|_| 0.6 + 0.8 * rng.unit());
    (sway, rate, rng)
}

impl Bank {
    fn new(ctx: &Context) -> Bank {
        let (sway, sway_rate, rng) = shuffled(ctx.seed);
        // A slow host has less room than the ear.
        let room = (0.5 * ctx.sample_rate / (AUDIBLE + FADE)).min(1.0);
        Bank {
            frame: 1.0 / ctx.sample_rate,
            audible: AUDIBLE * room,
            vanish: FADE * room,
            tuning: wheel_tuning(),
            octaves: std::array::from_fn(|k| (k as f32 + 1.0).log2()),
            form: Form::Drawbars,
            next: Form::Drawbars,
            duck: 1.0,
            bars: [0.0; BARS],
            struck: None,
            struck_level: 0.0,
            times: Times {
                contact: 0.001,
                attack: 0.001,
                decay: 1.0,
                sustain: 1.0,
                release: 0.001,
                damping: 0.0,
                bloom: 0.0,
                percussion: 1.0,
            },
            loud: 1.0,
            loud_to: 1.0,
            held: false,
            fresh: true,
            last: Controls::default(),
            moved: true,
            busy: false,
            fast: false,
            phase: [0.0; LANES],
            ratio: [1.0; LANES],
            gain: [0.0; LANES],
            top: 1.0,
            level: [0.0; LANES],
            fade: [1.0; LANES],
            rise: [0.0; LANES],
            damped: [1.0; LANES],
            timed: false,
            key: 0,
            turning: true,
            offset: [0; WHEEL_LANES],
            swap: [1.0; WHEEL_LANES],
            wait: [0.0; BARS],
            since: [0.0; BARS],
            chatter: [(0.0, 0.0); BARS],
            strike: 0.0,
            pipes: [Pipe::default(); RANKS],
            chiff: 0.0,
            comb_at: 0.0,
            sway,
            sway_rate,
            // The golden angle: neighbours stand apart, and so do octaves.
            place: std::array::from_fn(|k| (k as f32 * 0.618_034 * std::f32::consts::TAU).sin()),
            sides: [Ramps::ZERO, Ramps::ZERO],
            at: 0,
            length: 0,
            rng,
        }
    }

    fn reset(&mut self) {
        self.level = [0.0; LANES];
        self.sides = [Ramps::ZERO, Ramps::ZERO];
        self.strike = 0.0;
        self.held = false;
        self.busy = false;
        self.comb_at = 0.0;
        self.start_over();
    }

    /// What need not glide while nothing sounds.
    fn start_over(&mut self) {
        self.form = self.next;
        self.duck = 1.0;
        self.fresh = true;
        self.moved = true;
        self.timed = false;
        self.cut();
    }

    /// Ends the segment here.
    fn cut(&mut self) {
        self.at = self.length;
    }

    fn is_silent(&self) -> bool {
        self.level.iter().all(|v| *v == 0.0)
    }

    /// Whether the envelopes are at an end and nothing is to come.
    fn is_done(&self) -> bool {
        !self.held && self.is_silent() && self.sides[0].now.iter().all(|a| *a == 0.0)
    }

    fn note_on(&mut self, velocity: f32, loud: f32, note: f32) {
        self.loud_to = loud;
        self.held = true;
        (self.busy, self.fast) = (true, true);
        let fresh = self.is_silent();
        if fresh {
            self.start_over();
            self.loud = loud;
        }
        if self.form == Form::Pipes {
            if fresh {
                self.key = note.round() as i32;
                let hz = 440.0 * kit::semitones(note - 69.0);
                for r in 0..RANKS {
                    self.pipes[r] = Pipe::of(r, hz, self.key);
                }
                for phase in &mut self.phase {
                    *phase = self.rng.unit();
                }
                // Where ranks meet they begin a quarter of a turn apart, or every key would
                // have a loudness of its own until they have drifted.
                for rank in &RANK {
                    for phase in &mut self.phase[rank.from..][..2] {
                        *phase = rank.phase;
                    }
                }
            }
            for pipe in &mut self.pipes {
                pipe.speak(self.times.attack);
            }
        } else if self.form == Form::Spectrum {
            if fresh {
                // Phases that go with the square of the number keep the peaks of
                // any spectrum low: in step, 64 equal partials would be a spike.
                for (k, phase) in self.phase.iter_mut().enumerate() {
                    let k = k as f32 + 1.0;
                    let x = k * k * (0.5 / LANES as f32);
                    *phase = 1.0 - (x - x as i32 as f32);
                }
            }
            for (level, fade) in self.level.iter_mut().zip(&mut self.fade) {
                *level *= *fade;
                *fade = 1.0;
            }
        } else {
            if fresh {
                self.key = note.round() as i32 - FIRST_KEY;
                self.turning = true;
                let turn = 1.0 + self.rng.unit();
                for lane in 0..WHEEL_LANES {
                    self.offset[lane] = self.wanted(lane);
                    self.swap[lane] = 1.0;
                    // Somewhere in its turn, the same for all that play the wheel.
                    let x = turn * (self.offset[lane] + 40) as f32 * 7.548_777;
                    self.phase[lane] = x - x as i32 as f32;
                }
            }
            // The contacts are a hair apart in height, and a slow finger takes
            // longer over them.
            let soft = 1.0 - velocity;
            let spread = 0.0015 + 0.006 * soft * soft;
            for bar in 0..BARS {
                let open = if self.level[bar] > 0.0 {
                    self.times.contact
                } else {
                    0.0
                };
                self.wait[bar] = open + spread * self.rng.unit();
                self.since[bar] = 0.0;
                self.chatter[bar] = (
                    0.0004 + 0.0008 * self.rng.unit(),
                    0.0001 + 0.0003 * self.rng.unit(),
                );
            }
        }
        self.cut();
    }

    fn note_off(&mut self) {
        self.held = false;
        (self.busy, self.fast) = (true, true);
        for wait in &mut self.wait {
            *wait = 0.002 * self.rng.unit();
        }
        self.cut();
    }

    /// Which wheel a lane should play, in semitones from the key's own.
    fn wanted(&self, lane: usize) -> i32 {
        if lane < BARS {
            wheel(self.key, STOPS[lane]) - self.key
        } else {
            let (bar, away) = LEAKS[lane - BARS];
            wheel(self.key, STOPS[bar] + away) - self.key
        }
    }

    /// Works out where everything goes in the next segment.
    fn begin_segment(&mut self, c: &Controls, sway: f32, drift: f32, note: f32) {
        if self.next != self.form && self.duck <= 0.0 {
            // The other form starts as a new note does.
            let (held, loud) = (self.held, self.loud_to);
            self.level = [0.0; LANES];
            self.start_over();
            if held {
                self.note_on(1.0, loud, note);
            }
        }
        self.length = match (self.fast, self.form) {
            (false, _) => SEGMENT,
            (true, Form::Drawbars) => CLOSE,
            (true, _) => NEAR,
        };
        self.at = 0;
        let per_frame = 1.0 / self.length as f32;
        let time = self.length as f32 * self.frame;
        let fresh = std::mem::replace(&mut self.fresh, false);
        // Settings cover 63 % of a step in 4 ms.
        let glide = if fresh { 1.0 } else { (time * 250.0).min(1.0) };
        self.loud += (self.loud_to - self.loud) * glide;
        let stay = if self.next == self.form { 1.0 } else { -1.0 };
        self.duck = (self.duck + stay * time * 250.0).max(0.0).min(1.0);

        let mut c = *c;
        if drift != 0.0 {
            self.comb_at += drift * time;
            self.comb_at -= self.comb_at.floor();
        }
        c.comb_phase += self.comb_at;
        let pipes = self.form == Form::Pipes;
        if self.form != Form::Drawbars {
            // The pitch alone matters only where partials get too high.
            let low = c.hz.max(self.last.hz) * self.top < self.audible;
            let last = Controls {
                hz: if low { c.hz } else { self.last.hz },
                ..self.last
            };
            if self.moved || c != last {
                if pipes {
                    self.shape_pipes(&c, glide);
                } else {
                    self.shape_spectrum(&c, glide);
                }
            }
            if self.busy {
                self.advance_partials(time);
            }
        } else {
            let turned = self.turn_wheels(note, time);
            if self.moved || turned || c != self.last {
                self.shape_drawbars(&c, glide);
            }
            if self.busy {
                self.advance_contacts(time);
            }
        }
        self.last = c;

        let master = self.loud * self.duck;
        let [left, right] = &mut self.sides;
        for k in 0..LANES {
            left.to[k] = self.gain[k] * self.level[k] * self.fade[k] * master;
        }
        if pipes {
            let (chiff, wind) = (self.chiff, 0.05 * c.leak);
            for (pipe, rank) in self.pipes.iter_mut().zip(&RANK) {
                pipe.go_on(time, chiff, wind, &mut self.rng);
                for to in &mut left.to[rank.from..][..rank.count] {
                    *to *= pipe.breath;
                }
            }
        } else if self.form == Form::Drawbars {
            if let Some(bar) = self.struck {
                // The wheel its drawbar has: the two add up in step.
                let full = ORGAN * (2.0f32 / 3.0).sqrt() * 1.41;
                left.to[bar] += full * self.struck_level * self.strike * self.level[bar] * master;
            }
            for lane in 0..WHEEL_LANES {
                left.to[lane] *= self.swap[lane];
            }
        }
        let shimmers = self.form != Form::Drawbars && c.shimmer > 0.0;
        if shimmers {
            for k in 0..LANES {
                let at = self.sway[k] + self.sway_rate[k] * sway * time;
                self.sway[k] = at - at as i32 as f32;
            }
        }
        if c.width > 0.0 && pipes {
            for (pipe, rank) in self.pipes.iter().zip(&RANK) {
                let place = 0.9 * c.width * pipe.place;
                let (l, r) = ((1.0 - place).sqrt(), (1.0 + place).sqrt());
                for k in rank.from..rank.from + rank.count {
                    right.to[k] = left.to[k] * r;
                    left.to[k] *= l;
                }
            }
        } else if c.width > 0.0 {
            for k in 0..LANES {
                let place = 0.8 * c.width * self.place[k];
                let to = left.to[k];
                left.to[k] = to * (1.0 - place).sqrt();
                right.to[k] = to * (1.0 + place).sqrt();
            }
        }
        if shimmers {
            // A quarter of its slow turn between the sides: a partial wanders. The
            // first carries the note and moves half as far.
            let apart = 0.25 * c.width;
            let moves = |half: f32| {
                let mean = ((1.0 - half) * (1.0 - half) + 0.5 * half * half).sqrt();
                (half / mean, (1.0 - half) / mean)
            };
            let (mut swing, mut rest) = ([0.0; LANES], [0.0; LANES]);
            let (all, first) = (moves(0.5 * c.shimmer), moves(0.25 * c.shimmer));
            for k in 0..LANES {
                (swing[k], rest[k]) = if k == 0 { first } else { all };
            }
            for (side, turn) in [(left, 0.0), (right, apart)] {
                for k in 0..LANES {
                    let up = kit::sin_cycle(self.sway[k] + turn);
                    side.to[k] *= rest[k] + swing[k] * up;
                }
            }
        }
        let [left, right] = &mut self.sides;
        left.aim(per_frame);
        if c.width > 0.0 {
            right.aim(per_frame);
        }
    }

    /// Heads for the gains in `want`.
    fn approach(&mut self, want: &Lanes, glide: f32) {
        let mut most = 0.0f32;
        for k in 0..LANES {
            let missing = want[k] - self.gain[k];
            self.gain[k] += missing * glide;
            most = most.max(missing.abs());
        }
        self.moved = most > 1e-5;
        if !self.moved {
            self.gain = *want;
        }
    }

    fn shape_spectrum(&mut self, c: &Controls, glide: f32) {
        let mut want = [0.0; LANES];
        let mut power = 0.0;
        let (odd, even) = (
            (1.0 + c.odd_even).max(0.0).min(1.0),
            (1.0 - c.odd_even).max(0.0).min(1.0),
        );
        // At the ends the octave is a third wider or narrower.
        let stretch = 1.0 + 0.25 * squared(c.stretch);
        let depth = 0.5 * c.comb_depth;
        for k in 0..LANES {
            let number = (k + 1) as f32;
            let ratio = if c.stretch == 0.0 {
                number
            } else {
                kit::exp2(self.octaves[k] * stretch)
            };
            let there = (c.partials - k as f32).max(0.0).min(1.0);
            let kind = if k % 2 == 0 { odd } else { even };
            let comb = kit::sin_cycle(number * c.comb_rate + c.comb_phase + 0.25);
            let heard = ((self.audible + self.vanish - ratio * c.hz) * (1.0 / self.vanish))
                .max(0.0)
                .min(1.0);
            let gain = there
                * kind
                * heard
                * (1.0 - depth + depth * comb)
                * kit::exp2(-c.tilt * self.octaves[k]);
            self.ratio[k] = ratio;
            want[k] = gain;
            power += gain * gain;
        }
        self.top = self.ratio[LANES - 1];
        let norm = LOUD * std::f32::consts::SQRT_2 / power.max(1e-4).sqrt();
        for gain in &mut want {
            *gain *= norm;
        }
        self.approach(&want, glide);
    }

    fn shape_pipes(&mut self, c: &Controls, glide: f32) {
        let mut want = [0.0; LANES];
        let (odd, even) = (
            (1.0 + c.odd_even).max(0.0).min(1.0),
            (1.0 - c.odd_even).max(0.0).min(1.0),
        );
        let (mut power, mut set) = (0.0, 1e-3f32);
        self.top = 1.0;
        for (pipe, rank) in self.pipes.iter().zip(&RANK) {
            let drawn = drawn(self.bars[rank.bar]);
            set += drawn * drawn;
            let loud = drawn * pipe.loud;
            let tilt = pipe.tilt(c.tilt);
            for n in 0..rank.count {
                let k = rank.from + n;
                let ratio = pipe.ratio * (n + 1) as f32;
                let heard = ((self.audible + self.vanish - ratio * c.hz) * (1.0 / self.vanish))
                    .max(0.0)
                    .min(1.0);
                let there = (c.partials - n as f32).max(0.0).min(1.0);
                let kind = if n % 2 == 0 { odd } else { even };
                let gain = loud * kind * there * heard * kit::exp2(-tilt * self.octaves[n]);
                self.ratio[k] = ratio;
                self.top = self.top.max(ratio);
                want[k] = gain;
                power += gain * gain;
            }
        }
        // More ranks are louder, by half of what they add.
        let norm = LOUD * std::f32::consts::SQRT_2 / power.max(1e-6).sqrt()
            * (set * (1.0 / 3.0)).min(4.0).sqrt().sqrt();
        for gain in &mut want {
            *gain *= norm;
        }
        self.approach(&want, glide);
    }

    fn shape_drawbars(&mut self, c: &Controls, glide: f32) {
        let mut want = [0.0; LANES];
        for (want, bar) in want.iter_mut().zip(&self.bars) {
            *want = drawn(*bar);
        }
        let mut down = 1.0;
        if self.struck.is_some() {
            // It takes the contact of the last drawbar, and some of the others'
            // level.
            want[LAST_BAR] = 0.0;
            down = 1.0 - 0.3 * self.struck_level;
        }
        // Drawbars that play one wheel add up in step. An organ's wiring takes some
        // of that back; here it is all, or the top would be twice as loud.
        let (mut set, mut heard) = (1e-3f32, 1e-3f32);
        for i in 0..BARS {
            set += want[i] * want[i];
            for j in 0..BARS {
                if self.offset[i] == self.offset[j] {
                    heard += want[i] * want[j];
                }
            }
        }
        // More drawbars are louder, by half of what they add.
        let set = set * (1.0 / 3.0);
        let norm = ORGAN
            * (2.0f32 / 3.0).sqrt()
            * down
            * set.max(0.01).sqrt().sqrt()
            * (3.0 / heard).sqrt();
        for bar in 0..BARS {
            want[bar] *= norm;
        }
        for (lane, (bar, _)) in LEAKS.iter().enumerate() {
            want[BARS + lane] = want[*bar] * 0.05 * c.leak;
        }
        for lane in 0..WHEEL_LANES {
            let hz = self.ratio[lane] * c.hz;
            let heard = ((self.audible + self.vanish - hz) * (1.0 / self.vanish))
                .max(0.0)
                .min(1.0);
            want[lane] *= heard;
            if c.tilted {
                want[lane] *= kit::exp2((-c.tilt * log2(hz * (1.0 / TURN))).min(2.0));
            }
        }
        self.approach(&want, glide);
    }

    /// Puts each lane on its wheel. While a sounding key glides far enough for
    /// another one, the lane goes down, changes and comes back. Returns whether
    /// anything was moved.
    fn turn_wheels(&mut self, note: f32, time: f32) -> bool {
        let key = note - FIRST_KEY as f32;
        // (A vibrato between two keys does not flap.)
        if (key - self.key as f32).abs() > 0.7 {
            self.key = key.round() as i32;
            self.turning = true;
        }
        if !self.turning {
            return false;
        }
        self.turning = false;
        self.top = 9.0;
        for lane in 0..WHEEL_LANES {
            let wanted = self.wanted(lane);
            if wanted != self.offset[lane] && self.swap[lane] > 0.0 {
                // It changes at the next look, when nothing is heard of it.
                self.swap[lane] = (self.swap[lane] - time * 500.0).max(0.0);
                self.turning = true;
            } else {
                if wanted != self.offset[lane] {
                    self.offset[lane] = wanted;
                    let same = (0..WHEEL_LANES).find(|j| *j != lane && self.offset[*j] == wanted);
                    if let Some(j) = same {
                        self.phase[lane] = self.phase[j];
                    }
                }
                self.swap[lane] = (self.swap[lane] + time * 500.0).min(1.0);
                self.turning |= self.swap[lane] < 1.0;
            }
            let wheel = (self.key + self.offset[lane] - 1).clamp(0, WHEELS as i32 - 1);
            self.ratio[lane] =
                kit::semitones(self.offset[lane] as f32) * self.tuning[wheel as usize];
        }
        true
    }

    /// How fast each lane comes and goes, from the times that are set.
    fn time_lanes(&mut self) {
        if std::mem::replace(&mut self.timed, true) {
            return;
        }
        let t = &self.times;
        if self.form == Form::Pipes {
            for (pipe, rank) in self.pipes.iter().zip(&RANK) {
                let slow = pipe.slowness();
                for n in 0..rank.count {
                    // The upper harmonics are there first.
                    let quick = if n == 0 { 1.0 } else { 0.35 };
                    self.rise[rank.from + n] = 1.0 / (t.attack * slow * quick).max(0.003);
                    let fall = kit::exp2(t.damping * self.octaves[n]);
                    self.damped[rank.from + n] = fall / slow.sqrt();
                }
            }
            return;
        }
        for k in 0..LANES {
            let octave = if self.form == Form::Spectrum {
                self.octaves[k]
            } else if k < BARS {
                STOPS[k] as f32 * (1.0 / 12.0)
            } else {
                0.0
            };
            let slow = kit::exp2(t.bloom * octave);
            let attack = if self.form == Form::Spectrum {
                (t.attack * slow).max(0.002)
            } else {
                t.contact + ((t.attack - 0.001) * slow).max(0.0)
            };
            self.rise[k] = 1.0 / attack;
            self.damped[k] = kit::exp2(t.damping * octave);
        }
    }

    /// A level that rises to 1, fast first.
    #[inline(always)]
    fn risen(level: f32, way: f32) -> f32 {
        let at = (1.0 - (1.0 - level).max(0.0).sqrt() + way).min(1.0);
        at * (2.0 - at)
    }

    /// A decay towards `to`, which it has once it is as good as there.
    #[inline(always)]
    fn sunk(at: f32, to: f32, left: f32) -> f32 {
        let missing = (at - to) * left;
        if missing.abs() < NOTHING {
            to
        } else {
            to + missing
        }
    }

    fn advance_partials(&mut self, time: f32) {
        self.time_lanes();
        let t = self.times;
        let (mut busy, mut rises) = (false, false);
        if self.held {
            let fall = SIXTY * time / t.decay;
            if self.form == Form::Pipes {
                for (pipe, rank) in self.pipes.iter().zip(&RANK) {
                    for n in 0..rank.count {
                        let k = rank.from + n;
                        self.level[k] = Self::risen(self.level[k], self.rise[k] * time);
                        self.fade[k] = 1.0 + overblown(n + 1, self.chiff) * pipe.speech;
                        rises |= self.level[k] < 1.0;
                        busy |= self.fade[k] != 1.0;
                    }
                }
                self.fast = busy || rises;
                self.busy = self.fast;
                return;
            }
            for k in 0..LANES {
                self.level[k] = Self::risen(self.level[k], self.rise[k] * time);
                let left = kit::exp2(-fall * self.damped[k]);
                self.fade[k] = Self::sunk(self.fade[k], t.sustain, left);
                rises |= self.level[k] < 1.0;
                busy |= self.fade[k] != t.sustain;
            }
            self.fast = rises && t.attack < 0.03;
        } else {
            let release = t.release.max(0.005);
            let fall = SIXTY * time / release;
            for k in 0..LANES {
                let left = kit::exp2(-fall * self.damped[k]);
                self.level[k] = Self::sunk(self.level[k], 0.0, left);
                busy |= self.level[k] != 0.0;
            }
            self.fast = release < 0.05;
        }
        self.busy = busy || rises;
        self.fast &= self.busy;
    }

    fn advance_contacts(&mut self, time: f32) {
        self.time_lanes();
        let t = self.times;
        let contact = time / t.contact;
        // A release of no length is the contacts opening; else it dies away.
        let slow = ((t.release - 0.001) * 250.0).max(0.0).min(1.0);
        let (mut busy, mut fast) = (false, false);
        for bar in 0..BARS {
            let level = &mut self.level[bar];
            if self.wait[bar] > 0.0 {
                self.wait[bar] -= time;
                fast = true;
                if self.held {
                    // It was closed for another key, and lets go of that one first.
                    *level = (*level - contact).max(0.0);
                    if self.wait[bar] <= 0.0 {
                        self.fade[bar] = 1.0;
                        if self.struck == Some(bar) {
                            self.strike = 1.0;
                        }
                    }
                }
                continue;
            }
            if self.held {
                self.since[bar] += time;
                let (after, open) = self.chatter[bar];
                let away = self.since[bar] - after;
                *level = if away > 0.0 && away < open {
                    (*level - contact).max(0.0)
                } else {
                    Self::risen(*level, self.rise[bar] * time)
                };
                let left = kit::exp2(-SIXTY * time / t.decay * self.damped[bar]);
                self.fade[bar] = Self::sunk(self.fade[bar], t.sustain, left);
                busy |= *level < 1.0 || self.fade[bar] != t.sustain;
                fast |= away < open || (*level < 1.0 && self.rise[bar] > 200.0);
            } else if *level > 0.0 {
                let left = kit::exp2(-slow * SIXTY * time / t.release * self.damped[bar]);
                *level = Self::sunk(*level, 0.0, left);
                *level = (*level - (1.0 - slow) * contact).max(0.0);
                busy = true;
                fast |= t.release < 0.02;
            }
        }
        if self.strike > 0.0 {
            let left = kit::exp2(-SIXTY * time / t.percussion);
            self.strike = Self::sunk(self.strike, 0.0, left);
            busy = true;
        }
        for (lane, (bar, _)) in LEAKS.iter().enumerate() {
            self.level[BARS + lane] = self.level[*bar];
            self.fade[BARS + lane] = self.fade[*bar];
        }
        self.busy = busy || fast;
        self.fast = fast;
    }

    fn room(&self) -> usize {
        self.length - self.at
    }

    /// Writes the next frames, one per value of `hz` (no more than
    /// [`room`](Bank::room)). The right side is left out if it is not wanted.
    fn render(&mut self, hz: &[f32], left: &mut [f32], right: Option<&mut [f32]>) {
        let n = hz.len().min(SEGMENT);
        let steady = hz.iter().all(|h| *h == hz[0]);
        // How far the note itself has come, in cycles.
        let mut turn = [0.0f32; SEGMENT];
        let mut steps = [hz[0] * self.frame; SEGMENT / PIECE];
        let mut total = steps[0] * n as f32;
        let (mut gentle, mut pieces) = (true, 1);
        if !steady {
            total = 0.0;
            for (t, h) in turn.iter_mut().zip(hz) {
                *t = total;
                total += h * self.frame;
            }
            // A vibrato is as good as steady for 8 frames: the highest partial is
            // nowhere a 5000th of a cycle off. Modulation by a sound is not.
            pieces = n.div_ceil(PIECE);
            for (step, hz) in steps.iter_mut().zip(hz.chunks(PIECE)) {
                let least = hz.iter().fold(f32::MAX, |m, h| m.min(*h));
                let most = hz.iter().fold(0.0f32, |m, h| m.max(*h));
                gentle &= (most - least) * self.frame * self.top < 2e-4;
                *step = hz.iter().sum::<f32>() * self.frame / hz.len() as f32;
            }
        }
        let steps = &steps[..pieces];
        let used = if self.form == Form::Drawbars {
            WHEEL_LANES
        } else {
            LANES
        };
        let mut sums = [[[0.0f32; GROUP]; SEGMENT]; 2];
        let [l, r] = &mut sums;
        let wide = right.is_some();
        for at in (0..used).step_by(GROUP) {
            let sines = Sines {
                phase: group(&self.phase, at),
                ratio: group(&self.ratio, at),
                gain: self.sides.each_ref().map(|s| group(&s.now, at)),
                slope: self.sides.each_ref().map(|s| group(&s.step, at)),
            };
            if !sines.sound(wide) {
                continue;
            }
            match (gentle, wide) {
                (true, false) => sines.turned::<false>(steps, &mut l[..n], &mut r[..n]),
                (true, true) => sines.turned::<true>(steps, &mut l[..n], &mut r[..n]),
                (false, false) => sines.each::<false>(&turn[..n], &mut l[..n], &mut r[..n]),
                (false, true) => sines.each::<true>(&turn[..n], &mut l[..n], &mut r[..n]),
            }
        }
        for (out, sum) in left.iter_mut().zip(&*l) {
            *out = together(sum);
        }
        if let Some(right) = right {
            for (out, sum) in right.iter_mut().zip(&*r) {
                *out = together(sum);
            }
        }
        self.pass(n, total);
    }

    /// Lets the time of `frames` go by, in which the note turned `total` cycles.
    fn pass(&mut self, frames: usize, total: f32) {
        self.at += frames;
        let ended = self.at >= self.length;
        for k in 0..LANES {
            let phase = self.phase[k] + self.ratio[k] * total;
            self.phase[k] = phase - phase as i32 as f32;
        }
        let [left, right] = &mut self.sides;
        left.pass(frames as f32, ended);
        right.pass(frames as f32, ended);
    }
}

// ---------------------------------------------------------------------------
// The module

const MODE: usize = 1;
const FIRST_BAR: usize = 2;
const PERCUSSION: usize = 11;
const PERCUSSION_LEVEL: usize = 12;
const PERCUSSION_DECAY: usize = 13;
const CLICK: usize = 14;
const LEAKAGE: usize = 15;
const PARTIALS: usize = 16;
const TILT: usize = 17;
const ODD_EVEN: usize = 18;
const COMB_DEPTH: usize = 19;
const COMB_SPACING: usize = 20;
const COMB_PHASE: usize = 21;
const COMB_DRIFT: usize = 22;
const STRETCH: usize = 23;
const SHIMMER: usize = 24;
const SHIMMER_RATE: usize = 25;
const ATTACK: usize = 26;
const DECAY: usize = 27;
const SUSTAIN: usize = 28;
const RELEASE: usize = 29;
const DAMPING: usize = 30;
const BLOOM: usize = 31;
const TOUCH: usize = 32;
const GATED: usize = 33;
const WIDTH: usize = 34;
const OCT: usize = 35;
const SEMI: usize = 36;
const CENTS: usize = 37;
const GAIN: usize = 38;
const TILTED: usize = 39;

pub struct Harmonic {
    bank: Bank,
    pitch: Pitch,
    detune: [f32; 3],
    gate: Gate,
    gated: bool,
    tilted: bool,
    touch: f32,
    comb_drift: f32,
    shimmer_rate: f32,
    leakage: Lane,
    partials: Lane,
    tilt: Lane,
    odd_even: Lane,
    comb_depth: Lane,
    comb_spacing: Lane,
    comb_phase: Lane,
    stretch: Lane,
    shimmer: Lane,
    width: Lane,
    gain: Lane,
}

impl VoiceModule for Harmonic {
    const SPEC: NodeSpec = NodeSpec::module(
        "harmonic",
        "Harmonics and drawbars",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Tilt"),
            modulated(PortId::ParamMod2, "Comb phase"),
            modulated(PortId::ParamMod3, "Odd or even"),
            modulated(PortId::ParamMod4, "Stretch"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("mode", "Mode", &["Drawbars", "Spectrum", "Pipes"], 0),
            ParamSpec::float("drawbar_16", "Drawbar 16'", 0.0, 8.0, 8.0).step(1.0),
            ParamSpec::float("drawbar_5_1_3", "Drawbar 5 1/3'", 0.0, 8.0, 8.0).step(1.0),
            ParamSpec::float("drawbar_8", "Drawbar 8'", 0.0, 8.0, 8.0).step(1.0),
            ParamSpec::float("drawbar_4", "Drawbar 4'", 0.0, 8.0, 0.0).step(1.0),
            ParamSpec::float("drawbar_2_2_3", "Drawbar 2 2/3'", 0.0, 8.0, 0.0).step(1.0),
            ParamSpec::float("drawbar_2", "Drawbar 2'", 0.0, 8.0, 0.0).step(1.0),
            ParamSpec::float("drawbar_1_3_5", "Drawbar 1 3/5'", 0.0, 8.0, 0.0).step(1.0),
            ParamSpec::float("drawbar_1_1_3", "Drawbar 1 1/3'", 0.0, 8.0, 0.0).step(1.0),
            ParamSpec::float("drawbar_1", "Drawbar 1'", 0.0, 8.0, 0.0).step(1.0),
            ParamSpec::enumeration("percussion", "Percussion", &["Off", "Second", "Third"], 0),
            ParamSpec::float("percussion_level", "Percussion level", 0.0, 1.0, 0.7),
            ParamSpec::float("percussion_decay", "Percussion decay", 0.1, 8.0, 1.0)
                .unit("s")
                .log(),
            ParamSpec::float("click", "Key click", 0.0, 1.0, 0.4),
            ParamSpec::float("leakage", "Leakage", 0.0, 1.0, 0.2),
            ParamSpec::float("partials", "Partials", 1.0, 64.0, 64.0),
            ParamSpec::float("tilt", "Tilt", 0.0, 24.0, 6.0)
                .unit("dB/oct")
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("odd_even", "Even to odd", -1.0, 1.0, 0.0)
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("comb_depth", "Comb depth", 0.0, 1.0, 0.0),
            ParamSpec::float("comb_spacing", "Comb spacing", 2.0, 64.0, 8.0)
                .unit("partials")
                .log(),
            ParamSpec::float("comb_phase", "Comb phase", 0.0, 1.0, 0.0)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("comb_drift", "Comb drift", -4.0, 4.0, 0.0).unit("Hz"),
            ParamSpec::float("stretch", "Stretch", -1.0, 1.0, 0.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("shimmer", "Shimmer", 0.0, 1.0, 0.0),
            ParamSpec::float("shimmer_rate", "Shimmer rate", 0.05, 8.0, 0.4)
                .unit("Hz")
                .log(),
            ParamSpec::float("attack", "Attack", 0.001, 4.0, 0.001)
                .unit("s")
                .log(),
            ParamSpec::float("decay", "Decay", 0.05, 30.0, 4.0)
                .unit("s")
                .log(),
            ParamSpec::float("sustain", "Sustain", 0.0, 1.0, 1.0),
            ParamSpec::float("release", "Release", 0.001, 10.0, 0.001)
                .unit("s")
                .log(),
            ParamSpec::float("damping", "Damping", 0.0, 2.0, 0.0),
            ParamSpec::float("bloom", "Bloom", -1.0, 1.0, 0.0),
            ParamSpec::float("velocity", "Velocity to level", 0.0, 1.0, 0.0),
            ParamSpec::boolean("gated", "Follows the gate", true),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.0),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0)
                .unit("cents")
                .step(1.0),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::boolean("tilted", "Tilt the drawbars", false),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let mut node = Harmonic {
            bank: Bank::new(ctx),
            pitch: Pitch::new(ctx),
            detune: [0.0; 3],
            gate: Gate::default(),
            gated: true,
            tilted: false,
            touch: 0.0,
            comb_drift: 0.0,
            shimmer_rate: 0.4,
            leakage: lane(LEAKAGE),
            partials: lane(PARTIALS),
            tilt: lane(TILT),
            odd_even: lane(ODD_EVEN),
            comb_depth: lane(COMB_DEPTH),
            comb_spacing: lane(COMB_SPACING),
            comb_phase: lane(COMB_PHASE),
            stretch: lane(STRETCH),
            shimmer: lane(SHIMMER),
            width: lane(WIDTH),
            gain: lane(GAIN),
        };
        for (i, p) in Self::SPEC.params.iter().enumerate().skip(1) {
            node.set_param(i, p.default as f32);
        }
        node
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let bank = &mut self.bank;
        match index {
            MODE => {
                bank.next = match value as usize {
                    0 => Form::Drawbars,
                    1 => Form::Spectrum,
                    _ => Form::Pipes,
                }
            }
            TILTED => {
                self.tilted = value > 0.5;
                bank.moved = true;
            }
            PERCUSSION => {
                bank.struck = (value as usize)
                    .checked_sub(1)
                    .and_then(|i| STRUCK.get(i).copied());
                bank.strike = 0.0;
                bank.moved = true;
            }
            PERCUSSION_LEVEL => {
                bank.struck_level = value;
                bank.moved = true;
            }
            PERCUSSION_DECAY => bank.times.percussion = value,
            // 4 ms down to 0.1 ms.
            CLICK => {
                bank.times.contact = 0.004 * kit::exp2(-5.3 * value);
                bank.chiff = value;
                bank.timed = false;
            }
            LEAKAGE => self.leakage.set(value),
            PARTIALS => self.partials.set(value),
            TILT => self.tilt.set(value),
            ODD_EVEN => self.odd_even.set(value),
            COMB_DEPTH => self.comb_depth.set(value),
            COMB_SPACING => self.comb_spacing.set(value),
            COMB_PHASE => self.comb_phase.set(value),
            COMB_DRIFT => self.comb_drift = value,
            STRETCH => self.stretch.set(value),
            SHIMMER => self.shimmer.set(value),
            SHIMMER_RATE => self.shimmer_rate = value,
            ATTACK | DAMPING | BLOOM => {
                match index {
                    ATTACK => bank.times.attack = value,
                    DAMPING => bank.times.damping = value,
                    _ => bank.times.bloom = value,
                }
                bank.timed = false;
            }
            DECAY => bank.times.decay = value,
            SUSTAIN => {
                bank.times.sustain = value;
                bank.busy = true;
            }
            RELEASE => bank.times.release = value,
            TOUCH => self.touch = value,
            GATED => self.gated = value > 0.5,
            WIDTH => self.width.set(value),
            OCT | SEMI | CENTS => {
                self.detune[index - OCT] = value;
                let [oct, semi, cents] = self.detune;
                self.pitch.tune(12.0 * oct + semi + 0.01 * cents);
            }
            GAIN => self.gain.set(value),
            FIRST_BAR..PERCUSSION => {
                bank.bars[index - FIRST_BAR] = value;
                bank.moved = true;
            }
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [Some(left), Some(right)] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1])
        else {
            return;
        };
        let frames = frames.min(left.len()).min(right.len());
        let hz = self.pitch.fill(inputs, frames);
        let frames = hz.len();
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let leakage = self.leakage.fill(inputs, frames);
        let partials = self.partials.fill(inputs, frames);
        let tilt = self.tilt.fill(inputs, frames);
        let odd_even = self.odd_even.fill(inputs, frames);
        let comb_depth = self.comb_depth.fill(inputs, frames);
        let comb_spacing = self.comb_spacing.fill(inputs, frames);
        let comb_phase = self.comb_phase.fill(inputs, frames);
        let stretch = self.stretch.fill(inputs, frames);
        let shimmer = self.shimmer.fill(inputs, frames);
        let width = self.width.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let port = PortId::CombinedGate;
        let bank = &mut self.bank;
        let note_at = |i: usize| 69.0 + 12.0 * log2(hz[i] * (1.0 / 440.0));

        let mut edge = self.gate.next(inputs, port, 0, frames);
        let mut at = 0;
        while at < frames {
            if let Some((_, turns)) = edge.filter(|(i, _)| *i == at) {
                match turns {
                    Edge::On => {
                        let velocity = kit::velocity(inputs, at);
                        let loud = 1.0 - self.touch * (1.0 - velocity);
                        bank.note_on(velocity, loud, note_at(at));
                    }
                    Edge::Off if self.gated => bank.note_off(),
                    Edge::Off => {}
                }
                edge = self.gate.next(inputs, port, at + 1, frames);
            }
            if !self.gated && !bank.held {
                bank.note_on(1.0, 1.0, note_at(at));
            }
            let end = edge.map_or(frames, |(i, _)| i);
            if bank.is_done() {
                left[at..end].fill(0.0);
                right[at..end].fill(0.0);
                at = end;
                continue;
            }
            if bank.room() == 0 {
                let c = Controls {
                    hz: hz[at],
                    partials: partials[at],
                    tilt: tilt[at] * (1.0 / 6.020_6),
                    odd_even: odd_even[at],
                    comb_depth: comb_depth[at],
                    comb_rate: 1.0 / comb_spacing[at],
                    comb_phase: comb_phase[at],
                    stretch: stretch[at],
                    shimmer: shimmer[at],
                    width: width[at],
                    leak: leakage[at],
                    tilted: self.tilted,
                };
                if c.width > 0.0 && bank.last.width == 0.0 {
                    bank.sides[1] = bank.sides[0].clone();
                }
                bank.begin_segment(&c, self.shimmer_rate, self.comb_drift, note_at(at));
            }
            let n = bank.room().min(end - at);
            let (l, r) = (&mut left[at..at + n], &mut right[at..at + n]);
            let wide = bank.last.width > 0.0;
            bank.render(&hz[at..at + n], l, wide.then_some(&mut *r));
            if !wide {
                r.copy_from_slice(l);
            }
            at += n;
        }
        for ((l, r), g) in left.iter_mut().zip(right).zip(gain) {
            *l *= g;
            *r *= g;
        }
    }

    fn reset(&mut self) {
        self.bank.reset();
        self.gate.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use std::f64::consts::TAU;

    const A3: f32 = 220.0;
    /// A tilt of 6 dB an octave, as a power of the partial's number.
    const SIX: f64 = 6.0 / 6.020_6;

    fn hz(note: f32) -> f32 {
        440.0 * ((note - 69.0) / 12.0).exp2()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.abs().max(1e-12).log10()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    /// A node by its settings' names, and what is played on it.
    struct Player {
        node: Harmonic,
        rate: f32,
        hz: f32,
        velocity: f32,
        gate: f32,
    }

    const BLOCK: usize = 128;

    impl Player {
        fn new(rate: f32) -> Player {
            let mut node = Harmonic::new(&Context {
                sample_rate: rate,
                block_size: BLOCK,
                seed: 1,
            });
            for (i, p) in Harmonic::SPEC.params.iter().enumerate().skip(1) {
                node.set_param(i, p.default as f32);
            }
            let mut player = Player {
                node,
                rate,
                hz: A3,
                velocity: 1.0,
                gate: 0.0,
            };
            player.set("gain", 1.0);
            player
        }

        fn set(&mut self, key: &str, value: f32) {
            let index = Harmonic::SPEC.param_index(key).expect(key);
            assert_eq!(Harmonic::SPEC.params[index].sanitize(value), value, "{key}");
            self.node.set_param(index, value);
        }

        fn on(&mut self, hz: f32, velocity: f32) -> &mut Player {
            (self.gate, self.hz, self.velocity) = (1.0, hz, velocity);
            self
        }

        fn off(&mut self) -> &mut Player {
            self.gate = 0.0;
            self
        }

        /// A block with the pitch that `hz` gives for each of its frames.
        fn with(&mut self, n: usize, hz: impl Fn(usize) -> f32) -> (Vec<f32>, Vec<f32>) {
            let buffers = [
                (PortId::GlobalFrequency, (0..n).map(hz).collect()),
                (PortId::CombinedGate, vec![self.gate; n]),
                (PortId::GlobalVelocity, vec![self.velocity; n]),
            ];
            let sources = buffers.each_ref().map(|(port, buffer)| {
                let source = ModulationSource {
                    buffer: buffer.as_slice(),
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                };
                (*port, [source])
            });
            let mut inputs = Inputs::new();
            for (port, source) in &sources {
                inputs.insert(*port, source);
            }
            let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut l);
            outputs.insert(PortId::AudioOutput1, &mut r);
            self.node.render(&inputs, &mut outputs, n);
            (l, r)
        }

        fn sides(&mut self, seconds: f32) -> (Vec<f32>, Vec<f32>) {
            let (mut left, mut right) = (Vec::new(), Vec::new());
            let mut rest = (seconds * self.rate).round() as usize;
            while rest > 0 {
                let n = rest.min(BLOCK);
                rest -= n;
                let hz = self.hz;
                let (l, r) = self.with(n, |_| hz);
                left.extend(l);
                right.extend(r);
            }
            (left, right)
        }

        fn play(&mut self, seconds: f32) -> Vec<f32> {
            self.sides(seconds).0
        }
    }

    impl Player {
        /// An organ at a registration, "888000000", without the dirt.
        fn organ(rate: f32, registration: &str) -> Player {
            let mut p = Player::new(rate);
            p.set("click", 0.0);
            p.set("leakage", 0.0);
            p.pull(registration);
            p
        }

        fn pull(&mut self, registration: &str) {
            for (bar, digit) in registration.chars().enumerate() {
                let key = Harmonic::SPEC.params[FIRST_BAR + bar].key;
                self.set(key, digit.to_digit(9).expect("0 to 8") as f32);
            }
        }

        fn spectrum(rate: f32, settings: &[(&str, f32)]) -> Player {
            let mut p = Player::new(rate);
            p.set("mode", 1.0);
            for (key, value) in settings {
                p.set(key, *value);
            }
            p
        }
    }

    /// The four-term Blackman-Harris window: its side lobes are 92 dB down.
    fn window(i: usize, n: usize) -> f64 {
        let t = TAU * i as f64 / n as f64;
        0.358_75 - 0.488_29 * t.cos() + 0.141_28 * (2.0 * t).cos() - 0.011_68 * (3.0 * t).cos()
    }

    /// The amplitude of the sine at `hz` in `x`.
    fn partial(x: &[f32], hz: f64, rate: f32) -> f64 {
        let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = window(i, x.len());
            let at = TAU * hz * i as f64 / rate as f64;
            re += w * *v as f64 * at.cos();
            im += w * *v as f64 * at.sin();
            sum += w;
        }
        2.0 * (re * re + im * im).sqrt() / sum
    }

    /// The power spectrum and the width of its bins in Hz.
    fn spectrum(x: &[f32], rate: f32) -> (Vec<f64>, f64) {
        let n = x.len();
        let mut bins: Vec<_> = (0..n)
            .map(|i| rustfft::num_complex::Complex::new(x[i] as f64 * window(i, n), 0.0))
            .collect();
        rustfft::FftPlanner::new()
            .plan_fft_forward(n)
            .process(&mut bins);
        let power = bins[..n / 2].iter().map(|c| c.norm_sqr()).collect();
        (power, rate as f64 / n as f64)
    }

    /// The sines there are from `from` seconds on, louder than `floor` dB: Hz and
    /// amplitude.
    fn sines(x: &[f32], rate: f32, floor: f64) -> Vec<(f64, f64)> {
        let (power, bin) = spectrum(x, rate);
        let level = |i: usize| 10.0 * power[i].max(1e-30).log10();
        // The window's own sum.
        let full = 20.0 * (0.358_75 * x.len() as f64 / 2.0).log10();
        let mut found = Vec::new();
        for i in 2..power.len() - 2 {
            let (a, b, c) = (level(i - 1), level(i), level(i + 1));
            if b - full > floor && b >= a && b > c {
                let off = 0.5 * (a - c) / (a - 2.0 * b + c);
                let top = b - 0.25 * (a - c) * off - full;
                found.push(((i as f64 + off) * bin, 10f64.powf(top / 20.0)));
            }
        }
        found
    }

    fn cents(a: f64, b: f64) -> f64 {
        1_200.0 * (a / b).log2()
    }

    fn loudest(x: &[f32], rate: f32) -> f64 {
        let n = (0.1 * rate) as usize;
        x.chunks_exact(n).map(rms).fold(0.0, f64::max)
    }

    /// The most in a stretch of 5 ms above 9 kHz: what a click has and these
    /// sounds do not.
    fn click(x: &[f32]) -> f64 {
        let mut most = 0.0f64;
        // Three differences are a steep high-pass, scaled to 1 at 12 kHz.
        for w in x.windows(5) {
            let d = w[0] - 4.0 * w[1] + 6.0 * w[2] - 4.0 * w[3] + w[4];
            most = most.max(d.abs() as f64 * 0.25);
        }
        db(most)
    }

    // -----------------------------------------------------------------------
    // Drawbars

    #[test]
    fn the_wheels_turn_as_fast_as_a_hammonds() {
        let tuning = wheel_tuning();
        // From the service manual: C1, A3, F6 and F#8, the last.
        for (wheel, want) in [(1, 32.692), (34, 220.0), (66, 1_396.363), (91, 5_924.571)] {
            let equal = 440.0 * ((wheel as f64 + 23.0 - 69.0) / 12.0).exp2();
            let got = equal * tuning[wheel - 1] as f64;
            assert!(
                (got / want - 1.0).abs() < 1e-5,
                "wheel {wheel}: {got}, not {want}"
            );
        }
        // None is further than 2.1 cents out, and all differ from equal temperament.
        for ratio in tuning {
            assert!(cents(ratio as f64, 1.0).abs() < 2.1);
        }
    }

    #[test]
    fn each_drawbar_plays_its_wheel_and_folds_back_at_the_ends() {
        // The key, and the notes heard with their number of drawbars in step.
        let cases: [(i32, &[(i32, f64)]); 5] = [
            (
                60,
                &[
                    (48, 1.0),
                    (60, 1.0),
                    (67, 1.0),
                    (72, 1.0),
                    (79, 1.0),
                    (84, 1.0),
                    (88, 1.0),
                    (91, 1.0),
                    (96, 1.0),
                ],
            ),
            // The lowest octave of the 16' is that of the 8'.
            (
                36,
                &[
                    (36, 2.0),
                    (43, 1.0),
                    (48, 1.0),
                    (55, 1.0),
                    (60, 1.0),
                    (64, 1.0),
                    (67, 1.0),
                    (72, 1.0),
                ],
            ),
            (
                48,
                &[
                    (36, 1.0),
                    (48, 1.0),
                    (55, 1.0),
                    (60, 1.0),
                    (67, 1.0),
                    (72, 1.0),
                    (76, 1.0),
                    (79, 1.0),
                    (84, 1.0),
                ],
            ),
            // F#8 is the last wheel: G8 and above are an octave down.
            (
                84,
                &[
                    (72, 1.0),
                    (84, 1.0),
                    (91, 1.0),
                    (96, 1.0),
                    (103, 2.0),
                    (108, 2.0),
                    (112, 1.0),
                ],
            ),
            (
                96,
                &[(84, 1.0), (96, 1.0), (103, 3.0), (108, 3.0), (112, 1.0)],
            ),
        ];
        for (key, notes) in cases {
            for rate in [44_100.0, 96_000.0] {
                let mut p = Player::organ(rate, "888888888");
                p.on(hz(key as f32), 1.0).play(0.1);
                let x = p.play(65_536.0 / rate);
                let found = sines(&x, rate, -60.0);
                assert_eq!(found.len(), notes.len(), "key {key}: {found:?}");
                let unit = found.iter().map(|s| s.1).fold(f64::MAX, f64::min);
                for ((f, level), (note, bars)) in found.iter().zip(notes) {
                    let off = cents(*f, hz(*note as f32) as f64);
                    assert!(off.abs() < 2.2, "key {key}, note {note}: {off} cents");
                    let level = level / unit / bars;
                    assert!(
                        (level - 1.0).abs() < 0.03,
                        "key {key}, note {note}: {level}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_step_of_a_drawbar_is_3_db() {
        for step in 1..8 {
            let mut p = Player::organ(48_000.0, &format!("008{step}00000"));
            p.on(A3, 1.0).play(0.1);
            let x = p.play(0.5);
            let apart = db(partial(&x, 440.0, 48_000.0) / partial(&x, 220.0, 48_000.0));
            assert!(
                (apart + 3.01 * (8 - step) as f64).abs() < 0.05,
                "{step}: {apart}"
            );
        }
    }

    #[test]
    fn percussion_is_a_wheel_that_dies_away() {
        for (kind, note, seconds) in [(1.0, 72, 1.0), (2.0, 79, 1.0), (2.0, 79, 4.0)] {
            let mut p = Player::organ(48_000.0, "008000008");
            p.set("percussion", kind);
            p.set("percussion_level", 1.0);
            p.set("percussion_decay", seconds);
            let x = p.on(hz(60.0), 1.0).play(1.0);
            let f = hz(note as f32) as f64;
            let at = |from: f64| {
                let from = (from * 48_000.0) as usize;
                db(partial(&x[from..from + 4_096], f, 48_000.0))
            };
            assert!(at(0.02) > -16.0, "{}", at(0.02));
            let sixty = 60.0 * 0.4 / (at(0.1) - at(0.5));
            assert!((sixty / seconds as f64 - 1.0).abs() < 0.03, "{sixty} s");
            // It takes the contact of the 1', and only a new key brings it back.
            let last = partial(&x[24_000..], hz(96.0) as f64, 48_000.0);
            assert!(last < 1e-4, "{last}");
            p.off().play(0.05);
            let again = p.on(hz(60.0), 1.0).play(0.2);
            assert!(db(partial(&again[960..960 + 4_096], f, 48_000.0)) > -16.0);
        }
    }

    #[test]
    fn contacts_click_as_much_as_they_are_dirty() {
        let play = |click: f32, velocity: f32| {
            let mut p = Player::organ(48_000.0, "888000000");
            p.set("click", click);
            let (mut on, mut off) = (0.0, 0.0);
            // Where in its turn a wheel is caught is chance: the mean of some keys.
            for _ in 0..12 {
                on += self::click(&p.on(hz(48.0), velocity).play(0.03)) / 12.0;
                p.play(0.05);
                off += self::click(&p.off().play(0.03)) / 12.0;
            }
            (on, off)
        };
        let (dirty, dull) = (play(1.0, 1.0), play(0.0, 1.0));
        assert!(dirty.0 > -34.0 && dirty.1 > -38.0, "{dirty:?}");
        assert!(dull.0 < -52.0 && dull.1 < -60.0, "{dull:?}");
        let middle = play(0.4, 1.0).0;
        assert!(middle < dirty.0 - 8.0 && middle > dull.0 + 6.0, "{middle}");
        // The nine close one after the other, slower under a soft finger, and are
        // all there after 12 ms.
        let rises = |velocity: f32| {
            let mut p = Player::organ(48_000.0, "888888888");
            p.set("click", 1.0);
            p.on(A3, velocity);
            let mut waits = Vec::new();
            for i in 0..150 {
                p.play(4.0 / 48_000.0);
                let closed = p.node.bank.level[..BARS].iter().filter(|v| **v > 0.0);
                while waits.len() < closed.clone().count() {
                    waits.push(i as f32 * 4.0 / 48.0);
                }
            }
            assert_eq!(p.node.bank.level[..BARS], [1.0; BARS]);
            assert_eq!(waits.len(), BARS);
            waits[BARS - 1] - waits[0]
        };
        let (hard, soft) = (rises(1.0), rises(0.1));
        assert!(hard > 0.4 && hard < 1.6, "{hard} ms");
        assert!(soft > 2.0 * hard && soft < 7.0, "{soft} ms");
    }

    #[test]
    fn neighbouring_wheels_leak() {
        for (leakage, want) in [(0.2, -40.0), (1.0, -26.0)] {
            let mut p = Player::organ(48_000.0, "008000000");
            p.set("leakage", leakage);
            p.on(A3, 1.0).play(0.1);
            let x = p.play(1.0);
            let main = partial(&x, 220.0, 48_000.0);
            for wheel in [207.6, 233.0] {
                let level = db(partial(&x, wheel, 48_000.0) / main);
                assert!((level - want).abs() < 0.5, "{wheel} Hz: {level} dB");
            }
        }
    }

    #[test]
    fn a_glide_over_the_ends_folds_without_a_click() {
        let mut p = Player::organ(48_000.0, "888888888");
        p.on(hz(76.0), 1.0).play(0.1);
        let mut x = Vec::new();
        for i in 0..200 {
            p.hz = hz(76.0 + i as f32 * 0.1);
            x.extend(p.play(BLOCK as f32 / 48_000.0));
        }
        // The top wheels themselves are loud up there: no more than the loudest key.
        let top = (76..=96)
            .map(|key| {
                let mut p = Player::organ(48_000.0, "888888888");
                click(&p.on(hz(key as f32), 1.0).play(0.3))
            })
            .fold(-200.0, f64::max);
        assert!(click(&x) < top + 1.5, "{}, not {top}", click(&x));
        for part in x.chunks_exact(4_800) {
            assert!((0.28..0.44).contains(&rms(part)), "{}", rms(part));
        }
        assert!(sines(&x[x.len() - 2_048..], 48_000.0, -45.0)
            .iter()
            .all(|s| s.0 < 6_100.0));
    }

    // -----------------------------------------------------------------------
    // Spectra

    #[test]
    fn a_spectrum_is_what_its_settings_say() {
        type Rule = fn(f64) -> f64;
        let cases: [(&[(&str, f32)], Rule); 5] = [
            (&[], |k| k.powf(-SIX)),
            (&[("tilt", 12.0), ("odd_even", 1.0)], |k| {
                (k % 2.0) * k.powf(-2.0 * SIX)
            }),
            (&[("tilt", 3.0), ("odd_even", -0.5)], |k| {
                k.powf(-0.5 * SIX) * if k % 2.0 == 1.0 { 0.5 } else { 1.0 }
            }),
            (&[("tilt", 0.0), ("partials", 7.5)], |k| {
                (7.5 - k + 1.0).clamp(0.0, 1.0)
            }),
            (
                &[
                    ("comb_depth", 1.0),
                    ("comb_spacing", 6.0),
                    ("comb_phase", 0.25),
                ],
                |k| (0.5 + 0.5 * (TAU * (k / 6.0 + 0.25)).cos()) * k.powf(-SIX),
            ),
        ];
        for (settings, rule) in cases {
            for rate in [44_100.0, 96_000.0] {
                let mut p = Player::spectrum(rate, settings);
                p.on(A3, 1.0).play(0.1);
                let x = p.play(0.4);
                let power: f64 = (1..=64).map(|k| rule(k as f64).powi(2)).sum();
                for k in 1..=64 {
                    let want = rule(k as f64) * (2.0 / power).sqrt() * LOUD as f64;
                    let got = partial(&x, 220.0 * k as f64, rate);
                    assert!(
                        (got - want).abs() < 2e-3 * LOUD as f64,
                        "{settings:?}, partial {k}: {got}, not {want}"
                    );
                }
            }
        }
        // Stretched, the octave is a third wider at the end, and less in between.
        for (stretch, power) in [(1.0, 1.25), (-1.0, 0.75), (0.2, 1.01)] {
            let settings = [("stretch", stretch), ("partials", 5.0), ("tilt", 3.0)];
            let mut p = Player::spectrum(48_000.0, &settings);
            p.on(A3, 1.0).play(0.1);
            let found = sines(&p.play(65_536.0 / 48_000.0), 48_000.0, -50.0);
            assert_eq!(found.len(), 5);
            for (k, (f, _)) in found.iter().enumerate() {
                let want = 220.0 * (k as f64 + 1.0).powf(power);
                assert!(cents(*f, want).abs() < 0.2, "{f} Hz, not {want}");
            }
        }
    }

    #[test]
    fn nothing_is_out_of_tune_or_too_high() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for note in [24.0, 57.3, 96.2, 119.0] {
                let mut p = Player::spectrum(rate, &[("tilt", 0.0)]);
                let f = hz(note) as f64;
                p.on(hz(note), 1.0).play(0.1);
                let x = p.play(1.0);
                let (power, bin) = spectrum(&x, rate);
                let (mut off, mut all) = (0.0, 0.0);
                for (i, p) in power.iter().enumerate() {
                    let at = i as f64 * bin;
                    all += p;
                    if (at - (at / f).round() * f).abs() > 6.0 * bin || at > 19_600.0 {
                        off += p;
                    }
                }
                let off = 10.0 * (off / all).log10();
                assert!(off < -85.0, "note {note} at {rate}: {off} dB");
                // The tuning, from the phase of partial 1 half a second apart.
                let phase = |from: usize| {
                    let (mut re, mut im) = (0.0, 0.0);
                    for i in 0..16_384 {
                        let at = TAU * f * (from + i) as f64 / rate as f64;
                        re += window(i, 16_384) * x[from + i] as f64 * at.cos();
                        im -= window(i, 16_384) * x[from + i] as f64 * at.sin();
                    }
                    im.atan2(re) / TAU
                };
                let turned = phase(rate as usize / 2) - phase(0);
                let turned = turned - turned.round();
                assert!(cents(f + 2.0 * turned, f).abs() < 0.02, "{turned}");
            }
        }
    }

    /// Whatever the pitch does, the sound is the sum of sines of its phase.
    #[test]
    fn a_pitch_that_moves_is_followed_exactly() {
        for (cents, speed, most) in [
            (30.0f64, 5.5, -72.0),
            (700.0, 40.0, -72.0),
            (1_200.0, 700.0, -72.0),
        ] {
            let mut p = Player::spectrum(48_000.0, &[("partials", 30.0), ("attack", 0.002)]);
            let f = |i: usize| {
                220.0 * (cents / 1_200.0 * (TAU * speed * i as f64 / 48_000.0).sin()).exp2()
            };
            p.gate = 1.0;
            let mut got = Vec::new();
            while got.len() < 24_000 {
                let from = got.len();
                got.extend(p.with(BLOCK, |i| f(from + i) as f32).0);
            }
            let norm = LOUD as f64
                * (2.0 / (1..=30).map(|k| (k as f64).powf(-2.0 * SIX)).sum::<f64>()).sqrt();
            let (mut cycles, mut off) = (0.0, Vec::new());
            for (i, got) in got.iter().enumerate() {
                if i >= 4_800 {
                    let sum: f64 = (1..=30)
                        .map(|k| {
                            let k = k as f64;
                            (TAU * (k * cycles - k * k / 128.0)).sin() * k.powf(-SIX)
                        })
                        .sum();
                    off.push(*got - (norm * sum) as f32);
                }
                cycles += f(i) / 48_000.0;
            }
            let off = db(rms(&off) / LOUD as f64);
            assert!(off < most, "{cents} cents at {speed} Hz: {off} dB");
        }
    }

    #[test]
    fn partials_come_and_go_in_their_own_time() {
        // Struck: 60 dB in `decay` seconds, each partial sooner by its number to the
        // power of `damping`.
        let settings = [
            ("tilt", 3.0),
            ("sustain", 0.0),
            ("decay", 2.0),
            ("damping", 0.5),
        ];
        let mut p = Player::spectrum(48_000.0, &settings);
        let x = p.on(A3, 1.0).play(1.0);
        for k in [1.0f64, 4.0, 9.0] {
            let at = |from: usize| db(partial(&x[from..from + 4_800], 220.0 * k, 48_000.0));
            let sixty = 60.0 * 0.2 / (at(2_400) - at(12_000));
            let want = 2.0 / k.sqrt();
            assert!(
                (sixty / want - 1.0).abs() < 0.03,
                "partial {k}: {sixty} s, not {want}"
            );
        }
        assert!(p.play(3.0).ends_with(&[0.0; 1_000]), "it ends by itself");
        // Blown: the higher ones later.
        let settings = [("attack", 0.03), ("bloom", 1.0), ("tilt", 3.0)];
        let x = Player::spectrum(48_000.0, &settings).on(A3, 1.0).play(0.5);
        let half = |k: f64| {
            let level = |i: usize| partial(&x[i..i + 1_440], 220.0 * k, 48_000.0);
            let full = level(22_000);
            (0..200).find(|i| level(i * 96) > 0.7 * full).unwrap() * 2
        };
        assert!(
            half(1.0) < 15 && half(8.0) > 60,
            "{} {}",
            half(1.0),
            half(8.0)
        );
        // Let go: T60 again, and then nothing at all.
        let mut p = Player::spectrum(48_000.0, &[("release", 1.0)]);
        p.on(A3, 1.0).play(0.2);
        let x = p.off().play(2.0);
        let at = |from: usize| db(rms(&x[from..from + 4_800]));
        assert!((at(0) - at(24_000) - 30.0).abs() < 0.5);
        assert!(x.ends_with(&[0.0; 1_000]));
        // An oscillator for an envelope of the patch goes on without a gate.
        let mut p = Player::spectrum(48_000.0, &[("gated", 0.0)]);
        assert!(rms(&p.play(0.3)[4_800..]) > 0.25);
        assert!(rms(&p.on(A3, 1.0).play(0.2)) > 0.25 && rms(&p.off().play(0.2)) > 0.25);
    }

    #[test]
    fn shimmer_moves_partials_and_not_the_level() {
        let settings = [
            ("shimmer", 1.0),
            ("shimmer_rate", 4.0),
            ("tilt", 1.0),
            ("partials", 40.0),
            ("width", 1.0),
        ];
        let mut p = Player::spectrum(48_000.0, &settings);
        p.on(A3, 1.0).play(0.1);
        let (x, y) = p.sides(3.0);
        for k in [2.0, 7.0, 20.0] {
            let levels: Vec<f64> = x
                .chunks_exact(2_400)
                .map(|w| partial(w, 220.0 * k, 48_000.0))
                .collect();
            let (most, least) = (
                levels.iter().fold(0.0f64, |m, v| m.max(*v)),
                levels.iter().fold(9.0f64, |m, v| m.min(*v)),
            );
            assert!(db(most / least) > 12.0, "partial {k}: {}", db(most / least));
        }
        for side in [&x, &y] {
            for part in side.chunks_exact(4_800) {
                assert!((0.21..0.42).contains(&rms(part)), "{}", rms(part));
            }
        }
        let apart: Vec<f32> = x.iter().zip(&y).map(|(l, r)| l - r).collect();
        assert!(rms(&apart) > 0.4 * rms(&x));
        // Without width the sides are one.
        let mut p = Player::spectrum(48_000.0, &[("shimmer", 1.0)]);
        let (l, r) = p.on(A3, 1.0).sides(0.2);
        assert_eq!(l, r);
    }

    // -----------------------------------------------------------------------
    // Both

    #[test]
    fn everything_is_about_as_loud_everywhere() {
        let spectra: [&[(&str, f32)]; 9] = [
            &[],
            &[("tilt", 0.0)],
            &[("tilt", 24.0)],
            &[("odd_even", 1.0), ("tilt", 3.0)],
            &[("odd_even", -1.0)],
            &[("comb_depth", 1.0), ("comb_phase", 0.5)],
            &[("stretch", 1.0), ("tilt", 2.0)],
            &[("stretch", -1.0), ("tilt", 2.0)],
            &[("partials", 1.0), ("width", 1.0)],
        ];
        let organs = [
            "888000000",
            "008000000",
            "888888888",
            "808800008",
            "800000888",
        ];
        let players = || {
            let organs = organs
                .iter()
                .map(|r| (r.to_string(), Player::organ(48_000.0, r)));
            let spectra = spectra
                .iter()
                .map(|s| (format!("{s:?}"), Player::spectrum(48_000.0, s)));
            organs.chain(spectra)
        };
        for (name, mut p) in players() {
            for note in [24.0, 45.0, 57.0, 81.0, 96.0] {
                let x = p.on(hz(note), 1.0).play(0.4);
                p.off().play(0.1);
                let level = loudest(&x, 48_000.0);
                assert!(
                    (0.2..0.43).contains(&level),
                    "{name} at {note}: RMS {level}"
                );
                assert!(peak(&x) < 1.55, "{name} at {note}: peak {}", peak(&x));
            }
        }
    }

    #[test]
    fn nothing_clicks_that_changes_while_it_sounds() {
        let organ = || Player::organ(48_000.0, "888400000");
        let few = [("partials", 8.0), ("attack", 0.01), ("release", 0.05)];
        let spectrum = || Player::spectrum(48_000.0, &few);
        type Changes<'a> = &'a [(&'a str, f32)];
        let on_organs: Changes = &[
            ("drawbar_16", 0.0),
            ("drawbar_5_1_3", 2.0),
            ("drawbar_2", 8.0),
            ("percussion", 1.0),
            ("percussion_level", 0.0),
            ("click", 1.0),
            ("leakage", 1.0),
            ("sustain", 0.3),
            ("width", 1.0),
            ("detune_semi", 5.0),
            ("gated", 0.0),
            ("gain", 0.1),
        ];
        let on_spectra: Changes = &[
            ("mode", 0.0),
            ("partials", 2.0),
            ("tilt", 24.0),
            ("odd_even", 1.0),
            ("odd_even", -1.0),
            ("comb_depth", 1.0),
            ("comb_drift", 4.0),
            ("stretch", -1.0),
            ("shimmer", 1.0),
            ("sustain", 0.2),
            ("bloom", 1.0),
            ("width", 1.0),
            ("detune_semi", 5.0),
            ("gain", 0.1),
        ];
        let check = |p: &mut Player, key: &str, value: f32| {
            p.on(A3, 1.0).play(0.2);
            p.set(key, value);
            let changed = click(&p.play(0.1));
            assert!(changed < -50.0, "{key} = {value}: {changed} dB");
        };
        for (key, value) in on_organs {
            check(&mut organ(), key, *value);
        }
        for (key, value) in on_spectra {
            check(&mut spectrum(), key, *value);
        }
        // Another key on the same voice, at once and after 10 frames.
        for rest in [0.0, 10.0 / 48_000.0] {
            for note in [40.0, 64.0] {
                // (The wave has a bend where the pitch jumps, and no step.)
                for (mut p, most) in [(organ(), -40.0), (spectrum(), -32.0)] {
                    p.on(A3, 1.0).play(0.2);
                    let mut x = p.off().play(rest);
                    x.extend(p.on(hz(note), 0.6).play(0.1));
                    assert!(click(&x) < most, "key {note}: {} dB", click(&x));
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Sounds

    /// A name, a key in the middle, drawbars (none: a spectrum), settings.
    type Sound = (
        &'static str,
        u8,
        &'static str,
        &'static [(&'static str, f32)],
    );

    /// Sounds to start from.
    #[rustfmt::skip]
    const SOUNDS: &[Sound] = &[
        ("jazz organ", 60, "888000000", &[("percussion", 2.0), ("percussion_level", 0.8), ("percussion_decay", 1.0), ("click", 0.55), ("leakage", 0.3)]),
        ("rock organ", 60, "888600000", &[("click", 0.7), ("leakage", 0.5)]),
        ("gospel organ", 60, "888888888", &[("click", 0.5), ("leakage", 0.3)]),
        ("percussive organ", 60, "880800000", &[("percussion", 1.0), ("percussion_level", 1.0), ("percussion_decay", 0.6), ("click", 0.5), ("leakage", 0.2)]),
        ("ballad organ", 60, "008300000", &[("click", 0.25), ("leakage", 0.3)]),
        ("theatre organ", 60, "608555344", &[("click", 0.0), ("leakage", 0.0), ("attack", 0.03), ("release", 0.12), ("width", 0.5)]),
        ("church organ", 60, "", &[("partials", 24.0), ("tilt", 8.0), ("attack", 0.045), ("bloom", -0.35), ("release", 0.25), ("comb_depth", 0.35), ("comb_spacing", 5.0), ("comb_phase", 0.8), ("width", 0.5)]),
        ("reed organ", 60, "", &[("partials", 30.0), ("tilt", 5.0), ("odd_even", 0.2), ("attack", 0.06), ("release", 0.09), ("comb_depth", 0.5), ("comb_spacing", 14.0), ("comb_phase", 0.9)]),
        ("accordion", 60, "", &[("partials", 40.0), ("tilt", 3.5), ("odd_even", -0.1), ("attack", 0.035), ("release", 0.06), ("comb_depth", 0.6), ("comb_spacing", 18.0), ("comb_phase", 0.85)]),
        ("calliope", 72, "", &[("partials", 6.0), ("tilt", 11.0), ("odd_even", 0.4), ("attack", 0.03), ("bloom", -0.5), ("release", 0.08)]),
        ("ocarina", 72, "", &[("partials", 3.0), ("tilt", 22.0), ("attack", 0.05), ("release", 0.08)]),
        ("whistle", 84, "", &[("partials", 2.0), ("tilt", 24.0), ("attack", 0.05), ("release", 0.1)]),
        ("glass pad", 60, "", &[("partials", 24.0), ("tilt", 8.0), ("odd_even", 0.35), ("shimmer", 0.85), ("shimmer_rate", 0.5), ("attack", 0.9), ("bloom", 0.3), ("release", 2.5), ("width", 1.0)]),
        ("sweep pad", 48, "", &[("partials", 48.0), ("tilt", 4.0), ("comb_depth", 0.9), ("comb_spacing", 11.0), ("comb_drift", 0.13), ("shimmer", 0.3), ("attack", 0.8), ("release", 1.5), ("width", 0.8)]),
        ("metal pad", 48, "", &[("partials", 20.0), ("tilt", 5.0), ("stretch", 0.45), ("shimmer", 0.7), ("shimmer_rate", 0.8), ("attack", 0.4), ("release", 3.0), ("width", 1.0)]),
        ("brightness", 60, "", &[("partials", 40.0), ("tilt", 3.0), ("odd_even", 0.3), ("shimmer", 0.4), ("shimmer_rate", 2.0), ("attack", 0.02), ("sustain", 0.55), ("decay", 2.5), ("damping", 0.5), ("release", 1.2), ("width", 0.8), ("velocity", 0.6)]),
        ("crystal", 72, "", &[("partials", 14.0), ("tilt", 3.0), ("stretch", 0.6), ("odd_even", 0.2), ("attack", 0.002), ("sustain", 0.0), ("decay", 5.0), ("damping", 0.9), ("release", 3.0), ("width", 0.7), ("velocity", 0.7)]),
        ("harp-like pluck", 60, "", &[("partials", 40.0), ("tilt", 7.0), ("comb_depth", 0.8), ("comb_spacing", 5.0), ("comb_phase", 0.5), ("attack", 0.002), ("sustain", 0.0), ("decay", 5.0), ("damping", 0.7), ("release", 0.8), ("width", 0.3), ("velocity", 0.6)]),
    ];

    #[test]
    fn the_sounds_behave_like_their_instruments() {
        for (name, key, bars, settings) in SOUNDS {
            let make = || {
                let mut p = Player::new(48_000.0);
                p.set("mode", bars.is_empty() as u8 as f32);
                p.pull(bars);
                for (key, value) in *settings {
                    p.set(key, *value);
                }
                p
            };
            let mut p = make();
            let x = p.on(hz(*key as f32), 1.0).play(2.0);
            let tail = p.off().play(6.0);
            let level = loudest(&x, 48_000.0);
            assert!((0.2..0.43).contains(&level), "{name}: RMS {level}");
            assert!(peak(&x) < 1.5, "{name}: peak {}", peak(&x));
            assert!(tail.ends_with(&[0.0; 100]), "{name} hangs on");
            let organ = !bars.is_empty() || name.contains("organ");
            let ends = db(rms(&x[91_200..]) / level);
            let struck = settings.contains(&("sustain", 0.0));
            assert!(
                (ends < -8.0) == struck,
                "{name}: {ends} dB after two seconds"
            );
            if organ {
                assert!(rms(&tail[24_000..]) < 1e-3, "{name}: an organ stops");
            }
            for note in [36.0, 60.0, 84.0] {
                let level = loudest(&make().on(hz(note), 1.0).play(1.5), 48_000.0);
                assert!(
                    (0.19..0.45).contains(&level),
                    "{name} at {note}: RMS {level}"
                );
            }
        }
    }

    #[test]
    fn a_slow_host_has_no_partial_come_back_either() {
        for rate in [8_000.0, 22_050.0, 32_000.0] {
            for note in [48.0, 67.0, 84.0] {
                let mut p = Player::spectrum(rate, &[("tilt", 0.0)]);
                let x = p.on(hz(note), 1.0).play(0.6);
                let x = &x[(0.1 * rate) as usize..];
                for (at, level) in sines(x, rate, -70.0) {
                    let number = at / hz(note) as f64;
                    let off = cents(number, number.round());
                    assert!(
                        off.abs() < 5.0,
                        "{note} at {rate}: {at:.0} Hz, {:.0} dB",
                        db(level)
                    );
                }
            }
        }
    }

    #[test]
    fn a_reset_is_a_new_node() {
        let moving = [("shimmer", 1.0), ("comb_depth", 1.0), ("comb_drift", 1.0)];
        for mut p in [Player::new(48_000.0), Player::spectrum(48_000.0, &moving)] {
            let first = p.on(A3, 0.7).play(0.3);
            p.node.reset();
            // But for its luck, which goes on.
            let bank = &mut p.node.bank;
            (bank.sway, bank.sway_rate, bank.rng) = shuffled(1);
            for (a, b) in p.play(0.3).iter().zip(&first) {
                assert!((a - b).abs() < 1e-5, "{a} {b}");
            }
        }
    }

    /// A pipe organ with these ranks.
    fn pipes(rate: f32, registration: &str) -> Player {
        let mut p = Player::new(rate);
        p.set("mode", 2.0);
        p.pull(registration);
        p
    }

    /// The part of `x` within `wide` Hz of `hz`, as a level.
    fn near(x: &[f32], rate: f32, hz: f32, wide: f32) -> f64 {
        let (power, bin) = spectrum(x, rate);
        let at = |hz: f32| (hz.max(0.0) as f64 / bin) as usize;
        let sum: f64 = power[at(hz - wide)..=at(hz + wide)].iter().sum();
        10.0 * sum.max(1e-30).log10()
    }

    #[test]
    fn a_rank_of_pipes_sounds_where_its_drawbar_is() {
        for (registration, times) in [
            ("800000000", 0.5),
            ("080000000", 1.5),
            ("008000000", 1.0),
            ("000800000", 2.0),
            ("000080000", 3.0),
            ("000008000", 4.0),
            ("000000800", 5.0),
            ("000000080", 6.0),
            ("000000008", 8.0),
        ] {
            let mut p = pipes(48_000.0, registration);
            p.on(hz(48.0), 1.0).play(0.5);
            let x = p.play(1.0);
            let pipe = times * hz(48.0);
            let here = near(&x, 48_000.0, pipe, 4.0);
            assert!(here > near(&x, 48_000.0, 0.5 * pipe, 4.0) + 40.0, "{times}");
            // Loud enough, whatever is drawn.
            assert!((0.05..0.6).contains(&rms(&x)), "{times}: {}", rms(&x));
        }
    }

    #[test]
    fn pipes_begin_with_their_overtones_and_big_ones_take_longer() {
        let octave =
            |x: &[f32], hz: f32| near(x, 48_000.0, 2.0 * hz, 30.0) - near(x, 48_000.0, hz, 30.0);
        for note in [36.0, 48.0, 60.0] {
            let mut p = pipes(48_000.0, "008000000");
            p.set("attack", 0.06);
            let hz = hz(note);
            let first = p.on(hz, 1.0).play(0.08);
            p.play(0.7);
            let later = p.play(0.08);
            assert!(octave(&first, hz) > octave(&later, hz) + 4.0, "{note}");
        }
        // How long until half the level is there.
        let speech = |note: f32| {
            let mut p = pipes(48_000.0, "008000000");
            p.set("click", 0.0);
            p.set("partials", 1.0);
            p.set("attack", 0.06);
            let x = p.on(hz(note), 1.0).play(1.0);
            let full = rms(&x[40_000..]);
            let window = (48_000.0 / hz(note)) as usize;
            x.chunks(window).position(|x| rms(x) > 0.5 * full).unwrap() * window
        };
        assert!(speech(36.0) > 2 * speech(60.0) && speech(60.0) > speech(84.0));
    }

    #[test]
    fn high_ranks_break_back_and_nothing_is_shrill() {
        for note in 24..=108 {
            let mut p = pipes(48_000.0, "008868088");
            p.set("tilt", 6.0);
            p.on(hz(note as f32), 1.0).play(0.4);
            let x = p.play(0.4);
            let level = db(rms(&x));
            assert!((-14.0..-3.0).contains(&level), "{note}: {level} dB");
            let (power, bin) = spectrum(&x, 48_000.0);
            let from = (9_000.0 / bin) as usize;
            let high: f64 = power[from..].iter().sum();
            let all: f64 = power.iter().sum();
            assert!(high < 0.01 * all, "{note}: {}", 10.0 * (high / all).log10());
        }
    }

    #[test]
    fn the_wind_is_far_under_the_pipes_and_stops_with_them() {
        let mut p = pipes(48_000.0, "008800000");
        p.set("leakage", 1.0);
        p.on(A3, 1.0).play(0.6);
        let x = p.play(1.0);
        let mut lines = 0.0;
        for n in 1..=20 {
            lines += 10f64.powf(0.1 * near(&x, 48_000.0, n as f32 * A3, 5.0));
        }
        let (power, _) = spectrum(&x, 48_000.0);
        let all: f64 = power.iter().sum();
        let wind = 10.0 * ((all - lines) / all).log10();
        assert!((-60.0..-25.0).contains(&wind), "{wind} dB");
        p.set("release", 0.3);
        p.off().play(2.0);
        assert!(p.play(0.1).iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_tilt_of_the_drawbars_is_one_of_the_pitch() {
        let level = |tilted: bool, hz: f32, partial: f32| {
            let mut p = Player::organ(48_000.0, "008808008");
            p.set("tilted", tilted as u8 as f32);
            p.set("tilt", 6.0);
            p.on(hz, 1.0).play(0.2);
            near(&p.play(1.0), 48_000.0, partial * hz, 12.0)
        };
        for (hz, partial) in [(130.8, 1.0), (130.8, 4.0), (261.6, 2.0), (261.6, 8.0)] {
            let got = level(true, hz, partial) - level(false, hz, partial);
            let want = -6.0 * (hz * partial / TURN).log2() as f64;
            assert!((got - want).abs() < 0.3, "{hz} {partial}: {got} for {want}");
        }
    }
}
