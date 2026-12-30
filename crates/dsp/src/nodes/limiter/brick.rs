//! The limiter that nothing gets past.

use super::super::effect_kit::{loudest, Ramp, CHUNK};
use super::super::true_peak::{along, between};

/// Taps of the filters that look between the samples, coarsely (a filter for each quarter of a
/// sample) and finely (one for each eighth). A filter looks half its taps behind its newest
/// sample.
const COARSE: usize = 12;
const FINE: usize = 24;

/// How the brick wall looks between the samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Between {
    Nowhere,
    Coarse,
    Fine,
}

/// The brick wall: no sample of its output is over the ceiling, and if it looks between the
/// samples, what a converter draws there is not either.
///
/// The gain each sample needs is known when the sample comes in, `delay` samples
/// before it goes out. The lowest of those gains over the wait, let go slowly and
/// averaged twice, is at or below what the sample needs by the time it leaves, and it
/// gets there without a corner. So nothing passes and nothing clicks, whatever comes.
pub(super) struct Brick {
    delay: usize,
    between: Between,
    /// The gains in an average: as many as fit into the wait once a peak is known.
    half: usize,
    lines: [Vec<f32>; 2],
    at: usize,
    pub release: f32,
    /// The filters that look between the samples, and the inputs they still need.
    coarse: Places<COARSE, 3>,
    fine: Places<FINE, 7>,
    recent: [[f32; FINE - 1 + CHUNK]; 2],
    /// The falling gains of the wait: the first is the lowest.
    queue: Vec<(u32, f32)>,
    first: usize,
    queued: usize,
    time: u32,
    /// The lowest gain, let go twice.
    held: [f32; 2],
    /// The two averages, over `half` gains each (there may be room for more).
    windows: [Vec<f32>; 2],
    sums: [f64; 2],
    window_at: usize,
    /// How long every gain has been 1.
    rested: usize,
    /// The lowest gain there has been since somebody set this to 1.
    pub lowest: f32,
}

/// Filters for `COUNT` places between two samples, evenly spread.
struct Places<const TAPS: usize, const COUNT: usize> {
    taps: [[f32; TAPS]; COUNT],
    /// No sum over the taps is more than this times the loudest input.
    reach: f32,
}

impl<const TAPS: usize, const COUNT: usize> Places<TAPS, COUNT> {
    fn new() -> Self {
        let place = |i: usize| (i + 1) as f64 / (COUNT + 1) as f64;
        let taps: [[f32; TAPS]; COUNT] = std::array::from_fn(|i| between(place(i)));
        let sums = taps.iter().map(|t| t.iter().map(|h| h.abs()).sum::<f32>());
        Places {
            reach: sums.fold(1.0, f32::max),
            taps,
        }
    }

    /// Raises `peaks` to the magnitudes between the samples of `recent`: the `peaks.len()`
    /// newest at its end and those before them. (Unless all of them are under `ceiling`.)
    #[inline(always)]
    fn raise(&self, recent: &[f32], ceiling: f32, peaks: &mut [f32]) {
        let n = peaks.len();
        let window = &recent[recent.len() + 1 - n - TAPS..];
        let loudest = window.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        // Far below the ceiling nothing between the samples can reach it.
        if loudest * self.reach > ceiling {
            // A filter at a time over the whole run, which goes four abreast.
            for taps in &self.taps {
                if TAPS == COARSE {
                    Self::pairs(window, taps, peaks);
                    continue;
                }
                along(window, taps, |at, found| {
                    for (peak, x) in peaks[at..].iter_mut().zip(found) {
                        *peak = if x > peak { *x } else { *peak };
                    }
                });
            }
        }
    }

