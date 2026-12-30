//! A whole song in two numbers every 10 ms: how loud it is, and how loud it will be behind
//! a gain and the limiter, without playing it again.

use super::gates::{Blocks, SILENCE};
use super::meter::{EVERY, MOMENTARY, RANGE_HOPS, SHORT};
use super::{db, gain, lufs, power_of, Hop, HopSums, HOPS_PER_SECOND};

/// The loudness a mix is brought to before the effects of its chain, so that their settings
/// mean the same in every song.
const NOMINAL_LUFS: f64 = -18.0;
/// The gains the search goes through, in dB.
const GAINS: (f64, f64) = (-40.0, 40.0);
/// Halvings of that range: to a thousandth of a dB.
const HALVINGS: usize = 17;
/// This part of the song is limited no more than `most_db`. The rest are single strokes.
const MOSTLY: f64 = 0.99;

/// What the effect `loudness` is to reach.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub target_lufs: f32,
    /// No true peak goes over this, in dBTP.
    pub ceiling_db: f32,
    /// The limiter may take this much; a target that needs more is not reached.
    pub most_db: f32,
    pub release_ms: f32,
}

impl Default for Target {
    fn default() -> Self {
        Target {
            target_lufs: -14.0,
            ceiling_db: -1.0,
            most_db: 6.0,
            release_ms: 120.0,
        }
    }
}

/// How loud a sound is. What there is no figure for is NaN: all of silence, the range of
/// less than a minute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub lufs: f32,
    /// In dBTP.
    pub true_peak: f32,
    /// In LU.
    pub range: f32,
    pub seconds: f32,
}

/// A gain for the effect `loudness`, and what the song is behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solved {
    pub gain_db: f32,
    pub lufs: f32,
    pub true_peak: f32,
    pub range: f32,
    /// What the limiter takes, in dB: 99 % of the song less than this.
    pub reduction_db: f32,
    /// The target was not reached, because the limiter would have had to take more than
    /// `most_db`.
    pub limited: bool,
}

/// The sound behind a gain and the limiter.
#[derive(Clone, Copy)]
struct Behind {
    gain: f64,
    ceiling: f64,
    /// What is left of a reduction after a hop, in each of the limiter's two releases.
    keep: f64,
}

impl Behind {
    fn new(gain_db: f64, target: &Target) -> Behind {
        // The limiter lets go twice in a row, each time in half of its release.
        let half = (target.release_ms as f64 * 0.5e-3).max(1e-4);
        Behind {
            gain: gain(gain_db),
            ceiling: gain(target.ceiling_db as f64),
            keep: (-1.0 / (HOPS_PER_SECOND as f64 * half)).exp(),
        }
    }

    /// The gain alone.
    fn nothing() -> Behind {
        Behind {
            gain: 1.0,
            ceiling: f64::INFINITY,
            keep: 0.0,
        }
    }
}

/// The hops of a song. Feed it the whole sound once with [`run`](LoudnessTable::run); then
/// every question is answered from the table. 100 pairs of numbers a second: 144 KB for
/// three minutes.
#[derive(Clone, Debug)]
pub struct LoudnessTable {
    sums: HopSums,
    /// The K-weighted power and the true peak of each hop.
    hops: Vec<[f32; 2]>,
}

impl LoudnessTable {
    pub fn new(sample_rate: f32) -> LoudnessTable {
        LoudnessTable {
            sums: HopSums::everywhere(sample_rate),
            hops: Vec::new(),
        }
    }

    /// Takes the next stretch of the sound, of any length. (The last piece of a hop is
    /// dropped, as the standard drops a block that is not full.)
    pub fn run(&mut self, left: &[f32], right: &[f32]) {
        let hops = &mut self.hops;
        self.sums.run(left, right, |hop: Hop| {
            hops.push([hop.power, hop.peak[0].max(hop.peak[1])]);
        });
    }

    pub fn seconds(&self) -> f32 {
        self.hops.len() as f32 / HOPS_PER_SECOND as f32
    }

