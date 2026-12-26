//! The sound of all players on a note as one cycle of a wave, drawn anew 187 times a second,
//! and twice as often for higher notes.
//!
//! A partial of a section is not a line but a crowd of lines a few cents apart: a sine whose
//! strength and phase drift by themselves, unlike those of every other partial. That drift is
//! slow, some ten or thirty hertz, so it is enough to look at it every few milliseconds: add
//! up where the players are in their cycles, once for each partial, and turn the partials into
//! one cycle of sound with a Fourier transform. The cycle is read at the pitch of the note
//! and passes into the next one in a straight line, which is what the drift is in between.

use std::sync::Arc;

use cubed_simd::f32x4;
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use super::body::{Bodies, Hall, Kinds, SEATS};
use super::hair::{Hair, BANDS, MIDDLE, WIDE};
use super::players::{Players, PLAYERS};
use crate::modules::kit::{exp2, sin_cycle};

/// The most partials, and the shortest and the longest cycle, in points.
pub const PARTIALS: usize = 192;
const SHORT: usize = 64;
const LONG: usize = 1024;
/// Points of a cycle for each partial, at least: a straight line between two points is a
/// good enough reading of it then.
const FINE: usize = 4;

/// Left alone, a dozen strings on one note cancel their fundamental for half a second and
/// pile it up in the next. Players who heed each other lean against it: by so much at most for
/// the first partials.
const LEAN: [f32; 4] = [1.0, 0.7, 0.4, 0.2];

/// Nepers a partial far above the corner of the string gains if that opens by an octave.
const SLOPE: f32 = 2.0 * std::f32::consts::LN_2;

/// What all voices share.
pub struct Desk {
    pub kinds: Kinds,
    hall: Hall,
    pub hair: Hair,
    /// Transforms of 64, 128 and so on points.
    turns: [Arc<dyn Fft<f32>>; 5],
    /// The logarithm of each partial's number, and one over it.
    octave: [f32; PARTIALS],
    share: [f32; PARTIALS],
}

impl Desk {
    pub fn build(sample_rate: f32) -> Desk {
        let mut planner = FftPlanner::<f32>::new();
        Desk {
            kinds: Kinds::build(),
            hall: Hall::build(),
            hair: Hair::build(sample_rate),
            turns: std::array::from_fn(|i| planner.plan_fft_inverse(SHORT << i)),
            octave: std::array::from_fn(|i| ((i + 1) as f32).log2()),
            share: std::array::from_fn(|i| 1.0 / (i + 1) as f32),
        }
    }
}

/// The sum of the lanes of each.
#[inline(always)]
fn sums([a, b, c, d]: [f32x4; 4]) -> f32x4 {
    let ((low, high), (low2, high2)) = (a.interleave(b), c.interleave(d));
    let ([a, b, c, d], [e, f, g, h]) = ((low + high).to_array(), (low2 + high2).to_array());
    f32x4::from_array([a, b, e, f]) + f32x4::from_array([c, d, g, h])
}

/// How the note is to sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour {
    /// How far the string's corner is open, in octaves.
    pub open: f32,
    /// How much of what a seat sends comes by way of the wood and the walls.
    pub wood: f32,
    /// How different the two sides are, 0 to 1.
    pub width: f32,
}

/// One cycle, left and right by turns, its first point once more at the end.
struct Cycle {
    wave: Box<[f32; ROOM]>,
    size: usize,
}

const ROOM: usize = 2 * LONG + 4;

impl Cycle {
    fn new() -> Cycle {
        Cycle {
            wave: Box::new([0.0; ROOM]),
            size: SHORT,
        }
    }

    /// The point at `place` and the one after it.
    #[inline(always)]
    fn at(&self, place: u32) -> f32x4 {
        // (The mask is the longest cycle's: it only tells the compiler that it fits.)
        let i = 2 * (place as usize & (LONG - 1));
        f32x4::from_array([
            self.wave[i],
            self.wave[i + 1],
            self.wave[i + 2],
            self.wave[i + 3],
        ])
    }
}