    /// As [`along`], for twelve taps, summed in the order songs were limited with so far.
    #[inline(always)]
    fn pairs(window: &[f32], taps: &[f32; TAPS], peaks: &mut [f32]) {
        let n = peaks.len();
        let x: [&[f32]; TAPS] = std::array::from_fn(|k| &window[k..k + n]);
        for (i, peak) in peaks.iter_mut().enumerate() {
            let pair = |k: usize| x[k][i] * taps[k] + x[k + 1][i] * taps[k + 1];
            let y = (pair(0) + pair(2)) + (pair(4) + pair(6)) + (pair(8) + pair(10));
            let y = y.abs();
            *peak = if y > *peak { y } else { *peak };
        }
    }
}

impl Brick {
    /// `lookahead`: how long the sound waits, in samples; at least 12.
    pub fn new(lookahead: usize) -> Self {
        let delay = lookahead.max(12);
        let between = Between::Nowhere;
        let half = Self::half(delay, between);
        Self {
            delay,
            between,
            half,
            lines: [vec![0.0; delay], vec![0.0; delay]],
            at: 0,
            release: 0.0,
            coarse: Places::new(),
            fine: Places::new(),
            recent: [[0.0; FINE - 1 + CHUNK]; 2],
            queue: vec![(0, 1.0); (delay + 2).next_power_of_two()],
            first: 0,
            queued: 0,
            time: 0,
            held: [1.0; 2],
            windows: [vec![1.0; half], vec![1.0; half]],
            sums: [half as f64; 2],
            window_at: 0,
            rested: usize::MAX,
            lowest: 1.0,
        }
    }

    /// Two averages must have come to a gain by the time its sample leaves. That is known the
    /// later, the further the filters look back. (Without filters it is no reason to be
    /// different.)
    fn half(delay: usize, between: Between) -> usize {
        let behind = match between {
            Between::Fine => FINE / 2,
            Between::Nowhere | Between::Coarse => COARSE / 2,
        };
        (delay + 2 - behind) / 2
    }

    /// How it looks between the samples. Going to or from the fine look while it limits, it
    /// may let a peak pass for the length of its wait; it does not click.
    pub fn look(&mut self, between: Between) {
        self.between = between;
        let half = Self::half(self.delay, between);
        if half != self.half {
            let last = (self.sums[1] / self.half as f64).min(1.0) as f32;
            self.half = half;
            self.windows.iter_mut().for_each(|w| w.fill(last));
            self.sums = [last as f64 * half as f64; 2];
            self.window_at = 0;
        }
    }

