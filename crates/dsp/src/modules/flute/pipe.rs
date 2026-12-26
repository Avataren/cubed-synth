//! A jet of air, an edge, and the air in a pipe.
//!
//! The breath leaves the lips as a thin jet and crosses the mouth of the pipe to an edge. The
//! air that swings in and out of the mouth bends the jet where it is born; the bend grows and
//! travels with it, at about half its speed, and when it arrives the jet blows now into the
//! pipe and now past it. The flow into the pipe is a saturated picture of the bend, and what
//! drives the air is how fast that flow changes (Verge, Fabre, Hirschberg and Wijnands,
//! "Sound production in recorderlike instruments", 1997; Fabre and Hirschberg, "Physical
//! modeling of flue instruments: a review of lumped models", 2000).
//!
//! So the time a bend needs to the edge decides what sounds. A quarter of a cycle suits the
//! note; as the breath sets in the jet is slow and suits its octave or twelfth for a moment,
//! which is what a flute says before it says its note. Shorter than that, and it jumps to the
//! octave for good: it is overblown. A jet that is aimed beside the edge spends more of the
//! cycle on one side, and that makes the even partials.
//!
//! A jet is turbulent, most of all while it crosses the edge. Its hiss is blown into the same
//! pipe as the tone and so has its pitch, and it is there before the tone is.
//!
//! The pipe is one delay there and back: open at both ends, or stopped at the far one, where the
//! wave turns back as it came and leaves only odd partials. The far end keeps quick waves less
//! well than slow ones. How long it must be for a note is worked out from the jet's phase, and
//! a tuner takes away what is left.

use std::f32::consts::{FRAC_PI_2, LOG2_E, PI, TAU};

use super::super::kit::{self, exp2, sin_cycle, tanh, DelayLine, Rng};
use super::super::reed::bore::{log2, Ramp};
use super::super::reed::level::{estimate, Term};

pub const OPEN: usize = 0;

/// What the maker built.
#[derive(Clone, Copy)]
pub struct Build {
    /// [`OPEN`] at the far end, or stopped.
    pub end: usize,
    /// How well the air in it keeps a wave: 0 to 1.
    pub ring: f32,
    /// How much of what is below the holes gets out.
    pub lows: f32,
    /// The lowest note, in Hz, and how much purer its high notes are, or how much richer.
    pub lowest: f32,
    pub purer: f32,
    /// Between which pitches the jet hisses, the upper one, and how much of that is heard at the
    /// lips.
    pub hiss: f32,
    pub beside: f32,
}

/// How it is blown for the next tick.
#[derive(Clone, Copy)]
pub struct Blow {
    pub hz: f32,
    /// What the player means to blow, 0 to 1, and how much of it is there now (1 for all).
    pub force: f32,
    pub breath: f32,
    /// How far the lips are from the edge, how thin they make the jet and how far beside the
    /// edge they aim, 0 to 1 each.
    pub gap: f32,
    pub focus: f32,
    pub aim: f32,
    pub air: f32,
    pub holes: f32,
    pub brightness: f32,
    /// How much of the breath a new note begins with, 0 to 1.
    pub tongue: f32,
    /// How fast the pipe is stopped (a time constant in seconds), or 0 while the note is held.
    pub stops: f32,
}

/// What is known of a setting before it sounds, for [`estimate`]: 1, then the pitch in octaves
/// from A4, how far the jet is driven, its aim, its phase, what the pipe keeps, the pitch
/// of the holes and of the highs over the note's, the bell, and whether the pipe is stopped.
pub const KNOWN: usize = 10;
pub type Known = [f32; KNOWN];

