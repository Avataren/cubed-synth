//! Rendering the voices above the device's rate, for patches whose sound folds
//! back (phase modulation, feedback, hard filters driven hard): every voice, with
//! all its nodes, runs at two or four times the rate, the voices are summed
//! there, and the sum comes down to the device's rate once, before the effects.
//! So the filter costs the same for one voice and for sixteen.
//!
//! A voice is never handed a longer block: one block of the engine is `factor`
//! blocks of the same length for it, each a part of the time. Gates, pitches,
//! macros and gain lanes are held between the device's samples, so a note starts
//! on the sample it did.
#![cfg_attr(
    not(any(feature = "native-host", all(feature = "wasm", target_arch = "wasm32"))),
    allow(dead_code)
)]

use crate::nodes::NoiseType;
use crate::voice::Voice;
use cubed_simd::f32x8;
use cubed_simd::num::SimdFloat;
use std::sync::OnceLock;

/// The rate a factor is meant against: 2 promises voices at 88.2 kHz or more.
const REFERENCE_RATE: f32 = 44_100.0;

/// What a patch's `oversampling` means: 1, 2 or 4. Anything else a file may hold
/// is the nearest one below, and nothing sensible is 1.
pub(crate) fn sanitize(value: Option<f64>) -> usize {
    match value {
        Some(v) if v >= 4.0 => 4,
        Some(v) if v >= 2.0 => 2,
        _ => 1,
    }
}

/// The factor to render at on a device of `rate`: the smallest that takes the
/// voices to `requested` times 44.1 kHz. A 96 kHz device gives a patch that asks
/// for 2 what it wants without any, at the price it always paid.
pub(crate) fn factor_at(requested: usize, rate: f32) -> usize {
    let goal = requested as f32 * REFERENCE_RATE;
    let mut factor = 1;
    while factor < requested && rate * (factor as f32) < goal {
        factor *= 2;
    }
    factor
}

/// The noise node's settings at `factor` times the rate, so that what is heard
/// after the way down is the noise of factor 1: `cutoff` as a fraction of the
/// voices' rate, and what to scale it by. White noise of one power spreads over a
/// wider band and the part above is cut; a random walk gathers more; pink is the
/// same at any rate.
pub(crate) fn noise_settings(noise_type: NoiseType, cutoff: f32, factor: usize) -> (f32, f32) {
    if factor <= 1 {
        return (cutoff, 1.0);
    }
    // The node's one-pole takes in `(cutoff / nyquist)^2` of the new value each
    // sample: the same time constant in seconds takes `1 - (1 - a)^(1/factor)`.
    let taken = (2.0 * cutoff.clamp(0.0, 0.5)).powi(2);
    let taken = 1.0 - (1.0 - taken).powf(1.0 / factor as f32);
    let density = (factor as f32).sqrt();
    let makeup = match noise_type {
        NoiseType::White => density,
        NoiseType::Pink => 1.0,
        NoiseType::Brownian => 1.0 / density,
    };
    (0.5 * taken.sqrt(), makeup)
}

/// Pairs of taps of the last stage, 2x to 1x: 95 taps, flat to 19 kHz and 0.1 dB
/// down at 20 kHz on a 44.1 kHz device, 100 dB down from 0.572 of the rate, so
/// that nothing folds to below 18.9 kHz (20.5 kHz at 48 kHz).
const LAST_PAIRS: usize = 24;
/// The stage above it, 4x to 2x, only has to clear what the last one lets
/// through: 27 taps.
const FIRST_PAIRS: usize = 7;

