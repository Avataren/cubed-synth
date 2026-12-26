//! From the chip's rate to the host's: a windowed-sinc filter that is looked up between its
//! taps. Flat to 20 kHz at 48 kHz and 70 dB down where something would fold back below that; at
//! 44.1 kHz flat to 18 kHz.

use std::sync::Arc;

use super::super::kit::Shared;
use super::laws::CHIP_RATE;
use super::voice::SEGMENT;

const TAPS: usize = 32;
/// Places between two samples for which the taps are worked out; in between they go straight.
const PLACES: usize = 128;
const ROOM: usize = TAPS + 2 * SEGMENT;

/// For every place the taps and how they change to the next.
struct Taps(Vec<[[f32; TAPS]; 2]>);

static TABLES: Shared<u32, Taps> = Shared::new();

fn taps(host: f32) -> Taps {
    /// Kaiser's window for 70 dB.
    const BETA: f64 = 6.76;
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..40 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    };
    // Half the lower of the two rates, in cycles of the chip's.
    let cut = 0.5 * (host as f64 / CHIP_RATE).min(1.0);
    let half = TAPS as f64 / 2.0;
    let row = |place: usize| -> [f64; TAPS] {
        let part = place as f64 / PLACES as f64;
        let row: [f64; TAPS] = std::array::from_fn(|i| {
            let x = i as f64 - (half - 1.0) - part;
            let window = (1.0 - (x / half).powi(2)).max(0.0).sqrt();
            let turn = 2.0 * std::f64::consts::PI * cut * x;
            let sinc = if turn.abs() < 1e-9 {
                1.0
            } else {
                turn.sin() / turn
            };
            2.0 * cut * sinc * bessel(BETA * window) / bessel(BETA)
        });
        let sum: f64 = row.iter().sum();
        row.map(|t| t / sum)
    };
    let mut rows = Vec::with_capacity(PLACES);
    let mut here = row(0);
    for place in 0..PLACES {
        let next = row(place + 1);
        rows.push([
            here.map(|t| t as f32),
            std::array::from_fn(|i| (next[i] - here[i]) as f32),
        ]);
        here = next;
    }
    Taps(rows)
}

/// Takes segments at the chip's rate for two sides and gives them out at the host's.
pub struct Resampler {
    taps: Arc<Taps>,
    /// The chip's samples a frame.
    step: f64,
    /// Where the next frame's first tap is among the samples held.
    at: f64,
    held: usize,
    sides: [[f32; ROOM]; 2],
}

impl Resampler {
    pub fn new(host: f32) -> Resampler {
        Resampler {
            taps: TABLES.get(host.to_bits(), || taps(host)),
            step: CHIP_RATE / host as f64,
            at: 0.0,
            held: TAPS - 1,
            sides: [[0.0; ROOM]; 2],
        }
    }

    /// Forgets the sound but not where it is between two samples.
    pub fn clear(&mut self) {
        self.sides = [[0.0; ROOM]; 2];
    }

    /// Starts the second side as a copy of the first.
    pub fn split(&mut self) {
        self.sides[1] = self.sides[0];
    }

    /// Frames that can be made from what is held.
    pub fn ready(&self) -> usize {
        let last = (self.held - (TAPS - 1)) as f64;
        if self.at >= last {
            0
        } else {
            ((last - self.at) / self.step).ceil() as usize
        }
    }

    /// Makes room for a segment and gives the place for it on each side. Only when nothing is
    /// [`ready`](Resampler::ready).
    pub fn segment(&mut self) -> [&mut [f32]; 2] {
        let done = (self.at as usize).min(self.held);
        for side in &mut self.sides {
            side.copy_within(done..self.held, 0);
        }
        self.at -= done as f64;
        let from = self.held - done;
        self.held = from + SEGMENT;
        let [left, right] = &mut self.sides;
        [
            &mut left[from..from + SEGMENT],
            &mut right[from..from + SEGMENT],
        ]
    }