/// How loud a setting will be, in dB, and what the pipe must be longer by than theory says, in
/// cycles: found by trying some thousand settings.
const LOUD: [Term; 20] = [
    (0, 0, -1.8171),
    (0, 5, -8.7866),
    (0, 6, -5.6487),
    (6, 8, 4.8256),
    (0, 2, 6.1002),
    (0, 4, -2.0374),
    (3, 6, 1.0596),
    (2, 8, -1.6479),
    (2, 2, -1.3030),
    (4, 4, -3.6124),
    (2, 6, 0.4424),
    (1, 7, 0.2975),
    (6, 7, 0.1487),
    (5, 5, -0.6062),
    (1, 6, -0.1549),
    (8, 8, -2.2053),
    (3, 4, -2.3762),
    (0, 1, -0.2570),
    (2, 3, -1.9112),
    (0, 3, 2.4100),
];
const LONGER: [Term; 16] = [
    (0, 0, -0.002742),
    (2, 4, 0.006775),
    (2, 6, -0.000947),
    (0, 5, -0.000920),
    (0, 3, -0.012502),
    (2, 9, -0.002572),
    (3, 9, 0.003240),
    (3, 5, -0.002860),
    (4, 5, 0.004504),
    (0, 4, 0.009262),
    (1, 1, 0.000107),
    (3, 6, -0.001079),
    (6, 6, 0.000109),
    (2, 3, 0.002368),
    (2, 2, -0.001373),
    (2, 5, -0.001092),
];

/// How often a second the player is looked at.
const LOOKS: f32 = 750.0;
/// How well the mouth turns a wave back.
const MOUTH: f32 = 0.98;
/// The fundamental of a square wave.
const SQUARE: f32 = 4.0 / PI;
/// Above which pitch, by the note's, the jet is too slow to bend: one of two poles.
const STIFF: f32 = 1.8;

/// A wave that is put into the pipe: how large it is, how much of it comes back, how far it
/// turns in a frame, and what the far end and a pole of the jet leave of it and by how many
/// frames they are late.
struct Wave {
    size: f32,
    back: f32,
    turn: [f32; 2],
    far: [f32; 2],
    jet: [f32; 2],
}

pub struct Pipe {
    rate: f32,
    pub tick: usize,
    rng: Rng,
    /// The wave that leaves the mouth, and the swing of the air in it.
    bore: DelayLine,
    mouth: DelayLine,
    scratch: Vec<f32>,
    /// There and back, and from the lips to the edge, in frames.
    way: Ramp,
    carry: Ramp,
    /// How strongly the air bends the jet, where it is aimed, and what it drives.
    bends: Ramp,
    aim: Ramp,
    drive: Ramp,
    air: Ramp,
    keep: Ramp,
    /// The filters' coefficients: the far end, the jet, the hiss, the holes and the highs.
    far_c: f32,
    jet_c: f32,
    hiss_c: [f32; 2],
    holes_c: f32,
    tone_c: Ramp,
    lows: f32,
    beside: f32,
    far: f32,
    jet: [f32; 2],
    hiss: [f32; 2],
    low: f32,
    tone: [f32; 2],
    flow: f32,
    /// The part of the swing that moves at the note's pitch, turning with it.
    turn: [f32; 2],
    round: [f32; 2],
    pull: f32,
    /// The tuner: cycles since the wave went up last, and what the pipe must be longer by.
    since: f32,
    good: u32,
    /// By how much a cycle should be longer just now, for a breath that is not what it will be.
    due: f32,
    trim: f32,
    pub off: f32,
    pub guess: f32,
    hz: f32,
    /// The jet's phase and force on their way.
    settled: [f32; 2],
    pub known: Known,
    pub gives: f32,
}

/// The coefficient of a one-pole low-pass at `hz`.
fn pole(hz: f32, rate: f32) -> f32 {
    1.0 - exp2(-TAU * LOG2_E * (hz / rate).min(0.45))
}

