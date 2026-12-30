//! The figures of the meter beside the music.

use super::gates::Blocks;
use super::{db, lufs, Hop, HOPS_PER_SECOND};

/// Hops of the momentary loudness, and of the blocks of the integrated one: 0.4 s.
pub(super) const MOMENTARY: usize = 40;
/// Hops of the short-term loudness: 3 s.
pub(super) const SHORT: usize = 300;
/// A block is counted every 0.1 s.
pub(super) const EVERY: usize = 10;
/// The sides are compared over 0.3 s.
const COMPARED: usize = 30;
/// The range says little about less than a minute (R 128 does not recommend it).
pub(super) const RANGE_HOPS: usize = 60 * HOPS_PER_SECOND;
/// The two peaks fall this much a second, as those of the buses do.
const FALL_DB: f32 = 24.0;

/// What a meter shows. A figure there is none of yet is NaN.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MasterMeter {
    /// The peak of each side as an amplitude, falling 24 dB a second.
    pub peak: [f32; 2],
    /// The highest true peak since the last reset, in dBTP.
    pub true_peak: f32,
    /// The loudness of the last 0.4 s, in LUFS.
    pub momentary: f32,
    /// Of the last 3 s.
    pub short: f32,
    /// Since the last reset, without the quiet parts.
    pub integrated: f32,
    /// From the quiet to the loud parts, in LU; none before a minute has played.
    pub range: f32,
    /// 1: both sides alike, 0: nothing in common, under 0: against each other, which a
    /// single speaker makes thin. None while it is silent.
    pub correlation: f32,
}

impl Default for MasterMeter {
    fn default() -> Self {
        MasterMeter {
            peak: [0.0; 2],
            true_peak: f32::NAN,
            momentary: f32::NAN,
            short: f32::NAN,
            integrated: f32::NAN,
            range: f32::NAN,
            correlation: f32::NAN,
        }
    }
}

/// Takes the [`Hop`]s as they come and tells the figures at any time. It allocates in `new`
/// only, and what it holds does not grow.
#[derive(Clone, Debug)]
pub struct LoudnessMeter {
    /// The latest hops, the next one goes to `at`.
    recent: Box<[Hop; SHORT]>,
    at: usize,
    hops: u64,
    peak: [f32; 2],
    fall: f32,
    true_peak: f32,
    blocks: Blocks,
    shorts: Blocks,
}

impl Default for LoudnessMeter {
    fn default() -> Self {
        LoudnessMeter::new()
    }
}

impl LoudnessMeter {
    pub fn new() -> LoudnessMeter {
        LoudnessMeter {
            recent: Box::new([Hop::default(); SHORT]),
            at: 0,
            hops: 0,
            peak: [0.0; 2],
            fall: super::gain(-(FALL_DB as f64) / HOPS_PER_SECOND as f64) as f32,
            true_peak: 0.0,
            blocks: Blocks::new(),
            shorts: Blocks::new(),
        }
    }

    pub fn reset(&mut self) {
        self.recent.fill(Hop::default());
        (self.at, self.hops) = (0, 0);
        (self.peak, self.true_peak) = ([0.0; 2], 0.0);
        self.blocks.clear();
        self.shorts.clear();
    }

    pub fn take(&mut self, hop: &Hop) {
        self.recent[self.at] = *hop;
        self.at = (self.at + 1) % SHORT;
        self.hops += 1;
        for (peak, new) in self.peak.iter_mut().zip(hop.peak) {
            *peak = (*peak * self.fall).max(new);
            self.true_peak = self.true_peak.max(new);
        }
        if self.hops.is_multiple_of(EVERY as u64) {
            if self.hops >= MOMENTARY as u64 {
                self.blocks.add(self.mean(MOMENTARY));
            }
            if self.hops >= SHORT as u64 {
                self.shorts.add(self.mean(SHORT));
            }
        }
    }

    /// The last `count` hops.
    fn last(&self, count: usize) -> impl Iterator<Item = &Hop> {
        (0..count).map(move |back| &self.recent[(self.at + SHORT - 1 - back) % SHORT])
    }

    fn mean(&self, count: usize) -> f64 {
        self.last(count).map(|h| h.power as f64).sum::<f64>() / count as f64
    }

    /// The loudness range so far, however short that is.
    pub(super) fn range(&self) -> Option<f64> {
        self.shorts.range()
    }

    pub fn read(&self) -> MasterMeter {
        let figure = |x: f64| if x.is_finite() { x as f32 } else { f32::NAN };
        let or_none = |x: Option<f64>| x.map_or(f32::NAN, figure);
        let mut sums = [0.0f64; 3];
        for hop in self.last(COMPARED) {
            for (sum, product) in sums.iter_mut().zip(hop.products) {
                *sum += product as f64;
            }
        }
        let [ll, rr, lr] = sums.map(|x| x / COMPARED as f64);
        // Under -60 dBFS on either side there is nothing to compare.
        let correlation = (ll.min(rr) > 1e-6).then(|| (lr / (ll * rr).sqrt()).clamp(-1.0, 1.0));
        MasterMeter {
            peak: self.peak,
            true_peak: figure(db(self.true_peak as f64)),
            momentary: figure(lufs(self.mean(MOMENTARY))),
            short: figure(lufs(self.mean(SHORT))),
            integrated: or_none(self.blocks.integrated()),
            range: or_none(self.range().filter(|_| self.hops >= RANGE_HOPS as u64)),
            correlation: or_none(correlation),
        }
    }
}
