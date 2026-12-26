//! The hair of the bows: noise in four bands, drawn once for all voices.

use cubed_simd::f32x4;
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

use crate::modules::kit::{sin_cycle, Rng};

pub const BANDS: usize = 4;
/// The middle of each band, in Hz, and what the first and the last are half open at.
pub const MIDDLE: [f32; BANDS] = [260.0, 850.0, 2700.0, 7500.0];
/// How much of white noise is in each.
pub const WIDE: [f32; BANDS] = [0.018, 0.055, 0.17, 0.27];
const LOWEST: f32 = 130.0;
const HIGHEST: f32 = 16_000.0;

/// Frames of it, and how many are there twice so that a stretch can be read in one go.
const SIZE: usize = 1 << 15;
pub const MORE: usize = 2048;

pub struct Hair([Vec<f32>; BANDS]);

impl Hair {
    /// Noise that is white through all bands together: its power is 1 up to half of 48 kHz.
    pub fn build(sample_rate: f32) -> Hair {
        let fft = FftPlanner::<f32>::new().plan_fft_inverse(SIZE);
        let mut rng = Rng::new(0x4a12);
        // From one middle to the next a band goes and the other comes, with the same power.
        let open = |band: usize, hz: f32| {
            let edge = |low: f32, high: f32| {
                let way = (hz / low).log2() / (high / low).log2();
                sin_cycle(0.25 * way.max(0.0).min(1.0))
            };
            let up = match band {
                0 => edge(LOWEST * 0.7, LOWEST * 1.4),
                _ => edge(MIDDLE[band - 1], MIDDLE[band]),
            };
            let down = match band {
                b if b + 1 == BANDS => edge(HIGHEST * 1.25, HIGHEST * 0.8),
                _ => edge(MIDDLE[band + 1], MIDDLE[band]),
            };
            up.min(down)
        };
        let part = 48_000.0 / sample_rate;
        Hair(std::array::from_fn(|band| {
            let mut wave = vec![Complex::new(0.0f32, 0.0); SIZE];
            for i in 1..SIZE / 2 {
                let hz = i as f32 * sample_rate / SIZE as f32;
                let size = open(band, hz) / (SIZE as f32 * part).sqrt();
                let turn = rng.unit();
                let x = Complex::new(sin_cycle(turn + 0.25), sin_cycle(turn)) * size;
                wave[i] = x;
                wave[SIZE - i] = x.conj();
            }
            fft.process(&mut wave);
            let around = wave.iter().chain(&wave[..MORE]);
            around.map(|x| x.re).collect()
        }))
    }
}

/// Where one voice reads it, a place for each side.
pub struct Reader {
    at: [usize; 2],
    gains: [f32; BANDS],
}

impl Reader {
    pub fn new(rng: &mut Rng) -> Reader {
        Reader {
            at: std::array::from_fn(|_| rng.next_u32() as usize % SIZE),
            gains: [0.0; BANDS],
        }
    }

    pub fn stop(&mut self) {
        self.gains = [0.0; BANDS];
    }

    /// Adds it to both sides on its way to the gains of `to`, which are there in `left`
    /// frames.
    #[inline(never)]
    pub fn play(&mut self, hair: &Hair, to: &[f32; BANDS], left: usize, sides: [&mut [f32]; 2]) {
        let [l, r] = sides;
        let n = l.len().min(r.len());
        let (l, r) = (&mut l[..n], &mut r[..n]);
        for ((band, gain), to) in hair.0.iter().zip(&mut self.gains).zip(to) {
            let step = (to - *gain) / left.max(1) as f32;
            if gain.max(*to) > 1e-7 {
                for (side, at) in [&mut *l, &mut *r].into_iter().zip(self.at) {
                    let noise = &band[at..at + n];
                    let (fours, last) = side.as_chunks_mut::<4>();
                    let (from, from_last) = noise.as_chunks::<4>();
                    let first = [0.0, 1.0, 2.0, 3.0].map(|i| *gain + step * i);
                    let (mut now, step4) = (f32x4::from_array(first), f32x4::splat(4.0 * step));
                    for (out, x) in fours.iter_mut().zip(from) {
                        *out = (f32x4::from_array(*out) + now * f32x4::from_array(*x)).to_array();
                        now += step4;
                    }
                    let now = now.to_array();
                    for ((out, x), now) in last.iter_mut().zip(from_last).zip(now) {
                        *out += now * x;
                    }
                }
            }
            *gain += step * n as f32;
        }
        self.at = self.at.map(|at| (at + n) % SIZE);
    }
}
