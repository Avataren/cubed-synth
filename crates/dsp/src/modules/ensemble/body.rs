//! What the bows play on: the average violin, viola, cello and double bass as curves over
//! frequency that stay in place while the pitch moves, and the hundreds of resonances and
//! near walls that make every partial of every seat arrive in a strength and a phase of its
//! own.

use cubed_simd::f32x4;
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

use crate::modules::kit::{exp2, Rng};

/// Where players sit: each has walls and wood of its own.
pub const SEATS: usize = 4;

/// The curve of a voice: from 32 Hz up, so many points to an octave.
const LOWEST: f32 = 5.0;
const STEPS: f32 = 6.0;
pub const POINTS: usize = 57;

/// The mean of many instruments of one kind.
struct Instrument {
    /// What the bridge's force (a sawtooth's: one over the number of the partial) is worth
    /// in the hall, Hz and dB: nothing below the air in the body, the wood, the hollow above
    /// it, the hill of the bridge and the fall behind that.
    curve: &'static [[f32; 2]],
    /// Where the round corner of the string begins to be heard, in Hz: more force moves it.
    corner: f32,
    /// The key in the middle of its range.
    middle: f32,
}

/// From the basses up. The violin's air at 280 Hz, its wood around 500 and its bridge's hill
/// at 2400 are where George Bissinger's averages over many violins have them, and it falls by
/// some 12 dB an octave above; the larger ones are its likes, lower by their size. The heights
/// are round numbers for a whole section in a room, which is flatter than one instrument.
const INSTRUMENTS: [Instrument; 4] = [
    Instrument {
        curve: &[
            [30.0, -12.0],
            [45.0, -2.0],
            [62.0, 5.0],
            [100.0, 7.0],
            [220.0, 5.5],
            [450.0, 4.0],
            [800.0, 0.5],
            [1000.0, -1.5],
            [1400.0, -5.0],
            [2000.0, -8.5],
            [2800.0, -14.0],
            [4000.0, -21.0],
            [6000.0, -27.0],
            [12000.0, -34.0],
        ],
        corner: 700.0,
        middle: 31.0,
    },
    Instrument {
        curve: &[
            [55.0, -10.0],
            [75.0, 1.0],
            [105.0, 5.0],
            [160.0, 4.0],
            [270.0, -1.0],
            [420.0, 2.0],
            [600.0, 3.0],
            [900.0, 1.5],
            [1300.0, -2.0],
            [2000.0, -1.0],
            [2800.0, -3.5],
            [4000.0, -8.5],
            [5700.0, -15.0],
            [8000.0, -21.0],
            [12000.0, -28.0],
        ],
        corner: 1400.0,
        middle: 46.0,
    },
    Instrument {
        curve: &[
            [100.0, -14.0],
            [150.0, -6.0],
            [210.0, -4.0],
            [320.0, -1.5],
            [450.0, 2.5],
            [750.0, 2.0],
            [1200.0, -1.5],
            [2000.0, 1.0],
            [2800.0, 0.0],
            [4000.0, -4.5],
            [5700.0, -10.5],
            [8000.0, -16.5],
            [12000.0, -25.0],
        ],
        corner: 2000.0,
        middle: 58.0,
    },
    Instrument {
        curve: &[
            [150.0, -16.0],
            [200.0, -8.0],
            [280.0, -5.0],
            [450.0, 0.0],
            [700.0, -2.5],
            [1100.0, -2.0],
            [1700.0, 0.0],
            [2500.0, 3.0],
            [3300.0, 2.0],
            [4500.0, 0.0],
            [6000.0, -3.5],
            [8000.0, -9.0],
            [12000.0, -14.0],
            [18000.0, -24.0],
        ],
        corner: 2800.0,
        middle: 72.0,
    },
];

/// The lowest key of the cellos, the violas and the violins, and over how many keys one
/// kind gives way to the next.
const CHANGE: [f32; 3] = [40.0, 54.0, 63.0];
const OVERLAP: f32 = 6.0;

/// How much rounder the string's corner is for each octave above the middle, in octaves.
const REACH: f32 = 0.45;

fn decibels(curve: &[[f32; 2]], hz: f32) -> f32 {
    let after = curve.iter().position(|[at, _]| *at > hz);
    match after {
        Some(0) => curve[0][1] - 24.0 * (curve[0][0] / hz).log2(),
        Some(i) => {
            let ([a, x], [b, y]) = (curve[i - 1], curve[i]);
            x + (y - x) * (hz / a).log2() / (b / a).log2()
        }
        None => curve[curve.len() - 1][1],
    }
}

/// The curves of all four, in dB at the points of [`Bodies`].
pub struct Kinds([[f32; POINTS]; INSTRUMENTS.len()]);

impl Kinds {
    pub fn build() -> Kinds {
        let at = |i: usize| exp2(LOWEST + i as f32 / STEPS);
        Kinds(std::array::from_fn(|kind| {
            std::array::from_fn(|i| decibels(INSTRUMENTS[kind].curve, at(i)))
        }))
    }
}

/// The bodies under one note.
#[derive(Clone)]
pub struct Bodies {
    curve: [f32; POINTS],
    /// Where the string's corner is, in Hz, and how far it is open already, in octaves.
    pub corner: f32,
    pub reach: f32,
}

impl Bodies {
    pub fn new() -> Bodies {
        Bodies {
            curve: [1.0; POINTS],
            corner: 2000.0,
            reach: 0.0,
        }
    }

