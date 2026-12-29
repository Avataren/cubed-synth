//! A voice over many cycles at once.
//!
//! What a voice puts out is worked out cycle by cycle in `voice.rs`. Mostly, though, nothing happens
//! from one cycle to the next but that the accumulator goes on by the same number: the envelope steps
//! every 9 to 31251 cycles, the noise shifts once in 16 at most, and an oscillator reaches another
//! only where its top bit changes. In between, the sum over the cycles of an output sample is a sum
//! of whole numbers, four at a time, times one amplitude. The cycles in which something does happen
//! are left to `voice.rs`, so there is one description of them.
//!
//! The registers and counters are the same afterwards, to the bit. The sums are the same but for the
//! last digits of an `f64`: here 20 whole numbers are added and rounded once, there each is.

use super::super::envelope::NEVER;
use super::super::waveform::{combined_table, GATE, NOISE, PULSE, RING, SAW, TEST, TRI};
use super::super::{SidModel, ACC_MASK};
use super::{Voice, LEVEL_AMP, MSB, NOISE_CLOCK_BIT, WAVE0_FADE_CYCLES_6581};

/// The most cycles whose powers are kept (an output sample has 20 or 21 at 48 kHz).
const POWERS: usize = 24;

/// The 6581's lag behind a rising envelope over several cycles: what is left of the way after `n` of
/// them, and those parts added up.
#[derive(Debug, Clone)]
pub(crate) struct Lag {
    left: [f64; POWERS + 1],
    sum: [f64; POWERS + 1],
}

impl Lag {
    pub(crate) fn new(alpha: f64) -> Lag {
        let (mut left, mut sum) = ([1.0; POWERS + 1], [0.0; POWERS + 1]);
        for n in 1..=POWERS {
            left[n] = left[n - 1] * (1.0 - alpha);
            sum[n] = sum[n - 1] + left[n];
        }
        Lag { left, sum }
    }
}

/// Where in a row of output samples a cycle falls: the sample, and how many of its cycles are still
/// to come.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub(crate) sample: usize,
    pub(crate) left: u32,
}

impl Place {
    pub(crate) fn first(cycles: &[u32]) -> Place {
        let left = cycles.first().copied().unwrap_or(NEVER);
        let mut place = Place { sample: 0, left };
        place.go_on(cycles);
        place
    }

    /// On to a sample that has cycles left. (Behind the last there is room for any number.)
    #[inline(always)]
    fn go_on(&mut self, cycles: &[u32]) {
        while self.left == 0 {
            self.sample += 1;
            self.left = cycles.get(self.sample).copied().unwrap_or(NEVER);
        }
    }

    /// `n` cycles on, told for each sample how many of them it has.
    #[inline(always)]
    fn walk(&mut self, cycles: &[u32], mut n: u32, mut each: impl FnMut(usize, u32)) {
        while n > 0 {
            let now = n.min(self.left);
            each(self.sample, now);
            n -= now;
            self.left -= now;
            self.go_on(cycles);
        }
    }

    pub(crate) fn skip(&mut self, cycles: &[u32], n: u32) {
        self.walk(cycles, n, |_, _| {});
    }
}

/// The output samples a voice is heard in: each one's cycles, where the stretch begins, and what the
/// voice adds to each.
pub(crate) struct Heard<'a> {
    pub(crate) cycles: &'a [u32],
    pub(crate) place: Place,
    pub(crate) sums: &'a mut [f64],
}

/// A waveform as a function of the accumulator, all else standing still.
trait Shape: Copy {
    /// Four values at once, of accumulators within 24 bits.
    fn four(self, acc: [u32; 4]) -> [u32; 4];

    /// The values over the `n` cycles after `acc`, added up.
    #[inline(always)]
    fn total(self, acc: u32, step: u32, n: u32) -> u32 {
        let mut sums = [0u32; 4];
        let mut at = lanes(acc, step);
        for _ in 0..n / 4 {
            let values = self.four(at.map(|a| a & ACC_MASK));
            for l in 0..4 {
                sums[l] += values[l];
                at[l] = at[l].wrapping_add(4 * step);
            }
        }
        let rest = n % 4;
        if rest > 0 {
            let values = self.four(at.map(|a| a & ACC_MASK));
            for l in 0..rest as usize {
                sums[l] += values[l];
            }
        }
        sums.iter().sum()
    }

