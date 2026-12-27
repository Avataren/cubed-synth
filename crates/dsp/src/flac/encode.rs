//! Writing a FLAC file.
//!
//! All arithmetic with fractions is sums, products and quotients, which are the same
//! everywhere: the bytes do not depend on the machine.

use super::bits::{crc16, crc8, Writer};
use super::md5::Md5;

/// Frames of a block.
const BLOCK: usize = 4096;
/// The most coefficients of a predictor.
const MAX_LPC: usize = 12;
/// The bits of a coefficient.
const PRECISION: u32 = 14;
/// A block has at most this power of two of parts with a Rice parameter of their own.
const MAX_PARTS_LOG: u32 = 6;

/// How a channel of a block is predicted.
#[derive(Clone, Copy)]
enum Predictor {
    /// All samples are the same.
    Constant,
    /// The samples as they are.
    Verbatim,
    Fixed(usize),
    Lpc(Lpc),
}

/// Coefficients in whole numbers, that of the nearest sample first.
#[derive(Clone, Copy)]
struct Lpc {
    order: usize,
    shift: u32,
    q: [i32; MAX_LPC],
}

/// The parameters of the Rice codes of a block.
#[derive(Clone, Copy)]
struct Rice {
    parts_log: u32,
    k: [u8; 1 << MAX_PARTS_LOG],
    /// What it all takes, in bits.
    bits: u64,
}

