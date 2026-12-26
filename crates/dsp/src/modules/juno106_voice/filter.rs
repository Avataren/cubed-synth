//! The voice's low-pass and the high-pass behind the voices.

use super::super::kit::flush;
use super::laws;
use super::INNER;

/// Four equal one-pole low-passes in a row, the last fed back to the first, turned
/// round. At the frequency where each turns the wave by an eighth of a cycle the
/// loop closes on itself: there is the resonance, and with more feedback than the four
/// lose the filter sings by itself.
///
/// The loop is solved for each sample, not run a sample late, so the resonance sits at
/// the frequency it is told. (Zavalishin, "The Art of VA Filter Design", chapter 5, for the
/// structure.) Two things in it bend: the amplifier of the feedback, and each stage, which can
/// pass only so much current. A stage is slowed by a loud wave above the cutoff, and that is
/// what tames the singing under a loud sub: it is softer then, and flat by a semitone.
///
/// With the resonance at nothing the stages are straight, which takes less than half the time.
/// A saw's strongest partials are then out by 0.1 dB, all sources at full by up to 1.1.
#[derive(Default)]
pub struct Ladder {
    stages: [f32; 4],
    /// The stages' coefficient and the feedback at the end of the last segment.
    pole: f32,
    feedback: f32,
    /// What the feedback's amplifier passed of its wave in the last sample.
    passed: f32,
}

/// `tan(pi * hz / rate)`, up to 0.45 of the rate; there the stages' slope is steeper
/// than the instrument's, above 40 kHz.
///
/// A filter that sings stops at about 25 kHz instead. The instrument's goes on up to 50, but
/// here the overtones of its own bending would come back down from the rate as a whistle:
/// from a quarter of the rate they come back where they are. It sings on up there, unheard,
/// and so is there at once when an LFO or an envelope brings it down again.
fn warp(hz: f32, feedback: f32, rate: f32) -> f32 {
    let highest = (0.273 + (4.0 - feedback)).max(0.273).min(0.45);
    (std::f32::consts::PI * (hz / rate).max(0.0).min(highest)).tan()
}

impl Ladder {
    /// Out of silence: at rest, or singing already if it does that by itself. (In the
    /// instrument the filters are never switched off.) `phase` is where the singing is.
    pub fn start(&mut self, hz: f32, feedback: f32, inner: f32, phase: f32) {
        self.feedback = feedback;
        self.pole = Self::coefficient(hz, self.feedback, inner);
        self.passed = 1.0;
        let swing = laws::singing_swing(self.feedback);
        // Each stage lags an eighth of a cycle and loses a factor of sqrt(2).
        self.stages = std::array::from_fn(|k| {
            let before = (3 - k) as f32;
            let turn = std::f32::consts::TAU * (phase + 0.125 * before);
            swing * std::f32::consts::SQRT_2.powf(before) * turn.sin()
        });
    }

    fn coefficient(hz: f32, feedback: f32, inner: f32) -> f32 {
        let g = warp(hz * laws::trimmed(feedback), feedback, inner);
        g / (1.0 + g)
    }

    /// A segment in place, the cutoff going to `hz` and the feedback to `feedback`.
    pub fn run(&mut self, x: &mut [f32; INNER], hz: f32, feedback: f32, inner: f32) {
        const EACH: f32 = 1.0 / INNER as f32;
        let to = Self::coefficient(hz, feedback, inner);
        let (p, k) = (self.pole, self.feedback);
        let (p_step, k_step) = ((to - p) * EACH, (feedback - k) * EACH);
        (self.pole, self.feedback) = (to, feedback);
        if k == 0.0 && feedback == 0.0 {
            self.straight(x, p, p_step);
        } else {
            self.bending(x, (p, p_step), (k, k_step));
        }
        flush(&mut self.stages);
    }

    /// Without a loop, and so without any that would hold the processor up.
    fn straight(&mut self, x: &mut [f32; INNER], mut p: f32, p_step: f32) {
        let mut held = self.stages;
        for x in x.iter_mut() {
            p += p_step;
            let (y, sums) = Cascade::at(p, &held);
            let made = y.map_with(*x, &sums);
            for (s, y) in held.iter_mut().zip(made) {
                *s = 2.0 * y - *s;
            }
            *x = made[3];
        }
        self.stages = held;
    }

    /// With the loop: each value with its step a sample.
    fn bending(
        &mut self,
        x: &mut [f32; INNER],
        (mut p, p_step): (f32, f32),
        (mut k, k_step): (f32, f32),
    ) {
        const N: f32 = INNER as f32;
        // What the loop makes of a small swing. It only says how far things bend, so
        // a straight line through the segment is close enough, and saves a division.
        let small = |p: f32, k: f32| 1.0 / (1.0 + k * p * p * p * p);
        let mut open = small(p, k);
        let open_step = (small(self.pole, self.feedback) - open) * (1.0 / N);
        let mut held = self.stages;
        let mut passed = self.passed;
        for x in x.iter_mut() {
            p += p_step;
            k += k_step;
            open += open_step;
            let input = *x * (1.0 + laws::MAKE_UP * k);
            // First as if no stage bent: that says how far each has to go, and so how much
            // slower it is.
            let (y, sums) = Cascade::at(p, &held);
            let near = (y.0[3] * input + sums[3]) * open;
            let first = input - k * passed * near;
            let y = y.map_with(first, &sums);
            let way = [first - y[0], y[0] - y[1], y[1] - y[2], y[2] - y[3]];
            let g = p / (1.0 - p);
            let mut part = [0.0f32; 4];
            for (part, way) in part.iter_mut().zip(way) {
                let (over, under) = bent(way, 1.0 / laws::STAGE_SWING);
                let over = g * over;
                *part = over / (under + over);
            }
            // Then each at its own speed: `gain` is what comes through as far as this stage,
            // `sum` what the stages hold of it.
            let (mut gain, mut sum) = (1.0, 0.0);
            let (mut gains, mut sums) = ([0.0f32; 4], [0.0f32; 4]);
            for i in 0..4 {
                gain *= part[i];
                sum = part[i] * sum + (1.0 - part[i]) * held[i];
                (gains[i], sums[i]) = (gain, sum);
            }
            // The output with no feedback, and with what the amplifier passes at the swing
            // there is.
            let free = gain * input + sum;
            let (over, under) = bent(free * open, laws::DRIVE);
            let back = k * over;
            let out = free / (under + back * gain);
            passed = over / under;
            let u = input - out * back;
            for i in 0..4 {
                held[i] = 2.0 * (gains[i] * u + sums[i]) - held[i];
            }
            *x = out * under;
        }
        self.stages = held;
        self.passed = passed;
    }
}

