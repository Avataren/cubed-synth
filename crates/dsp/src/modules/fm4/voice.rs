//! Four operators, wired up in one of eight ways, and what drives them. They are made in
//! segments of 16 of the chip's samples (0.29 ms): in between every level goes in a straight
//! line.

use super::super::kit;
use super::envelope::{Envelope, Stage, Way};
use super::laws;
use super::wobble::Wobble;

pub const OPS: usize = 4;
/// The chip's samples in a segment.
pub const SEGMENT: usize = 16;
/// The most samples an operator makes in a segment.
pub const INNER: usize = 2 * SEGMENT;

/// Where silence begins, in octaves below full (120 dB).
const SILENCE: f32 = 20.0;
/// The amplitude of one carrier at level 99, as the six-operator node has it.
const LOUD: f32 = 0.45;
/// A level setting of 0 is this far down: 95 dB. Such an operator is not worked out.
const OFF: f32 = 15.875;
/// How far a modulator at full level swings its target, in cycles.
const SWING: f32 = 4.0;
/// How far an operator swings itself at a feedback of 7, in cycles; half as far for each step
/// less.
const FEEDBACK_SWING: f32 = 2.0;
/// Segments in which the sound goes down to change its wires, and up again.
const DUCK: f32 = 8.0;

/// Which operators sound and which are modulated by whom, a bit for each. Operators count from
/// 0 here, and a modulator always has a higher number than its target.
struct Algorithm {
    carriers: u8,
    from: [u8; OPS],
}

/// The TX81Z's algorithms 1 to 8. The fourth operator has the feedback in all of them.
const ALGORITHMS: [Algorithm; 8] = [
    wires(0b0001, [0b0010, 0b0100, 0b1000, 0]),
    wires(0b0001, [0b0010, 0b1100, 0, 0]),
    wires(0b0001, [0b1010, 0b0100, 0, 0]),
    wires(0b0001, [0b0110, 0, 0b1000, 0]),
    wires(0b0101, [0b0010, 0, 0b1000, 0]),
    wires(0b0111, [0b1000, 0b1000, 0b1000, 0]),
    wires(0b0111, [0, 0, 0b1000, 0]),
    wires(0b1111, [0, 0, 0, 0]),
];

const fn wires(carriers: u8, from: [u8; OPS]) -> Algorithm {
    Algorithm { carriers, from }
}

/// An operator's settings.
#[derive(Clone, Copy, Default)]
struct Op {
    ratio: f32,
    detune: f32,
    fixed: bool,
    hz: f32,
    /// Octaves below full.
    level: f32,
    vel: f32,
    key_level: f32,
    key_rate: f32,
    attack: f32,
    decay: f32,
    decay_level: f32,
    sustain: f32,
    release: f32,
    /// What is left of the envelope's range.
    shift: f32,
    tremolo: bool,
}

/// What moves the voice, at the start of a segment.
#[derive(Clone, Copy)]
pub struct Controls {
    pub hz: f32,
    /// The key that is meant, whatever the node's own tuning.
    pub note: f32,
    pub depth: f32,
    pub feedback: f32,
    /// How much of its wheel's share the LFO gets, 0 to 1.
    pub wheel: f32,
    pub time: f32,
    pub width: f32,
}

type Lanes = [f32; OPS];

/// A value per operator that goes in a straight line through a segment.
#[derive(Clone, Copy)]
struct Ramps {
    now: Lanes,
    to: Lanes,
}

impl Ramps {
    const ZERO: Ramps = Ramps {
        now: [0.0; OPS],
        to: [0.0; OPS],
    };

    /// The value of operator `k` at the segment's first sample and its step.
    #[inline(always)]
    fn line(&self, k: usize, per_sample: f32) -> (f32, f32) {
        (self.now[k], (self.to[k] - self.now[k]) * per_sample)
    }

    #[inline(always)]
    fn is_zero(&self, k: usize) -> bool {
        self.now[k] == 0.0 && self.to[k] == 0.0
    }
}

/// 0, 1, 2, ...
const COUNT: [f32; INNER] = {
    let mut c = [0.0; INNER];
    let mut i = 0;
    while i < INNER {
        c[i] = i as f32;
        i += 1;
    }
    c
};

pub struct Voice {
    pub wobble: Wobble,
    /// Semitones the modulators are shifted by.
    pub shift: f32,
    /// 0 to 7.
    reverb: f32,
    ops: [Op; OPS],
    /// The algorithm and the operators' waves, what they are to be, and how far the sound is
    /// down for the change.
    wires: (usize, [usize; OPS]),
    next: (usize, [usize; OPS]),
    duck: f32,
    /// Samples the operators make for each of the chip's: 1, or 2 for a cleaner sound.
    inner: usize,