pub struct Wave {
    sample_rate: f32,
    pub bodies: Bodies,
    /// What each seat does to each partial: left and right, real and imaginary part.
    seats: Vec<[f32x4; 4]>,
    partials: usize,
    /// How many points the next cycle has.
    size: usize,
    /// The mean power of the first partials.
    mean: [f32; LEAN.len()],
    /// What it was all worked out for.
    hz: f32,
    colour: Colour,
    /// What makes every note as loud as the others, and as loud on the right as on the left.
    even: [f32; 2],
    /// How loud the noise of a bow is in each band.
    pub hair: [f32; BANDS],
    /// How much louder a partial is, and each band of that noise, if the corners of the strings
    /// open by an octave.
    lift: Vec<f32>,
    pub tilt: [f32; BANDS],
    from: Cycle,
    to: Cycle,
    /// The partials of the next cycle, and the cycle: left is the real part of it, right the
    /// imaginary one.
    plan: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// Where in the cycle, all of it 2^32.
    phase: u32,
}

impl Wave {
    pub fn new(sample_rate: f32, desk: &Desk) -> Wave {
        let need = |turn: &Arc<dyn Fft<f32>>| turn.get_inplace_scratch_len();
        let scratch = desk.turns.iter().map(need).max().unwrap_or(0);
        Wave {
            sample_rate,
            bodies: Bodies::new(),
            seats: vec![[f32x4::splat(0.0); 4]; PARTIALS],
            partials: 1,
            size: SHORT,
            mean: [1.0; LEAN.len()],
            hz: 0.0,
            colour: Colour {
                open: 0.0,
                wood: 0.0,
                width: 0.0,
            },
            even: [0.0; 2],
            hair: [0.0; BANDS],
            lift: vec![0.0; PARTIALS],
            tilt: [0.0; BANDS],
            from: Cycle::new(),
            to: Cycle::new(),
            plan: vec![Complex::new(0.0, 0.0); LONG],
            scratch: vec![Complex::new(0.0, 0.0); scratch],
            phase: 0,
        }
    }

    pub fn stop(&mut self) {
        for cycle in [&mut self.from, &mut self.to] {
            cycle.size = SHORT;
            cycle.wave[..2 * SHORT + 2].fill(0.0);
        }
        // The next note is another one, whatever its pitch.
        self.hz = 0.0;
    }