    /// The same with each cycle times what is left of the lag then; `n` is at most [`POWERS`].
    #[inline(always)]
    fn lagged(self, acc: u32, step: u32, n: u32, lag: &Lag) -> f64 {
        let mut sums = [0.0f64; 4];
        let mut at = lanes(acc, step);
        let (fours, rest) = lag.left[1..=n as usize].as_chunks::<4>();
        for left in fours {
            let values = self.four(at.map(|a| a & ACC_MASK));
            for l in 0..4 {
                sums[l] += values[l] as i32 as f64 * left[l];
                at[l] = at[l].wrapping_add(4 * step);
            }
        }
        let values = self.four(at.map(|a| a & ACC_MASK));
        for l in 0..rest.len() {
            sums[l] += values[l] as i32 as f64 * rest[l];
        }
        (sums[0] + sums[1]) + (sums[2] + sums[3])
    }
}

#[inline(always)]
fn lanes(acc: u32, step: u32) -> [u32; 4] {
    [acc + step, acc + 2 * step, acc + 3 * step, acc + 4 * step]
}

/// One value all along: noise between two shifts, a held one, all that TEST holds.
#[derive(Clone, Copy)]
struct Flat(u32);

impl Shape for Flat {
    #[inline(always)]
    fn four(self, _: [u32; 4]) -> [u32; 4] {
        [self.0; 4]
    }
    #[inline(always)]
    fn total(self, _: u32, _: u32, n: u32) -> u32 {
        self.0 * n
    }
    #[inline(always)]
    fn lagged(self, _: u32, _: u32, n: u32, lag: &Lag) -> f64 {
        self.0 as f64 * lag.sum[n as usize]
    }
}

#[derive(Clone, Copy)]
struct Saw;

impl Shape for Saw {
    #[inline(always)]
    fn four(self, acc: [u32; 4]) -> [u32; 4] {
        acc.map(|a| a >> 12)
    }
}

/// The triangle, folded where its top bit says so, turned over by the ring source's: all ones, or 0.
#[derive(Clone, Copy)]
struct Triangle {
    turned: u32,
}

impl Shape for Triangle {
    #[inline(always)]
    fn four(self, acc: [u32; 4]) -> [u32; 4] {
        // (The top bit spread over a whole word.)
        acc.map(|a| {
            let fold = (((a << 8) as i32) >> 31) as u32;
            ((a ^ fold ^ self.turned) >> 11) & 0xFFE
        })
    }
}

/// High from this accumulator on.
#[derive(Clone, Copy)]
struct Pulse(u32);

impl Shape for Pulse {
    #[inline(always)]
    fn four(self, acc: [u32; 4]) -> [u32; 4] {
        acc.map(|a| if a as i32 >= self.0 as i32 { 0xFFF } else { 0 })
    }

    #[inline(always)]
    fn total(self, acc: u32, step: u32, n: u32) -> u32 {
        // Most samples have no edge in them.
        let (first, last) = (acc + step, acc + n * step);
        if last <= ACC_MASK && (first >= self.0) == (last >= self.0) {
            return if first >= self.0 { 0xFFF * n } else { 0 };
        }
        let mut sums = [0u32; 4];
        let mut at = lanes(acc, step);
        for from in (0..n).step_by(4) {
            let values = self.four(at.map(|a| a & ACC_MASK));
            for l in 0..4 {
                sums[l] += values[l] & (((from + l as u32) < n) as u32).wrapping_neg();
                at[l] = at[l].wrapping_add(4 * step);
            }
        }
        sums.iter().sum()
    }
}

/// Several at once: their AND, through the chip's table.
#[derive(Clone, Copy)]
struct Combined<'a> {
    triangle: Option<Triangle>,
    saw: bool,
    pulse: Option<Pulse>,
    noise: u32,
    table: Option<&'a [u16; 4096]>,
}

impl Shape for Combined<'_> {
    #[inline(always)]
    fn four(self, acc: [u32; 4]) -> [u32; 4] {
        let mut out = [self.noise; 4];
        let mut and = |values: [u32; 4]| {
            for l in 0..4 {
                out[l] &= values[l];
            }
        };
        if let Some(triangle) = self.triangle {
            and(triangle.four(acc));
        }
        if self.saw {
            and(Saw.four(acc));
        }
        if let Some(pulse) = self.pulse {
            and(pulse.four(acc));
        }
        match self.table {
            Some(table) => out.map(|a| table[(a & 0xFFF) as usize] as u32),
            None => out,
        }
    }
}