    ways: [Way; OPS],
    reverbs: [usize; OPS],
    /// What each operator loses for good, in octaves, and its detuning in Hz.
    targets: [f32; OPS],
    detunes: [f32; OPS],
    /// The key that these four are for, and whether a setting moved them since.
    key: f32,
    stale: bool,

    velocity: f32,
    held: bool,
    /// The next segment is a note's first: settings jump to where they are.
    fresh: bool,
    /// The first operator has not come down far enough yet for the reverb rate.
    dry: bool,
    envelopes: [Envelope; OPS],
    /// An operator whose envelope has its whole range, whatever its shift.
    whole: [bool; OPS],
    offsets: [f32; OPS],
    ratios: [f32; OPS],
    phases: Lanes,
    /// Cycles a sample.
    steps: Lanes,
    amps: Ramps,
    links: (f32, f32),
    sides: [Ramps; 2],
    feedback: (f32, f32),
    /// The last samples of the operator that is fed back.
    past: [f32; 4],
}

impl Voice {
    pub fn new() -> Voice {
        Voice {
            wobble: Wobble::new(),
            shift: 0.0,
            reverb: 0.0,
            ops: [Op {
                ratio: 1.0,
                shift: 1.0,
                ..Op::default()
            }; OPS],
            wires: (0, [0; OPS]),
            next: (0, [0; OPS]),
            duck: 1.0,
            inner: 1,
            ways: [Way {
                attack: 0,
                decay: 0,
                sustain: 0,
                release: 0,
                decay_level: 0.0,
            }; OPS],
            reverbs: [0; OPS],
            targets: [0.0; OPS],
            detunes: [0.0; OPS],
            key: 0.0,
            stale: true,
            velocity: 0.0,
            held: false,
            fresh: true,
            dry: true,
            envelopes: [Envelope::IDLE; OPS],
            whole: [true; OPS],
            offsets: [0.0; OPS],
            ratios: [1.0; OPS],
            phases: [0.0; OPS],
            steps: [0.0; OPS],
            amps: Ramps::ZERO,
            links: (0.0, 0.0),
            sides: [Ramps::ZERO; 2],
            feedback: (0.0, 0.0),
            past: [0.0; 4],
        }
    }

    pub fn reset(&mut self) {
        self.envelopes = [Envelope::IDLE; OPS];
        self.whole = [true; OPS];
        self.amps = Ramps::ZERO;
        self.held = false;
        self.start_over();
    }

    fn start_over(&mut self) {
        self.phases = [0.0; OPS];
        self.past = [0.0; 4];
        self.wires = self.next;
        self.duck = 1.0;
        self.fresh = true;
    }

    pub fn set_algorithm(&mut self, algorithm: usize) {
        self.next.0 = algorithm.min(ALGORITHMS.len() - 1);
    }

    pub fn set_reverb(&mut self, rate: f32) {
        self.reverb = rate;
        self.stale = true;
    }

    /// Runs the operators at twice the chip's rate or at the chip's own.
    pub fn set_inner(&mut self, inner: usize) {
        if inner != self.inner {
            self.inner = inner;
            self.past = [0.0; 4];
        }
    }

    pub fn inner(&self) -> usize {
        self.inner
    }

    /// Sets the setting of operator `k` that is the `field`th in the node's list.
    pub fn set_op(&mut self, k: usize, field: usize, value: f32) {
        let Some(op) = self.ops.get_mut(k) else {
            return;
        };
        let was = op.fixed;
        match field {
            0 => self.next.1[k] = (value as usize).min(7),
            1 => op.ratio = value,
            2 => op.detune = value,
            3 => op.fixed = value != 0.0,
            4 => op.hz = value,
            5 => op.level = laws::level(value),
            6 => op.vel = value,
            7 => op.key_level = value,
            8 => op.key_rate = value,
            9 => op.attack = value,
            10 => op.decay = value,
            11 => op.decay_level = laws::decay_level(value),
            12 => op.sustain = value,
            13 => op.release = value,
            14 => op.shift = laws::shift(value),
            _ => op.tremolo = value != 0.0,
        }
        if op.fixed != was {
            // Another unit: nothing to glide between.
            self.ratios[k] = if op.fixed { op.hz } else { op.ratio };
        }
        self.stale = true;
    }