/// Four equal straight stages: a stage gives `p * in + (1 - p) * held`, so each one's output is
/// a gain times the first one's input, and a sum of what the stages hold.
struct Cascade([f32; 4]);

impl Cascade {
    #[inline(always)]
    fn at(p: f32, held: &[f32; 4]) -> (Cascade, [f32; 4]) {
        let [s1, s2, s3, s4] = *held;
        let q = 1.0 - p;
        let (p2, p3) = (p * p, p * p * p);
        let sums = [
            q * s1,
            q * (p * s1 + s2),
            q * (p2 * s1 + (p * s2 + s3)),
            q * (p2 * (p * s1 + s2) + (p * s3 + s4)),
        ];
        (Cascade([p, p2, p3, p2 * p2]), sums)
    }

    #[inline(always)]
    fn map_with(&self, input: f32, sums: &[f32; 4]) -> [f32; 4] {
        std::array::from_fn(|i| self.0[i] * input + sums[i])
    }
}

/// `tanh(drive * x) / (drive * x)`, what an amplifier passes of a swing `x`, as a fraction:
/// right within 1 % up to a `drive * x` of 2, 5 % up to 3 and 12 % at 4.
#[inline(always)]
fn bent(x: f32, drive: f32) -> (f32, f32) {
    let x2 = (drive * drive) * (x * x);
    (15.0 + x2, 15.0 + 6.0 * x2)
}

/// The high-pass switch, which all voices share in the instrument. As it is linear, each
/// voice can have its own.
///
/// The lowest position is none at all but an amplifier for the bass beside the straight
/// way: 10.5 dB more at the bottom, 1.4 dB everywhere (*Notes*, the diagram of the jack
/// board: 47 and 220 kilohms, 47 and 10 nanofarads at 47 kilohms, 22 nanofarads at 10 and
/// 100). The second is a wire, the other two are a capacitor of 15 and of 4.7 nanofarads
/// before 47 kilohms.
pub struct HighPass {
    /// `b0 b1 b2 a1 a2` for each position.
    positions: [[f32; 5]; 4],
    at: usize,
    state: [f32; 2],
}

impl HighPass {
    pub fn new(sample_rate: f32) -> HighPass {
        let k = 2.0 * sample_rate as f64;
        // Polynomials in `s`, which is `k (z - 1) / (z + 1)`: no higher than they are, or
        // there would be a pole at half the rate that only the arithmetic holds still.
        let second = |p: [f64; 3]| {
            let (x, y) = (p[1] * k, p[2] * k * k);
            [p[0] + x + y, 2.0 * (p[0] - y), p[0] - x + y]
        };
        let ready =
            |b: [f64; 3], a: [f64; 3]| [b[0], b[1], b[2], a[1], a[2]].map(|x| (x / a[0]) as f32);
        let boost = {
            let (r, c, more) = (47e3, 47e-9, 10e-9);
            let (series, back, c2) = (10e3, 100e3, 22e-9);
            let both = series * back / (series + back);
            // 1 + part * (1 + a s)(1 + b s) / ((1 + c s)(1 + d s))
            let part = 47.0 / 220.0 * (1.0 + back / series);
            let (a, b, c, d) = (r * c, both * c2, r * (c + more), back * c2);
            let over = [1.0 + part, (c + d) + part * (a + b), c * d + part * a * b];
            ready(second(over), second([1.0, c + d, c * d]))
        };
        let one = |farads: f64| {
            let t = 47e3 * farads * k;
            ready([t, -t, 0.0], [1.0 + t, 1.0 - t, 0.0])
        };
        let wire = [1.0, 0.0, 0.0, 0.0, 0.0];
        let positions = [boost, wire, one(15e-9), one(4.7e-9)];
        HighPass {
            positions,
            at: 1,
            state: [0.0; 2],
        }
    }

    pub fn set(&mut self, position: usize) {
        self.at = position.min(3);
    }

    pub fn run(&mut self, x: &mut [f32]) {
        let [b0, b1, b2, a1, a2] = self.positions[self.at];
        let [mut s1, mut s2] = self.state;
        for x in x {
            let y = b0 * *x + s1;
            s1 = b1 * *x - a1 * y + s2;
            s2 = b2 * *x - a2 * y;
            *x = y;
        }
        self.state = [s1, s2];
        flush(&mut self.state);
    }

    pub fn clear(&mut self) {
        self.state = [0.0; 2];
    }
}