    /// Whoever plays `hz`: `kind` 0 is whose range it is in, 1 to 4 the violins to the
    /// basses. `size` 2 is a body twice as long, `depth` how much of the curve is heard.
    pub fn seat(&mut self, kinds: &Kinds, hz: f32, kind: usize, size: f32, depth: f32) {
        let key = 69.0 + 12.0 * (hz.max(8.0) * (1.0 / 440.0)).log2();
        let at = match kind {
            // Smaller bodies are for higher notes: so is the place where they change.
            0 => {
                let key = key - 12.0 * size.log2();
                let over = |change: &f32| ((key - change) / OVERLAP + 0.5).max(0.0).min(1.0);
                CHANGE.iter().map(over).sum()
            }
            kind => (INSTRUMENTS.len() - kind.min(INSTRUMENTS.len())) as f32,
        };
        let low = (at as usize).min(INSTRUMENTS.len() - 2);
        let (a, b, part) = (&INSTRUMENTS[low], &INSTRUMENTS[low + 1], at - low as f32);
        let between = |x: f32, y: f32| x + (y - x) * part;
        // A body twice as long has the curve of a small one an octave down.
        let shift = STEPS * size.log2();
        let whole = shift.floor();
        let rest = shift - whole;
        let (one, two) = (&kinds.0[low], &kinds.0[low + 1]);
        for (i, point) in self.curve.iter_mut().enumerate() {
            let near = |i: i32| {
                let i = i.clamp(0, POINTS as i32 - 1) as usize;
                between(one[i], two[i])
            };
            let place = i as i32 + whole as i32;
            let db = near(place) + rest * (near(place + 1) - near(place));
            *point = exp2(db * depth * 0.166_096_4);
        }
        self.corner = between(a.corner, b.corner) / size;
        self.reach = REACH / 12.0 * (key - between(a.middle, b.middle));
    }

    /// The curve at `octave` (the logarithm of the frequency in Hz).
    #[inline(always)]
    pub fn at(&self, octave: f32) -> f32 {
        let place = ((octave - LOWEST) * STEPS)
            .max(0.0)
            .min((POINTS - 2) as f32);
        let i = (place as usize).min(POINTS - 2);
        let part = (place - i as f32).min(1.0);
        self.curve[i] + part * (self.curve[i + 1] - self.curve[i])
    }
}

/// Hz from one point of [`Hall`] to the next, and how many points.
const GRID_HZ: f32 = 6.0;
const GRID: usize = 3072;

/// What each seat's sound goes through on its way, by frequency: two independent sums of
/// echoes, real and imaginary part of each, on average as strong as what goes in.
pub struct Hall(Vec<[f32x4; 4]>);

impl Hall {
    pub fn build() -> Hall {
        // Echoes in time, 8192 points of 49152 a second: steps of 6 Hz.
        const SIZE: usize = 8192;
        const RATE: f32 = GRID_HZ * SIZE as f32;
        let fft = FftPlanner::<f32>::new().plan_fft_forward(SIZE);
        let mut rng = Rng::new(0x5ea7);
        let mut points = vec![[[0.0f32; SEATS]; 4]; GRID];
        for lane in 0..2 * SEATS {
            // Wood and air ring on for longer in the lows; the nearest walls answer a few
            // times in the next hundredths of a second.
            let mut heard = |seconds: f32, walls: f32| {
                let mut echo = vec![Complex::new(0.0, 0.0); SIZE];
                for (i, x) in echo.iter_mut().enumerate() {
                    let fall = exp2(-(i as f32) / (seconds * RATE));
                    x.re = fall * rng.bipolar() / (seconds * RATE * 0.24).sqrt();
                }
                for _ in 0..8 {
                    let late = 0.006 + 0.024 * rng.unit();
                    let strong = walls * exp2(-late / 0.02) * rng.bipolar();
                    echo[(late * RATE) as usize].re += strong;
                }
                fft.process(&mut echo);
                echo
            };
            let (low, high) = (heard(0.012, 0.6), heard(0.004, 0.6));
            let mut power = 0.0;
            let mut line: Vec<Complex<f32>> = (0..GRID)
                .map(|i| {
                    let hz = i as f32 * GRID_HZ;
                    let up = hz * hz / (hz * hz + 1.4e6);
                    let sum = low[i] * (1.0 - up).sqrt() + high[i] * up.sqrt();
                    power += sum.norm_sqr();
                    sum
                })
                .collect();
            let even = (GRID as f32 / power).sqrt();
            for (i, x) in line.iter_mut().enumerate() {
                *x *= even;
                // The two sides differ in what is shorter than the way between two ears
                // and two microphones.
                if lane >= SEATS {
                    let hz = i as f32 * GRID_HZ;
                    *x *= (hz * hz / (hz * hz + 1.2e5)).sqrt();
                }
                let part = 2 * (lane / SEATS);
                points[i][part][lane % SEATS] = x.re;
                points[i][part + 1][lane % SEATS] = x.im;
            }
        }
        let vector = |point: [[f32; SEATS]; 4]| point.map(f32x4::from_array);
        Hall(points.into_iter().map(vector).collect())
    }

    #[inline(always)]
    pub fn at(&self, hz: f32) -> [f32x4; 4] {
        let place = (hz * (1.0 / GRID_HZ)).max(0.0).min((GRID - 2) as f32);
        let i = (place as usize).min(GRID - 2);
        let part = f32x4::splat(place - i as f32);
        let (a, b) = (&self.0[i], &self.0[i + 1]);
        std::array::from_fn(|k| a[k] + part * (b[k] - a[k]))
    }
}