    fn is_carrier(&self, k: usize) -> bool {
        ALGORITHMS[self.wires.0].carriers >> k & 1 == 1
    }

    /// Whether nothing comes from the voice, now and until the segment ends.
    pub fn is_silent(&self) -> bool {
        (0..OPS).all(|k| !self.is_carrier(k) || self.amps.is_zero(k))
    }

    /// Whether the two sides differ, or are about to.
    pub fn is_spread(&self) -> bool {
        self.sides[0].now != self.sides[1].now
    }

    pub fn note_on(&mut self, velocity: f32, note: f32) {
        self.velocity = velocity;
        // Below -60 dB a note begins afresh, all operators in step. One that still sounds goes
        // on from where it is.
        let carriers = (0..OPS).filter(|k| self.is_carrier(*k));
        let loudest = carriers.fold(0.0f32, |m, k| m.max(self.amps.now[k]));
        let fresh = loudest < 1e-3;
        if fresh {
            self.start_over();
        }
        self.held = true;
        self.dry = true;
        self.wobble.note_on();
        self.find_ways(whole_key(note));
        for k in 0..OPS {
            let envelope = &mut self.envelopes[k];
            if std::mem::replace(&mut self.whole[k], false) {
                envelope.level /= self.ops[k].shift;
            }
            envelope.start(fresh, &self.ways[k]);
            if fresh {
                self.offsets[k] = self.targets[k];
            }
        }
    }

    pub fn note_off(&mut self) {
        self.held = false;
        self.envelopes.iter_mut().for_each(Envelope::release);
    }

    /// Works out what depends on the key: the chip's rates, the levels and the detuning.
    fn find_ways(&mut self, key: f32) {
        self.key = key;
        self.stale = false;
        let place = laws::place(key);
        for k in 0..OPS {
            self.targets[k] = self.offset(k, key);
            self.detunes[k] = laws::detune(self.ops[k].detune, place);
        }
        for (k, op) in self.ops.iter().enumerate() {
            let of = |rate| laws::rate(rate, op.key_rate, place);
            self.ways[k] = Way {
                attack: of(op.attack),
                decay: of(op.decay),
                sustain: of(op.sustain),
                release: laws::slow_rate(op.release, op.key_rate, place),
                decay_level: op.decay_level,
            };
            self.reverbs[k] = laws::slow_rate(self.reverb, op.key_rate, place);
        }
    }

    /// What the level, the key and the velocity take from an operator, in octaves.
    fn offset(&self, k: usize, note: f32) -> f32 {
        let op = &self.ops[k];
        op.level
            + laws::by_the_key(op.key_level, note, op.vel, self.velocity)
            + if self.is_carrier(k) {
                laws::for_carriers(self.wires.0)
            } else {
                0.0
            }
    }

