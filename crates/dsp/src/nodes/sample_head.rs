//! A playhead for the sampler's sinc quality: where it is in a sample, how it
//! moves through a loop, and what the sample sounds like there.
//!
//! The position is an `f64`, so a long sample is as much in tune at its end as
//! at its start. Between two frames the sound is what a band-limited signal
//! has there: a windowed sinc, stretched when the sample is played faster than
//! it was recorded, so that nothing above the output's Nyquist frequency folds.

use super::sampler::{SampleData, SamplerLoopMode};
use std::f64::consts::PI;
use std::sync::OnceLock;

/// Frames the narrowest kernel covers.
const TAPS: usize = 24;
/// The kernel's window (Kaiser): what it should not let through is 70 dB down.
const BETA: f64 = 7.0;
/// Positions between two frames the narrowest kernel is worked out for; those
/// between them are a line, which is right to -90 dB.
const PHASES: usize = 256;
/// Kernels per octave of playback speed, and the octaves there are kernels for: a
/// sample played more than three octaves up may fold.
const PER_OCTAVE: usize = 4;
const OCTAVES: usize = 3;
const MOST_TAPS: usize = TAPS << OCTAVES;
/// A sample may play this much too fast without a stretched kernel: a detune or a
/// rate that is all but the sample's own keeps its full brightness.
const SLACK: f64 = 1.02;

/// The sinc for playback up to one speed.
struct Kernel {
    /// Frames per output sample up to which nothing folds.
    top: f64,
    taps: usize,
    phases: usize,
    /// `phases + 1` rows of `taps` weights.
    rows: Box<[f32]>,
}

impl Kernel {
    fn new(index: usize) -> Kernel {
        let stretch = (index as f64 / PER_OCTAVE as f64).exp2();
        // Four at a time, and as many before a position as after it.
        let taps = ((TAPS as f64 * stretch) / 4.0).ceil() as usize * 4;
        let phases = (PHASES as f64 / stretch).ceil() as usize;
        let half = taps as f64 / 2.0;
        let mut rows = Vec::with_capacity((phases + 1) * taps);
        for phase in 0..=phases {
            let at = phase as f64 / phases as f64;
            let start = rows.len();
            for tap in 0..taps {
                let x = tap as f64 - (half - 1.0) - at;
                let edge = (x / half).clamp(-1.0, 1.0);
                let window = bessel_i0(BETA * (1.0 - edge * edge).sqrt()) / bessel_i0(BETA);
                let turn = PI * x / stretch;
                let sinc = if turn.abs() < 1e-9 {
                    1.0
                } else {
                    turn.sin() / turn
                };
                rows.push((window * sinc) as f32);
            }
            // Exactly the level of the sample, wherever between two frames.
            let sum: f32 = rows[start..].iter().sum();
            rows[start..].iter_mut().for_each(|w| *w /= sum);
        }
        Kernel {
            top: SLACK * stretch,
            taps,
            phases,
            rows: rows.into(),
        }
    }
}

/// The modified Bessel function of order 0.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

/// The kernels, made once for the process (it takes a few ms): call this where a
/// sampler is built, not first from the audio thread.
pub(crate) fn kernels() -> &'static Kernels {
    static KERNELS: OnceLock<Kernels> = OnceLock::new();
    KERNELS.get_or_init(|| Kernels((0..=PER_OCTAVE * OCTAVES).map(Kernel::new).collect()))
}

/// Every kernel, for the slowest playback first.
pub(crate) struct Kernels(Vec<Kernel>);

/// The part of a sample that repeats, in frames.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Loop {
    mode: SamplerLoopMode,
    frames: i64,
    /// The first frame of the loop, and the one after the last; for a loop that goes
    /// back and forth the last one itself, which is where it turns.
    start: i64,
    end: i64,
}

