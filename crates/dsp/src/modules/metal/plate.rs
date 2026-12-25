//! Hundreds of modes for the price of forty.
//!
//! A cymbal has a mode every twenty Hz or so from its lowest to beyond hearing, and each
//! rings for itself: that is what tells it from noise. Here they are turned at a sixteenth
//! of the sample rate, where a mode of any pitch is as good as another: it folds down, and
//! nothing is lost of a sound that is complex-valued. The folded modes are added up in
//! bands half the slow rate wide, and a filter bank puts each band back where it belongs:
//! turned by its middle frequency, and smoothed between the slow samples.
//!
//! What goes in is noise whose power is given for each band and tick: the blow itself, a
//! millisecond long; energy that the plate's bending carries up from the lows, a little
//! later; and the hits of another plate that touches it.

use crate::modules::kit::{self, exp2, sin_cycle, Rng};

/// The most modes a plate has.
pub const MODES: usize = 512;
/// The most bands 20 kHz can need: they are 1.35 to 2.7 kHz wide.
pub const BANDS: usize = 16;
/// A band's modes are counted in fours, and the last of them may not be full.
const FOURS: usize = MODES / 4 + BANDS;
/// How many slow samples the filter that smooths them is long: images 50 dB down.
const TAPS: usize = 6;
/// The slow rate is the sample rate by a power of two, up to this.
pub const SLOWEST: usize = 64;
/// Slow samples to a tick, on which envelopes move.
pub const TICK: usize = 2;
/// A band under this (-100 dB) for so many ticks has ended.
const SILENT: f32 = 1e-5;
const QUIET_TICKS: u32 = 48;

/// What drives the bands during a tick: the amplitude of the noise, and what the modes
/// keep of theirs beside their own decay.
#[derive(Clone, Copy)]
pub struct Drive {
    pub noise: [f32; BANDS],
    pub keep: [f32; BANDS],
    /// The share of slow samples that have a hit in them, 1 for steady noise, and how much
    /// harder those are.
    pub dense: f32,
    pub harder: f32,
}

/// One mode, as the maker of a plate says it.
#[derive(Clone, Copy, Default)]
pub struct Mode {
    pub hz: f32,
    /// Seconds to -60 dB.
    pub ring: f32,
}

pub struct Plate {
    /// Samples to a slow one, and how many slow ones a second has.
    slow: usize,
    pub rate: f32,
    bands: usize,
    /// Each band's modes: from which four to which.
    from: [usize; BANDS + 1],
    /// Which mode stands at each place, or [`MODES`] for none.
    of: Vec<u16>,
    re: Vec<f32>,
    im: Vec<f32>,
    cos: Vec<f32>,
    sin: Vec<f32>,
    take: Vec<f32>,
    /// The filter bank: each band's turn over one slow sample, the smoothing, and what the
    /// last slow samples were, in the middle and at the side.
    turn: [Vec<f32>; 2],
    window: Vec<f32>,
    past: [Vec<f32>; 2],
    at: usize,
    noise: [u32; BANDS],
    quiet: [u32; BANDS],
    /// Slow samples until the bank has let out all it holds.
    left: usize,
}

/// 1 over the root of 2: a hit is as hard in every direction of the plane.
const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