    /// The sound as it is.
    pub fn measured(&self) -> Measured {
        let solved = self.behind(0.0, Behind::nothing());
        Measured {
            lufs: solved.lufs,
            true_peak: solved.true_peak,
            range: solved.range,
            seconds: self.seconds(),
        }
    }

    /// The input gain that brings this mix to the level the settings of a mastering chain
    /// are made for; 0 for silence.
    pub fn input_db(&self) -> f32 {
        let mix = self.measured().lufs as f64;
        if mix.is_finite() {
            (NOMINAL_LUFS - mix).clamp(-24.0, 36.0) as f32
        } else {
            0.0
        }
    }

    /// The gain that reaches the target, or comes as near to it as `most_db` allows.
    pub fn solve(&self, target: &Target) -> Solved {
        let wanted = target.target_lufs as f64;
        let mut tenths = Vec::new();
        let mut loudness = |gain_db: f64| {
            self.tenths(Behind::new(gain_db, target), &mut tenths);
            integrated(&tenths)
        };
        if loudness(0.0).is_none() {
            return self.behind(0.0, Behind::new(0.0, target));
        }
        let mut gain_db = highest(GAINS, |g| loudness(g).is_none_or(|l| l <= wanted));
        let most = target.most_db.max(0.0) as f64;
        let mut taken = Vec::new();
        let mut too_much = |g: f64| self.reduction(Behind::new(g, target), &mut taken) > most;
        let limited = too_much(gain_db);
        if limited {
            gain_db = highest((GAINS.0, gain_db), |g| !too_much(g));
        }
        Solved {
            limited,
            ..self.played(gain_db as f32, target)
        }
    }

    /// The song behind a gain that is there already.
    pub fn played(&self, gain_db: f32, target: &Target) -> Solved {
        self.behind(gain_db, Behind::new(gain_db as f64, target))
    }

    /// For a picture of the song in `points` parts of the same length: the short-term
    /// loudness in LUFS (the highest of the part, -70 at least) and what the limiter takes
    /// in dB (the most of the part).
    pub fn line(&self, gain_db: f32, target: &Target, points: usize) -> (Vec<f32>, Vec<f32>) {
        let behind = Behind::new(gain_db as f64, target);
        let mut tenths = Vec::new();
        self.tenths(behind, &mut tenths);
        let short: Vec<f32> = (0..tenths.len())
            .map(|at| {
                // From the start on, over what there is of the 3 s.
                let last = &tenths[(at + 1).saturating_sub(SHORT / EVERY)..=at];
                lufs(last.iter().sum::<f64>() / last.len() as f64).max(SILENCE) as f32
            })
            .collect();
        let work: Vec<f32> = self
            .limited(behind)
            .map(|hop| -db(hop.reduction) as f32)
            .collect();
        (
            most_of_parts(&short, points, SILENCE as f32),
            most_of_parts(&work, points, 0.0),
        )
    }

