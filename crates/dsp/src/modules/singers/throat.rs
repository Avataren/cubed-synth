//! What a throat does: the vowels of men and women, and how loud a note comes out of one.

use std::sync::OnceLock;

use super::super::kit::{exp2, sin_cycle};

/// The resonances of a throat that are followed one by one.
pub const FORMANTS: usize = 5;
/// ee, eh, ah, oh, oo, and mm with the lips closed.
pub const VOWELS: usize = 6;
/// Bass, tenor, alto, soprano.
const KINDS: usize = 4;

/// The formants of a sung vowel in Hz, from the lowest up.
type Row = [f32; FORMANTS];

/// Sung, not spoken: the larynx is low, the jaw follows the note, and a man's upper three
/// stand close together. In round numbers from the literature on singing, set against
/// recordings of single singers and of choirs.
const HZ: [[Row; KINDS]; VOWELS] = [
    [
        [270.0, 1_900.0, 2_500.0, 3_000.0, 3_400.0],
        [290.0, 2_000.0, 2_650.0, 3_150.0, 3_550.0],
        [320.0, 2_250.0, 2_950.0, 3_800.0, 4_700.0],
        [340.0, 2_400.0, 3_100.0, 4_000.0, 5_000.0],
    ],
    [
        [460.0, 1_600.0, 2_400.0, 2_900.0, 3_300.0],
        [490.0, 1_700.0, 2_550.0, 3_050.0, 3_450.0],
        [560.0, 1_900.0, 2_800.0, 3_700.0, 4_600.0],
        [600.0, 2_050.0, 2_950.0, 3_900.0, 4_900.0],
    ],
    [
        [585.0, 1_000.0, 2_400.0, 2_750.0, 3_150.0],
        [620.0, 1_060.0, 2_600.0, 2_950.0, 3_350.0],
        [680.0, 1_130.0, 2_750.0, 3_600.0, 4_500.0],
        [735.0, 1_200.0, 2_900.0, 3_850.0, 4_900.0],
    ],
    [
        [430.0, 770.0, 2_350.0, 2_700.0, 3_100.0],
        [460.0, 820.0, 2_500.0, 2_900.0, 3_300.0],
        [510.0, 890.0, 2_700.0, 3_500.0, 4_500.0],
        [540.0, 950.0, 2_850.0, 3_800.0, 4_900.0],
    ],
    [
        [300.0, 700.0, 2_200.0, 2_600.0, 3_050.0],
        [315.0, 730.0, 2_350.0, 2_800.0, 3_200.0],
        [345.0, 780.0, 2_600.0, 3_450.0, 4_400.0],
        [370.0, 820.0, 2_750.0, 3_700.0, 4_800.0],
    ],
    [
        [240.0, 1_000.0, 2_050.0, 2_650.0, 3_100.0],
        [250.0, 1_050.0, 2_150.0, 2_800.0, 3_250.0],
        [270.0, 1_150.0, 2_400.0, 3_400.0, 4_400.0],
        [290.0, 1_250.0, 2_500.0, 3_600.0, 4_700.0],
    ],
];

/// How wide they are, in Hz. A closed mouth sounds through the nose, whose walls damp it.
const WIDTHS: [Row; VOWELS] = [
    [70.0, 110.0, 110.0, 130.0, 170.0],
    [100.0, 130.0, 110.0, 130.0, 170.0],
    [190.0, 210.0, 110.0, 130.0, 170.0],
    [100.0, 120.0, 110.0, 130.0, 170.0],
    [80.0, 140.0, 120.0, 140.0, 180.0],
    [80.0, 300.0, 300.0, 350.0, 400.0],
];

/// What the lips let through above the lowest formant: a slope that begins this many times
/// lower than with an open mouth.
const LIPS: [f32; VOWELS] = [1.0, 1.0, 1.0, 1.0, 1.0, 0.25];

/// [`HZ`] in octaves, in which the vowels are mixed.
fn octaves() -> &'static [[Row; KINDS]; VOWELS] {
    static OCTAVES: OnceLock<[[Row; KINDS]; VOWELS]> = OnceLock::new();
    OCTAVES.get_or_init(|| HZ.map(|vowel| vowel.map(|row| row.map(f32::log2))))
}

/// How far the second formant goes with the second partial of a note so high that this
/// lies above it: sopranos who sing "ah" up there open the mouth until both are at home.
const PULLS: [f32; VOWELS] = [0.0, 0.3, 0.65, 0.4, 0.2, 0.0];

/// A vowel for every kind of voice.
#[derive(Clone, Copy)]
pub struct Vowel {
    /// Octaves of Hz, by formant and kind.
    hz: [[f32; KINDS]; FORMANTS],
    pub width: Row,
    pub lips: f32,
    pub pull: f32,
}

impl Vowel {
    /// Works out the tables, which takes the logarithms of all of them: not on the audio
    /// thread.
    pub fn prepare() {
        octaves();
    }