impl Plate {
    pub fn new(sample_rate: f32, rng: &mut Rng) -> Plate {
        let mut slow = 1;
        while slow < SLOWEST && sample_rate / (2 * slow) as f32 >= 2_700.0 {
            slow *= 2;
        }
        // Where band `b` stands at sample `q` of a slow one, in cycles.
        let angle = |i: usize| 0.5 * ((i / slow) * (i % slow)) as f32 / slow as f32;
        // A sinc through every slow sample, under a Kaiser window.
        let bessel = |x: f64| {
            let (mut sum, mut term) = (1.0, 1.0);
            for k in 1..24 {
                term *= (0.5 * x / k as f64).powi(2);
                sum += term;
            }
            sum
        };
        let half = (TAPS * slow) as f64 * 0.5;
        let window = (0..TAPS * slow)
            .map(|n| {
                let x = (n as f64 - half) / slow as f64 * std::f64::consts::PI;
                let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
                let edge = (n as f64 - half) / half;
                let kaiser = bessel(4.5 * (1.0 - edge * edge).max(0.0).sqrt()) / bessel(4.5);
                (sinc * kaiser) as f32
            })
            .collect();
        let table = |quarter: f32| {
            let turns = (0..BANDS * slow).map(|i| sin_cycle(angle(i) + quarter));
            turns.collect::<Vec<f32>>()
        };
        Plate {
            slow,
            rate: sample_rate / slow as f32,
            bands: 0,
            from: [0; BANDS + 1],
            of: vec![MODES as u16; 4 * FOURS],
            re: vec![0.0; 4 * FOURS],
            im: vec![0.0; 4 * FOURS],
            cos: vec![0.0; 4 * FOURS],
            sin: vec![0.0; 4 * FOURS],
            take: vec![0.0; 4 * FOURS],
            turn: [table(0.25), table(0.0)],
            window,
            past: [(); 2].map(|_| vec![0.0; TAPS * 2 * slow]),
            at: 0,
            noise: std::array::from_fn(|_| rng.next_u32() | 1),
            quiet: [QUIET_TICKS; BANDS],
            left: 0,
        }
    }

    /// Samples from one call of [`step`](Plate::step) to the next.
    pub fn slow(&self) -> usize {
        self.slow
    }

    pub fn bands(&self) -> usize {
        self.bands
    }

    /// The band a mode of `hz` is in.
    pub fn band(&self, hz: f32) -> usize {
        ((hz / (0.5 * self.rate) + 0.5) as usize).min(BANDS - 1)
    }

    /// The middle of band `b`, in Hz.
    pub fn middle(&self, b: usize) -> f32 {
        let width = 0.5 * self.rate;
        (b as f32 * width).max(0.35 * width)
    }

    /// Up to where a mode can be heard at this sample rate.
    pub fn highest(&self) -> f32 {
        (0.45 * self.rate * self.slow as f32).min(19_500.0)
    }

    /// Lays the modes (from low to high) into bands. They may be ringing: where a place
    /// goes on at another pitch it does so without a jump.
    pub fn tune(&mut self, modes: &[Mode]) {
        let (mut at, mut band) = (0, 0);
        self.from[0] = 0;
        for (i, mode) in modes.iter().enumerate().take(MODES) {
            let b = self.band(mode.hz);
            while band < b {
                // The band before ends, its last four filled up with nothing.
                at = self.fill_up(at);
                band += 1;
                self.from[band] = at / 4;
            }
            let kept = exp2(-9.965_784 / (mode.ring.max(1e-3) * self.rate));
            let turn = mode.hz / self.rate;
            self.of[at] = i as u16;
            self.cos[at] = kept * sin_cycle(turn + 0.25);
            self.sin[at] = kept * sin_cycle(turn);
            at += 1;
        }
        at = self.fill_up(at);
        self.bands = band + 1;
        for b in self.bands..=BANDS {
            self.from[b] = at / 4;
        }
    }

    fn fill_up(&mut self, from: usize) -> usize {
        let to = from.next_multiple_of(4);
        self.of[from..to].fill(MODES as u16);
        for part in [
            &mut self.re,
            &mut self.im,
            &mut self.cos,
            &mut self.sin,
            &mut self.take,
        ] {
            part[from..to].fill(0.0);
        }
        to
    }

    /// How much each mode takes of what hits its band: `take[i]` for mode `i`.
    pub fn take(&mut self, take: &[f32]) {
        for (to, of) in self.take.iter_mut().zip(&self.of) {
            *to = take.get(*of as usize).copied().unwrap_or(0.0);
        }
    }

    /// How much rings in band `b`, and how much of a hit of power 1 its modes take.
    pub fn power(&self, b: usize) -> f32 {
        let of = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
        of(&self.re[self.places(b)]) + of(&self.im[self.places(b)])
    }

    pub fn taken(&self, b: usize) -> f32 {
        self.take[self.places(b)].iter().map(|x| x * x).sum()
    }

    /// One hit on all modes at once.
    pub fn kick(&mut self, force: f32) {
        // (On their way through the middle, where they start without a jump.)
        for (im, take) in self.im.iter_mut().zip(&self.take) {
            *im += force * take;
        }
    }