    /// The hops behind the limiter.
    fn limited(&self, behind: Behind) -> impl Iterator<Item = Limited> + '_ {
        let mut held = [1.0f64; 2];
        // The hop before: its power, and the limiter's gain at its end.
        let mut last = (0.0, 1.0f64);
        self.hops.iter().map(move |&[power, peak]| {
            let (power, peak) = (power as f64, peak as f64 * behind.gain);
            let mut next = if peak > behind.ceiling {
                behind.ceiling / peak
            } else {
                1.0
            };
            for held in &mut held {
                *held = next.min(next + (*held - next) * behind.keep);
                next = *held;
            }
            // The gain changes somewhere within the hop, on average in its middle. Until then
            // there was half of what the hop before had; out of silence that is nothing.
            let before = 0.5 * power.min(last.0);
            let limited = before * last.1.powi(2) + (power - before) * next.powi(2);
            last = (power, next);
            Limited {
                power: limited * behind.gain.powi(2),
                peak: peak * next,
                reduction: next,
                sounds: power > power_of(SILENCE),
            }
        })
    }

    /// The power of each tenth of a second.
    fn tenths(&self, behind: Behind, tenths: &mut Vec<f64>) {
        tenths.clear();
        tenths.reserve(self.hops.len() / EVERY);
        let (mut sum, mut hops) = (0.0, 0);
        for hop in self.limited(behind) {
            sum += hop.power;
            hops += 1;
            if hops == EVERY {
                tenths.push(sum / EVERY as f64);
                (sum, hops) = (0.0, 0);
            }
        }
    }

    /// What the limiter takes from all but the loudest hundredth of the song, in dB.
    /// `taken` is only room to work in.
    fn reduction(&self, behind: Behind, taken: &mut Vec<f64>) -> f64 {
        taken.clear();
        let sounds = self.limited(behind).filter(|hop| hop.sounds);
        taken.extend(sounds.map(|hop| hop.reduction));
        if taken.is_empty() {
            return 0.0;
        }
        let place = ((taken.len() - 1) as f64 * (1.0 - MOSTLY)).round() as usize;
        let (_, gain, _) = taken.select_nth_unstable_by(place, f64::total_cmp);
        // (Plus 0: not "minus nothing".)
        -db(*gain) + 0.0
    }

    fn behind(&self, gain_db: f32, behind: Behind) -> Solved {
        let mut tenths = Vec::new();
        self.tenths(behind, &mut tenths);
        let mut shorts = Blocks::new();
        for window in tenths.windows(SHORT / EVERY) {
            shorts.add(window.iter().sum::<f64>() / window.len() as f64);
        }
        let figure = |x: Option<f64>| x.map_or(f32::NAN, |x| x as f32);
        let peak = self.limited(behind).map(|hop| hop.peak).fold(0.0, f64::max);
        Solved {
            gain_db,
            lufs: figure(integrated(&tenths)),
            true_peak: figure((peak > 0.0).then(|| db(peak))),
            range: figure(shorts.range().filter(|_| self.hops.len() >= RANGE_HOPS)),
            reduction_db: self.reduction(behind, &mut Vec::new()) as f32,
            limited: false,
        }
    }
}

struct Limited {
    power: f64,
    peak: f64,
    /// The limiter's gain, 1 at most.
    reduction: f64,
    /// The hop is no silence.
    sounds: bool,
}

/// The integrated loudness from the power of every tenth of a second.
fn integrated(tenths: &[f64]) -> Option<f64> {
    let mean = |gate: f64| {
        let blocks = tenths.windows(MOMENTARY / EVERY);
        let blocks = blocks.map(|w| w.iter().sum::<f64>() / w.len() as f64);
        let (count, sum) = blocks
            .filter(|power| *power > gate)
            .fold((0u64, 0.0), |(count, sum), power| (count + 1, sum + power));
        (count > 0).then(|| sum / count as f64)
    };
    // 10 dB under the mean is a tenth of its power.
    let silence = power_of(SILENCE);
    mean((mean(silence)? * 0.1).max(silence)).map(lufs)
}

/// The highest number of a range for which something holds that holds up to there; the
/// lowest if it never does.
fn highest((mut low, mut high): (f64, f64), mut holds: impl FnMut(f64) -> bool) -> f64 {
    if holds(high) {
        return high;
    }
    for _ in 0..HALVINGS {
        let middle = 0.5 * (low + high);
        if holds(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// The most in each of `points` equal parts; a part between two values has the one it is in.
fn most_of_parts(values: &[f32], points: usize, least: f32) -> Vec<f32> {
    let edge = |point: usize| (point as u64 * values.len() as u64 / points as u64) as usize;
    (0..points)
        .map(|point| {
            let from = edge(point);
            let to = edge(point + 1).max(from + 1).min(values.len());
            values[from.min(to)..to]
                .iter()
                .copied()
                .fold(least, f32::max)
        })
        .collect()
}
