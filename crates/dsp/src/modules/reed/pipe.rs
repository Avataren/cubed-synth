//! A reed on a tube.
//!
//! The reed is a valve that the breath pushes shut. Air runs through the slit as fast as the
//! difference of the pressures makes it, and the wave that comes back from the far end opens
//! and closes the slit: that keeps the wave going. Blown hard, the reed is shut for a part of
//! every cycle, and what it cuts off so sharply is the brightness of a loud note.
//!
//! The tube is one delay there and back with a row of open holes at its end ([`Holes`]). In
//! a cylinder a wave comes back upside down after half a cycle, which leaves the odd partials.
//! In a cone the air of the tip that is cut off is missing: at the reed it acts as a mass
//! beside the tube, and the volume of the mouthpiece makes up for it, so that all partials
//! are there (Benade; Ollivier, Dalmont and Kergomard, "Idealized models of reed woodwinds",
//! 2004). Mass, volume and tube meet the slit in one place that can only lose energy, and
//! the flow there is the root of a quadratic: no guessing and no iterating (Guillemain,
//! Kergomard and Voinier, "Real-time synthesis of clarinet-like instruments using digital
//! impedance models", 2005).
//!
//! A low note of a cone would sooner sound in its second register. A player keeps it down
//! with the mouth, which is a resonator of its own (Chen, Smith and Wolfe, "Saxophone acoustics:
//! introducing a compendium of impedance and sound spectra", 2009, and what they found of
//! the vocal tract); so does this one, only as far as the tube needs it.

use std::f32::consts::{PI, TAU};

use super::super::kit::{self, exp2, sin_cycle, DelayLine, Rng};
use super::bore::{log2, tangent, Holes, Ramp};
use super::level::{estimate, Term};

/// What the maker built.
#[derive(Clone, Copy)]
pub struct Tube {
    pub double: bool,
    /// From a cylinder (0) to a cone (1), and the tip that is cut off, in seconds of sound.
    pub bore: f32,
    pub tip: f32,
    /// How large the mouthpiece is inside: a small one is bright.
    pub chamber: f32,
    pub strength: f32,
    pub bell: f32,
    /// From beside the player (0) to right in front of the bell (1).
    pub facing: f32,
    /// The lowest note, and the first with the register hole open.
    pub lowest: f32,
    pub register: f32,
}

/// How it is blown for the next tick.
#[derive(Clone, Copy)]
pub struct Blow {
    pub hz: f32,
    /// 0 to 1: from where the reed just speaks to where it can hardly open.
    pub breath: f32,
    /// How far the tongue is off the reed.
    pub open: f32,
    pub lip: f32,
    pub holes: f32,
    pub air: f32,
    /// It is not blown by a reed of its own: [`Pipe::play`] is told the flow.
    pub driven: bool,
    /// What the breath will be once the note stands.
    pub steady: f32,
}

/// What is known of a setting before it sounds: 1, then the pitch in octaves from A4, the
/// cutoff in octaves above it, the breath, the slit in octaves, the missing tip in half-waves
/// (as octaves), the bell (the same), the strength of the reed, the bore, the root of the
/// breath, whether the reed is double, how far the bell is turned to you, and the chamber.
type Known = [f32; 13];

/// Fitted to 9000 settings: how loud the tube will be, in dB, and what it must be longer by
/// than theory says to be in tune, in cycles.
const LOUD: [Term; 30] = [
    (0, 0, -48.5),
    (0, 2, -3.46),
    (5, 9, 4.79),
    (3, 11, 6.93),
    (4, 6, -0.734),
    (3, 4, -1.13),
    (5, 7, -0.0433),
    (0, 9, 27.4),
    (0, 5, -22.2),
    (2, 6, 0.855),
    (0, 1, -1.75),
    (5, 5, -3.9),
    (4, 8, 1.54),
    (1, 3, 2.6),
    (1, 11, 2.62),
    (1, 10, -0.616),
    (3, 7, -7.91),
    (0, 7, 9.25),
    (2, 8, -2.08),
    (6, 6, 0.834),
    (0, 6, 3.26),
    (5, 12, -1.24),
    (1, 5, 0.886),
    (11, 11, 6.36),
    (0, 11, -7.47),
    (2, 11, 1.18),
    (6, 12, 0.785),
    (2, 4, 0.402),
    (4, 7, 1.59),
    (1, 7, -0.658),
];
const LONGER: [Term; 24] = [
    (0, 0, -0.261),
    (0, 1, -0.0333),
    (0, 7, 0.0627),
    (4, 8, 0.0302),
    (5, 12, 0.00291),
    (3, 8, 0.0147),
    (0, 4, -0.0734),
    (1, 4, -0.00989),
    (8, 8, 0.0603),
    (5, 8, 0.143),
    (1, 3, 0.00711),
    (2, 8, 0.00721),
    (4, 7, 0.0192),
    (4, 4, -0.0134),
    (1, 5, -0.00601),
    (12, 12, -0.0158),
    (1, 7, -0.00729),
    (1, 1, 0.00219),
    (1, 2, 0.00228),
    (5, 7, 0.0206),
    (7, 8, 0.0181),
    (0, 5, -0.146),
    (0, 8, 0.118),
    (4, 12, -0.00633),
];

