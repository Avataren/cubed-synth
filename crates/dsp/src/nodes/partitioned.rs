//! Convolution with a long impulse response, in the frequency domain and without
//! latency: what the [`Convolver`](super::Convolver) runs.
//!
//! The response is cut into partitions as long as a block, each a spectrum that is
//! multiplied with the spectrum of the block it meets. That is cheap for a short
//! response, but the work grows with the number of partitions: two seconds of plate
//! are 750 of them. So a long response has only its first part ([`Head`]) in short
//! partitions. The rest ([`Tail`]) is in ones sixteen times as long, of which there
//! are sixteen times fewer. They have a whole long partition's time to be worked out,
//! and the work is spread over it, so no block has more to do than another.

use std::sync::Arc;

use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex;

use super::effect_kit::held;

type Bin = Complex<f32>;

/// The tail's partitions are this many of the head's long. The work for one is done in
/// as many slots: two transforms, the products in equal shares, two transforms back.
const SLOTS: usize = 16;
/// The slots that share the products.
const SHARES: usize = SLOTS - 4;
/// Below this many partitions of the head's size a second stage saves nothing.
const WORTH_IT: usize = 4 * SLOTS;

/// The transforms of `2 * size` real samples, with their scratch.
struct Fft {
    size: usize,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    real: Vec<f32>,
    scratch: Vec<Bin>,
}

impl Fft {
    fn new(size: usize) -> Fft {
        let mut planner = RealFftPlanner::new();
        let forward = planner.plan_fft_forward(2 * size);
        let inverse = planner.plan_fft_inverse(2 * size);
        let scratch = forward.get_scratch_len().max(inverse.get_scratch_len());
        Fft {
            size,
            forward,
            inverse,
            real: vec![0.0; 2 * size],
            scratch: vec![Bin::default(); scratch],
        }
    }

    fn bins(&self) -> usize {
        self.size + 1
    }

    /// The spectrum of `real`, which it uses up.
    fn forward(&mut self, out: &mut [Bin]) {
        // It only fails for a wrong length, which these are not.
        let _ = self
            .forward
            .process_with_scratch(&mut self.real, out, &mut self.scratch);
    }

    /// The samples of a spectrum, which it uses up, into `real`.
    fn inverse(&mut self, spectrum: &mut [Bin]) {
        let _ = self
            .inverse
            .process_with_scratch(spectrum, &mut self.real, &mut self.scratch);
        let scale = 1.0 / self.real.len() as f32;
        for x in &mut self.real {
            *x *= scale;
        }
    }

    /// The spectrum of each `size` samples of a response, `count` of them.
    fn spectra(&mut self, ir: &[f32], count: usize) -> Vec<Bin> {
        let bins = self.bins();
        let mut spectra = vec![Bin::default(); count * bins];
        for (part, out) in ir.chunks(self.size).zip(spectra.chunks_exact_mut(bins)) {
            self.real[..part.len()].copy_from_slice(part);
            self.real[part.len()..].fill(0.0);
            self.forward(out);
        }
        spectra
    }
}

/// `sum += a * b`, bin by bin.
#[inline]
fn accumulate(sum: &mut [Bin], a: &[Bin], b: &[Bin]) {
    for ((sum, a), b) in sum.iter_mut().zip(a).zip(b) {
        sum.re += a.re * b.re - a.im * b.im;
        sum.im += a.re * b.im + a.im * b.re;
    }
}

/// One side's convolution in partitions of a block. It gives each sample's output at
/// once, whatever the length of the blocks.
struct Head {
    fft: Fft,
    /// The response's partitions and the last inputs', the newest at `current`.
    ir: Arc<Vec<Bin>>,
    input: Vec<Bin>,
    count: usize,
    current: usize,
    /// How many inputs since the last reset are behind `current`.
    known: usize,
    /// The products that do not change while a partition fills.
    older: Vec<Bin>,
    sum: Vec<Bin>,
    overlap: Vec<f32>,
    /// The partition that fills.
    block: Vec<f32>,
    fill: usize,
}

impl Head {
    fn new(size: usize, ir: Arc<Vec<Bin>>) -> Head {
        let bins = size + 1;
        let count = ir.len() / bins;
        Head {
            fft: Fft::new(size),
            input: vec![Bin::default(); ir.len()],
            ir,
            count,
            current: 0,
            known: 0,
            older: vec![Bin::default(); bins],
            sum: vec![Bin::default(); bins],
            overlap: vec![0.0; size],
            block: vec![0.0; size],
            fill: 0,
        }
    }