    pub fn wake(&mut self) {
        self.stay();
        self.left = TAPS;
    }

    /// However quiet a band is, it is not over yet.
    pub fn stay(&mut self) {
        self.quiet = [0; BANDS];
    }

    pub fn is_silent(&self) -> bool {
        self.left == 0
    }

    pub fn silence(&mut self) {
        self.re.fill(0.0);
        self.im.fill(0.0);
        self.past.iter_mut().for_each(|past| past.fill(0.0));
        self.quiet = [QUIET_TICKS; BANDS];
        self.left = 0;
    }

    /// The places of band `b`.
    fn places(&self, b: usize) -> std::ops::Range<usize> {
        4 * self.from[b]..4 * self.from[b + 1]
    }

    /// Once a tick: what the hand and the other plate take from the modes.
    pub fn lose(&mut self, keep: &[f32; BANDS]) {
        for b in 0..self.bands {
            if keep[b] == 1.0 || self.quiet[b] >= QUIET_TICKS {
                continue;
            }
            let range = self.places(b);
            for part in [&mut self.re[range.clone()], &mut self.im[range]] {
                part.iter_mut().for_each(|x| *x *= keep[b]);
            }
        }
    }

    /// The next slow sample, and the samples it stands for: `slow` of them, in the middle
    /// and at the side. `first`: a tick begins with it.
    pub fn step(&mut self, drive: &Drive, first: bool, mid: &mut [f32], side: &mut [f32]) {
        match self.slow {
            1 => self.put::<1>(drive, first, mid, side),
            2 => self.put::<2>(drive, first, mid, side),
            4 => self.put::<4>(drive, first, mid, side),
            8 => self.put::<8>(drive, first, mid, side),
            16 => self.put::<16>(drive, first, mid, side),
            32 => self.put::<32>(drive, first, mid, side),
            _ => self.put::<SLOWEST>(drive, first, mid, side),
        }
    }

    fn put<const D: usize>(
        &mut self,
        drive: &Drive,
        first: bool,
        mid: &mut [f32],
        side: &mut [f32],
    ) {
        // A band's turn over two slow samples is the same there and back, but for the sign
        // of its imaginary half: one slow sample of each half is enough. (And the one in
        // the middle, where bands are either up or down.)
        let mut real = [[0.0f32; D]; 2];
        let mut imaginary = [[0.0f32; D]; 2];
        let mut middle = [0.0f32; 2];
        let mut awake = false;
        for b in 0..self.bands {
            let noise = drive.noise[b];
            if self.quiet[b] >= QUIET_TICKS && noise == 0.0 {
                continue;
            }
            awake = true;
            let sums = self.turn_band(b, noise, drive);
            if first {
                self.listen(b, noise, &sums);
            }
            let row = |table: &[f32]| {
                table
                    .get(b * D..)
                    .and_then(|t| t.first_chunk::<D>().copied())
            };
            let (Some(cos), Some(sin)) = (row(&self.turn[0]), row(&self.turn[1])) else {
                continue;
            };
            let up = if b % 2 == 0 { 1.0 } else { -1.0 };
            for (k, [x, y]) in sums.into_iter().enumerate() {
                for q in 0..D {
                    real[k][q] += x * cos[q];
                }
                for q in 0..D {
                    imaginary[k][q] += y * sin[q];
                }
                middle[k] += up * x;
            }
        }
        self.left = if awake {
            TAPS
        } else {
            self.left.saturating_sub(1)
        };
        self.at = (self.at + TAPS - 1) % TAPS;
        for (k, out) in [mid, side].into_iter().enumerate() {
            let past = &mut self.past[k];
            let (real, imaginary) = (&real[k], &imaginary[k]);
            if let Some(two) = past.get_mut(2 * D * self.at..2 * D * (self.at + 1)) {
                let (there, back) = two.split_at_mut(D);
                for q in 0..D {
                    there[q] = real[q] - imaginary[q];
                }
                back[0] = middle[k];
                for q in 1..D {
                    back[D - q] = real[q] + imaginary[q];
                }
            }
            let mut smooth = [0.0f32; D];
            for t in 0..TAPS {
                let from = 2 * D * ((self.at + t) % TAPS) + (t & 1) * D;
                let (Some(past), Some(window)) = (
                    past.get(from..).and_then(|x| x.first_chunk::<D>()),
                    self.window.get(t * D..).and_then(|x| x.first_chunk::<D>()),
                ) else {
                    continue;
                };
                for q in 0..D {
                    smooth[q] += past[q] * window[q];
                }
            }
            out.iter_mut().zip(smooth).for_each(|(out, x)| *out = x);
        }
    }