impl Loop {
    /// The loop points are fractions of the sample's length, as a patch has them;
    /// they are meant to be whole frames. `frames` is at least 1.
    pub(crate) fn new(mode: SamplerLoopMode, start: f32, end: f32, frames: usize) -> Loop {
        let frames = frames as i64;
        let at = |fraction: f32| (fraction as f64 * frames as f64).round() as i64;
        let (first, mut last) = (at(start).clamp(0, frames - 1), at(end));
        last = last.clamp(first + 1, frames);
        let mut start = first;
        if mode == SamplerLoopMode::PingPong {
            last = last.min(frames - 1);
            start = start.min((last - 1).max(0));
        }
        Loop {
            mode,
            frames,
            start,
            end: last,
        }
    }

    /// The frames that are simply what the sample has there.
    fn plain(&self, looped: bool) -> std::ops::Range<i64> {
        let first = if looped { self.start } else { 0 };
        match self.mode {
            SamplerLoopMode::Off => 0..self.frames,
            SamplerLoopMode::Loop | SamplerLoopMode::AttackLoop => first..self.end,
            SamplerLoopMode::PingPong => first..self.end + 1,
        }
    }

    /// The frame heard at `frame`, which may be before the sample or the loop or
    /// after it: the loop goes on across its ends. `None` is silence.
    fn heard(&self, frame: i64, looped: bool) -> Option<usize> {
        let at = if self.plain(looped).contains(&frame) {
            frame
        } else if frame < 0 && !looped {
            return None;
        } else {
            match self.mode {
                SamplerLoopMode::Off => return None,
                SamplerLoopMode::Loop | SamplerLoopMode::AttackLoop => {
                    self.start + (frame - self.start).rem_euclid(self.end - self.start)
                }
                SamplerLoopMode::PingPong => {
                    let width = self.end - self.start;
                    if width == 0 {
                        self.start
                    } else {
                        let at = (frame - self.start).rem_euclid(2 * width);
                        self.start + at.min(2 * width - at)
                    }
                }
            }
        };
        Some(at as usize)
    }
}

/// Where a sample is being played.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Head {
    /// In frames.
    position: f64,
    /// Going back through a loop that goes back and forth.
    backwards: bool,
    /// Has come to the end of the loop at least once: what is before the loop is
    /// not heard any more, not even by the kernel.
    looped: bool,
    /// The sample is over.
    done: bool,
}

impl Head {
    /// The start of a note at `position`. A plain loop is all there is of its sample:
    /// a note that would start before it starts with it.
    pub(crate) fn start(position: f64, region: &Loop) -> Head {
        let only_loop = region.mode == SamplerLoopMode::Loop;
        let first = if only_loop { region.start as f64 } else { 0.0 };
        Head {
            position: position.max(first),
            backwards: false,
            looped: only_loop,
            done: false,
        }
    }

    /// In frames.
    pub(crate) fn position(&self) -> f64 {
        self.position
    }

    pub(crate) fn is_done(&self) -> bool {
        self.done
    }

    /// Moves on by `rate` frames.
    #[inline]
    pub(crate) fn advance(&mut self, rate: f64, region: &Loop) {
        self.position += if self.backwards { -rate } else { rate };
        let (start, end) = (region.start as f64, region.end as f64);
        match region.mode {
            SamplerLoopMode::Off => self.done |= self.position >= region.frames as f64,
            SamplerLoopMode::Loop | SamplerLoopMode::AttackLoop => {
                let width = end - start;
                if self.position >= end {
                    self.position = start + remainder(self.position - start, width);
                    self.looped = true;
                } else if self.looped && self.position < start {
                    self.position = end - remainder(start - self.position, width);
                    if self.position >= end {
                        self.position = start;
                    }
                }
            }
            SamplerLoopMode::PingPong => {
                // A step longer than the loop turns more than once.
                for _ in 0..4 {
                    if self.position > end {
                        self.position = 2.0 * end - self.position;
                        self.looped = true;
                    } else if self.looped && self.position < start {
                        self.position = 2.0 * start - self.position;
                    } else {
                        break;
                    }
                    self.backwards = !self.backwards;
                }
                self.position = self.position.min(end);
            }
        }
        self.position = self.position.max(0.0);
    }