    fn reset(&mut self) {
        // What is not `known` is not read, so the spectra can stay.
        self.known = 0;
        self.fill = 0;
        self.block.fill(0.0);
        self.overlap.fill(0.0);
    }

    fn skip(&mut self, samples: usize) {
        self.known = 0;
        self.fill = (self.fill + samples) % self.fft.size;
    }

    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        let (size, bins) = (self.fft.size, self.fft.bins());
        let mut at = 0;
        while at < output.len() {
            let from = self.fill;
            let n = (output.len() - at).min(size - from);
            for (slot, x) in self.block[from..from + n].iter_mut().zip(&input[at..]) {
                *slot = held(*x);
            }
            self.fft.real[..size].copy_from_slice(&self.block);
            self.fft.real[size..].fill(0.0);
            let now = self.current * bins..(self.current + 1) * bins;
            self.fft.forward(&mut self.input[now.clone()]);

            if from == 0 {
                self.older.fill(Bin::default());
                for i in 1..self.count.min(self.known + 1) {
                    let then = (self.current + i) % self.count * bins;
                    accumulate(
                        &mut self.older,
                        &self.ir[i * bins..(i + 1) * bins],
                        &self.input[then..then + bins],
                    );
                }
            }
            self.sum.copy_from_slice(&self.older);
            accumulate(&mut self.sum, &self.input[now], &self.ir[..bins]);
            self.fft.inverse(&mut self.sum);

            let wet = self.fft.real[from..from + n].iter();
            let wet = wet.zip(&self.overlap[from..from + n]);
            for (out, (x, overlap)) in output[at..at + n].iter_mut().zip(wet) {
                *out = x + overlap;
            }
            self.fill += n;
            if self.fill == size {
                self.fill = 0;
                self.block.fill(0.0);
                self.overlap.copy_from_slice(&self.fft.real[size..]);
                self.known = (self.known + 1).min(self.count);
                self.current = self.current.checked_sub(1).unwrap_or(self.count - 1);
            }
            at += n;
        }
    }
}

/// Spectra with their real and imaginary parts apart, which multiplies faster.
struct Split {
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Split {
    fn new(len: usize) -> Split {
        Split {
            re: vec![0.0; len],
            im: vec![0.0; len],
        }
    }

    fn store(&mut self, at: usize, spectrum: &[Bin]) {
        let n = spectrum.len();
        let parts = self.re[at..at + n].iter_mut().zip(&mut self.im[at..at + n]);
        for ((re, im), bin) in parts.zip(spectrum) {
            (*re, *im) = (bin.re, bin.im);
        }
    }

    fn of(spectra: &[Bin]) -> Split {
        let mut split = Split::new(spectra.len());
        split.store(0, spectra);
        split
    }

    /// `self += a[a_at..] * b[b_at..]`.
    fn accumulate(&mut self, a: &Split, a_at: usize, b: &Split, b_at: usize) {
        let n = self.re.len();
        let (sum_re, sum_im) = (&mut self.re[..n], &mut self.im[..n]);
        let (a_re, a_im) = (&a.re[a_at..a_at + n], &a.im[a_at..a_at + n]);
        let (b_re, b_im) = (&b.re[b_at..b_at + n], &b.im[b_at..b_at + n]);
        for i in 0..n {
            sum_re[i] += a_re[i] * b_re[i] - a_im[i] * b_im[i];
            sum_im[i] += a_re[i] * b_im[i] + a_im[i] * b_re[i];
        }
    }
}

/// One side of the tail.
struct TailSide {
    ir: Arc<Split>,
    /// Three partitions of input: the one that fills and the two before it.
    recent: Vec<f32>,
    input: Split,
    sum: Split,
    /// Two partitions of output: the one that plays and the one that is worked out.
    output: Vec<f32>,
}

/// Both sides' convolution with the response from two long partitions on.
struct Tail {
    fft: Fft,
    spectrum: Vec<Bin>,
    sides: [TailSide; 2],
    count: usize,
    current: usize,
    known: usize,
    /// Samples into the partition, and which third and half are in use.
    at: usize,
    third: usize,
    half: usize,
    /// Products done of this partition's.
    done: usize,
}

impl Tail {
    fn new(size: usize, irs: [Arc<Split>; 2]) -> Tail {
        let fft = Fft::new(size);
        let bins = fft.bins();
        let count = irs[0].re.len() / bins;
        Tail {
            spectrum: vec![Bin::default(); bins],
            fft,
            sides: irs.map(|ir| TailSide {
                recent: vec![0.0; 3 * size],
                input: Split::new(ir.re.len()),
                sum: Split::new(bins),
                output: vec![0.0; 2 * size],
                ir,
            }),
            count,
            current: 0,
            known: 0,
            at: 0,
            third: 0,
            half: 0,
            done: 0,
        }
    }

