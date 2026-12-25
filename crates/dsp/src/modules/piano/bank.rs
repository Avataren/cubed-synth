//! Many decaying sines at once, and what strikes them.

use cubed_simd::f32x4;

use super::super::kit::{self, sin_cycle, Rng};

/// Modes of a chunk, which run together and end together.
pub const WIDE: usize = 16;
/// Lanes of a vector. Which one a mode is in is its place on the stage.
pub const LANES: usize = 4;
const FOURS: usize = WIDE / LANES;
/// The most chunks a note has.
pub const CHUNKS: usize = 26;
/// The most frames between two looks at the controls.
pub const GRID: usize = 64;
/// What the chunks are added up in: the strings' low partials, their high ones, the
/// soundboard.
pub const LOW: usize = 0;
pub const HIGH: usize = 1;
pub const BOARD: usize = 2;
pub const BUSES: usize = 3;

/// Below this swing a chunk has ended (some 90 dB under a full note).
const SILENT: f32 = 1e-5;

pub type Lanes = f32x4;
pub type Sums = [[Lanes; GRID]; BUSES];

/// Sixteen modes. Each is a place and a speed: the speed is pulled back by the place and
/// both lose a little every frame, which needs half the multiplications a turning vector
/// does and is as exact at 27 Hz.
#[derive(Clone, Copy)]
pub struct Chunk {
    pub bus: usize,
    pub live: bool,
    place: [f32; WIDE],
    speed: [f32; WIDE],
    /// What a frame leaves of the speed, and the pull.
    keep: [f32; WIDE],
    pull: [f32; WIDE],
    /// How far a push of 1 moves the speed.
    push: [f32; WIDE],
    /// How much of the speed, which is a quarter of a swing ahead, goes to the sides.
    aside: [f32; WIDE],
    /// The modes as they were struck: Hz, loss of amplitude in 1/s, what the damper takes.
    pub hz: [f32; WIDE],
    pub loss: [f32; WIDE],
    pub felt: [f32; WIDE],
}

impl Chunk {
    pub const EMPTY: Chunk = Chunk {
        bus: 0,
        live: false,
        place: [0.0; WIDE],
        speed: [0.0; WIDE],
        keep: [0.0; WIDE],
        pull: [0.0; WIDE],
        push: [0.0; WIDE],
        aside: [0.0; WIDE],
        hz: [100.0; WIDE],
        loss: [10.0; WIDE],
        felt: [0.0; WIDE],
    };

    pub fn silence(&mut self) {
        self.live = false;
        self.place = [0.0; WIDE];
        self.speed = [0.0; WIDE];
    }

    /// A mode for the next strike: `level` is how wide it will swing.
    pub fn mode(&mut self, i: usize, hz: f32, loss: f32, felt: f32, push: f32) {
        self.hz[i] = hz;
        self.loss[i] = loss;
        self.felt[i] = felt;
        self.push[i] = push;
    }

    /// Changes how far a push moves a mode.
    pub fn scale(&mut self, i: usize, by: f32) {
        self.push[i] *= by;
    }

    /// Sets how wide a mode is: with 1 it is a quarter of a swing apart in the two ears.
    pub fn widen(&mut self, i: usize, by: f32, per_frame: f32) {
        let half = sin_cycle(0.5 * (self.hz[i] * per_frame).min(0.48));
        self.aside[i] = by / (2.0 * half).max(1e-4);
    }

    pub fn no_mode(&mut self, i: usize) {
        self.mode(i, 100.0, 100.0, 0.0, 0.0);
    }

    /// Tunes the modes: their pitch times `bend`, the damper on by `damped` (0 to 1).
    pub fn tune(&mut self, bend: f32, damped: f32, per_frame: f32) {
        for i in 0..WIDE {
            let half = sin_cycle(0.5 * (self.hz[i] * bend * per_frame).min(0.48));
            let x = (self.loss[i] + damped * self.felt[i]) * per_frame;
            // exp(-x), never negative.
            let left = 1.0 / (1.0 + x * (1.0 + x * (0.5 + x * (1.0 / 6.0))));
            let lost = 1.0 - left;
            self.keep[i] = left * left;
            let pull = lost * lost + 4.0 * left * half * half;
            // A string that is bent swings as wide as before.
            if self.speed[i] != 0.0 {
                self.speed[i] *= (pull / self.pull[i].max(1e-12)).sqrt();
            }
            self.pull[i] = pull;
        }
    }

    /// Whether anything is left to hear; puts the chunk to rest if not.
    pub fn settle(&mut self) {
        let mut most = 0.0f32;
        for i in 0..WIDE {
            let swing = self.place[i] * self.place[i]
                + self.speed[i] * self.speed[i] / self.pull[i].max(1e-9);
            most = most.max(swing);
        }
        let sounds = most > SILENT * SILENT && most < 1e6;
        if !sounds {
            self.silence();
        }
    }