impl Voice {
    /// Its envelope closed, as after a long rest.
    pub(crate) fn quench(&mut self) {
        self.env.quench();
        self.control &= !GATE;
        self.amp = 0.0;
    }

    /// Closes an envelope that stands at 0 with its gate down.
    pub(crate) fn close_unstruck(&mut self) {
        if self.env.level() == 0 && self.control & GATE == 0 {
            self.env.quench();
        }
    }

    pub(crate) fn set_phase(&mut self, phase: u32) {
        self.acc = phase & ACC_MASK;
    }

    /// Whether the envelope is at 0 and stays there until the gate opens.
    pub(crate) fn is_closed(&self) -> bool {
        self.env.level() == 0 && self.env.rests()
    }

    /// `n` cycles in which no register is written and no other oscillator reaches this one: it is
    /// not reset by its source, and the source's accumulator keeps its top bit, as in `source_acc`.
    /// (And TEST has held the accumulator for a cycle, if it is set.)
    pub(crate) fn run(&mut self, n: u32, source_acc: u32, lag: &Lag, mut heard: Option<Heard>) {
        if self.env.rests() && self.env.level() == 0 {
            // (What it adds is 0, and stays so.)
            heard = None;
            if self.model == SidModel::Sid6581 {
                self.amp = 0.0;
            }
        }
        let mut left = n;
        while left > 0 {
            let still = left.min(self.until_event() - 1);
            if still > 0 {
                self.still(still, source_acc, lag, heard.as_mut());
                left -= still;
            }
            if left > 0 {
                self.clock_accumulator();
                self.finish_cycle(source_acc);
                if let Some(heard) = &mut heard {
                    let out = self.output();
                    let sums = &mut heard.sums;
                    heard.place.walk(heard.cycles, 1, |k, _| sums[k] += out);
                }
                left -= 1;
            }
        }
    }

    /// Cycles from now to the next one in which more happens than that the accumulator goes on.
    #[inline]
    fn until_event(&self) -> u32 {
        let mut until = self.env.until_change();
        if self.control & NOISE != 0 && self.control & TEST == 0 {
            until = until.min(self.until_shift());
        }
        let floats = self.control & 0xF0 == 0 && self.model == SidModel::Sid6581;
        if floats && self.wave0_age < WAVE0_FADE_CYCLES_6581 {
            until = until.min(WAVE0_FADE_CYCLES_6581 - self.wave0_age);
        }
        until
    }

    /// Cycles from now to the next one in which the noise shifts.
    #[inline]
    fn until_shift(&self) -> u32 {
        if self.freq == 0 {
            return NEVER;
        }
        // (The bit rises half a turn of the bits below it from where it falls.)
        let past = (self.acc + NOISE_CLOCK_BIT) & (2 * NOISE_CLOCK_BIT - 1);
        (2 * NOISE_CLOCK_BIT - past).div_ceil(self.freq as u32)
    }

    /// Cycles from now to the next one in which the top bit of the accumulator rises, or, with
    /// `falls`, changes. (No other oscillator resets it before.)
    #[inline]
    pub(crate) fn until_msb(&self, falls: bool) -> u32 {
        if self.freq == 0 || self.control & TEST != 0 {
            return NEVER;
        }
        let to = match (self.acc < MSB, falls) {
            (true, _) => MSB,
            (false, true) => 2 * MSB,
            (false, false) => 3 * MSB,
        };
        (to - self.acc).div_ceil(self.freq as u32)
    }

    /// Whether TEST is set and the accumulator does not stand at 0 yet.
    #[inline]
    pub(crate) fn is_falling_to_test(&self) -> bool {
        self.control & TEST != 0 && self.acc != 0
    }