    /// The frames left before the sample is over, if it will be.
    #[inline]
    pub(crate) fn left(&self, region: &Loop) -> f64 {
        match region.mode {
            SamplerLoopMode::Off => region.frames as f64 - self.position,
            _ => f64::INFINITY,
        }
    }

    /// What is heard here, left and right, from a sample that is played at `rate`
    /// frames per output sample. `band` remembers the kernel from call to call.
    #[inline]
    pub(crate) fn read(
        &self,
        data: &SampleData,
        region: &Loop,
        kernels: &Kernels,
        rate: f64,
        band: &mut usize,
    ) -> (f32, f32) {
        let kernels = &kernels.0[..];
        while *band + 1 < kernels.len() && rate > kernels[*band].top {
            *band += 1;
        }
        while *band > 0 && rate <= kernels[*band - 1].top {
            *band -= 1;
        }
        let kernel = &kernels[*band];
        let taps = kernel.taps;

        let frame = self.position as i64;
        let row = (self.position - frame as f64) * kernel.phases as f64;
        let mix = (row - row as usize as f64) as f32;
        let row = (row as usize).min(kernel.phases - 1) * taps;
        let near = &kernel.rows[row..row + taps];
        let far = &kernel.rows[row + taps..row + 2 * taps];

        let first = frame - (taps as i64 / 2 - 1);
        let plain = region.plain(self.looped);
        let channels = data.channels.max(1);
        let has = data.samples.len();
        let from = first.max(0) as usize * channels;
        let direct = first >= plain.start
            && first + taps as i64 <= plain.end
            && from + taps * channels <= has;
        if direct && channels == 1 {
            let y = weigh(near, far, mix, &data.samples[from..from + taps]);
            return (y, y);
        }
        if direct && channels == 2 {
            return weigh_stereo(near, far, mix, &data.samples[from..from + 2 * taps]);
        }
        // Across an end of the sample or the loop.
        let mut frames = [0.0f32; 2 * MOST_TAPS];
        for (k, out) in frames.chunks_exact_mut(2).take(taps).enumerate() {
            if let Some(at) = region.heard(first + k as i64, self.looped) {
                let get = |i: usize| data.samples.get(i).copied().unwrap_or(0.0);
                out[0] = get(at * channels);
                out[1] = get(at * channels + usize::from(channels > 1));
            }
        }
        weigh_stereo(near, far, mix, &frames[..2 * taps])
    }
}

/// `x mod width` for a positive `x`.
fn remainder(x: f64, width: f64) -> f64 {
    let rest = x - width * (x / width) as i64 as f64;
    if rest < 0.0 || rest >= width {
        0.0
    } else {
        rest
    }
}

/// The sum of `frames`, each times its weight `mix` of the way from `near` to `far`.
#[inline(always)]
fn weigh(near: &[f32], far: &[f32], mix: f32, frames: &[f32]) -> f32 {
    let mut sum = [0.0f32; 4];
    for ((near, far), x) in near
        .chunks_exact(4)
        .zip(far.chunks_exact(4))
        .zip(frames.chunks_exact(4))
    {
        for k in 0..4 {
            sum[k] += (near[k] + (far[k] - near[k]) * mix) * x[k];
        }
    }
    (sum[0] + sum[2]) + (sum[1] + sum[3])
}

#[inline(always)]
fn weigh_stereo(near: &[f32], far: &[f32], mix: f32, frames: &[f32]) -> (f32, f32) {
    let (mut l, mut r) = ([0.0f32; 4], [0.0f32; 4]);
    for ((near, far), x) in near
        .chunks_exact(4)
        .zip(far.chunks_exact(4))
        .zip(frames.chunks_exact(8))
    {
        let mut w = [0.0f32; 4];
        for k in 0..4 {
            w[k] = near[k] + (far[k] - near[k]) * mix;
        }
        for k in 0..4 {
            l[k] += w[k] * x[2 * k];
        }
        for k in 0..4 {
            r[k] += w[k] * x[2 * k + 1];
        }
    }
    ((l[0] + l[2]) + (l[1] + l[3]), (r[0] + r[2]) + (r[1] + r[3]))
}