    /// Works out where everything goes in the next [`SEGMENT`] samples of the chip.
    pub fn begin_segment(&mut self, c: &Controls) {
        const SECONDS: f32 = (SEGMENT as f64 / laws::CHIP_RATE) as f32;
        /// How much of the way a setting goes in a segment: 63 % in 4 ms.
        const GLIDE: f32 = 0.069;
        // What was ahead is reached.
        self.amps.now = self.amps.to;
        self.sides[0].now = self.sides[0].to;
        self.sides[1].now = self.sides[1].to;
        self.links.0 = self.links.1;
        self.feedback.0 = self.feedback.1;
        let fresh = std::mem::replace(&mut self.fresh, false);
        let glide = if fresh { 1.0 } else { GLIDE };

        // Other wires are another sound: it goes down for a moment, they change, it comes back.
        if self.next != self.wires && self.duck <= 0.0 {
            self.wires = self.next;
            self.stale = true;
        }
        let stay = self.next == self.wires;
        let by = if stay { 1.0 / DUCK } else { -1.0 / DUCK };
        self.duck = (self.duck + by).max(0.0).min(1.0);

        let key = whole_key(c.note);
        if self.stale || key != self.key {
            self.find_ways(key);
        }
        self.wobble.pass(SECONDS);
        let moved = self.wobble.now(c.wheel);
        let time = SECONDS / c.time;
        let bend = kit::exp2(moved.pitch);
        let shifted = kit::exp2(self.shift * (1.0 / 12.0));
        let cycle = (1.0 / laws::CHIP_RATE) as f32 / self.inner as f32;

        let mut levels = [0.0; OPS];
        for k in 0..OPS {
            let carrier = self.is_carrier(k);
            let op = self.ops[k];
            // A carrier whose envelope ends above silence would sound for ever once the key is
            // up. From there on it has the whole range.
            if !self.held && carrier && !self.whole[k] && op.shift < 1.0 {
                self.whole[k] = true;
                let envelope = &mut self.envelopes[k];
                envelope.level *= op.shift;
                envelope.stage = Stage::Release;
            }
            let range = if self.whole[k] { 1.0 } else { op.shift };
            let envelope = &mut self.envelopes[k];
            let reverb = (!self.dry && self.reverb >= 1.0).then_some(self.reverbs[k]);
            envelope.advance(time, &self.ways[k], reverb);
            let down = envelope.level * range;
            let ended = envelope.stage == Stage::Ended && range == 1.0 || op.level >= OFF;
            if k == 0 && envelope.stage != Stage::Attack && down >= laws::REVERB_FROM {
                self.dry = false;
            }

            self.offsets[k] += (self.targets[k] - self.offsets[k]) * glide;
            let dip = if op.tremolo { moved.level } else { 0.0 };
            levels[k] = if ended {
                0.0
            } else {
                SILENCE - down - self.offsets[k] - dip
            };

            let target = if op.fixed { op.hz } else { op.ratio };
            let missing = target - self.ratios[k];
            self.ratios[k] = if missing.abs() < 1e-5 * target {
                target
            } else {
                self.ratios[k] + missing * glide
            };
            let hz = if op.fixed {
                self.ratios[k]
            } else {
                (c.hz * bend + self.detunes[k]) * self.ratios[k]
            };
            self.steps[k] = hz * cycle * if carrier { 1.0 } else { shifted };
        }
        for level in &mut levels {
            // An octave above the floor is 1 here: the floor itself is silence.
            *level = (kit::exp2(level.max(0.0)) - 1.0) * (1.0 / 1_048_575.0);
        }
        self.amps.to = levels;
        self.links.1 = SWING * c.depth;
        // Up to 1 it opens in a straight line.
        self.feedback.1 = FEEDBACK_SWING
            * if c.feedback < 1.0 {
                c.feedback.max(0.0) * (1.0 / 64.0)
            } else {
                kit::exp2(c.feedback - 7.0)
            };
        let places = places(ALGORITHMS[self.wires.0].carriers);
        for (k, place) in places.into_iter().enumerate() {
            let place = 0.8 * c.width * place;
            self.sides[0].to[k] = LOUD * self.duck * (1.0 - place).max(0.0).sqrt();
            self.sides[1].to[k] = LOUD * self.duck * (1.0 + place).max(0.0).sqrt();
        }
        if fresh {
            self.links.0 = self.links.1;
            self.feedback.0 = self.feedback.1;
            self.sides[0].now = self.sides[0].to;
            self.sides[1].now = self.sides[1].to;
            for k in 0..OPS {
                // The chip begins at full level if the attack takes no time.
                if self.envelopes[k].stage != Stage::Attack && self.ways[k].attack == laws::AT_ONCE
                {
                    self.amps.now[k] = self.amps.to[k];
                }
            }
        }
    }

    /// Writes a segment at the operators' own rate. The right side is left out if it is not
    /// wanted.
    pub fn render(&mut self, left: &mut [f32], right: Option<&mut [f32]>) {
        let n = SEGMENT * self.inner;
        let per_sample = 1.0 / n as f32;
        let algorithm = &ALGORITHMS[self.wires.0];
        let link = (self.links.0, (self.links.1 - self.links.0) * per_sample);
        let mut waves = [[0.0f32; INNER]; OPS];
        for k in (0..OPS).rev() {
            if self.amps.is_zero(k) {
                continue;
            }
            let from = algorithm.from[k];
            let mut push = [0.0f32; INNER];
            for (j, wave) in waves.iter().enumerate().filter(|(j, _)| from >> j & 1 == 1) {
                if !self.amps.is_zero(j) {
                    add(&mut push[..n], &wave[..n], (1.0, 0.0));
                }
            }
            let line = Line {
                phase: self.phases[k],
                step: self.steps[k],
                amp: self.amps.line(k, per_sample),
            };
            let out = &mut waves[k][..n];
            let fed = k == OPS - 1 && (self.feedback.0 > 0.0 || self.feedback.1 > 0.0);
            let feedback = (
                self.feedback.0,
                (self.feedback.1 - self.feedback.0) * per_sample,
            );
            let (past, lag) = (&self.past, self.inner);
            macro_rules! with_wave {
                ($($w:literal)*) => {
                    match self.wires.1[k] {
                        $($w if fed => line.looped::<$w>(feedback, past, lag, out),)*
                        $($w => line.run::<$w>(&push[..n], link, out),)*
                        _ => {}
                    }
                };
            }
            with_wave!(0 1 2 3 4 5 6 7);
        }
        // What the feedback remembers, should it be turned up now.
        self.past.copy_from_slice(&waves[OPS - 1][n - 4..n]);

        let carriers = |k: &usize| algorithm.carriers >> k & 1 == 1 && !self.amps.is_zero(*k);
        left[..n].fill(0.0);
        for k in (0..OPS).filter(carriers) {
            add(
                &mut left[..n],
                &waves[k][..n],
                self.sides[0].line(k, per_sample),
            );
        }
        if let Some(right) = right {
            right[..n].fill(0.0);
            for k in (0..OPS).filter(carriers) {
                add(
                    &mut right[..n],
                    &waves[k][..n],
                    self.sides[1].line(k, per_sample),
                );
            }
        }
        self.pass();
    }

