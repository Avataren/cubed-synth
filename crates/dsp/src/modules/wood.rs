//! The body of a bowed or plucked instrument: a violin, or one of its larger kin.
//!
//! What makes a violin's tone its own does not move with the note: the air in the
//! body and the first modes of the wood, each by itself, and above them hundreds of
//! modes so close together that a vibrato of a fifth of a semitone runs over their
//! hills and valleys. No two notes have the same colour, nor two moments of one.
//!
//! The low modes are resonators side by side. The many above are a small network of
//! four delays that feed each other (their echoes die as fast as the wood's), after a
//! filter that has the shape they have in common: the hill of the bridge between 2
//! and 3 kHz, the dip under it that keeps the tone from being nasal, and little above
//! 5 kHz.

use std::f32::consts::PI;

use super::kit::{exp2, sin_cycle};

const LOW: usize = 8;

/// A violin's: Hz, Q and gain of the modes that stand by themselves. The air, the
/// waist, the two of the whole body, and four of the plates.
const MODES: [(f32, f32, f32); LOW] = [
    (265.0, 7.0, 1.4),
    (385.0, 16.0, -0.95),
    (455.0, 13.0, 1.0),
    (520.0, 14.0, -0.75),
    (730.0, 12.0, 1.4),
    (865.0, 14.0, 1.15),
    (990.0, 13.0, 0.9),
    (1240.0, 14.0, -0.55),
];
/// Seconds round each of the network's delays, for a violin. No two have an echo
/// in common for long.
const LINES: [f32; 4] = [0.00278, 0.00454, 0.00633, 0.00826];
/// How long the plates ring, to -60 dB.
const RINGS: f32 = 0.065;
/// Below this the modes stand by themselves.
const CROSS: f32 = 1450.0;
/// The hill: Hz, Q, dB.
const HILL: (f32, f32, f32) = (2900.0, 0.9, 5.5);
const TOP: f32 = 9000.0;
/// The plates against the low modes.
const PLATES: f32 = 0.7;
/// What each side hears of the four delays.
const SIDES: [[f32; 4]; 2] = [[1.0, 0.6, -0.7, 0.4], [0.7, 0.9, -0.2, -0.75]];
/// The largest body, times a violin.
pub const LARGEST: f32 = 6.0;
/// The most frames worked out at once.
const CHUNK: usize = 64;

type V = [f32; 4];

/// A filter of the second order.
#[derive(Clone, Copy, Default)]
struct Second {
    b: [f32; 3],
    a: [f32; 2],
    s: [f32; 2],
}