    /// The samples after which nothing of a sound is left in it.
    pub fn memory(&self) -> usize {
        let taps = match self.between {
            Between::Fine => FINE,
            Between::Nowhere | Between::Coarse => COARSE,
        };
        self.delay + taps
    }

    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(|line| line.fill(0.0));
        self.recent = [[0.0; FINE - 1 + CHUNK]; 2];
        self.rest();
    }

    /// Every gain 1.
    fn rest(&mut self) {
        self.queued = 0;
        self.held = [1.0; 2];
        self.windows.iter_mut().for_each(|w| w.fill(1.0));
        self.sums = [self.half as f64; 2];
        self.rested = usize::MAX;
    }

    /// Whether every gain is 1 and stays so without a louder sample.
    fn resting(&self) -> bool {
        self.rested > self.delay + 2 * self.half
    }

    /// The peak of a chunk's samples, or a bound of it that is under the ceiling.
    #[inline(always)]
    fn peaks(&mut self, io: [&[f32]; 2], ceiling: f32, peaks: &mut [f32]) {
        let n = peaks.len();
        peaks.fill(0.0);
        for (recent, x) in self.recent.iter_mut().zip(io) {
            recent[FINE - 1..FINE - 1 + n].copy_from_slice(x);
            for (peak, x) in peaks.iter_mut().zip(x) {
                *peak = peak.max(x.abs());
            }
            let window = &recent[..FINE - 1 + n];
            match self.between {
                Between::Nowhere => {}
                Between::Coarse => self.coarse.raise(window, ceiling, peaks),
                Between::Fine => self.fine.raise(window, ceiling, peaks),
            }
            recent.copy_within(n..n + FINE - 1, 0);
        }
    }

    /// The gain for the sample that leaves when one comes in that needs `gain`.
    #[inline(always)]
    fn gain(&mut self, gain: f32) -> f32 {
        // The lowest gain of the last `delay + 1` samples: one that is not below a
        // later one can never be it again.
        let mask = self.queue.len() - 1;
        while self.queued > 0 && self.queue[(self.first + self.queued - 1) & mask].1 >= gain {
            self.queued -= 1;
        }
        let expired = |(since, _): (u32, f32)| self.time.wrapping_sub(since) > self.delay as u32;
        if self.queued > 0 && expired(self.queue[self.first & mask]) {
            self.first = (self.first + 1) & mask;
            self.queued -= 1;
        }
        self.queue[(self.first + self.queued) & mask] = (self.time, gain);
        self.queued += 1;
        self.time = self.time.wrapping_add(1);
        let mut next = self.queue[self.first & mask].1;

        for held in &mut self.held {
            *held = if next < *held {
                next
            } else {
                next + (*held - next) * self.release
            };
            // It would never quite get there.
            if *held > 1.0 - 1e-6 {
                *held = 1.0;
            }
            next = *held;
        }
        self.rested = if next == 1.0 {
            self.rested.saturating_add(1)
        } else {
            0
        };
        // Sums of single-precision numbers in double precision do not drift.
        for (window, sum) in self.windows.iter_mut().zip(&mut self.sums) {
            *sum += next as f64 - window[self.window_at] as f64;
            window[self.window_at] = next;
            next = (*sum / self.half as f64) as f32;
        }
        self.window_at += 1;
        if self.window_at == self.half {
            self.window_at = 0;
        }
        next.min(1.0)
    }

    /// At most `CHUNK` samples.
    pub fn run(&mut self, left: &mut [f32], right: &mut [f32], ceiling: &mut Ramp) {
        let n = left.len();
        if loudest(left, right) >= f32::INFINITY.to_bits() {
            // What is no number would wait in the lines and come out in a later block.
            for x in left.iter_mut().chain(right.iter_mut()) {
                *x = if x.is_finite() { *x } else { 0.0 };
            }
        }
        let mut peaks = [0.0f32; CHUNK];
        let peaks = &mut peaks[..n];
        let lowest = ceiling.value().min(ceiling.target());
        self.peaks([&*left, &*right], lowest, peaks);
        let loudest = peaks.iter().fold(0.0f32, |m, p| m.max(*p));
        if self.resting() && loudest <= lowest {
            // Nothing to do but wait.
            ceiling.skip(n as u32);
            for (line, io) in self.lines.iter_mut().zip([left, right]) {
                let mut at = self.at;
                for x in io {
                    std::mem::swap(x, &mut line[at]);
                    at = if at + 1 == line.len() { 0 } else { at + 1 };
                }
            }
            self.at = (self.at + n) % self.delay;
            return;
        }
        if self.resting() {
            self.rest();
            self.rested = 0;
        }
        for i in 0..n {
            let ceiling = ceiling.next();
            let peak = peaks[i];
            // A hair more than needed, for what the averages round.
            let gain = self.gain(if peak > ceiling {
                ceiling * 0.999_99 / peak
            } else {
                1.0
            });
            self.lowest = self.lowest.min(gain);
            for (line, x) in self.lines.iter_mut().zip([&mut left[i], &mut right[i]]) {
                let out = std::mem::replace(&mut line[self.at], *x);
                *x = out * gain;
            }
            self.at = if self.at + 1 == self.delay {
                0
            } else {
                self.at + 1
            };
        }
    }

    /// Time that passes in silence, the lines being empty.
    pub fn skip(&mut self, samples: usize) {
        self.at = (self.at + samples) % self.delay;
        if !self.resting() {
            for _ in 0..samples {
                self.gain(1.0);
            }
        }
    }
}