    /// Works out what the bodies and the hall make of each partial at `hz`, if that moved by
    /// more than nobody hears.
    #[inline(never)]
    pub fn aim(&mut self, desk: &Desk, players: usize, hz: f32, colour: Colour) {
        // (Where a few play the partials are lines, and a vibrato is heard to climb over the
        // hills; the middle of many strays by a cent or two, and nobody hears that.)
        let near = if players > 3 { 1.2e-3 } else { 1e-4 };
        let moved = (hz - self.hz).abs() > near * hz;
        let still = colour.wood == self.colour.wood && colour.width == self.colour.width;
        if !moved && still && (colour.open - self.colour.open).abs() < 0.01 {
            return;
        }
        let leaps = (hz - self.hz).abs() > 0.03 * self.hz;
        (self.hz, self.colour) = (hz, colour);
        // Up to where a section has nothing but the noise of its hair: small bodies go on for
        // longer, and so do high notes, with a few strong partials.
        let top = (4_000.0 + 3.6 * self.bodies.corner + 4.0 * hz + 2_000.0 * colour.open)
            .max(5_000.0)
            .min(17_000.0)
            .min(0.42 * self.sample_rate);
        let count = ((top / hz) as usize).clamp(1, PARTIALS);
        self.partials = count;
        let size = (FINE * count).next_power_of_two().max(SHORT).min(LONG);
        let base = hz.log2();
        let v = f32x4::splat;

        // How many of the players sit at each seat, and where that is.
        let on = |seat: usize| (players + SEATS - 1 - seat) / SEATS;
        let taken: [f32; SEATS] = std::array::from_fn(|seat| on(seat) as f32 / players as f32);
        let taken = f32x4::from_array(taken);
        let place: [f32; SEATS] = match players {
            1 => [0.0; SEATS],
            2 => [-0.5, 0.5, 0.0, 0.0],
            3 => [-0.6, 0.6, 0.0, 0.0],
            _ => [-0.85, 0.3, -0.3, 0.85],
        };
        let side = |sign: f32| {
            let near = |at: f32| sin_cycle(0.125 * (1.0 + sign * colour.width * at));
            f32x4::from_array(place.map(near))
        };
        let [near_left, near_right] = [side(-1.0), side(1.0)];
        // The straight way, the way over the wood that both sides share, and the one they do
        // not.
        let straight = v((1.0 - colour.wood * colour.wood).max(0.0).sqrt());
        let apart = 0.125 * colour.width;
        let shared = v(colour.wood * sin_cycle(0.25 - apart));
        let own = v(colour.wood * sin_cycle(apart));

        // (A short string high up takes a firm bow: its corner is sharper.)
        let reach = self.bodies.reach + 0.4 * (base - 440.0f32.log2()).max(0.0);
        let [first, now, plain] = [0.0, colour.open + reach, reach].map(|open| {
            let corner = 1.0 / (self.bodies.corner * exp2(open));
            corner * corner
        });
        // Force opens the corner and does not lift the note itself, not even one that lies
        // above it.
        let below = (1.0 + hz * hz * now) / (1.0 + hz * hz * plain);
        let points = (hz / top, 1.0 / size as f32);
        let mut loudness = [v(1e-9); 2];
        for (i, seat) in self.seats[..count].iter_mut().enumerate() {
            let number = (i + 1) as f32;
            let at = hz * number;
            let square = at * at;
            // The bridge's force on the body. The very last partials come and go softly as the
            // pitch moves, and what the straight lines take of the high ones is given back.
            let last = (8.0 * (1.0 - number * points.0) + 0.1).min(1.0).max(0.1);
            let x = number * points.1;
            let x = x * x;
            let given = 1.0 + x * (3.29 + 8.4 * x);
            let force = self.bodies.at(base + desk.octave[i]) * desk.share[i] * last;
            let round = 1.0 + square * first;
            let mild = force * round / (1.0 + square * plain);
            let closed = 1.0 / (1.0 + square * now);
            self.lift[i] = SLOPE * square * now * closed;
            let force = v(force * given * below * round * closed);

            let [a, b, c, d] = desk.hall.at(at);
            let (re, im) = (straight + shared * a, shared * b);
            let (sre, sim) = (own * c, own * d);
            let left = [near_left * (re + sre), near_left * (im + sim)];
            let right = [near_right * (re - sre), near_right * (im - sim)];
            // As an ear weighs it, which makes more of what is above 1.5 kHz.
            let weight = v(mild * mild * (1.0 + 1.5 * square / (square + 2.2e6)));
            loudness[0] += (left[0] * left[0] + left[1] * left[1]) * weight;
            loudness[1] += (right[0] * right[0] + right[1] * right[1]) * weight;
            *seat = [
                left[0] * force,
                left[1] * force,
                right[0] * force,
                right[1] * force,
            ];
        }
        // The lowest strings are the weakest: 3 dB down for each octave under a cello's F.
        let deep = (hz * (1.0 / 88.0)).min(1.0).sqrt();
        // And the highest are a few partials that a soft bow takes most of, which is made up
        // for by 2 dB.
        let deep = deep * (1.0 + 0.25 * ((hz - 800.0) * 0.002).max(0.0).min(1.0));
        let all = |x: f32x4| x.to_array().iter().sum::<f32>();
        for (even, loudness) in self.even.iter_mut().zip(loudness) {
            let goal = deep / (2.0 * all(loudness * taken)).sqrt();
            // At once for a new note, and slowly while one sways: a vibrato that climbs over a
            // resonance is heard as one.
            *even = if leaps {
                goal
            } else {
                *even + 0.05 * (goal - *even)
            };
        }
        let [left, right] = self.even.map(v);
        for seat in &mut self.seats[..count] {
            let [a, b, c, d] = *seat;
            *seat = [a * left, b * left, c * right, d * right];
        }
        for (mean, seat) in self.mean.iter_mut().zip(&self.seats) {
            let power = seat.iter().fold(v(0.0), |sum, x| sum + *x * *x) * taken;
            *mean = all(power) + 1e-12;
        }
        // The noise of the hair goes through the same bodies. How loud it is all together is
        // the bow's business, not the note's.
        let mut noise = 1e-9;
        for (band, (hz, wide)) in MIDDLE.into_iter().zip(WIDE).enumerate() {
            let square = hz * hz;
            self.tilt[band] = SLOPE * square * now / (1.0 + square * now);
            let round = (1.0 + square * first) / (1.0 + square * now);
            // (A bow hisses less where the body is dull than the string sings there: its noise
            // goes by the skin of the string, not by the bridge alone.)
            let force = self.bodies.at(hz.log2());
            let force = force * force.powf(0.3);
            noise += force * force * wide;
            self.hair[band] = force * round;
        }
        // (Less of it high up, where little of a short string lies under the hair.)
        let short = exp2(-0.6 * (hz * (1.0 / 500.0)).max(1.0).log2());
        let noise = deep * short / noise.sqrt();
        self.hair = self.hair.map(|gain| gain * noise);
        // The air over a section.
        self.hair[BANDS - 1] *= 1.5;
        self.size = size;
    }