    /// The vowel at `at` along the row, 0 to 5: between two of them half way in music.
    pub fn at(at: f32) -> Vowel {
        let i = (at as usize).min(VOWELS - 2);
        let part = at - i as f32;
        let mix = |a: f32, b: f32| a + part * (b - a);
        let (from, to) = (&octaves()[i], &octaves()[i + 1]);
        Vowel {
            hz: std::array::from_fn(|k| {
                std::array::from_fn(|kind| mix(from[kind][k], to[kind][k]))
            }),
            width: std::array::from_fn(|k| mix(WIDTHS[i][k], WIDTHS[i + 1][k])),
            lips: mix(LIPS[i], LIPS[i + 1]),
            pull: mix(PULLS[i], PULLS[i + 1]),
        }
    }

    /// Formant `k` in octaves of Hz, for a voice from 0 (bass) to 1 (soprano).
    #[inline(always)]
    pub fn octaves(&self, k: usize, voice: f32) -> f32 {
        let at = voice * (KINDS - 1) as f32;
        let i = (at as usize).min(KINDS - 2);
        let row = &self.hz[k];
        row[i] + (at - i as f32) * (row[i + 1] - row[i])
    }
}

/// One singer's throat and cords, as far as they set how loud the note is.
pub struct Voice {
    /// The note, Hz.
    pub hz: f32,
    /// What lies above this many Hz is not there: half the sample rate.
    pub end: f32,
    /// The part of the cycle in which the cords are open.
    pub open: f32,
    /// Where the slope of the cords' sound begins, Hz.
    pub tilt: f32,
    /// What is above `bend` Hz is lifted by this much.
    pub lift: f32,
    pub bend: f32,
    /// And what is above `bright` Hz by this much more.
    pub shine: f32,
    pub bright: f32,
    pub formants: Row,
    pub widths: Row,
}

/// Between the lowest two formants and the upper three of an open vowel, Hz.
pub const BEND: f32 = 1_800.0;
/// Where the upper three begin, whatever the vowel, Hz.
pub const BRIGHT: f32 = 2_400.0;
/// Partials that are added up.
const PARTIALS: usize = 24;

impl Voice {
    /// The power of the note as an ear weighs it, from its partials; and the lowest of
    /// them, weighed too, as they are where the cycle begins.
    pub fn weigh(&self) -> (f32, [Line; LOW]) {
        let mut powers = [0.0f32; PARTIALS];
        let mut lines = [Line::default(); LOW];
        let shape: [[f32; 2]; FORMANTS] = std::array::from_fn(|k| {
            let hz = self.formants[k];
            let damp = self.widths[k] / hz;
            [1.0 / (hz * hz), damp * damp]
        });
        for (h, power) in powers.iter_mut().enumerate() {
            let n = (h + 1) as f32;
            let hz = n * self.hz;
            if hz > self.end {
                break;
            }
            let square = hz * hz;
            // The pulse x (2 - 3 x) over the open part, as a Fourier integral.
            let turn = std::f32::consts::TAU * n * self.open;
            let (sin, cos) = (sin_cycle(n * self.open), sin_cycle(n * self.open + 0.25));
            let r = 1.0 / turn;
            let (r2, r3) = (r * r, r * r * r);
            let re = 2.0 * (r2 * (cos - 1.0) + r * sin)
                - 3.0 * (r * sin + 2.0 * r2 * cos - 2.0 * r3 * sin);
            let im = 2.0 * (r * cos - r2 * sin)
                - 3.0 * (r * cos - 2.0 * r2 * sin - 2.0 * r3 * cos + 2.0 * r3);
            let scale = 2.0 * self.open * self.open;
            let mut p = scale * (re * re + im * im);
            p /= 1.0 + square / (self.tilt * self.tilt);
            // What a one-pole at `at` leaves of the partial, of what lies above it.
            let above = |at: f32| {
                let x = hz / at;
                let part = x / (1.0 + x * x);
                Line(x * part, part)
            };
            let bright = above(self.bright);
            let more = Line(self.lift + self.shine * bright.0, self.shine * bright.1);
            let Line(lifted, turned) = above(self.bend).times(more);
            let shelf = Line(1.0 + lifted, turned);
            p *= shelf.0 * shelf.0 + shelf.1 * shelf.1;
            for [near, damp] in shape {
                let x = square * near;
                p /= (1.0 - x) * (1.0 - x) + damp * x;
            }
            // Lows weigh less, and what is above 1.5 kHz somewhat more.
            let low = square / (square + 1_600.0);
            // (What no ear hears is not raised without end.)
            *power = p * (low * low).max(0.05) * (1.0 + 1.5 * square / (square + 2_250_000.0));
            if let Some(line) = lines.get_mut(h) {
                // The way it is turned: by the pulse, which ends with the cycle, by the
                // slope and by every resonance.
                let mut way = Line(re, im).times(Line(cos, sin));
                way = way.times(Line(1.0, -hz / self.tilt)).times(shelf);
                for [near, damp] in shape {
                    let x = square * near;
                    way = way.times(Line(1.0 - x, -(damp * x).sqrt()));
                }
                let long = (way.0 * way.0 + way.1 * way.1).max(1e-30);
                let size = (*power / long).sqrt();
                *line = Line(way.0 * size, way.1 * size);
            }
        }
        (powers.iter().sum(), lines)
    }
}