    /// Runs the modes for `sums.len()` frames and adds them up, lane by lane: where they are,
    /// and what the one ear gets of them and the other lacks.
    #[inline(always)]
    fn ring<const DRIVEN: bool, const WIDENED: bool>(
        &mut self,
        drive: &[f32],
        sums: &mut [Lanes],
        apart: &mut [Lanes],
    ) {
        let load = |of: &[f32; WIDE]| -> [Lanes; FOURS] {
            std::array::from_fn(|g| Lanes::from_slice(&of[g * LANES..]))
        };
        let (keep, pull, push) = (load(&self.keep), load(&self.pull), load(&self.push));
        let aside = load(&self.aside);
        let (mut place, mut speed) = (load(&self.place), load(&self.speed));
        let apart = &mut apart[..sums.len()];
        for (i, sum) in sums.iter_mut().enumerate() {
            let p = Lanes::splat(if DRIVEN { drive[i] } else { 0.0 });
            for g in 0..FOURS {
                speed[g] = keep[g] * speed[g] - pull[g] * place[g];
                if DRIVEN {
                    speed[g] += push[g] * p;
                }
                place[g] += speed[g];
                *sum += place[g];
                if WIDENED {
                    apart[i] += aside[g] * speed[g];
                }
            }
        }
        for g in 0..FOURS {
            self.place[g * LANES..][..LANES].copy_from_slice(&place[g].to_array());
            self.speed[g * LANES..][..LANES].copy_from_slice(&speed[g].to_array());
        }
    }

    pub fn run(&mut self, drive: Option<&[f32]>, sums: &mut [Lanes], apart: &mut [Lanes]) {
        match (drive, self.bus == BOARD) {
            (Some(drive), false) => self.ring::<true, true>(&drive[..sums.len()], sums, apart),
            (Some(drive), true) => self.ring::<true, false>(&drive[..sums.len()], sums, apart),
            (None, false) => self.ring::<false, true>(&[], sums, apart),
            (None, true) => self.ring::<false, false>(&[], sums, apart),
        }
    }
}

/// A push that swells and dies away: what a hammer gives a string. Its spectrum falls by 12
/// dB an octave and has no holes.
#[derive(Clone, Copy, Default)]
pub struct Pulse {
    first: f32,
    second: f32,
    fall: f32,
    /// How much noise is in it, 0 to 1.
    rough: f32,
}

impl Pulse {
    /// Starts one that leaves out what is over `hz`, on top of what is left of the last.
    pub fn start(&mut self, hz: f32, size: f32, rough: f32, sample_rate: f32) {
        let fall = 1.0 - kit::one_pole(hz, sample_rate);
        self.fall = fall;
        self.rough = rough;
        self.first += size * (1.0 - fall) * (1.0 - fall) / fall.max(1e-6);
    }

    /// How much of a sine of so many turns a frame a push of size 1 has in it.
    pub fn response(hz: f32, turn: f32, sample_rate: f32) -> f32 {
        let fall = 1.0 - kit::one_pole(hz, sample_rate);
        let half = sin_cycle(0.5 * turn.min(0.48));
        let gone = (1.0 - fall) * (1.0 - fall);
        gone / (gone + 4.0 * fall * half * half)
    }

    pub fn lasts(&self) -> bool {
        self.first != 0.0 || self.second != 0.0
    }

    pub fn fill(&mut self, out: &mut [f32], rng: &mut Rng) {
        for o in out.iter_mut() {
            self.second = self.fall * (self.second + self.first);
            self.first *= self.fall;
            *o = self.second;
            if self.rough > 0.0 {
                *o *= 1.0 + self.rough * 3.0 * rng.bipolar();
            }
        }
    }

    /// Ends one that has died away.
    pub fn settle(&mut self) {
        if self.first.abs() + self.second.abs() < 1e-8 {
            *self = Pulse::default();
        }
    }
}

/// The air and the wood between the partials for the first tenth of a second: noise that a
/// blow leaves, another on each side.
pub struct Haze {
    /// Its own chances, so that nobody else's depend on how long it lasts.
    rng: Rng,
    size: f32,
    fall: f32,
    cut: f32,
    under: [[f32; 3]; 2],
}

impl Haze {
    pub fn new(seed: u64) -> Haze {
        Haze {
            rng: Rng::new(seed),
            size: 0.0,
            fall: 0.0,
            cut: 0.0,
            under: [[0.0; 3]; 2],
        }
    }

    /// Starts it `size` loud, dull above `hz`, 60 dB down after `seconds`.
    pub fn start(&mut self, size: f32, hz: f32, seconds: f32, sample_rate: f32) {
        // White noise is spread up to half the rate: as loud in every band at any rate.
        let even = (sample_rate / 48_000.0).sqrt();
        self.size = self.size.max(size * even);
        self.fall = 1.0 - kit::time_coef(seconds / 6.9, sample_rate);
        self.cut = kit::one_pole(hz, sample_rate);
    }

    pub fn silence(&mut self) {
        self.size = 0.0;
        self.under = [[0.0; 3]; 2];
    }

    /// Ends one that has died away.
    pub fn settle(&mut self) {
        if self.size < SILENT {
            self.silence();
        }
    }

    pub fn add(&mut self, sums: &mut [Lanes]) {
        if self.size == 0.0 {
            return;
        }
        for sum in sums {
            let [left, right] = [0, 1].map(|side| {
                let [a, b, c] = &mut self.under[side];
                *a += self.cut * (self.size * self.rng.bipolar() - *a);
                *b += self.cut * (*a - *b);
                *c += self.cut * (*b - *c);
                *c
            });
            self.size *= self.fall;
            *sum += Lanes::from_array([left, right, 0.0, 0.0]);
        }
    }
}