    /// How loud the first partials are if `players` of the same loudness stand there in their
    /// cycles, where they are 1 on average.
    pub fn sum(&self, ahead: &[f32; PLAYERS], players: usize) -> f32 {
        let zero = f32x4::splat(0.0);
        let mut heard = [[zero; 2]; LEAN.len()];
        for row in 0..players.div_ceil(SEATS) {
            let of = |lane: usize| row * SEATS + lane;
            let there = |lane| (of(lane) < players) as u32 as f32;
            let turn = |quarter: f32| {
                f32x4::from_array(std::array::from_fn(|k| sin_cycle(ahead[of(k)] + quarter)))
            };
            let (cos, sin) = (turn(0.25), turn(0.0));
            let mut at = [f32x4::from_array(std::array::from_fn(there)), zero];
            for heard in &mut heard {
                at = [at[0] * cos - at[1] * sin, at[0] * sin + at[1] * cos];
                heard[0] += at[0];
                heard[1] += at[1];
            }
        }
        let all = |x: f32x4| x.to_array().iter().sum::<f32>();
        let (mut power, mut mean) = (0.0, 1e-12);
        let count = LEAN.len().min(self.partials);
        for ((seat, [re, im]), one) in self.seats[..count].iter().zip(heard).zip(self.mean) {
            for side in [0, 2] {
                let (a, b) = (seat[side], seat[side + 1]);
                power += all(re * a - im * b).powi(2) + all(re * b + im * a).powi(2);
            }
            mean += one * players as f32;
        }
        power / mean
    }

    /// Draws the cycle the sound goes to next.
    /// `heed`: how much the players lean against what cancels.
    pub fn draw(&mut self, desk: &Desk, players: &Players, heed: f32) {
        std::mem::swap(&mut self.from, &mut self.to);
        let size = self.size;
        let groups = players.playing.div_ceil(SEATS);
        match groups {
            1 => self.gather::<1>(players, size, heed),
            2 => self.gather::<2>(players, size, heed),
            3 => self.gather::<3>(players, size, heed),
            4 => self.gather::<4>(players, size, heed),
            5 => self.gather::<5>(players, size, heed),
            _ => self.gather::<{ PLAYERS / SEATS }>(players, size, heed),
        }
        let turn = &desk.turns[(size / SHORT).trailing_zeros() as usize];
        let plan = &mut self.plan[..size];
        turn.process_with_scratch(plan, &mut self.scratch);
        let wave = &mut self.to.wave;
        for (point, x) in wave.as_chunks_mut::<2>().0.iter_mut().zip(&*plan) {
            *point = [x.re, x.im];
        }
        (wave[2 * size], wave[2 * size + 1]) = (wave[0], wave[1]);
        self.to.size = size;
    }