/// The lowest partials, those whose coming and going is heard as such.
pub const LOW: usize = 4;

/// A partial: its cosine's part and its sine's, a complex number.
#[derive(Clone, Copy, Default)]
pub struct Line(pub f32, pub f32);

impl Line {
    #[inline(always)]
    pub fn times(self, other: Line) -> Line {
        let (Line(a, b), Line(c, d)) = (self, other);
        Line(a * c - b * d, a * d + b * c)
    }
}

/// A resonance at `hz`, `width` Hz wide, as the two factors of
/// `y = (1 - b - c) x + b y1 + c y2`, which passes what lies far below it as it is.
#[inline(always)]
pub fn resonance(hz: f32, width: f32, seconds: f32) -> [f32; 2] {
    // exp(-pi x) as a power of two.
    const FALL: f32 = -std::f32::consts::PI * std::f32::consts::LOG2_E;
    let radius = exp2(FALL * width * seconds);
    [
        2.0 * radius * sin_cycle(hz * seconds + 0.25),
        -radius * radius,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vowel_is_the_table_s_and_between_two_in_between() {
        let ah = Vowel::at(2.0);
        assert!((ah.octaves(0, 1.0).exp2() - 735.0).abs() < 0.1);
        assert!((ah.octaves(1, 0.0).exp2() - 1_000.0).abs() < 0.1);
        let last = Vowel::at(5.0);
        assert!((last.octaves(0, 0.0).exp2() - 240.0).abs() < 0.1);
        let between = Vowel::at(3.5).octaves(0, 0.0).exp2();
        assert!(
            (between - (430.0f32 * 300.0).sqrt()).abs() < 0.5,
            "{between}"
        );
        for vowel in 0..=50 {
            let vowel = Vowel::at(vowel as f32 * 0.1);
            for voice in 0..=10 {
                let hz: Row = std::array::from_fn(|k| vowel.octaves(k, voice as f32 * 0.1).exp2());
                assert!(hz.windows(2).all(|w| w[1] > 1.1 * w[0]), "{hz:?}");
            }
        }
    }

    #[test]
    fn a_resonance_peaks_where_it_should_and_passes_what_is_below() {
        let seconds = 1.0 / 48_000.0;
        let [b, c] = resonance(700.0, 80.0, seconds);
        let gain = |hz: f32| {
            let turn = |n: f32| {
                (
                    sin_cycle(n * hz * seconds + 0.25),
                    sin_cycle(n * hz * seconds),
                )
            };
            let ((c1, s1), (c2, s2)) = (turn(1.0), turn(2.0));
            (1.0 - b - c) / (1.0 - b * c1 - c * c2).hypot(b * s1 + c * s2)
        };
        assert!((gain(10.0) - 1.0).abs() < 0.01);
        assert!((gain(700.0) - 700.0 / 80.0).abs() < 0.3, "{}", gain(700.0));
        assert!(gain(660.0) < gain(700.0) && gain(740.0) < gain(700.0));
    }

    /// The sum over partials is the power of the wave itself.
    #[test]
    fn the_power_is_that_of_the_wave() {
        let voice = Voice {
            hz: 200.0,
            end: 1e6,
            open: 0.6,
            tilt: 1e6,
            lift: 0.0,
            bend: BEND,
            shine: 0.0,
            bright: BRIGHT,
            formants: [1e6; FORMANTS],
            widths: [1e6; FORMANTS],
        };
        // The pulse over many points, high-passed as the ear does it, partial by partial.
        let n = 4_096;
        let wave: Vec<f64> = (0..n)
            .map(|i| {
                let x = ((i as f64 / n as f64 - 0.4) / 0.6).max(0.0);
                x * (2.0 - 3.0 * x)
            })
            .collect();
        let mut power = 0.0;
        for h in 1..=PARTIALS {
            let turn = std::f64::consts::TAU * h as f64 / n as f64;
            let (mut re, mut im) = (0.0, 0.0);
            for (i, x) in wave.iter().enumerate() {
                re += x * (turn * i as f64).cos();
                im += x * (turn * i as f64).sin();
            }
            let hz = 200.0 * h as f64;
            let square = hz * hz;
            let low = square / (square + 1_600.0);
            let weight = low * low * (1.0 + 1.5 * square / (square + 2_250_000.0));
            let hz_part = square / 1e12;
            let through = 1.0 / (1.0 + hz_part) / ((1.0 - hz_part).powi(2) + hz_part).powi(5);
            power += 2.0 * (re * re + im * im) / (n * n) as f64 * weight * through;
        }
        let ratio = voice.weigh().0 as f64 / power;
        assert!((ratio - 1.0).abs() < 0.01, "{ratio}");
    }
}