    fn reset(&mut self) {
        for side in &mut self.sides {
            side.recent.fill(0.0);
            side.output.fill(0.0);
            side.sum.re.fill(0.0);
            side.sum.im.fill(0.0);
        }
        self.known = 0;
        self.at = 0;
    }

    fn skip(&mut self, samples: usize) {
        self.known = 0;
        self.at = (self.at + samples) % self.fft.size;
    }

    /// The work due at the start of a slot, for the output of the next partition.
    fn work(&mut self, slot: usize) {
        let (size, bins) = (self.fft.size, self.fft.bins());
        match slot {
            0 | 1 => {
                // Both blocks before the one that fills: of the convolution with them
                // the second half is whole.
                let side = &mut self.sides[slot];
                for (half, real) in self.fft.real.chunks_exact_mut(size).enumerate() {
                    let third = (self.third + 1 + half) % 3 * size;
                    real.copy_from_slice(&side.recent[third..third + size]);
                }
                self.fft.forward(&mut self.spectrum);
                side.input.store(self.current * bins, &self.spectrum);
                side.sum.re.fill(0.0);
                side.sum.im.fill(0.0);
                self.done = 0;
            }
            _ if slot < 2 + SHARES => {
                let known = self.count.min(self.known + 1);
                let share = slot - 1;
                while self.done < (2 * known * share).div_ceil(SHARES) {
                    let (side, i) = (&mut self.sides[self.done % 2], self.done / 2);
                    let then = (self.current + i) % self.count * bins;
                    side.sum.accumulate(&side.ir, i * bins, &side.input, then);
                    self.done += 1;
                }
            }
            _ => {
                let side = &mut self.sides[slot - 2 - SHARES];
                for (bin, (re, im)) in self
                    .spectrum
                    .iter_mut()
                    .zip(side.sum.re.iter().zip(&side.sum.im))
                {
                    *bin = Bin::new(*re, *im);
                }
                // A real signal's: anything else here is rounding.
                self.spectrum[0].im = 0.0;
                self.spectrum[size].im = 0.0;
                self.fft.inverse(&mut self.spectrum);
                let next = (1 - self.half) * size;
                side.output[next..next + size].copy_from_slice(&self.fft.real[size..]);
            }
        }
    }

    /// Takes the inputs and adds the tail to the outputs.
    fn process(&mut self, inputs: [&[f32]; 2], outputs: [&mut [f32]; 2]) {
        let size = self.fft.size;
        let slot = size / SLOTS;
        let n = inputs[0].len();
        let [out_left, out_right] = outputs;
        let mut from = 0;
        while from < n {
            if self.at.is_multiple_of(slot) {
                self.work(self.at / slot);
            }
            let run = (n - from).min(slot - self.at % slot);
            let write = self.third * size + self.at;
            let read = self.half * size + self.at;
            let io = inputs.iter().zip([&mut *out_left, &mut *out_right]);
            for (side, (input, output)) in self.sides.iter_mut().zip(io) {
                let recent = &mut side.recent[write..write + run];
                for (slot, x) in recent.iter_mut().zip(&input[from..]) {
                    *slot = held(*x);
                }
                let tail = &side.output[read..read + run];
                for (out, tail) in output[from..].iter_mut().zip(tail) {
                    *out += tail;
                }
            }
            self.at += run;
            if self.at == size {
                self.at = 0;
                self.third = (self.third + 1) % 3;
                self.half = 1 - self.half;
                self.known = (self.known + 1).min(self.count);
                self.current = self.current.checked_sub(1).unwrap_or(self.count - 1);
            }
            from += run;
        }
    }
}

/// Two sides, each convolved with its own response.
pub(super) struct Partitioned {
    heads: [Head; 2],
    tail: Option<Tail>,
    /// Samples until the last input is out.
    memory: usize,
}

impl Partitioned {
    /// `irs`: the response of both sides, or one for each. `partition`: the usual
    /// length of a block, a power of two.
    pub fn new(irs: &[Vec<f32>], partition: usize) -> Partitioned {
        let length = irs.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let long = SLOTS * partition;
        let two_stage = length > WORTH_IT * partition;
        let cut = if two_stage { 2 * long } else { length };

        let mut fft = Fft::new(partition);
        let count = cut.div_ceil(partition);
        let heads = irs
            .iter()
            .take(2)
            .map(|ir| Arc::new(fft.spectra(&ir[..ir.len().min(cut)], count)))
            .collect::<Vec<_>>();
        let tail = two_stage.then(|| {
            let mut fft = Fft::new(long);
            let count = (length - cut).div_ceil(long);
            let tails = irs
                .iter()
                .take(2)
                .map(|ir| Arc::new(Split::of(&fft.spectra(&ir[ir.len().min(cut)..], count))))
                .collect::<Vec<_>>();
            Tail::new(long, [tails[0].clone(), tails[tails.len() - 1].clone()])
        });
        Partitioned {
            heads: [
                Head::new(partition, heads[0].clone()),
                Head::new(partition, heads[heads.len() - 1].clone()),
            ],
            memory: length + if two_stage { 3 * long } else { 2 * partition },
            tail,
        }
    }