/// A signed number as an unsigned one, small where it was small.
#[inline]
fn folded(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

/// The best parameter for `count` numbers with this sum, and about what they take.
fn best_k(sum: u64, count: u64) -> (u8, u64) {
    // About half of every last bit is lost in `u >> k`.
    let bits = |k: u32| {
        let high = if k == 0 {
            sum
        } else {
            (sum >> k).saturating_sub(count / 2)
        };
        count * (k as u64 + 1) + high
    };
    let near = (sum / count.max(1)).checked_ilog2().unwrap_or(0).min(28);
    let mut best = (0, u64::MAX);
    for k in near.saturating_sub(1)..=near + 1 {
        if bits(k) < best.1 {
            best = (k as u8, bits(k));
        }
    }
    best
}

impl Rice {
    /// For what is left of a block after its first `order` samples.
    fn best(residual: &[i32], order: usize) -> Rice {
        let n = residual.len();
        let mut parts_log = n.trailing_zeros().min(MAX_PARTS_LOG);
        while parts_log > 0 && n >> parts_log <= order {
            parts_log -= 1;
        }
        let part = |p: usize, log: u32| {
            let each = n >> log;
            (p * each).max(order)..(p + 1) * each
        };
        let mut sums = [0u64; 1 << MAX_PARTS_LOG];
        for (p, sum) in sums[..1 << parts_log].iter_mut().enumerate() {
            let left = &residual[part(p, parts_log)];
            *sum = left.iter().map(|&v| folded(v) as u64).sum();
        }
        let mut best = Rice {
            parts_log: 0,
            k: [0; 1 << MAX_PARTS_LOG],
            bits: u64::MAX,
        };
        loop {
            let mut now = Rice {
                parts_log,
                bits: 0,
                ..best
            };
            for p in 0..1 << parts_log {
                let (k, bits) = best_k(sums[p], part(p, parts_log).len() as u64);
                now.k[p] = k;
                now.bits += bits + 4;
            }
            if now.bits < best.bits {
                best = now;
            }
            if parts_log == 0 {
                break;
            }
            parts_log -= 1;
            for p in 0..1 << parts_log {
                sums[p] = sums[2 * p] + sums[2 * p + 1];
            }
        }
        // What it takes in truth.
        best.bits = 6;
        for p in 0..1 << best.parts_log {
            let left = &residual[part(p, best.parts_log)];
            let k = best.k[p] as u32;
            let high: u64 = left.iter().map(|&v| (folded(v) >> k) as u64).sum();
            best.bits += best.width() as u64 + left.len() as u64 * (k as u64 + 1) + high;
        }
        best
    }

    /// The bits of a parameter.
    fn width(&self) -> u32 {
        // (15 in four bits means something else.)
        4 + self.k[..1 << self.parts_log].iter().any(|&k| k > 14) as u32
    }

    fn write(&self, w: &mut Writer, residual: &[i32], order: usize) {
        let width = self.width();
        w.put(width - 4, 2);
        w.put(self.parts_log, 4);
        let each = residual.len() >> self.parts_log;
        for (p, part) in residual.chunks_exact(each).enumerate() {
            let k = self.k[p] as u32;
            w.put(k, width);
            let from = if p == 0 { order } else { 0 };
            part[from..].iter().for_each(|&v| w.rice(folded(v), k));
        }
    }
}

/// `log2`, good to four digits.
fn log2(x: f64) -> f64 {
    let bits = x.to_bits();
    let exponent = (bits >> 52) as i32 - 1023;
    let m = f64::from_bits((bits & ((1 << 52) - 1)) | (1023 << 52)) / std::f64::consts::SQRT_2;
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let ln = 2.0 * s * (1.0 + s2 * (1.0 / 3.0 + s2 * (0.2 + s2 / 7.0)));
    exponent as f64 + 0.5 + ln * std::f64::consts::LOG2_E
}

/// The predictor that fits a block of samples best; none if nothing can be predicted.
fn find_lpc(x: &[i32], window: &[f64], windowed: &mut Vec<f64>) -> Option<Lpc> {
    let n = x.len();
    let most = MAX_LPC.min(n / 4);
    if most == 0 {
        return None;
    }
    // How alike the block is to itself, so many samples later.
    windowed.clear();
    windowed.resize(MAX_LPC, 0.0);
    windowed.extend(x.iter().zip(window).map(|(&x, w)| x as f64 * w));
    let mut alike = [0.0f64; MAX_LPC + 1];
    for span in windowed.windows(MAX_LPC + 1) {
        let now = span[MAX_LPC];
        for (a, &past) in alike.iter_mut().zip(span) {
            *a += now * past;
        }
    }
    alike.reverse();
    if alike[0] <= 0.0 {
        return None;
    }

    // Levinson and Durbin: the best coefficients of every order, each from those before.
    let mut c = [0.0f64; MAX_LPC];
    let mut error = alike[0];
    let mut best = (f64::MAX, 0, c);
    for order in 0..most {
        let mut r = alike[order + 1];
        for j in 0..order {
            r -= c[j] * alike[order - j];
        }
        r /= error;
        let before = c;
        c[order] = r;
        for j in 0..order {
            c[j] = before[j] - r * before[order - 1 - j];
        }
        error *= 1.0 - r * r;
        if error <= 0.0 || !error.is_finite() {
            // Predicted without a rest: as good as it gets.
            best = (0.0, order + 1, c);
            break;
        }
        // The bits of what is left when it is spread as sound is, and of the coefficients.
        let each = (0.5 * log2(error * 0.5 / n as f64)).max(0.0);
        let bits = each * (n - order - 1) as f64 + ((order + 1) as u32 * (PRECISION + 16)) as f64;
        if bits < best.0 {
            best = (bits, order + 1, c);
        }
    }
    let (_, order, c) = best;

    // In whole numbers; what rounding leaves goes on to the next.
    let largest = c[..order].iter().fold(0.0f64, |m, c| m.max(c.abs()));
    if largest <= 0.0 || !largest.is_finite() {
        return None;
    }
    let exponent = (largest.to_bits() >> 52) as i32 - 1022;
    let shift = (PRECISION as i32 - 1 - exponent).min(15);
    if shift < 0 {
        return None;
    }
    let limit = 1 << (PRECISION - 1);
    let mut q = [0; MAX_LPC];
    let mut rest = 0.0;
    for (q, c) in q[..order].iter_mut().zip(c) {
        let exact = c * (1u32 << shift) as f64 + rest;
        *q = (exact.round() as i32).clamp(-limit, limit - 1);
        rest = exact - *q as f64;
    }
    Some(Lpc {
        order,
        shift: shift as u32,
        q,
    })
}

impl Lpc {
    /// Writes what the prediction leaves over of samples of `bits` bits. False when that is more
    /// than 32 bits can hold.
    fn residual(&self, x: &[i32], bits: u32, out: &mut Vec<i32>) -> bool {
        let q = &self.q[..self.order];
        let most = q.iter().map(|q| q.unsigned_abs() as u64).sum::<u64>() << (bits - 1);
        out.clear();
        out.resize(x.len(), 0);
        let (_, left) = out.split_at_mut(self.order);
        if most > i32::MAX as u64 {
            for (i, v) in left.iter_mut().enumerate() {
                let past = x[i..i + self.order].iter().rev();
                let sum: i64 = q.iter().zip(past).map(|(&q, &p)| q as i64 * p as i64).sum();
                let rest = x[i + self.order] as i64 - (sum >> self.shift);
                if rest.unsigned_abs() >= 1 << 30 {
                    return false;
                }
                *v = rest as i32;
            }
            return true;
        }
        for (j, &q) in q.iter().enumerate() {
            for (v, &p) in left.iter_mut().zip(&x[self.order - 1 - j..]) {
                *v += q * p;
            }
        }
        for (v, &x) in left.iter_mut().zip(&x[self.order..]) {
            *v = x - (*v >> self.shift);
        }
        true
    }
}

/// The order of the polynomial that leaves the least over, and what it leaves.
fn best_fixed(x: &[i32], out: &mut Vec<i32>) -> usize {
    let mut sums = [0u64; 5];
    let mut last = [0i32; 4];
    for (i, &x) in x.iter().enumerate() {
        let mut d = x;
        // (The first four samples have no fourth difference: they count for none.)
        let counts = (i >= 4) as u64;
        sums[0] += counts * d.unsigned_abs() as u64;
        for (last, sum) in last.iter_mut().zip(&mut sums[1..]) {
            let next = d - *last;
            *last = d;
            d = next;
            *sum += counts * d.unsigned_abs() as u64;
        }
    }
    let order = (0..5)
        .min_by_key(|&o| sums[o])
        .unwrap_or(0)
        .min(x.len() - 1);
    out.clear();
    out.extend_from_slice(x);
    for o in 0..order {
        for i in (o + 1..out.len()).rev() {
            out[i] -= out[i - 1];
        }
    }
    order
}

/// A channel of a block and the way it is written.
struct Channel {
    /// The samples without the lowest bits that are 0 in all of them.
    x: Vec<i32>,
    wasted: u32,
    /// The bits of a sample that remain.
    bits: u32,
    predictor: Predictor,
    residual: Vec<i32>,
    rice: Rice,
    /// What it takes, in bits.
    size: u64,
}

impl Channel {
    fn new() -> Channel {
        Channel {
            x: Vec::with_capacity(BLOCK),
            wasted: 0,
            bits: 16,
            predictor: Predictor::Verbatim,
            residual: Vec::with_capacity(BLOCK),
            rice: Rice {
                parts_log: 0,
                k: [0; 1 << MAX_PARTS_LOG],
                bits: 0,
            },
            size: 0,
        }
    }

    /// Finds the smallest way to write samples of `bits` bits.
    fn plan(&mut self, samples: impl Iterator<Item = i32>, bits: u32, work: &mut Work) {
        self.x.clear();
        self.x.extend(samples);
        self.wasted = 0;
        self.bits = bits;
        let first = self.x[0];
        let (mut any, mut other) = (0, 0);
        for &x in &self.x {
            any |= x;
            other |= x ^ first;
        }
        if other == 0 {
            self.predictor = Predictor::Constant;
            self.size = 8 + bits as u64;
            return;
        }
        self.wasted = any.trailing_zeros();
        if self.wasted > 0 {
            self.bits -= self.wasted;
            self.x.iter_mut().for_each(|x| *x >>= self.wasted);
        }
        let bits = self.bits as u64;
        self.predictor = Predictor::Verbatim;
        self.size = self.x.len() as u64 * bits;

        let order = best_fixed(&self.x, &mut work.residual);
        let rice = Rice::best(&work.residual, order);
        let size = order as u64 * bits + rice.bits;
        self.keep_smaller(Predictor::Fixed(order), rice, size, work);
        if let Some(lpc) = find_lpc(&self.x, &work.window, &mut work.windowed) {
            if lpc.residual(&self.x, self.bits, &mut work.residual) {
                let rice = Rice::best(&work.residual, lpc.order);
                let size = lpc.order as u64 * (bits + PRECISION as u64) + 9 + rice.bits;
                self.keep_smaller(Predictor::Lpc(lpc), rice, size, work);
            }
        }
        self.size += 8 + self.wasted as u64;
    }

    fn keep_smaller(&mut self, predictor: Predictor, rice: Rice, size: u64, work: &mut Work) {
        if size < self.size {
            self.predictor = predictor;
            self.rice = rice;
            self.size = size;
            std::mem::swap(&mut self.residual, &mut work.residual);
        }
    }

    fn write(&self, w: &mut Writer) {
        let kind = match self.predictor {
            Predictor::Constant => 0,
            Predictor::Verbatim => 1,
            Predictor::Fixed(order) => 8 + order,
            Predictor::Lpc(lpc) => 31 + lpc.order,
        };
        w.put((kind as u32) << 1 | (self.wasted > 0) as u32, 8);
        if self.wasted > 0 {
            w.zeros(self.wasted - 1);
        }
        let mut start = |n: usize| self.x[..n].iter().for_each(|&x| w.put_signed(x, self.bits));
        match self.predictor {
            Predictor::Constant => start(1),
            Predictor::Verbatim => start(self.x.len()),
            Predictor::Fixed(order) => {
                start(order);
                self.rice.write(w, &self.residual, order);
            }
            Predictor::Lpc(lpc) => {
                start(lpc.order);
                w.put(PRECISION - 1, 4);
                w.put(lpc.shift, 5);
                for &q in &lpc.q[..lpc.order] {
                    w.put_signed(q, PRECISION);
                }
                self.rice.write(w, &self.residual, lpc.order);
            }
        }
    }
}

/// Room that is used again for every channel.
struct Work {
    /// How much each sample of a block counts when a predictor is sought: those at its ends
    /// less, as nothing before and after them is known.
    window: Vec<f64>,
    windowed: Vec<f64>,
    residual: Vec<i32>,
}

/// Flat, with soft ends of a quarter each.
fn window(n: usize) -> Vec<f64> {
    let quarter = (n / 4).max(1) as f64;
    (0..n)
        .map(|i| {
            let from_end = i.min(n - 1 - i) as f64 + 0.5;
            let x = (from_end / quarter).min(1.0);
            x * x * (3.0 - 2.0 * x)
        })
        .collect()
}

/// A number in the way of UTF-8, up to 31 bits.
fn put_number(out: &mut Vec<u8>, n: u32) {
    if n < 0x80 {
        out.push(n as u8);
        return;
    }
    // So many bytes of six bits follow the first.
    let more = (1..6).find(|m| n >> (6 * m + 6 - m) == 0).unwrap_or(5);
    let first = (0xFF00u32 >> (more + 1)) as u8;
    out.push(first | (n >> (6 * more)) as u8);
    for m in (0..more).rev() {
        out.push(0x80 | (n >> (6 * m)) as u8 & 0x3F);
    }
}

/// The start of a frame: `pair` as the format numbers the ways to write two channels.
fn put_head(out: &mut Vec<u8>, number: u32, frames: usize, rate: u32, pair: u8) {
    let start = out.len();
    let size = if frames == BLOCK { 12 } else { 7 };
    let (rate_code, rate_more) = match rate {
        88_200 => (1, None),
        176_400 => (2, None),
        192_000 => (3, None),
        8_000 => (4, None),
        16_000 => (5, None),
        22_050 => (6, None),
        24_000 => (7, None),
        32_000 => (8, None),
        44_100 => (9, None),
        48_000 => (10, None),
        96_000 => (11, None),
        0..=0xFFFF => (13, Some(rate as u16)),
        _ => (0, None),
    };
    out.extend([0xFF, 0xF8, size << 4 | rate_code, pair << 4 | 4 << 1]);
    put_number(out, number);
    if size == 7 {
        out.extend(((frames - 1) as u16).to_be_bytes());
    }
    if let Some(rate) = rate_more {
        out.extend(rate.to_be_bytes());
    }
    out.push(crc8(&out[start..]));
}

/// Writes a FLAC file: interleaved samples, two channels or (for any other number) one. The
/// file can say rates from 1 to 655,350.
pub fn encode(samples: &[i16], channels: u8, rate: u32) -> Vec<u8> {
    let frames = samples.len() / if channels == 2 { 2 } else { 1 };
    let mut encoder = Encoder::new(channels, rate, frames);
    encoder.add(samples);
    encoder.finish()
}

/// Writes a FLAC file of sound that comes in parts, or is taken in parts since all of it at once
/// would take too long. In whatever parts, the file is that of [`encode`].
pub struct Encoder {
    count: usize,
    rate: u32,
    out: Vec<u8>,
    blocks: Blocks,
    md5: Md5,
    /// Samples that do not fill a block yet.
    rest: Vec<i16>,
    /// The samples that came.
    samples: usize,
}

/// What writes one block after the other.
struct Blocks {
    work: Work,
    /// The channels, and for two their middle and their difference.
    planned: Vec<Channel>,
    written: u32,
    smallest: usize,
    largest: usize,
}

impl Encoder {
    /// The bytes at the start of a file that are filled in by [`finish`](Self::finish), as they
    /// say what is known then.
    pub const HEAD: usize = 42;

    /// As [`encode`]; `frames` is how many will come, as far as that is known.
    pub fn new(channels: u8, rate: u32, frames: usize) -> Encoder {
        let count = if channels == 2 { 2 } else { 1 };
        let mut out = Vec::with_capacity(frames * count * 5 / 4 + 256);
        out.extend_from_slice(b"fLaC");
        // The one block before the sound.
        out.extend([0x80, 0, 0, 34]);
        out.resize(Encoder::HEAD, 0);
        Encoder {
            count,
            rate: rate.clamp(1, 655_350),
            out,
            blocks: Blocks {
                work: Work {
                    window: window(BLOCK),
                    windowed: Vec::new(),
                    residual: Vec::new(),
                },
                planned: (0..if count == 2 { 4 } else { 1 })
                    .map(|_| Channel::new())
                    .collect(),
                written: 0,
                smallest: usize::MAX,
                largest: 0,
            },
            md5: Md5::new(),
            rest: Vec::new(),
            samples: 0,
        }
    }

    /// Takes the next samples, interleaved. A block is written when there are 4096 frames for
    /// it: that is where the time goes.
    pub fn add(&mut self, mut samples: &[i16]) {
        let whole = BLOCK * self.count;
        self.samples += samples.len();
        if !self.rest.is_empty() {
            let (more, after) = samples.split_at((whole - self.rest.len()).min(samples.len()));
            self.rest.extend_from_slice(more);
            samples = after;
            if self.rest.len() < whole {
                return;
            }
            self.md5.add(&self.rest);
            self.blocks
                .write(&self.rest, self.count, self.rate, &mut self.out);
            self.rest.clear();
        }
        let blocks = samples.chunks_exact(whole);
        self.rest.extend_from_slice(blocks.remainder());
        for block in blocks {
            self.md5.add(block);
            self.blocks
                .write(block, self.count, self.rate, &mut self.out);
        }
    }

    /// How many samples have come.
    pub fn samples(&self) -> usize {
        self.samples
    }

    /// The file as far as it is written. All behind [`HEAD`](Self::HEAD) stays as it is.
    pub fn written(&self) -> &[u8] {
        &self.out
    }

    /// Writes the last, shorter block and the head, and gives the file.
    pub fn finish(mut self) -> Vec<u8> {
        let count = self.count;
        let frames = self.samples / count;
        // (A frame that is not whole is none.)
        self.rest.truncate(self.rest.len() / count * count);
        if !self.rest.is_empty() {
            self.blocks
                .write(&self.rest, count, self.rate, &mut self.out);
        }
        let sum = self.md5.finish(&self.rest);
        let Blocks {
            smallest, largest, ..
        } = self.blocks;
        let mut info = Vec::with_capacity(34);
        let mut w = Writer::new(&mut info);
        w.put(BLOCK as u32, 16);
        w.put(BLOCK as u32, 16);
        w.put(if frames == 0 { 0 } else { smallest as u32 }, 24);
        w.put(largest as u32, 24);
        w.put(self.rate, 20);
        w.put(count as u32 - 1, 3);
        w.put(15, 5);
        w.put((frames as u64 >> 32) as u32 & 0xF, 4);
        w.put(frames as u32, 32);
        w.finish();
        info.extend(sum);
        self.out[8..Encoder::HEAD].copy_from_slice(&info);
        self.out
    }
}

impl Blocks {
    fn write(&mut self, block: &[i16], count: usize, rate: u32, out: &mut Vec<u8>) {
        let Blocks { work, planned, .. } = self;
        let n = block.len() / count;
        if n != work.window.len() {
            work.window = window(n);
        }
        let start = out.len();
        let (pair, written) = if count == 1 {
            planned[0].plan(block.iter().map(|&x| x as i32), 16, work);
            (0, [0, 0])
        } else {
            let (pairs, _) = block.as_chunks::<2>();
            let both = || pairs.iter().map(|f| (f[0] as i32, f[1] as i32));
            planned[0].plan(both().map(|(l, _)| l), 16, work);
            planned[1].plan(both().map(|(_, r)| r), 16, work);
            planned[2].plan(both().map(|(l, r)| (l + r) >> 1), 16, work);
            planned[3].plan(both().map(|(l, r)| l - r), 17, work);
            // Left and right, left and side, side and right, middle and side.
            [(1, [0, 1]), (8, [0, 3]), (9, [3, 1]), (10, [2, 3])]
                .into_iter()
                .min_by_key(|(_, [a, b])| planned[*a].size + planned[*b].size)
                .unwrap_or((1, [0, 1]))
        };
        put_head(out, self.written, n, rate, pair);
        let mut w = Writer::new(out);
        for &c in &written[..count] {
            planned[c].write(&mut w);
        }
        w.finish();
        let sum = crc16(&out[start..]);
        out.extend(sum.to_be_bytes());
        self.written += 1;
        self.smallest = self.smallest.min(out.len() - start);
        self.largest = self.largest.max(out.len() - start);
    }
}