/// The taps a halfband lowpass has besides its centre (which is 1/2) and its
/// zeros, from the outermost in: `pairs` of them, each used on both sides. A
/// Kaiser window on the ideal response, with a gain of exactly 1 at DC.
fn halfband(pairs: usize, attenuation_db: f64) -> Vec<f32> {
    let beta = 0.1102 * (attenuation_db - 8.7);
    // The zeroth order modified Bessel function, by its series.
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..60 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    };
    let edge = 2.0 * pairs as f64;
    let mut taps: Vec<f64> = (0..pairs)
        .map(|j| {
            let k = edge - 1.0 - 2.0 * j as f64;
            let angle = std::f64::consts::FRAC_PI_2 * k;
            angle.sin() / (2.0 * angle) * bessel(beta * (1.0 - (k / edge).powi(2)).sqrt())
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    taps.iter_mut().for_each(|t| *t *= 0.25 / sum);
    taps.into_iter().map(|t| t as f32).collect()
}

fn last_taps() -> &'static [f32] {
    static TAPS: OnceLock<Vec<f32>> = OnceLock::new();
    TAPS.get_or_init(|| halfband(LAST_PAIRS, 100.0))
}

fn first_taps() -> &'static [f32] {
    static TAPS: OnceLock<Vec<f32>> = OnceLock::new();
    TAPS.get_or_init(|| halfband(FIRST_PAIRS, 110.0))
}

/// One halving of the rate, for one channel.
#[derive(Debug, Clone)]
struct Halver {
    taps: &'static [f32],
    /// The input's odd samples, which meet the taps, after the ones of the
    /// blocks before.
    odd: Vec<f32>,
    /// Its even samples, which meet the centre.
    even: Vec<f32>,
}

impl Halver {
    fn new(taps: &'static [f32], max_output: usize) -> Self {
        Self {
            taps,
            odd: vec![0.0; 2 * taps.len() - 1 + max_output],
            even: vec![0.0; taps.len() - 1 + max_output],
        }
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn clear(&mut self) {
        self.odd.fill(0.0);
        self.even.fill(0.0);
    }

    /// `output.len()` samples of twice as many. Sample `n` out is centred on
    /// sample `2 (n - pairs + 1)` in.
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        let pairs = self.taps.len();
        let (odd_past, even_past) = (2 * pairs - 1, pairs - 1);
        let n = output.len();
        debug_assert_eq!(input.len(), 2 * n);
        for ((pair, even), odd) in input
            .chunks_exact(2)
            .zip(&mut self.even[even_past..])
            .zip(&mut self.odd[odd_past..])
        {
            *even = pair[0];
            *odd = pair[1];
        }
        let (odd, even) = (&self.odd[..odd_past + n], &self.even[..even_past + n]);
        let mut chunks = output.chunks_exact_mut(8);
        let mut at = 0;
        for chunk in &mut chunks {
            let mut sum = f32x8::from_slice(&even[at..]) * f32x8::splat(0.5);
            for (j, &tap) in self.taps.iter().enumerate() {
                let old = f32x8::from_slice(&odd[at + j..]);
                let new = f32x8::from_slice(&odd[at + odd_past - j..]);
                sum += (old + new) * f32x8::splat(tap);
            }
            sum.copy_to_slice(chunk);
            at += 8;
        }
        for out in chunks.into_remainder() {
            let mut sum = even[at] * 0.5;
            for (j, &tap) in self.taps.iter().enumerate() {
                sum += (odd[at + j] + odd[at + odd_past - j]) * tap;
            }
            *out = sum;
            at += 1;
        }
        self.odd.copy_within(n..n + odd_past, 0);
        self.even.copy_within(n..n + even_past, 0);
    }
}

/// One channel's way down from the voices' rate to the device's.
#[derive(Debug, Clone)]
pub(crate) struct Decimator {
    /// 4x to 2x, when there is one.
    first: Option<Halver>,
    half: Vec<f32>,
    last: Halver,
    /// Samples out until nothing of the last sound is left in the stages.
    ringing: usize,
}