    /// Adds up the players, `N` rows of one at each seat, for every partial.
    #[inline(never)]
    fn gather<const N: usize>(&mut self, players: &Players, size: usize, heed: f32) {
        let load = |from: &[f32; PLAYERS], row: usize| {
            f32x4::from_array(std::array::from_fn(|seat| from[row * SEATS + seat]))
        };
        let turn = |quarter: f32| {
            let all: [f32; PLAYERS] =
                std::array::from_fn(|k| sin_cycle(players.ahead[k] + quarter));
            all
        };
        let (cos, sin) = (turn(0.25), turn(0.0));
        let step: [[f32x4; 2]; N] = std::array::from_fn(|row| [load(&cos, row), load(&sin, row)]);
        // Where everybody is in the cycle of the partial, as long as he is loud.
        let mut at: [[f32x4; 2]; N] =
            std::array::from_fn(|row| [load(&players.loud, row), f32x4::splat(0.0)]);
        let level = players.loud.iter().map(|x| x * x).sum::<f32>() + 1e-12;
        let wave = &mut self.plan[..size];
        wave.fill(Complex::new(0.0, 0.0));
        let seats = self.seats[..self.partials].iter();
        for (i, (seat, lift)) in seats.zip(&self.lift).enumerate() {
            let (mut re, mut im) = (f32x4::splat(0.0), f32x4::splat(0.0));
            for (at, step) in at.iter_mut().zip(&step) {
                *at = [
                    at[0] * step[0] - at[1] * step[1],
                    at[0] * step[1] + at[1] * step[0],
                ];
                re += at[0];
                im += at[1];
            }
            // Left and right, real and imaginary part.
            let mut sum = sums([
                re * seat[0] - im * seat[1],
                re * seat[1] + im * seat[0],
                re * seat[2] - im * seat[3],
                re * seat[3] + im * seat[2],
            ]);
            if let (Some(lean), true) = (LEAN.get(i), N > 1 && heed > 0.0) {
                let power = sum.to_array().iter().map(|x| x * x).sum::<f32>();
                let short = 1.03 / (power / (self.mean[i] * level) + 0.03);
                sum *= f32x4::splat(exp2(0.5 * heed * lean * short.log2()));
            }
            let [lre, lim, rre, rim] =
                (sum * f32x4::splat(0.5 + 0.5 * players.open * lift)).to_array();
            wave[i + 1] = Complex::new(lre - rim, lim + rre);
            wave[size - 1 - i] = Complex::new(lre + rim, rre - lim);
        }
    }

    /// Reads on, `done` frames into a frame of `frames`, at the pitch `hz`; `scale` is one over
    /// the sample rate, times what the players are off the pitch, and what comes to that with
    /// each sample.
    #[inline(never)]
    pub fn play(
        &mut self,
        hz: &[f32],
        [scale, slope]: [f32; 2],
        done: usize,
        frames: usize,
        [left, right]: [&mut [f32]; 2],
    ) {
        const WHOLE: f32 = 4_294_967_296.0;
        let v = f32x4::splat;
        let part = 1.0 / frames as f32;
        let (mut way, part) = (v((done as f32 + 1.0) * part), v(part));
        let (mut scale, slope) = (scale * WHOLE, slope * WHOLE);
        let (from, to) = (&self.from, &self.to);
        let bits = |size: usize| size.trailing_zeros();
        let (one, two) = (bits(from.size), bits(to.size));
        let same = one == two;
        let mut phase = self.phase;
        let n = hz.len().min(left.len()).min(right.len());
        let (hz, left, right) = (&hz[..n], &mut left[..n], &mut right[..n]);
        // Between two points: the rest of the phase, 0 to 1.
        let rest =
            |phase: u32, bits: u32| ((phase << bits) >> 1) as i32 as f32 * (1.0 / (0.5 * WHOLE));
        let line = |x: f32x4, part: f32| {
            let [a, b, c, d] = x.to_array();
            [a + (c - a) * part, b + (d - b) * part]
        };
        for i in 0..n {
            // (Half a cycle a sample at most, which `min` makes of anything odd as well.)
            let step = (hz[i] * scale).min(0.49 * WHOLE).max(0.0);
            // SAFETY: that is under 2^31.
            phase = phase.wrapping_add(unsafe { step.to_int_unchecked::<i32>() } as u32);
            scale += slope;
            let a = from.at(phase >> (32 - one));
            let part_a = rest(phase, one);
            let [l, r] = if same {
                let b = to.at(phase >> (32 - one));
                line(a + (b - a) * way, part_a)
            } else {
                let a = line(a, part_a);
                let b = line(to.at(phase >> (32 - two)), rest(phase, two));
                let way = way.to_array()[0];
                [a[0] + (b[0] - a[0]) * way, a[1] + (b[1] - a[1]) * way]
            };
            left[i] = l;
            right[i] = r;
            way += part;
        }
        self.phase = phase;
    }
}