pub struct Pipe {
    rate: f32,
    pub tick: usize,
    line: DelayLine,
    /// The way there and back in frames.
    way: Ramp,
    /// While fingers move: the last cycle of the old note, latest frame last, how long it is
    /// and where in it we are, the holes it leaves by, and how much of the new note there is.
    past: Vec<f32>,
    cycle: f32,
    at: f32,
    leaving: Holes,
    pass: Ramp,
    passing: bool,
    driven: bool,
    holes: Holes,
    reed: super::bore::Poles,
    pressure: Ramp,
    slit: Ramp,
    air: Ramp,
    mass: Ramp,
    /// What all the ways into the mouthpiece take together, and the volume's part of it (these
    /// two move in step, or the volume would give more than it holds).
    meet: Ramp,
    cup: Ramp,
    keep: f32,
    lay: f32,
    duct: f32,
    ahead: f32,
    /// What the mass and the volume hold (a flow and a pressure, so that both may be changed
    /// at any time), and the pressures of the frame before.
    held: [f32; 2],
    drop: f32,
    bent: f32,
    thin: f32,
    top: f32,
    top_c: f32,
    edge: Ramp,
    hiss: [f32; 2],
    /// Between which pitches air hisses, as the poles of its two filters.
    windy: [f32; 2],
    rng: Rng,
    /// The part of the pressure that moves at the note's pitch, turning with it.
    turn: [f32; 2],
    /// The same once more, for the tuner: nothing but the first partial is left.
    clean: [f32; 2],
    round: [f32; 2],
    pull: f32,
    mouth: f32,
    holding: f32,
    /// The tuner: where the wave went up last, and what the tube must be longer by, in cycles.
    since: f32,
    good: u32,
    pub off: f32,
    pub guess: f32,
    hz: f32,
    /// The clap of a key, falling.
    knock: f32,
    fall: f32,
    push: f32,
    pub known: Known,
    /// How loud this setting is expected to be, in dB, and how loud the note before was.
    pub gives: f32,
    gave: f32,
}

/// How often a second the player is looked at.
const LOOKS: f32 = 750.0;
/// How much of a wave comes back, in the middle.
const KEEP: f32 = 0.965;
/// The most of a half-wave the missing tip may be: the tip of a real instrument is as short.
const TIP: f32 = 0.27;
/// The softest closing, and how much softer it is when the reed hardly moves.
const LAY: f32 = 0.03;
/// What the tube must give at the pitch for the reed to hold on to it by itself.
const HOLD: f32 = 34.0;
/// Above this (three times higher when it is loud) the bell sends the sound where it points.
const TOP: f32 = 1000.0;
/// How much of its wave a new note has, about.
const SPARK: f32 = 0.5;
/// How long its corners take, in cycles.
const ROUND: f32 = 0.12;
/// The softest is this much more than nothing, the loudest leaves the reed this far from shut.
const MARGIN: f32 = 0.015;
const FULL: f32 = 0.82;

fn quartic(x: f32) -> f32 {
    x * x * x * x
}

/// What must be blown so that `pressure` is left over the reed: a double reed has a narrow
/// duct behind the slit that takes some.
fn before_the_duct(pressure: f32, slit: f32, duct: f32) -> f32 {
    let flow = slit * (1.0 - pressure).max(0.0);
    pressure * (1.0 + duct * flow * flow)
}