    /// Puts a band to rest that has not been heard for a while.
    fn listen(&mut self, b: usize, noise: f32, sums: &[[f32; 2]; 2]) {
        let loud: f32 = sums.iter().flatten().map(|x| x * x).sum();
        // (What is no number is not above it, and so ends too.)
        if noise > 0.0 || (loud > SILENT * SILENT && loud < 1e12) {
            self.quiet[b] = 0;
            return;
        }
        self.quiet[b] += 1;
        if self.quiet[b] >= QUIET_TICKS {
            let range = self.places(b);
            self.re[range.clone()].fill(0.0);
            self.im[range].fill(0.0);
        }
    }

    /// Turns the modes of a band by one slow sample and hits them, and adds them up: all
    /// of them, and with the sign of every other one turned.
    #[inline(always)]
    fn turn_band(&mut self, b: usize, noise: f32, drive: &Drive) -> [[f32; 2]; 2] {
        let range = self.places(b);
        let n = range.len();
        let re = &mut self.re[range.clone()];
        let im = &mut self.im[range.clone()][..n];
        let (cos, sin) = (&self.cos[range.clone()][..n], &self.sin[range.clone()][..n]);
        // (Turned first, hit and added up after: in one loop the compiler weaves the two
        // parts into each other, at four times the price.)
        for i in 0..n {
            let (x, y) = (re[i], im[i]);
            re[i] = x * cos[i] - y * sin[i];
            im[i] = y * cos[i] + x * sin[i];
        }
        if noise > 0.0 {
            let take = &self.take[range];
            let [u, v] = hit(&mut self.noise[b], noise * HALF_POWER, drive);
            re.iter_mut().zip(take).for_each(|(x, take)| *x += u * take);
            im.iter_mut().zip(take).for_each(|(y, take)| *y += v * take);
        }
        let (re, im) = (add_up(re), add_up(im));
        [
            [re[0] + re[1], im[0] + im[1]],
            [re[0] - re[1], im[0] - im[1]],
        ]
    }

    /// Once a block: takes out what has become too small to count.
    pub fn flush(&mut self) {
        let end = 4 * self.from[self.bands.min(BANDS)];
        kit::flush(&mut self.re[..end]);
        kit::flush(&mut self.im[..end]);
    }
}

/// The sum of the even ones and of the odd ones.
#[inline(always)]
fn add_up(x: &[f32]) -> [f32; 2] {
    let mut sums = [0.0f32; 16];
    let mut sixteens = x.chunks_exact(16);
    for sixteen in &mut sixteens {
        for k in 0..16 {
            sums[k] += sixteen[k];
        }
    }
    for (sum, x) in sums.iter_mut().zip(sixteens.remainder()) {
        *sum += x;
    }
    let every_other = |from: usize| (0..8).map(|k| sums[from + 2 * k]).sum();
    [every_other(0), every_other(1)]
}

/// A hit in a random direction, `force` hard; with `dense` under 1 only so many of them
/// come, and those harder.
#[inline(always)]
fn hit(state: &mut u32, force: f32, drive: &Drive) -> [f32; 2] {
    let s = state;
    *s ^= *s << 13;
    *s ^= *s >> 17;
    *s ^= *s << 5;
    let chance = (*s & 0xFFFF) as f32 * (1.0 / 65_536.0);
    let force = if chance < drive.dense {
        force * drive.harder
    } else {
        0.0
    };
    let signed = |bits: u32| f32::from_bits(force.to_bits() ^ (bits & 0x8000_0000));
    [signed(*s), signed(*s << 1)]
}