impl Second {
    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        let one = 1.0 / a[0];
        self.b = b.map(|b| b * one);
        self.a = [a[1] * one, a[2] * one];
    }

    /// Sine and cosine of the angle of `hz`.
    fn angle(hz: f32, rate: f32) -> (f32, f32) {
        let turn = (hz / rate).min(0.45);
        (sin_cycle(turn), sin_cycle(turn + 0.25))
    }

    fn high_pass(&mut self, hz: f32, rate: f32) {
        let (sin, cos) = Second::angle(hz, rate);
        let wide = sin * std::f32::consts::FRAC_1_SQRT_2;
        let b = 0.5 * (1.0 + cos);
        self.set([b, -2.0 * b, b], [1.0 + wide, -2.0 * cos, 1.0 - wide]);
    }

    fn low_pass(&mut self, hz: f32, rate: f32) {
        let (sin, cos) = Second::angle(hz, rate);
        let wide = sin * std::f32::consts::FRAC_1_SQRT_2;
        let b = 0.5 * (1.0 - cos);
        self.set([b, 2.0 * b, b], [1.0 + wide, -2.0 * cos, 1.0 - wide]);
    }

    fn hill(&mut self, hz: f32, q: f32, db: f32, rate: f32) {
        let (sin, cos) = Second::angle(hz, rate);
        let root = exp2(db / 12.041_2);
        let (up, down) = (0.5 * sin / q * root, 0.5 * sin / q / root);
        self.set(
            [1.0 + up, -2.0 * cos, 1.0 - up],
            [1.0 + down, -2.0 * cos, 1.0 - down],
        );
    }

    #[inline(always)]
    fn next(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.s[0];
        self.s[0] = self.b[1] * x - self.a[0] * y + self.s[1];
        self.s[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    fn response(&self, z: C) -> C {
        let up = C(self.b[2], 0.0).times(z).plus(C(self.b[1], 0.0));
        let up = up.times(z).plus(C(self.b[0], 0.0));
        let down = C(self.a[1], 0.0).times(z).plus(C(self.a[0], 0.0));
        up.over(down.times(z).plus(C(1.0, 0.0)))
    }
}

/// A complex number.
#[derive(Clone, Copy, Default)]
struct C(f32, f32);

impl C {
    fn plus(self, o: C) -> C {
        C(self.0 + o.0, self.1 + o.1)
    }

    fn less(self, o: C) -> C {
        C(self.0 - o.0, self.1 - o.1)
    }

    fn times(self, o: C) -> C {
        C(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }

    fn over(self, o: C) -> C {
        let one = 1.0 / (o.0 * o.0 + o.1 * o.1).max(1e-20);
        let top = self.times(C(o.0, -o.1));
        C(top.0 * one, top.1 * one)
    }

    /// `e^(-i 2 pi turn)`.
    fn back(turn: f32) -> C {
        C(sin_cycle(turn + 0.25), -sin_cycle(turn))
    }
}

/// What the ear makes of the power at `hz` (the weighting of ITU-R BS.1770).
pub fn ear(hz: f32) -> f32 {
    let (low, high) = (hz * (1.0 / 38.0), hz * (1.0 / 1500.0));
    let low = low * low / (1.0 + low * low);
    low * low * (1.0 + 2.5 * high * high) / (1.0 + high * high)
}

pub struct Wood {
    rate: f32,
    size: f32,
    modes: Modes,
    shape: [Second; 3],
    /// The plates: each line a ring as long as its delay, and where it is read and
    /// written next.
    lines: [Vec<f32>; 4],
    delay: [usize; 4],
    at: [usize; 4],
    /// What a round trip leaves.
    keep: V,
    /// The plates against the low modes.
    loud: f32,
    /// How loud it still is.
    peak: f32,
}

type M = [f32; LOW];

/// The low modes: poles that turn and decay.
#[derive(Clone, Copy, Default)]
struct Modes {
    cos: M,
    sin: M,
    /// How much of the imaginary part goes with the real one, so that a mode
    /// radiates nothing at 0 Hz.
    tilt: M,
    left: M,
    right: M,
    re: M,
    im: M,
}

impl Wood {
    pub fn new(rate: f32) -> Wood {
        let line = |k: usize| vec![0.0; (LINES[k] * LARGEST * rate) as usize + 2];
        let mut wood = Wood {
            rate,
            size: 0.0,
            modes: Modes::default(),
            shape: [Second::default(); 3],
            lines: std::array::from_fn(line),
            delay: [2; 4],
            at: [0; 4],
            keep: [0.0; 4],
            loud: 0.0,
            peak: 0.0,
        };
        wood.tune(1.0);
        wood
    }

    /// The size for a new note: at once if the last one has died away.
    pub fn settle(&mut self, size: f32) {
        if self.peak < 0.002 {
            self.clear();
        }
        self.tune(size);
    }

    /// A body `size` times as large as a violin's. The delays keep their length while
    /// it sounds: a new one is heard from the next silence on.
    pub fn tune(&mut self, size: f32) {
        let size = size.max(0.3).min(LARGEST);
        if size == self.size {
            return;
        }
        let rate = self.rate;
        self.size = size;
        for (k, (hz, q, gain)) in MODES.iter().enumerate() {
            let hz = (hz / size).min(0.4 * rate);
            let radius = (-PI * hz / q / rate).exp();
            let (cos, sin) = (
                radius * sin_cycle(hz / rate + 0.25),
                radius * sin_cycle(hz / rate),
            );
            let m = &mut self.modes;
            (m.cos[k], m.sin[k], m.tilt[k]) = (cos, sin, (1.0 - cos) / sin);
            // The real part peaks at half the gain of the pole.
            let gain = gain * 2.0 * (1.0 - radius);
            // The modes do not radiate to all sides alike.
            let lean = if k % 2 == 0 { 0.2 } else { -0.2 };
            (m.left[k], m.right[k]) = (gain * (1.0 + lean), gain * (1.0 - lean));
        }
        // A larger one has a flatter hill, and less above it, though it is not as much
        // larger there as its air and its plates are.
        self.shape[0].high_pass(CROSS / size, rate);
        self.shape[1].hill(
            HILL.0 * size.powf(-0.6),
            HILL.1,
            HILL.2 * size.powf(-0.4),
            rate,
        );
        self.shape[2].low_pass(TOP * size.powf(-0.5), rate);
        self.loud = PLATES * size.powf(0.7);
        if self.peak == 0.0 {
            self.lengthen();
        }
    }

    fn lengthen(&mut self) {
        let ring = RINGS * self.size.powf(0.3);
        for (k, line) in LINES.iter().enumerate() {
            let frames = ((line * self.size * self.rate + 0.5) as usize)
                .max(2)
                .min(self.lines[k].len());
            self.delay[k] = frames;
            self.keep[k] = exp2(-9.965_784 * frames as f32 / self.rate / ring);
        }
        self.at = [0; 4];
    }

    /// Adds what the body makes of `x` to both sides.
    pub fn run(&mut self, x: &[f32], left: &mut [f32], right: &mut [f32]) {
        let mut peak = 0.0f32;
        for ((x, left), right) in x
            .chunks(CHUNK)
            .zip(left.chunks_mut(CHUNK))
            .zip(right.chunks_mut(CHUNK))
        {
            let n = x.len().min(left.len()).min(right.len());
            let mut push = [0.0f32; CHUNK];
            let [mut cut, mut hill, mut top] = self.shape;
            for (push, x) in push.iter_mut().zip(x) {
                // (The tiny offset keeps what feeds back out of the denormals.)
                *push = top.next(hill.next(cut.next(*x + 1e-18)));
            }
            self.shape = [cut, hill, top];
            let mut done = 0;
            while done < n {
                done += self.plates(&push[done..n], &mut left[done..n], &mut right[done..n]);
            }
            self.modes.run(&x[..n], &mut left[..n], &mut right[..n]);
            peak = left[..n].iter().fold(peak, |most, y| most.max(y.abs()));
        }
        // What is no number goes round and round.
        let modes = self.modes.re.iter().sum::<f32>();
        self.peak = if peak.is_finite() && modes.is_finite() {
            peak.max(0.9 * self.peak)
        } else {
            f32::MAX
        };
    }

    /// As many frames of the plates as there are until one of the lines goes round:
    /// how many that were.
    fn plates(&mut self, push: &[f32], left: &mut [f32], right: &mut [f32]) -> usize {
        let (at, delay) = (self.at, self.delay);
        let n = (0..4).fold(push.len(), |n, k| n.min(delay[k] - at[k]));
        let [l0, l1, l2, l3] = &mut self.lines;
        let (l0, l1) = (&mut l0[at[0]..at[0] + n], &mut l1[at[1]..at[1] + n]);
        let (l2, l3) = (&mut l2[at[2]..at[2] + n], &mut l3[at[3]..at[3] + n]);
        let (push, left, right) = (&push[..n], &mut left[..n], &mut right[..n]);
        let [k0, k1, k2, k3] = self.keep;
        let [sl, sr] = SIDES.map(|s| s.map(|s| s * self.loud));
        for i in 0..n {
            let (a, b, c, d) = (k0 * l0[i], k1 * l1[i], k2 * l2[i], k3 * l3[i]);
            left[i] += (a * sl[0] + b * sl[1]) + (c * sl[2] + d * sl[3]);
            right[i] += (a * sr[0] + b * sr[1]) + (c * sr[2] + d * sr[3]);
            let (sum, less) = (0.5 * (a + b), 0.5 * (a - b));
            let (sum2, less2) = (0.5 * (c + d), 0.5 * (c - d));
            l0[i] = sum + sum2 + push[i];
            l1[i] = less + less2 - push[i];
            l2[i] = sum - sum2 + push[i];
            l3[i] = less - less2 - push[i];
        }
        for k in 0..4 {
            self.at[k] = if at[k] + n < delay[k] { at[k] + n } else { 0 };
        }
        n
    }

    /// Whether anything is left to be heard. Call it once a block: it takes out what
    /// is no number.
    pub fn sounds(&mut self) -> bool {
        if self.peak > 1e6 || (self.peak > 0.0 && self.peak < 1e-6) {
            self.clear();
        }
        self.peak > 0.0
    }

    pub fn clear(&mut self) {
        if self.peak > 0.0 {
            (self.modes.re, self.modes.im) = ([0.0; LOW], [0.0; LOW]);
            for filter in &mut self.shape {
                filter.s = [0.0; 2];
            }
            for (line, delay) in self.lines.iter_mut().zip(self.delay) {
                line[..delay].fill(0.0);
            }
            self.peak = 0.0;
        }
        self.lengthen();
    }

    /// What a listener between the two sides gets of the power at `hz`.
    pub fn power(&self, hz: f32) -> f32 {
        let of = |(re, im): (f32, f32)| re * re + im * im;
        0.5 * (of(self.response(hz, 0)) + of(self.response(hz, 1)))
    }

    /// [`Wood::power`] of a whole band around `hz`: the hills of the plates are too
    /// narrow to be there or not for all of it.
    pub fn power_about(&self, hz: f32) -> f32 {
        let z = C::back((hz / self.rate).min(0.499));
        let (shape, low) = (self.shape(z), self.low(z, 0));
        let mut plates = 0.0;
        for (k, keep) in self.keep.iter().enumerate() {
            let both = SIDES[0][k] * SIDES[0][k] + SIDES[1][k] * SIDES[1][k];
            plates += 0.5 * both * keep * keep;
        }
        // Each time round the four share what is left.
        let left = self.keep.iter().map(|k| 0.25 * k * k).sum::<f32>();
        let plates = plates / (1.0 - left.min(0.99));
        (shape.0 * shape.0 + shape.1 * shape.1) * plates + (low.0 * low.0 + low.1 * low.1)
    }

    /// What a side (0 left, 1 right) makes of a sine at `hz`, real and imaginary.
    pub fn response(&self, hz: f32, side: usize) -> (f32, f32) {
        let turn = (hz / self.rate).min(0.499);
        let z = C::back(turn);
        let sum = self
            .low(z, side)
            .plus(self.shape(z).times(self.network(turn, side)));
        (sum.0, sum.1)
    }

    /// The low modes' part of it.
    fn low(&self, z: C, side: usize) -> C {
        let m = &self.modes;
        let gains = if side == 0 { &m.left } else { &m.right };
        let mut sum = C::default();
        for k in 0..LOW {
            // (re + i im)[n] = p (re + i im)[n-1] + x, and its mirror image.
            let (cos, sin) = (m.cos[k], m.sin[k]);
            let down = C(1.0, 0.0)
                .less(C(2.0 * cos, 0.0).times(z))
                .plus(C(cos * cos + sin * sin, 0.0).times(z.times(z)));
            let real = C(1.0, 0.0).less(C(cos, 0.0).times(z));
            let y = real.less(C(m.tilt[k] * sin, 0.0).times(z)).over(down);
            sum = sum.plus(C(gains[k] * y.0, gains[k] * y.1));
        }
        sum
    }

    /// What goes into the plates.
    fn shape(&self, z: C) -> C {
        self.shape.iter().fold(C(self.loud, 0.0), |all, filter| {
            all.times(filter.response(z))
        })
    }

    /// The plates' part of it: four equations, solved.
    fn network(&self, turn: f32, side: usize) -> C {
        const MIX: [V; 4] = [
            [0.5, 0.5, 0.5, 0.5],
            [0.5, -0.5, 0.5, -0.5],
            [0.5, 0.5, -0.5, -0.5],
            [0.5, -0.5, -0.5, 0.5],
        ];
        let mut rows = [[C::default(); 5]; 4];
        for (k, row) in rows.iter_mut().enumerate() {
            // Once round the delay.
            let around = C::back((turn * self.delay[k] as f32).fract());
            let g = around.times(C(self.keep[k], 0.0));
            for (j, mix) in MIX[k].iter().enumerate() {
                row[j] = C(-g.0 * mix, -g.1 * mix);
            }
            row[k].0 += 1.0;
            let push = if k % 2 == 0 { 1.0 } else { -1.0 };
            row[4] = C(g.0 * push, g.1 * push);
        }
        for i in 0..4 {
            let pivot = rows[i];
            for row in rows.iter_mut().skip(i + 1) {
                let part = row[i].over(pivot[i]);
                for (a, b) in row.iter_mut().zip(pivot) {
                    *a = a.less(part.times(b));
                }
            }
        }
        let mut y = [C::default(); 4];
        for i in (0..4).rev() {
            let known = (i + 1..4).fold(rows[i][4], |sum, j| sum.less(rows[i][j].times(y[j])));
            y[i] = known.over(rows[i][i]);
        }
        let parts = y.iter().zip(SIDES[side]);
        parts.fold(C::default(), |sum, (y, side)| {
            sum.plus(C(y.0 * side, y.1 * side))
        })
    }
}

impl Modes {
    /// Adds what the low modes make of `x` to both sides.
    fn run(&mut self, x: &[f32], left: &mut [f32], right: &mut [f32]) {
        let m = *self;
        let (mut re, mut im) = (m.re, m.im);
        for ((x, l), r) in x.iter().zip(left).zip(right) {
            let (mut yl, mut yr) = ([0.0f32; LOW], [0.0f32; LOW]);
            for k in 0..LOW {
                let a = m.cos[k] * re[k] - m.sin[k] * im[k] + *x;
                let b = m.sin[k] * re[k] + m.cos[k] * im[k];
                (re[k], im[k]) = (a, b);
                let y = a - m.tilt[k] * b;
                yl[k] = y * m.left[k];
                yr[k] = y * m.right[k];
            }
            // Folded in halves, which vectorizes where a plain sum would not.
            let fold = |y: &M| {
                let mut sum = [0.0f32; LOW / 2];
                for k in 0..LOW / 2 {
                    sum[k] = y[k] + y[k + LOW / 2];
                }
                (sum[0] + sum[2]) + (sum[1] + sum[3])
            };
            *l += fold(&yl);
            *r += fold(&yr);
        }
        (self.re, self.im) = (re, im);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    /// What comes out of the left side for a sine, by experiment.
    fn measured(wood: &mut Wood, hz: f32, rate: f32) -> f32 {
        let frames = (0.6 * rate) as usize;
        let x: Vec<f32> = (0..frames)
            .map(|i| (TAU * (hz / rate * i as f32).fract()).sin())
            .collect();
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        for ((x, l), r) in x
            .chunks(128)
            .zip(left.chunks_mut(128))
            .zip(right.chunks_mut(128))
        {
            wood.run(x, l, r);
        }
        let end = &left[frames / 2..];
        (2.0 * end.iter().map(|x| x * x).sum::<f32>() / end.len() as f32).sqrt()
    }

    #[test]
    fn it_answers_as_it_says_it_will() {
        for (rate, size) in [(48_000.0, 1.0), (44_100.0, 2.5)] {
            for hz in [110.0, 277.0, 700.0, 1500.0, 2600.0, 5000.0] {
                let mut wood = Wood::new(rate);
                wood.tune(size);
                let (re, im) = wood.response(hz, 0);
                let (said, is) = (re.hypot(im), measured(&mut wood, hz, rate));
                assert!(
                    (said - is).abs() < 0.03 * said + 0.002,
                    "{hz} Hz, size {size}: {said} said, {is} heard"
                );
            }
        }
    }

    #[test]
    fn a_band_has_the_power_that_its_partials_have_on_average() {
        for size in [1.0, 1.3, 3.6] {
            let mut wood = Wood::new(48_000.0);
            wood.tune(size);
            for hz in [2000.0, 3000.0, 4500.0] {
                let hz = hz / size;
                // An octave of it.
                let all = (0..400).map(|i| wood.power(hz * ((i as f32 - 200.0) / 400.0).exp2()));
                let about =
                    (0..400).map(|i| wood.power_about(hz * ((i as f32 - 200.0) / 400.0).exp2()));
                let off = 10.0 * (all.sum::<f32>() / about.sum::<f32>()).log10();
                assert!(off.abs() < 1.5, "{hz} Hz, size {size}: {off:.1} dB");
            }
        }
    }

    #[test]
    fn it_dies_away_at_every_rate_and_size_and_then_is_silent() {
        for rate in [8000.0, 22_050.0, 44_100.0, 96_000.0, 192_000.0] {
            for size in [0.1, 1.0, 2.4, 100.0] {
                let mut wood = Wood::new(rate);
                wood.settle(size);
                let mut last = 0.0;
                for block in 0..(1.5 * rate / 128.0) as usize {
                    // A click, and a size that changes while it sounds.
                    let mut x = [0.0f32; 128];
                    if block < 4 {
                        x[7] = 1.0;
                        wood.tune(size * (1.0 + 0.3 * block as f32));
                    }
                    let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
                    wood.run(&x, &mut left, &mut right);
                    last = left.iter().chain(&right).fold(0.0, |a: f32, y| {
                        assert!(
                            y.is_finite() && y.abs() < 8.0,
                            "{rate} Hz, size {size}: {y}"
                        );
                        a.max(y.abs())
                    });
                    if !wood.sounds() && block > 4 {
                        last = 0.0;
                        break;
                    }
                }
                assert!(last < 1e-6, "{rate} Hz, size {size}: {last}");
            }
        }
    }

    #[test]
    fn what_is_no_number_does_not_stay_in_it() {
        let mut wood = Wood::new(48_000.0);
        let (mut left, mut right) = ([0.0f32; 64], [0.0f32; 64]);
        wood.run(&[f32::NAN; 64], &mut left, &mut right);
        assert!(!wood.sounds());
        let (mut left, mut right) = ([0.0f32; 64], [0.0f32; 64]);
        wood.run(&[0.5; 64], &mut left, &mut right);
        assert!(left.iter().chain(&right).all(|y| y.is_finite()));
        assert!(wood.sounds());
    }
}