impl Pipe {
    /// The lowest pitch there is room for, and the highest: above it nobody hears a note, and
    /// the mouth could not hold it.
    pub const LOWEST: f32 = 12.0;
    const HIGHEST: f32 = 14_000.0;

    pub fn new(rate: f32, seed: u64) -> Pipe {
        Pipe {
            rate,
            tick: ((rate / LOOKS) as usize).max(4),
            line: DelayLine::new((1.4 * rate / Pipe::LOWEST) as usize),
            way: Ramp::default(),
            past: vec![0.0; (rate / Pipe::LOWEST) as usize + 4],
            cycle: 1.0,
            at: 0.0,
            leaving: Holes::default(),
            pass: Ramp::default(),
            passing: false,
            driven: false,
            holes: Holes::default(),
            reed: Default::default(),
            pressure: Ramp::default(),
            slit: Ramp::default(),
            air: Ramp::default(),
            mass: Ramp::default(),
            cup: Ramp::default(),
            meet: Ramp::default(),
            keep: 0.0,
            lay: LAY,
            duct: 0.0,
            ahead: 0.0,
            held: [0.0; 2],
            drop: 0.0,
            bent: 0.0,
            thin: 0.5,
            top: 0.0,
            top_c: 0.5,
            edge: Ramp::default(),
            hiss: [0.0; 2],
            windy: [4500.0, 400.0]
                .map(|hz| 1.0 - exp2(-TAU * std::f32::consts::LOG2_E * hz / rate)),
            rng: Rng::new(seed),
            turn: [0.0; 2],
            clean: [0.0; 2],
            round: [1.0, 0.0],
            pull: 0.0,
            mouth: 0.0,
            holding: 0.0,
            since: 0.0,
            good: 0,
            off: 0.0,
            guess: 0.0,
            hz: 440.0,
            knock: 0.0,
            fall: exp2(-std::f32::consts::LOG2_E / (0.004 * rate)),
            push: 0.0,
            known: [0.0; 13],
            gives: 0.0,
            gave: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.line.clear();
        self.holes.clear();
        self.reed.clear();
        (self.held, self.top) = ([0.0; 2], 0.0);
        (self.drop, self.bent) = (0.0, 0.0);
        self.hiss = [0.0; 2];
        self.passing = false;
        self.off = 0.0;
        (self.turn, self.clean) = ([0.0; 2], [0.0; 2]);
        (self.since, self.good) = (0.0, 0);
    }

    pub fn flush(&mut self) {
        self.holes.flush();
        self.reed.flush();
        kit::flush(&mut self.held);
        kit::flush(&mut self.turn);
        kit::flush(&mut self.clean);
        kit::flush(&mut self.hiss);
        for x in [
            &mut self.drop,
            &mut self.bent,
            &mut self.top,
            &mut self.knock,
        ] {
            kit::flush(std::slice::from_mut(x));
        }
    }

    /// A key claps on its hole, or lifts off it.
    pub fn knock(&mut self, hard: f32) {
        self.knock = self.knock.max(0.25 * hard * hard);
    }

    /// The next tick. A `fresh` note comes out of silence, and has some of its wave in the tube
    /// already. `slur` seconds are what fingers take that go to another note.
    pub fn look(&mut self, tube: &Tube, now: &Blow, jump: bool, slur: f32) {
        let rate = self.rate;
        let each = 1.0 / self.tick as f32;
        let hz = now.hz.max(Pipe::LOWEST).min(Pipe::HIGHEST.min(0.3 * rate));
        let leap = !jump && (hz / self.hz - 1.0).abs() > 0.035;
        let was = self.hz;
        self.hz = hz;
        self.driven = now.driven;
        // A note starts with a push, which is gone after a few cycles.
        self.push = if jump {
            0.5
        } else {
            self.push * exp2(-0.4 * hz / LOOKS)
        };
        let breath = now.breath + self.push * (0.9 - now.breath).max(0.0);

        // Above the break a hole high on the tube is open. It spoils the hollow sound of a
        // cylinder, whose even partials are as strong up there as the odd ones.
        let above = smooth(12.0 * log2(hz / tube.register) + 0.5);
        // The lowest notes have few holes left to go out by, the last one only the bell.
        let under = smooth(1.0 - 4.0 * log2(hz / tube.lowest));

        if leap {
            self.leaving = self.holes;
            self.leaving.bell.aim(self.holes.bell.value, 0.0, true);
        }

        // The row of holes: never so low that the note itself does not come back.
        // Blown harder, more of the quick waves get out.
        let holes = now.holes * (1.0 + 0.35 * under) * exp2(0.8 * (breath - 0.6));
        let above_it = 1.35 + 9.0 * hz / rate;
        let cutoff = (quartic(holes) + quartic(above_it * hz)).sqrt().sqrt();
        let sharp = if tube.double { 0.85 } else { 0.2 };
        let focus = sharp * smooth(log2(cutoff / hz) - 0.4);
        let bell = (0.06 + 0.5 * tube.bell) * (1.0 + 0.6 * under);
        self.holes.set(cutoff.min(0.42 * rate), focus, rate);
        self.holes.bell.aim(bell, each, jump);

        // The missing tip and the mouthpiece. On the way from cone to cylinder the tip becomes
        // as long as half the tube, which takes the even partials away, and then loses hold.
        let share = 2.0 * tube.tip * hz;
        let share = (share * share + 0.0036).sqrt();
        let over = share * (1.0 / TIP);
        let share = share * exp2(-log2(1.0 + over * over * over) * (1.0 / 3.0));
        let share = share + (0.5 - share) * (2.0 - 2.0 * tube.bore).min(1.0);
        let tip = 0.5 * share / hz;
        let hold = (2.0 * tube.bore).min(1.0);
        let hold = hold + (1.0 - hold) * 0.1 * above;
        let warped = tangent((hz / rate).min(0.45));
        let mass = hold / (tip * 2.0 * rate);
        let room = 0.07 * exp2(3.2 * tube.chamber);
        let cup = 2.0 * rate * room * (hold * hold * tip + (1.0 - hold) * 1.2e-5);
        self.mass.aim(mass, each, jump);
        let meet = 1.0 / (1.0 + mass + cup);
        self.meet.aim(meet, each, jump);
        self.cup.aim(meet * cup, each, jump);

        // The reed: looser lips let it open wider.
        let wide = if tube.double {
            0.85
        } else {
            0.4 + 0.22 * tube.bore
        };
        let slit = wide * exp2((0.5 - now.lip) * 1.3 / (1.0 + hz * hz * 1e-6));
        self.known = [
            1.0,
            log2(hz * (1.0 / 440.0)),
            log2(cutoff / hz),
            breath,
            log2(slit),
            log2(share),
            log2(bell),
            tube.strength,
            tube.bore,
            breath.max(0.0).sqrt(),
            if tube.double { 1.0 } else { 0.0 },
            tube.facing,
            1.23 * tube.chamber - 0.3,
        ];
        let gives = estimate(&LOUD, &self.known);
        self.guess = if now.driven {
            0.0
        } else {
            estimate(&LONGER, &self.known)
        };

        // How much comes back at the pitch, and the angle it must come back with.
        let (size, late) = self.holes.back(hz, rate);
        let wall = 1.0 - (1.0 - KEEP) * (1.0 + 0.4 * above) * (300.0 / hz).max(0.1).powf(0.3);
        self.keep = (wall / size.max(0.5)).min(0.99);
        let back = self.keep * size;
        let x = cup * warped - mass / warped;
        let ask = x * (1.0 + back * back) / (2.0 * back * (1.0 + x * x).sqrt());
        let angle = ask.max(-1.0).min(1.0).asin() + x.atan();
        let turn = TAU * hz / rate;
        let mut way = PI - late - angle + TAU * (self.guess + self.off);
        while way < 1.6 * turn {
            way += TAU;
        }
        let way = (way / turn - 1.0).min(self.line.max_delay() - 2.0);
        if leap {
            self.gave = self.gives;
            self.finger(rate / was, way);
            self.pass.aim(0.0, each, true);
            self.passing = true;
            self.clean = self.turn;
            (self.since, self.good) = (0.0, 0);
        } else {
            self.way.aim(way, each, jump);
        }
        if self.passing {
            if self.pass.value > 0.999 {
                self.passing = false;
            } else {
                let step = 1.0 / (slur * LOOKS).max(1.0);
                self.pass
                    .aim((self.pass.value + step).min(1.0), each, false);
            }
        }
        let new = if self.passing { self.pass.value } else { 1.0 };
        self.gives = self.gave + new * (gives - self.gave);

        // The mouth helps where the tube holds the note less than the reed needs.
        let gives = (1.0 + 2.0 * back * angle.cos() + back * back) / (1.0 - back * back);
        // (More so in a tube that is neither cylinder nor cone: its resonances fit no note.)
        let odd = 1.0 + 6.0 * hold * (1.0 - hold);
        self.mouth = (HOLD * odd / gives - 1.0).max(0.0);
        let gives = gives * (1.0 + self.mouth);

        self.duct = if tube.double { 0.45 } else { 0.05 };
        let stiff = 600.0 * exp2(2.6 * tube.strength);
        let stiff = stiff.max(2.4 * hz).min(0.4 * rate);
        self.reed.set(stiff, 1.0, rate);
        let calm = (1.0 - breath).max(0.0);
        self.lay = LAY + 0.7 * calm * calm * (1.2 - 0.8 * tube.strength);

        // Where it speaks: the slit must give more at the pitch than the tube loses. (With a
        // stiff reed and a hard lay that is Kergomard's threshold, a third of what shuts it.)
        let q = 1.0 / (slit * gives);
        let x = hz / stiff;
        // The reed lags behind the pressure, and it is asked one frame late: where a frame is
        // a good part of a cycle its next step is guessed.
        self.ahead = smooth((turn - 0.25) * 1.6);
        let (sin, cos) = (sin_cycle(hz / rate), sin_cycle(hz / rate + 0.25));
        let (re, im) = (1.0 - x * x, x);
        let one = 1.0 / (re * re + im * im);
        let (re, im) = (one * (re * cos - im * sin), -one * (re * sin + im * cos));
        let grow = (1.0 + self.ahead * (1.0 - cos), self.ahead * sin);
        let lead = (re * grow.0 - im * grow.1).max(0.2);
        let mut s = (q + (q * q + 3.0).sqrt()) * (1.0 / 3.0);
        for _ in 0..3 {
            let open = 1.0 - s * s;
            let round = (open * open + self.lay * self.lay).sqrt();
            let steep = lead * (1.0 + open / round);
            let next = (q + (q * q + 0.5 * steep * (open + round)).sqrt()) / steep.max(0.1);
            s = 0.4 * s + 0.6 * next;
        }
        let speaks = (s * s + MARGIN + 0.1 * self.duct * slit).min(0.8);
        let blown = |breath: f32| {
            let pressure = speaks + (FULL - speaks) * breath * (0.45 + 0.55 * breath);
            before_the_duct(pressure, slit, self.duct)
        };
        let (pressure, steady) = (blown(breath), blown(now.steady));
        // It gives no more than it needs to: after a leap down the old wave is far too large.
        let size = (self.turn[0] * self.turn[0] + self.turn[1] * self.turn[1]).sqrt();
        let most = (0.8 + 0.25 / share) * pressure;
        self.holding = (self.mouth * size / most).max(1.0).recip() * self.mouth;
        if jump {
            self.pressure = Ramp::default();
        }
        self.pressure.aim(pressure, each, false);
        self.slit.aim(slit * now.open, each, jump);
        self.air.aim(now.air, each, jump);
        // A loud wave is steeper by the time it leaves.
        let edge = 0.3 * exp2(4.0 * tube.facing + 3.4 * (breath - 0.75));
        self.edge.aim(edge, each, jump);
        let top = (TOP * exp2(1.5 * breath) / rate).min(0.45);
        self.top_c = 1.0 - exp2(-TAU * std::f32::consts::LOG2_E * top);

        // The part that moves at the pitch is found with one pole that turns.
        let radius = 1.0 - turn * (1.0 / 6.0);
        self.round = [
            radius * sin_cycle(hz / rate + 0.25),
            radius * sin_cycle(hz / rate),
        ];
        self.pull = 2.0 * (1.0 - radius);

        if jump && !now.driven {
            let part = share + (0.5 - share) * (1.0 - hold);
            let part = part.max(0.2);
            self.spark(SPARK * steady / part, way, part);
        }
    }

    /// Puts the wave a reed makes into the tube: shut for `part` of a cycle, else open, with
    /// round corners. It comes out of nothing at both ends, for nothing is what the reed and
    /// the holes did before.
    fn spark(&mut self, size: f32, way: f32, part: f32) {
        let n = way as usize + 4;
        let step = self.hz / self.rate;
        let round = |x: f32| smooth(x * (1.0 / ROUND));
        for i in 0..n {
            let at = (i as f32 - n as f32) * step;
            let at = at - at.floor();
            let shut = round(at) * round(part + ROUND - at);
            let end = round(i.min(n - i) as f32 * step);
            self.line.write(size * end * (part - shut));
        }
    }

    /// Fingers open or close holes: the wave that is in the tube goes on in one that is `way`
    /// long. The old one is kept for a moment, a hole does not open at once.
    fn finger(&mut self, cycle: f32, way: f32) {
        let n = (cycle as usize + 3).min(self.past.len());
        self.cycle = cycle.min((n - 3) as f32);
        for (i, x) in self.past[..n].iter_mut().enumerate() {
            *x = self.line.tap(n - 1 - i);
        }
        // Where the far end is in that: `way` before the latest frame.
        self.at = (n - 1) as f32 - self.way.value;
        while self.at < 1.0 {
            self.at += self.cycle;
        }
        // Breath that changes, or growls, leaves the cycle with ends that do not meet. The older
        // one is bent to the later one, but nothing of what is still to be heard first.
        let end = self.cycle + 1.0;
        let k = end as usize;
        let gap = self.past[k] + (end - k as f32) * (self.past[k + 1] - self.past[k]);
        let gap = gap - self.past[1];
        let first = self.at;
        for (i, x) in self.past[..n].iter_mut().enumerate() {
            let left = (first - i as f32) / (first - 1.0).max(4.0);
            *x += gap * left.max(0.0).min(1.0);
        }
        let by = self.cycle * self.hz / self.rate;
        let new = ((way + 3.0).max(1.0 / by) as usize).min(self.line.max_delay() as usize);
        for i in (0..new).rev() {
            let mut at = (n - 1) as f32 - i as f32 * by;
            while at < 0.0 {
                at += self.cycle;
            }
            let k = (at as usize).min(n - 2);
            let part = at - k as f32;
            self.line
                .write(self.past[k] + part * (self.past[k + 1] - self.past[k]));
        }
        self.way.aim(way, 0.0, true);
    }

    /// The next frames, at most to the end of the tick: what is heard, added to `out`.
    /// `flow` is blown in by something else than the reed, if there is any.
    pub fn play(&mut self, out: &mut [f32], flow: Option<&[f32]>) {
        match (flow, self.passing) {
            (None, false) => self.run::<false, false>(out, &[]),
            (None, true) => self.run::<false, true>(out, &[]),
            (Some(flow), false) => self.run::<true, false>(out, flow),
            (Some(flow), true) => self.run::<true, true>(out, flow),
        }
        // Whatever was done to it, a wave that has run away is not left in the tube.
        let holds = self.held[0] + self.held[1] + self.drop + self.top + self.turn[0];
        if !holds.is_finite() || holds.abs() > 1e6 {
            self.clear();
            self.thin = 0.5;
            out.fill(0.0);
        }
    }

    #[inline(always)]
    fn run<const DRIVEN: bool, const PASSING: bool>(&mut self, out: &mut [f32], flow: &[f32]) {
        let (keep, lay, duct) = (self.keep, self.lay * self.lay, self.duct);
        let each = self.hz / self.rate;
        let (fall, top_c, mut edge) = (self.fall, self.top_c, self.edge);
        let last = (self.cycle + 1.0).min((self.past.len() - 2) as f32);
        // What the next frame needs of this one goes from hand to hand, not through memory.
        let (mut holes, mut reed, mut top) = (self.holes, self.reed, self.top);
        let ([mut mass_holds, mut cup_holds], mut drop) = (self.held, self.drop);
        let ([mut re, mut im], [mut re2, mut im2]) = (self.turn, self.clean);
        let ([cos, sin], pull, holding) = (self.round, self.pull, self.holding);
        let (ahead, [quick, slow]) = (self.ahead, self.windy);
        let mut low = reed.before();
        let mut ready = 1.0 - low - ahead * (low - self.bent);
        let at_once = (1.0 + ahead) * reed.now();
        let mut thin = self.thin;
        let mut broad = 0.5 / thin;
        for (i, out) in out.iter_mut().enumerate() {
            let way = self.way.next();
            let far = self.line.linear(way);
            let (back, mut heard) = holes.run(far);
            if PASSING {
                let k = self.at as usize;
                let old = self.past[k] + (self.at - k as f32) * (self.past[k + 1] - self.past[k]);
                self.at += 1.0;
                if self.at >= last {
                    self.at -= self.cycle;
                }
                let (_, old) = self.leaving.run(old);
                let new = self.pass.next();
                heard = new * (1.5 - 0.5 * new) * heard + (1.0 - new) * (1.0 + 0.5 * new) * old;
            }
            let back = -keep * back;
            top += top_c * (heard - top);
            *out += top + edge.next() * (heard - top);

            // The mouthpiece: three ways in, one pressure.
            let (mass, cup) = (self.mass.next(), self.cup.next());
            let res = self.meet.next();
            let from = res * (2.0 * back - mass_holds) + cup * cup_holds;
            let slit = self.slit.next();
            let pressure = self.pressure.next();
            let hiss = self.rng.bipolar();
            self.hiss[0] += quick * (hiss - self.hiss[0]);
            self.hiss[1] += slow * (self.hiss[0] - self.hiss[1]);
            let hiss = self.hiss[0] - self.hiss[1];
            let clap = self.knock * hiss;
            self.knock *= fall;
            let hiss = 1.0 + self.air.next() * hiss;
            let u = if DRIVEN {
                // The slot of a free reed stands open, and lets some of the wave back out.
                (flow[i] - 0.6 * from) / (1.0 + 0.6 * res)
            } else {
                let open = ready - at_once * drop;
                let open = 0.5 * (open + (open * open + lay).sqrt());
                let over = pressure - from - holding * re;
                // Half of one over what the duct makes of it changes little from frame to frame.
                let zy = slit * open;
                let (wide, g) = (1.0 + duct * zy * zy, res * zy);
                let s = ((g * g + 4.0 * broad * over.abs()).sqrt() - g) * thin;
                (broad, thin) = (wide, 0.5 / wide);
                // The reed follows what was over it.
                let bent = low + reed.now() * drop;
                reed.take(drop, bent);
                drop = (s * s).copysign(over);
                low = reed.before();
                ready = 1.0 - low - ahead * (low - bent);
                self.bent = bent;
                (zy * s).copysign(over) * hiss
            };
            let p = from + res * (u + clap);
            mass_holds += 2.0 * mass * p;
            cup_holds = 2.0 * p - cup_holds;
            self.line.write(p - back);

            // What moves at the pitch, and when it goes up through nothing.
            (re, im) = (cos * re - sin * im + pull * p, sin * re + cos * im);
            let was = re2;
            (re2, im2) = (cos * re2 - sin * im2 + pull * re, sin * re2 + cos * im2);
            self.since += each;
            if was < 0.0 && re2 >= 0.0 {
                self.listen(re2 / (re2 - was) * each);
            }
        }
        (self.holes, self.reed, self.top, self.thin) = (holes, reed, top, thin);
        self.edge = edge;
        (self.held, self.drop) = ([mass_holds, cup_holds], drop);
        (self.turn, self.clean) = ([re, im], [re2, im2]);
    }

    /// A cycle has ended, `part` of a cycle ago: was it as long as it should be?
    fn listen(&mut self, part: f32) {
        let off = self.since - part - 1.0;
        if off.abs() < 0.12 {
            self.good += 1;
            if self.good > 2 && !self.passing && !self.driven {
                self.off = (self.off - 0.08 * off).max(-0.15).min(0.15);
            }
        } else {
            self.good = 0;
        }
        self.since = part;
    }
}

/// 0 below 0, 1 above 1, and no corner between.
pub fn smooth(x: f32) -> f32 {
    let x = x.max(0.0).min(1.0);
    x * x * (3.0 - 2.0 * x)
}