impl Decimator {
    /// For `factor` 2 or 4 and up to `block` samples out at a time.
    pub(crate) fn new(factor: usize, block: usize) -> Self {
        let first = (factor > 2).then(|| Halver::new(first_taps(), 2 * block));
        Self {
            half: vec![0.0; if first.is_some() { 2 * block } else { 0 }],
            first,
            last: Halver::new(last_taps(), block),
            ringing: 0,
        }
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn clear(&mut self) {
        if let Some(first) = &mut self.first {
            first.clear();
        }
        self.last.clear();
        self.ringing = 0;
    }

    /// The device samples of `input`, `factor` times as many (more are left
    /// alone). `sounding` false
    /// says that the input is all zeros: once the last sound has run out the
    /// output is exact silence, for nothing.
    pub(crate) fn process(&mut self, input: &[f32], output: &mut [f32], sounding: bool) {
        if sounding {
            self.ringing = 4 * (LAST_PAIRS + FIRST_PAIRS);
        } else if self.ringing == 0 {
            output.fill(0.0);
            return;
        } else {
            self.ringing = self.ringing.saturating_sub(output.len());
        }
        match &mut self.first {
            Some(first) => {
                let half = &mut self.half[..2 * output.len()];
                first.process(&input[..4 * output.len()], half);
                self.last.process(half, output);
            }
            None => self.last.process(&input[..2 * output.len()], output),
        }
    }
}

/// How many device samples later than at factor 1 the voices come out.
pub(crate) fn latency(factor: usize) -> usize {
    match factor {
        0 | 1 => 0,
        2 => LAST_PAIRS - 1,
        _ => LAST_PAIRS - 1 + (FIRST_PAIRS - 1) / 2,
    }
}

/// What a voice plays in one block of the engine, a value per device sample (or
/// one for the block).
pub(crate) struct VoiceBlock<'a> {
    pub gates: &'a [f32],
    pub frequencies: &'a [f32],
    /// The macros' values, `macro_len` of each, one macro after the other.
    pub macros: &'a [f32],
    pub macro_len: usize,
    pub gain: f32,
    /// A gain per sample instead of `gain`.
    pub gain_lane: Option<&'a [f32]>,
}

/// The engine's part of rendering at a higher rate: the voices' sum up there and
/// the way down.
pub(crate) struct Oversampler {
    factor: usize,
    block: usize,
    mix: [Vec<f32>; 2],
    down: [Decimator; 2],
    /// The lanes of the voice being rendered, held.
    gates: Vec<f32>,
    frequencies: Vec<f32>,
    values: Vec<f32>,
    /// Part of a voice's block, as it comes.
    voice: [Vec<f32>; 2],
    /// A voice has added to `mix` in this block.
    sounding: bool,
}

/// `held.len()` of the voices' samples from sample `start` on, of a lane of
/// device samples each held for `factor` of them, and `after` past its end.
fn hold(lane: &[f32], start: usize, factor: usize, after: f32, held: &mut [f32]) {
    fn spread<const N: usize>(lane: &[f32], held: &mut [f32]) {
        for (held, &value) in held.chunks_exact_mut(N).zip(lane) {
            held.fill(value);
        }
    }
    let end = start + held.len();
    if start % factor == 0 && end % factor == 0 && end <= factor * lane.len() {
        let lane = &lane[start / factor..];
        match factor {
            2 => return spread::<2>(lane, held),
            4 => return spread::<4>(lane, held),
            _ => (),
        }
    }
    for (i, held) in held.iter_mut().enumerate() {
        *held = lane.get((start + i) / factor).copied().unwrap_or(after);
    }
}

/// [`hold`] for a gate or a pitch, whose last value stays; a single value is
/// handed on as it is.
fn hold_last<'a>(lane: &'a [f32], start: usize, factor: usize, held: &'a mut [f32]) -> &'a [f32] {
    let Some(&last) = lane.last().filter(|_| lane.len() > 1) else {
        return lane;
    };
    hold(lane, start, factor, last, held);
    held
}

/// The largest magnitude in `x`.
fn peak(x: &[f32]) -> f32 {
    let mut chunks = x.chunks_exact(8);
    let mut most = f32x8::splat(0.0);
    for chunk in &mut chunks {
        most = most.simd_max(f32x8::from_slice(chunk).abs());
    }
    let rest = chunks
        .remainder()
        .iter()
        .fold(0.0, |m: f32, x| m.max(x.abs()));
    most.reduce_max().max(rest)
}