    /// The next frames, no more than are ready. The right side is left alone if it is not
    /// wanted.
    pub fn run(&mut self, left: &mut [f32], right: Option<&mut [f32]>) {
        let frames = left.len();
        let mut right = right;
        for n in 0..frames {
            let at = self.at + self.step * n as f64;
            let whole = at as usize;
            let place = (at - whole as f64) as f32 * PLACES as f32;
            let nth = (place as usize).min(PLACES - 1);
            let part = place - nth as f32;
            let [taps, more] = &self.taps.0[nth];
            left[n] = dot(taps, more, part, &self.sides[0][whole..]);
            if let Some(right) = right.as_deref_mut() {
                right[n] = dot(taps, more, part, &self.sides[1][whole..]);
            }
        }
        self.at += self.step * frames as f64;
    }

    /// Lets `frames` go by that nobody hears.
    pub fn skip(&mut self, frames: usize) {
        self.at += self.step * frames as f64;
    }
}

#[inline(always)]
fn dot(taps: &[f32; TAPS], more: &[f32; TAPS], part: f32, x: &[f32]) -> f32 {
    let Some(x) = x.first_chunk::<TAPS>() else {
        return 0.0;
    };
    let mut sums = [0.0f32; 8];
    let [x, taps, more] = [x, taps, more].map(|all| all.as_chunks::<8>().0);
    for ((x, taps), more) in x.iter().zip(taps).zip(more) {
        for i in 0..8 {
            sums[i] += x[i] * (taps[i] + part * more[i]);
        }
    }
    let four: [f32; 4] = std::array::from_fn(|i| sums[i] + sums[i + 4]);
    (four[0] + four[2]) + (four[1] + four[3])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `hz` at full level through the filter, as decibels of what comes out at any pitch.
    fn through(hz: f64, host: f32) -> f64 {
        let mut resampler = Resampler::new(host);
        let (mut made, mut out) = (0usize, Vec::new());
        while out.len() < 8192 {
            let ready = resampler.ready();
            if ready == 0 {
                let [left, _] = resampler.segment();
                for x in left {
                    *x = (std::f64::consts::TAU * hz * made as f64 / CHIP_RATE).sin() as f32;
                    made += 1;
                }
                continue;
            }
            let mut frames = vec![0.0; ready];
            resampler.run(&mut frames, None);
            out.extend(frames);
        }
        let tail = &out[512..];
        let power: f64 = tail.iter().map(|x| (*x as f64).powi(2)).sum();
        10.0 * (2.0 * power / tail.len() as f64).log10()
    }

    #[test]
    fn it_is_flat_where_one_hears_and_deaf_where_it_would_fold() {
        for hz in [50.0, 1_000.0, 10_000.0, 18_000.0, 20_000.0] {
            let level = through(hz, 48_000.0);
            assert!(level.abs() < 0.1, "{hz} Hz: {level:.2} dB");
        }
        assert!(through(17_500.0, 44_100.0).abs() < 0.1);
        assert!(through(20_000.0, 96_000.0).abs() < 0.1);
        // At 44.1 kHz this would come back at 17.6 kHz.
        let folded = through(26_500.0, 44_100.0);
        assert!(folded < -65.0, "folded: {folded:.1} dB");
    }

    /// The mirror images of a sine at the chip's rate do not get through.
    #[test]
    fn it_adds_nothing() {
        let host = 48_000.0;
        let hz = 12_000.0;
        let mut resampler = Resampler::new(host);
        let (mut made, mut out) = (0usize, Vec::new());
        while out.len() < 8192 {
            let ready = resampler.ready();
            if ready == 0 {
                let [left, _] = resampler.segment();
                for x in left {
                    *x = (std::f64::consts::TAU * hz * made as f64 / CHIP_RATE).sin() as f32;
                    made += 1;
                }
                continue;
            }
            let mut frames = vec![0.0; ready];
            resampler.run(&mut frames, None);
            out.extend(frames);
        }
        // 12 kHz is a quarter of the rate: what is left of it after four frames is something else.
        let tail = &out[512..];
        let rest = tail
            .windows(3)
            .map(|w| ((w[0] + w[2]) as f64).powi(2))
            .sum::<f64>();
        let level = 10.0 * (rest / tail.len() as f64).log10();
        assert!(level < -70.0, "{level:.1} dB");
    }
}