    /// `n` cycles in which nothing happens but that the accumulator goes on.
    #[inline]
    fn still(&mut self, n: u32, source_acc: u32, lag: &Lag, heard: Option<&mut Heard>) {
        self.env.pass(n);
        let test = self.control & TEST != 0;
        let step = if test { 0 } else { self.freq as u32 };
        if test {
            self.noise.test_reset();
        }
        let turned = if self.control & RING != 0 && source_acc & MSB == 0 {
            0x7F_FFFF
        } else {
            0
        };
        let target = LEVEL_AMP[self.env.level() as usize];
        match heard {
            Some(heard) => {
                let triangle = Triangle { turned };
                let pulse = Pulse((self.pw as u32) << 12);
                match self.control & 0xF0 {
                    0 => self.add(Flat(self.wave as u32), step, n, target, lag, heard),
                    _ if test => {
                        let w = self.select(source_acc).unwrap_or(0);
                        self.add(Flat(w as u32), step, n, target, lag, heard);
                    }
                    TRI => self.add(triangle, step, n, target, lag, heard),
                    SAW => self.add(Saw, step, n, target, lag, heard),
                    PULSE => self.add(pulse, step, n, target, lag, heard),
                    NOISE => {
                        let w = self.noise.output();
                        self.add(Flat(w as u32), step, n, target, lag, heard);
                    }
                    several => {
                        let shape = Combined {
                            triangle: (several & TRI != 0).then_some(triangle),
                            saw: several & SAW != 0,
                            pulse: (several & PULSE != 0).then_some(pulse),
                            noise: if several & NOISE != 0 {
                                self.noise.output() as u32
                            } else {
                                0xFFF
                            },
                            table: combined_table(self.model, several),
                        };
                        self.add(shape, step, n, target, lag, heard);
                    }
                }
            }
            None => self.rise(n, target, lag),
        }

        // The noise goes on whether it is selected or not.
        let to = self.acc + step * n;
        if self.control & NOISE == 0 && !test {
            let rises = |acc: u32| (acc + NOISE_CLOCK_BIT) / (2 * NOISE_CLOCK_BIT);
            for _ in rises(self.acc)..rises(to) {
                self.noise.shift();
            }
        }
        self.acc = to & ACC_MASK;
        match self.select(source_acc) {
            Some(w) => {
                self.wave = w;
                self.wave0_age = 0;
            }
            None if self.model == SidModel::Sid6581 => {
                self.wave0_age = (self.wave0_age + n).min(WAVE0_FADE_CYCLES_6581);
            }
            None => {}
        }
    }

    /// The amplitude of the cycles to come if it stays the same: the level, or, where the last step
    /// of an `f64` on the way up to it is too small to be made, what it has come to. None while it
    /// is on its way.
    #[inline]
    fn steady(&mut self, target: f64) -> Option<f64> {
        if self.model == SidModel::Sid8580 {
            return Some(target);
        }
        if target <= self.amp {
            self.amp = target;
        } else if self.amp + (target - self.amp) * self.lag_alpha > self.amp {
            return None;
        }
        Some(self.amp)
    }

    /// The amplitude after `n` cycles of a stretch in which nobody hears it.
    fn rise(&mut self, n: u32, target: f64, lag: &Lag) {
        if self.steady(target).is_none() {
            let mut behind = target - self.amp;
            for _ in 0..n / POWERS as u32 {
                behind *= lag.left[POWERS];
            }
            self.amp = target - behind * lag.left[n as usize % POWERS];
        }
    }

    /// Adds the stretch to the samples it falls into.
    #[inline(always)]
    fn add(
        &mut self,
        shape: impl Shape,
        step: u32,
        n: u32,
        target: f64,
        lag: &Lag,
        heard: &mut Heard,
    ) {
        let offset = match self.model {
            SidModel::Sid8580 => -1.0,
            SidModel::Sid6581 => self.dc - 1.0,
        };
        let mut acc = self.acc;
        let sums = &mut *heard.sums;
        if let Some(amp) = self.steady(target) {
            heard.place.walk(heard.cycles, n, |k, n| {
                let total = shape.total(acc, step, n);
                acc = (acc + n * step) & ACC_MASK;
                sums[k] += (total as i32 as f64 * (1.0 / 2048.0) + offset * n as i32 as f64) * amp;
            });
            return;
        }
        // Each cycle has an amplitude of its own: the level, less what is left of the lag.
        let mut behind = target - self.amp;
        heard.place.walk(heard.cycles, n, |k, n| {
            let mut left = n;
            while left > 0 {
                let n = left.min(POWERS as u32);
                let total = shape.total(acc, step, n) as i32 as f64;
                let lagged = shape.lagged(acc, step, n, lag);
                acc = (acc + n * step) & ACC_MASK;
                sums[k] += (total * (1.0 / 2048.0) + offset * n as i32 as f64) * target
                    - (lagged * (1.0 / 2048.0) + offset * lag.sum[n as usize]) * behind;
                behind *= lag.left[n as usize];
                left -= n;
            }
        });
        self.amp = target - behind;
    }
}