impl Oversampler {
    /// `None` for factor 1: then the engine has nothing to do.
    pub(crate) fn new(factor: usize, block: usize) -> Option<Self> {
        (factor > 1).then(|| Self {
            factor,
            block,
            mix: [vec![0.0; factor * block], vec![0.0; factor * block]],
            down: [Decimator::new(factor, block), Decimator::new(factor, block)],
            gates: vec![0.0; block],
            frequencies: vec![0.0; block],
            values: vec![0.0; block],
            voice: [vec![0.0; block], vec![0.0; block]],
            sounding: false,
        })
    }

    pub(crate) fn factor(&self) -> usize {
        self.factor
    }

    /// Starts a block: nothing in the sum yet.
    pub(crate) fn begin(&mut self) {
        if self.sounding {
            self.mix.iter_mut().for_each(|side| side.fill(0.0));
            self.sounding = false;
        }
    }

    /// Renders a voice's block and adds it to the sum with its gain; `mono` gets
    /// `(left + right) / 2` of what was added. Returns the largest sample of
    /// either side.
    pub(crate) fn render_voice(
        &mut self,
        voice: &mut Voice,
        input: &VoiceBlock<'_>,
        mut mono: Option<&mut [f32]>,
    ) -> f32 {
        self.sounding = true;
        let factor = self.factor;
        let [left, right] = &mut self.voice;
        let mut loudest = 0.0_f32;
        for pass in 0..factor {
            let start = pass * self.block;
            let macros = input.macros.chunks_exact(input.macro_len.max(1));
            for (index, lane) in macros.enumerate() {
                if voice.follows_macro(index) {
                    // As at the device's rate, a short lane is followed by zeros.
                    hold(lane, start, factor, 0.0, &mut self.values);
                    let _ = voice.update_macro(index, &self.values);
                }
            }
            let gates = hold_last(input.gates, start, factor, &mut self.gates);
            if gates.len() > 1 {
                voice.current_gate = gates.iter().copied().fold(0.0, f32::max);
            }
            let frequencies = hold_last(input.frequencies, start, factor, &mut self.frequencies);
            left.fill(0.0);
            right.fill(0.0);
            voice.process_audio(gates, frequencies, left, right);
            voice.beat = voice.beat.after(self.block);

            match input.gain_lane {
                Some(lane) => {
                    hold(lane, start, factor, 0.0, &mut self.values);
                    for side in [&mut *left, &mut *right] {
                        side.iter_mut()
                            .zip(&self.values)
                            .for_each(|(x, gain)| *x *= gain);
                    }
                }
                None => {
                    for side in [&mut *left, &mut *right] {
                        side.iter_mut().for_each(|x| *x *= input.gain);
                    }
                }
            }
            let [mix_left, mix_right] = &mut self.mix;
            for (mix, side) in [(mix_left, &*left), (mix_right, &*right)] {
                for (mix, x) in mix[start..].iter_mut().zip(side) {
                    *mix += x;
                }
                loudest = loudest.max(peak(side));
            }
            if let Some(mono) = mono.as_deref_mut() {
                for ((mono, left), right) in mono[start..].iter_mut().zip(&*left).zip(&*right) {
                    *mono = (left + right) * 0.5;
                }
            }
        }
        loudest
    }

    /// The block's sum at the device's rate.
    pub(crate) fn finish(&mut self, left: &mut [f32], right: &mut [f32]) {
        for ((down, mix), out) in self.down.iter_mut().zip(&self.mix).zip([left, right]) {
            // A host's block may be another than the engine's: the voices have
            // rendered no more than that.
            let (out, rest) = out.split_at_mut(out.len().min(self.block));
            down.process(mix, out, self.sounding);
            rest.fill(0.0);
        }
    }
}