/// `atan(x)`, within 1e-3.
fn atan(x: f32) -> f32 {
    let (y, turned) = if x.abs() > 1.0 {
        (1.0 / x, true)
    } else {
        (x, false)
    };
    let y2 = y * y;
    let a = y * (15.0 + 4.0 * y2) / (15.0 + 9.0 * y2);
    if turned {
        FRAC_PI_2.copysign(x) - a
    } else {
        a
    }
}

/// What a one-pole does to a wave of `cos` and `sin` a frame: its size, and by how much of a
/// radian it is late.
fn passes(c: f32, cos: f32, sin: f32) -> (f32, f32) {
    let keep = 1.0 - c;
    let size = c / (1.0 - 2.0 * keep * cos + keep * keep).sqrt();
    (size, atan(keep * sin / (1.0 - keep * cos)))
}

/// What is left of a wave of `cos` a frame that is read `behind` frames ago, between two of
/// them.
fn blurred(behind: f32, cos: f32) -> f32 {
    let part = behind - behind.floor();
    (1.0 - 2.0 * part * (1.0 - part) * (1.0 - cos)).sqrt()
}

/// How far off its own resonance a pipe sounds that keeps `keep` of a wave, blown by a jet that
/// is `ahead` of what would suit it best (radians).
fn pulled(keep: f32, ahead: f32) -> f32 {
    let lean = ahead.max(-1.2).min(1.2);
    let slope = sin_cycle(lean / TAU) / sin_cycle(lean / TAU + 0.25);
    let a = keep * (1.0 + MOUTH);
    let b = slope * keep * (1.0 - MOUTH);
    let c = slope * (1.0 - MOUTH * keep * keep);
    let one = (a * a + b * b).sqrt();
    let x = (c / one).max(-0.98).min(0.98);
    atan(x / (1.0 - x * x).sqrt()) + b / a
}

impl Pipe {
    /// The lowest pitch there is room for, and the highest.
    const LOWEST: f32 = 12.0;
    const HIGHEST: f32 = 9_000.0;