    /// Lets a segment's time go by.
    pub fn pass(&mut self) {
        let n = (SEGMENT * self.inner) as f32;
        for (phase, step) in self.phases.iter_mut().zip(self.steps) {
            let turned = *phase + step * n;
            *phase = turned - turned as i32 as f32;
        }
    }
}

/// One operator through one segment.
struct Line {
    phase: f32,
    step: f32,
    amp: (f32, f32),
}

impl Line {
    /// Its wave `W`, pushed about by the modulators' sum.
    #[inline(always)]
    fn run<const W: usize>(&self, push: &[f32], link: (f32, f32), out: &mut [f32]) {
        for ((x, push), i) in out.iter_mut().zip(push).zip(&COUNT) {
            let at = self.phase + self.step * i + push * (link.0 + link.1 * i);
            *x = wave::<W>(at) * (self.amp.0 + self.amp.1 * i);
        }
    }

    /// Its wave `W`, pushed about by itself: by the mean of the chip's last two samples, which
    /// are `lag` of ours apart.
    #[inline(always)]
    fn looped<const W: usize>(
        &self,
        feedback: (f32, f32),
        past: &[f32; 4],
        lag: usize,
        out: &mut [f32],
    ) {
        let mut heard = [0.0f32; 4 + INNER];
        heard[..4].copy_from_slice(past);
        let lag = lag.min(2);
        for (n, (x, i)) in out.iter_mut().zip(&COUNT).enumerate() {
            let mean = 0.5 * (heard[4 + n - lag] + heard[4 + n - 2 * lag]);
            let at = self.phase + self.step * i + mean * (feedback.0 + feedback.1 * i);
            *x = wave::<W>(at) * (self.amp.0 + self.amp.1 * i);
            heard[4 + n] = *x;
        }
    }
}

/// The eight waves over a phase in cycles, each at full level: a sine, its square with the
/// sine's sign, the upper half of both with silence for the other, the same two at twice the
/// speed within the first half, and those with both their halves up.
#[inline(always)]
fn wave<const W: usize>(at: f32) -> f32 {
    let s = kit::sin_cycle(at);
    let half = s.max(0.0);
    match W {
        0 => return s,
        1 => return s * s.abs(),
        2 => return half,
        3 => return half * half,
        _ => {}
    }
    let t = kit::sin_cycle(2.0 * at);
    let x = match W {
        4 => t,
        5 => t * t.abs(),
        6 => t.abs(),
        _ => t * t,
    };
    if s >= 0.0 {
        x
    } else {
        0.0
    }
}

/// Adds a wave to `out`, times a level on its way.
#[inline(always)]
fn add(out: &mut [f32], wave: &[f32], gain: (f32, f32)) {
    for ((o, x), i) in out.iter_mut().zip(wave).zip(&COUNT) {
        *o += x * (gain.0 + gain.1 * i);
    }
}

/// The key a pitch belongs to: the one it has reached.
fn whole_key(note: f32) -> f32 {
    (note + 0.01).max(0.0).min(127.0).trunc()
}

/// Where the carriers stand from left to right, -1 to 1, when they are spread: the first of an
/// odd number in the middle, the others in pairs, the first pair widest.
fn places(carriers: u8) -> [f32; OPS] {
    match carriers {
        0b0101 => [-1.0, 0.0, 1.0, 0.0],
        0b0111 => [0.0, -1.0, 1.0, 0.0],
        0b1111 => [-1.0, 1.0, -0.5, 0.5],
        _ => [0.0; OPS],
    }
}