    pub fn memory(&self) -> usize {
        self.memory
    }

    /// Forgets the inputs, at a cost that does not grow with the response.
    pub fn reset(&mut self) {
        self.heads.iter_mut().for_each(Head::reset);
        self.tail.iter_mut().for_each(Tail::reset);
    }

    /// Time that passes in silence, with no input left in it.
    pub fn skip(&mut self, samples: usize) {
        self.heads.iter_mut().for_each(|head| head.skip(samples));
        self.tail.iter_mut().for_each(|tail| tail.skip(samples));
    }

    /// Writes the convolved inputs to `outputs`; all slices of one length.
    pub fn process(&mut self, inputs: [&[f32]; 2], outputs: [&mut [f32]; 2]) {
        let [left, right] = outputs;
        self.heads[0].process(inputs[0], left);
        self.heads[1].process(inputs[1], right);
        if let Some(tail) = &mut self.tail {
            tail.process(inputs, [left, right]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, mut seed: u32) -> Vec<f32> {
        std::iter::repeat_with(|| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        })
        .take(n)
        .collect()
    }

    fn run(node: &mut Partitioned, input: &[f32], blocks: &[usize]) -> [Vec<f32>; 2] {
        let mut out = [vec![0.0; input.len()], vec![0.0; input.len()]];
        let (mut at, mut b) = (0, 0);
        while at < input.len() {
            let n = blocks[b % blocks.len()].min(input.len() - at);
            let [l, r] = &mut out;
            let input = &input[at..at + n];
            node.process([input, input], [&mut l[at..at + n], &mut r[at..at + n]]);
            (at, b) = (at + n, b + 1);
        }
        out
    }

    /// Every sample of a two-stage convolution is the plain sum it stands for,
    /// whatever the length of the blocks, and each side has its own response.
    #[test]
    fn two_stages_are_the_convolution() {
        let irs = [noise(3_000, 1), noise(2_700, 2)];
        let input = noise(5_000, 3);
        for blocks in [&[16][..], &[7, 16, 40, 300, 1]] {
            let mut node = Partitioned::new(&irs, 16);
            assert!(node.tail.is_some());
            let out = run(&mut node, &input, blocks);
            for (ir, out) in irs.iter().zip(&out) {
                for at in (0..input.len()).step_by(37) {
                    let whole: f64 = (0..ir.len().min(at + 1))
                        .map(|i| ir[i] as f64 * input[at - i] as f64)
                        .sum();
                    let error = (out[at] as f64 - whole).abs();
                    assert!(error < 1e-3, "{error} off at {at} with {blocks:?}");
                }
            }
        }
    }

    /// After a reset nothing of the past is heard, and a rest in silence changes
    /// nothing about what comes after it.
    #[test]
    fn it_forgets_and_it_rests() {
        for length in [200, 3_000] {
            let ir = [noise(length, 1)];
            let input = noise(4_000, 5);
            let mut fresh = Partitioned::new(&ir, 16);
            let expected = run(&mut fresh, &input, &[16]);
            let mut used = Partitioned::new(&ir, 16);
            run(&mut used, &noise(5_003, 9), &[16]);
            used.reset();
            assert_eq!(run(&mut used, &input, &[16]), expected);

            let silence = vec![0.0; used.memory().next_multiple_of(16) + 16];
            run(&mut used, &silence, &[16]);
            run(&mut fresh, &silence, &[16]);
            let rest = 16 * 137;
            used.skip(rest);
            run(&mut fresh, &vec![0.0; rest], &[16]);
            let (a, b) = (
                run(&mut used, &input, &[16]),
                run(&mut fresh, &input, &[16]),
            );
            assert_eq!(a, b);
        }
    }
}