    pub fn new(rate: f32, seed: u64) -> Pipe {
        let room = (1.3 * rate / Pipe::LOWEST) as usize;
        Pipe {
            rate,
            tick: ((rate / LOOKS) as usize).max(4),
            rng: Rng::new(seed),
            bore: DelayLine::new(room),
            mouth: DelayLine::new(room),
            scratch: vec![0.0; room + 8],
            way: Ramp::default(),
            carry: Ramp::default(),
            bends: Ramp::default(),
            aim: Ramp::default(),
            drive: Ramp::default(),
            air: Ramp::default(),
            keep: Ramp::default(),
            far_c: 0.5,
            jet_c: 0.5,
            hiss_c: [0.5, 0.05],
            holes_c: 0.1,
            tone_c: Ramp::default(),
            lows: 0.1,
            beside: 0.0,
            far: 0.0,
            jet: [0.0; 2],
            hiss: [0.0; 2],
            low: 0.0,
            tone: [0.0; 2],
            flow: 0.0,
            turn: [0.0; 2],
            round: [1.0, 0.0],
            pull: 0.0,
            since: 0.0,
            good: 0,
            due: 0.0,
            trim: 0.0,
            off: 0.0,
            guess: 0.0,
            hz: 440.0,
            settled: [0.0; 2],
            known: [0.0; KNOWN],
            gives: 0.0,
        }
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    pub fn clear(&mut self) {
        self.bore.clear();
        self.mouth.clear();
        self.far = 0.0;
        self.jet = [0.0; 2];
        self.low = 0.0;
        self.tone = [0.0; 2];
        self.flow = 0.0;
        self.turn = [0.0; 2];
        (self.since, self.good, self.off) = (0.0, 0, 0.0);
    }

    pub fn flush(&mut self) {
        kit::flush(&mut self.jet);
        kit::flush(&mut self.tone);
        kit::flush(&mut self.turn);
        for x in [&mut self.far, &mut self.low] {
            kit::flush(std::slice::from_mut(x));
        }
    }

    /// The next tick. A `fresh` note comes out of silence.
    pub fn look(&mut self, build: &Build, now: &Blow, fresh: bool) {
        let rate = self.rate;
        let each = 1.0 / self.tick as f32;
        let hz = now.hz.max(Pipe::LOWEST).min(Pipe::HIGHEST.min(0.2 * rate));
        let ratio = self.hz / hz;
        let leap = !fresh && !(0.965..1.035).contains(&ratio);
        let jump = fresh || leap;
        self.hz = hz;
        let turn = hz / rate;
        let w = TAU * turn;
        let (sin, cos) = (sin_cycle(turn), sin_cycle(turn + 0.25));

        // High on a pipe a player blows a thinner jet more evenly at the edge.
        let up = log2(hz / build.lowest).max(0.0);
        let force = now.force.max(0.02).min(1.0);
        let steady = [now.gap, force];
        for (x, to) in self.settled.iter_mut().zip(steady) {
            *x += (to - *x) * if fresh { 1.0 } else { 0.02 };
        }
        let [gap, slow] = self.settled;
        // The bend's phase at the edge, for the breath that is meant.
        let phase = FRAC_PI_2 * (0.55 + 0.9 * gap) * exp2(0.35 * (0.6 - slow));
        // How far the jet is driven beyond what just makes the pipe sound.
        let up = up * build.purer;
        let thin = now.focus * now.focus * exp2(-0.6 * up);
        let driven = 1.12 + 6.0 * thin * (0.12 + 0.88 * force);
        let aim = (1.5 * now.aim * exp2(-up)).min(2.0);

        // The far end, and what comes back from it at the pitch.
        let stopped = build.end != OPEN;
        let holes = (now.holes * now.holes + 2.5 * hz * hz).sqrt();
        self.far_c = pole(holes, rate);
        let (size, late) = passes(self.far_c, cos, sin);
        let back = 0.72 + 0.24 * build.ring;
        let back = back - (0.1 * hz / 1500.0).min(0.12);
        let keep = (back / size).min(0.99);
        let back = keep * size;
        // The jet.
        self.jet_c = pole(STIFF * hz, rate);
        let (soft, sluggish) = passes(self.jet_c, cos, sin);
        // How fast it is, by the breath: slower, a bend takes longer to the edge and is wider.
        let breath = now.breath.max(1e-3).min(2.0);
        let speed = breath.sqrt();
        let travels = (phase - 2.0 * sluggish).max(0.05);
        let ahead = FRAC_PI_2 - 0.5 * w - phase;
        let meant = ahead;
        let lags = pulled(back, meant);
        let ahead = ahead - travels * (1.0 / speed - 1.0);
        let whole = if stopped { PI } else { TAU };
        self.due = (lags - pulled(back, ahead)) / whole;

        self.known = [
            1.0,
            log2(hz * (1.0 / 440.0)),
            log2(driven),
            aim,
            phase - FRAC_PI_2,
            log2(1.0 - back),
            log2(holes / hz),
            0.0,
            build.lows,
            stopped as u32 as f32,
        ];
        self.guess = estimate(&LONGER, &self.known);
        // The lips make up for half of what a breath that swells does to the pitch.
        self.due *= 0.5;
        let longer = whole * (1.0 + self.guess + self.off - self.due) + lags - late;
        let way = (longer / w - 1.0).max(1.0);
        if leap {
            self.stretch(ratio, 1.2 * rate / hz);
            (self.since, self.good) = (0.0, 0);
        }
        self.way.aim(way, each, jump);
        // (What is lost by reading between two frames is 3 % of a high wave for one key and
        // nothing for the next: as much as a weak jet has to spare.)
        let keep = (keep / blurred(way, cos)).min(0.995);
        let carry = (travels / (w * speed) - 1.0).max(0.0);
        let carry = carry.min(2.5 / turn);
        self.carry.aim(carry, each, jump);
        // (Beside the edge a small bend does less: what it would lack to start by itself.)
        let lacks = 0.5 * (exp2(aim * LOG2_E) + exp2(-aim * LOG2_E));
        // And one that comes too late or too early drives with a part of its force only.
        let suits = sin_cycle(meant / TAU + 0.25).max(0.3);
        let needs = (1.0 - MOUTH * back) / ((1.0 + back) * soft * soft * suits);
        let bends = driven * lacks * lacks * needs / (speed * blurred(carry, cos));
        self.bends.aim(bends, each, jump);
        self.aim.aim(aim, each, jump);
        // What drives the pipe by the pitch, so that every note is as strong.
        self.drive.aim(breath / w, each, jump);
        // (Whoever stops a note shuts the mouth as well: what is in the pipe goes with the breath.)
        let kept = if now.stops > 0.0 {
            keep * exp2(-LOG2_E * way / (rate * now.stops))
        } else {
            keep
        };
        self.keep
            .aim(if stopped { kept } else { -kept }, each, jump);
        self.air.aim(now.air * breath * 3.0, each, false);

        // The way to the ear.
        self.hiss_c = [pole(build.hiss, rate), pole(300.0, rate)];
        self.holes_c = pole(0.45 * now.holes, rate);
        self.lows = build.lows;
        self.beside = build.beside;
        let bright = exp2(4.0 * (now.brightness - 0.5) + 0.9 * (force - 0.6));
        let tone = 4500.0 * bright * (0.35 + 0.65 * breath.min(1.0)) + hz;
        self.known[7] = log2(tone / hz);
        self.tone_c.aim(pole(tone, rate), each, jump);
        self.gives = estimate(&LOUD, &self.known);
        if fresh {
            if now.tongue > 0.0 {
                // As large as the jet will make it, by how much of the breath is there.
                let beyond = (1.0 - 1.0 / (driven * driven)).max(0.0).sqrt();
                self.fill(Wave {
                    size: now.tongue * SQUARE * beyond / (1.0 - MOUTH * back),
                    back,
                    turn: [cos, sin],
                    far: [size, late / w],
                    jet: [soft, sluggish / w],
                });
            }
            self.flow = tanh(bends * self.jet[1] - aim);
        }

        let radius = 1.0 - w * (1.0 / 6.0);
        self.round = [radius * cos, radius * sin];
        self.pull = 2.0 * (1.0 - radius);
        // It listens closely as the note starts and then hardly at all, or a vibrato would be
        // taken for a mistake. A breath that is not there yet tells it nothing.
        self.trim = if (0.5..1.6).contains(&breath) {
            0.06
        } else {
            0.0
        };
    }

    /// The tongue lets go of a breath that is there already, and the note stands at once: the
    /// wave as it will be is put into the pipe and in front of the lips, from where it crosses
    /// zero.
    fn fill(&mut self, wave: Wave) {
        let (way, carry) = (
            self.way.value + wave.far[1],
            self.carry.value + 2.0 * wave.jet[1],
        );
        let n = (way.max(carry) as usize + 4).min(self.scratch.len());
        let [cos, sin] = wave.turn;
        let mut at = [wave.size, 0.0];
        for y in &mut self.scratch[..n] {
            *y = -at[1];
            at = [cos * at[0] - sin * at[1], sin * at[0] + cos * at[1]];
        }
        let swings = 1.0 + wave.back;
        for y in self.scratch[..n].iter().rev() {
            self.bore.write(*y);
            self.mouth.write(swings * y);
        }
        self.far = wave.far[0] * self.bore.linear(way);
        let [soft, late] = wave.jet;
        self.jet = [
            soft * self.mouth.linear(self.carry.value + late),
            soft * soft * self.mouth.linear(carry),
        ];
    }

    /// The pipe is `ratio` times as long as it was, and the wave in it goes on.
    fn stretch(&mut self, ratio: f32, room: f32) {
        let n = (room as usize + 8).min(self.scratch.len());
        let step = 1.0 / ratio;
        for line in [&mut self.bore, &mut self.mouth] {
            for (i, y) in self.scratch[..n].iter_mut().enumerate() {
                *y = line.linear(i as f32 * step);
            }
            for y in self.scratch[..n].iter().rev() {
                line.write(*y);
            }
        }
    }

    /// The next frames, at most to the end of the tick, added to `out`.
    pub fn play(&mut self, out: &mut [f32]) {
        let each = self.hz / self.rate;
        // What the next frame needs of this one goes from hand to hand, not through memory.
        let (far_c, jet_c, holes_c) = (self.far_c, self.jet_c, self.holes_c);
        let (lows, beside) = (self.lows, self.beside);
        let [quick, slow] = self.hiss_c;
        let ([cos, sin], pull) = (self.round, self.pull);
        let (mut far, [mut jet0, mut jet1]) = (self.far, self.jet);
        let ([mut hiss0, mut hiss1], mut low) = (self.hiss, self.low);
        let ([mut tone0, mut tone1], mut flow) = (self.tone, self.flow);
        let ([mut re, mut im], mut rng) = (self.turn, self.rng.clone());
        for out in out.iter_mut() {
            far += far_c * (self.bore.linear(self.way.next()) - far);
            let back = self.keep.next() * far;
            // The jet, as it was bent when it left the lips.
            let bent = self.mouth.linear(self.carry.next());
            jet0 += jet_c * (bent - jet0);
            jet1 += jet_c * (jet0 - jet1);
            let into = tanh(self.bends.next() * jet1 - self.aim.next());
            let push = self.drive.next() * (into - flow);
            flow = into;
            // It is roughest while it crosses the edge.
            hiss0 += quick * (rng.bipolar() - hiss0);
            hiss1 += slow * (hiss0 - hiss1);
            let rough = 1.0 - 0.6 * into * into;
            let hiss = self.air.next() * rough * (hiss0 - hiss1);
            let sent = push + hiss - MOUTH * back;
            let swing = sent - back;
            self.bore.write(sent);
            self.mouth.write(swing);
            // What is heard of it: mostly how fast it changes.
            low += holes_c * (swing - low);
            let heard = swing - (1.0 - lows) * low;
            let open = self.tone_c.next();
            tone0 += open * (heard - tone0);
            tone1 += open * (tone0 - tone1);
            *out += tone1 + beside * hiss;

            let was = re;
            (re, im) = (cos * re - sin * im + pull * swing, sin * re + cos * im);
            self.since += each;
            if was < 0.0 && re >= 0.0 {
                self.listen(re / (re - was) * each);
            }
        }
        (self.far, self.jet, self.hiss) = (far, [jet0, jet1], [hiss0, hiss1]);
        (self.low, self.tone, self.flow) = (low, [tone0, tone1], flow);
        (self.turn, self.rng) = ([re, im], rng);
        // Whatever was done to it, a wave that has run away is not left in the pipe.
        let holds = self.far + self.tone[1] + self.turn[0];
        if !holds.is_finite() || holds.abs() > 1e6 {
            self.clear();
            out.fill(0.0);
        }
    }

    /// A cycle has ended, `part` of a cycle ago: was it as long as it should be?
    fn listen(&mut self, part: f32) {
        let off = self.since - part - 1.0 - self.due;
        if off.abs() < 0.1 {
            self.good += 1;
            if self.good > 2 {
                // (The first cycles say most: what is known then is little, and a note that begins
                // a few cents off is in tune before it is noticed.)
                let quick = if self.trim > 0.0 {
                    0.4 / self.good as f32
                } else {
                    0.0
                };
                self.off = (self.off - self.trim.max(quick) * off).max(-0.12).min(0.12);
            }
        } else {
            self.good = 0;
        }
        self.since = part;
    }
}
