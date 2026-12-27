//! What a microphone or a cable would bring in, made by program: a sung phrase, an electric guitar
//! and a bass straight from their pickups, hiss. Nothing here is meant to be mistaken for a person or a
//! real guitar; each has what the patches must cope with (loud and soft words, s and p, breaths,
//! a chord that dies away, damped strokes) at the levels such things are recorded at.

use std::f32::consts::{PI, TAU};

pub const RATE: usize = 48_000;
const SR: f32 = RATE as f32;

/// White noise that is the same every time.
pub struct Noise(u32);

impl Noise {
    pub fn new(seed: u32) -> Noise {
        Noise(seed.max(1))
    }

    /// The next value, -1 to 1.
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// A resonance of two poles, at a gain of 1 at its peak.
#[derive(Default, Clone, Copy)]
struct Pole {
    y1: f32,
    y2: f32,
}

impl Pole {
    fn next(&mut self, x: f32, hz: f32, width: f32) -> f32 {
        let r = (-PI * width / SR).exp();
        let w = TAU * hz / SR;
        let gain = (1.0 - r) * (1.0 - 2.0 * r * (2.0 * w).cos() + r * r).sqrt();
        let y = gain * x + 2.0 * r * w.cos() * self.y1 - r * r * self.y2;
        (self.y2, self.y1) = (self.y1, y);
        y
    }
}

/// A first-order low-pass.
#[derive(Default, Clone, Copy)]
struct Low(f32);

impl Low {
    fn next(&mut self, x: f32, hz: f32) -> f32 {
        self.0 += (1.0 - (-TAU * hz / SR).exp()) * (x - self.0);
        self.0
    }
}

fn hz(note: f32) -> f32 {
    440.0 * 2f32.powf((note - 69.0) / 12.0)
}

/// Makes the largest sample as large as this.
fn to_peak(sound: &mut [f32], peak: f32) {
    let top = sound.iter().fold(0f32, |a, x| a.max(x.abs()));
    sound.iter_mut().for_each(|x| *x *= peak / top.max(1e-9));
}

// ----- a singer -------------------------------------------------------------

/// The first five resonances of a mouth, in Hz: ah, eh, ee, oh, oo.
const VOWELS: [[f32; 5]; 5] = [
    [760.0, 1_180.0, 2_600.0, 3_300.0, 4_200.0],
    [560.0, 1_750.0, 2_550.0, 3_400.0, 4_300.0],
    [310.0, 2_200.0, 2_950.0, 3_500.0, 4_400.0],
    [480.0, 850.0, 2_500.0, 3_200.0, 4_100.0],
    [340.0, 720.0, 2_300.0, 3_150.0, 4_050.0],
];
const WIDTHS: [f32; 5] = [80.0, 95.0, 130.0, 180.0, 250.0];
/// How loud each is against the first, in a voice with some ring to it.
const PARTS: [f32; 5] = [1.0, 0.6, 0.42, 0.38, 0.16];

enum Said {
    /// From, seconds; for how long; the note; from which vowel to which; how loud.
    Sung(f32, f32, f32, usize, usize, f32),
    /// An s: from, for how long, how loud.
    S(f32, f32, f32),
    /// The puff of a p too near to the microphone.
    P(f32, f32),
    Breath(f32, f32, f32),
}

/// Twelve seconds of singing, loud and soft, with a peak of -6 dB. The last two are silent. `up`
/// moves it in semitones: 0 for a low voice, 12 for a high one.
pub fn voice(up: f32) -> Vec<f32> {
    use Said::*;
    let score = [
        Breath(0.15, 0.35, 0.05),
        P(0.60, 0.5),
        Sung(0.62, 0.70, 50.0, 0, 1, 0.8),
        Sung(1.35, 0.45, 52.0, 1, 2, 0.8),
        S(1.80, 0.14, 0.24),
        Sung(1.95, 1.10, 55.0, 0, 0, 1.0),
        Breath(3.15, 0.3, 0.05),
        // Softly, as one says it.
        Sung(3.50, 0.35, 48.0, 3, 1, 0.16),
        S(3.84, 0.10, 0.06),
        Sung(3.95, 0.40, 50.0, 2, 2, 0.14),
        Sung(4.40, 0.60, 47.0, 4, 3, 0.18),
        Breath(5.10, 0.3, 0.06),
        // And with all there is.
        S(5.50, 0.12, 0.3),
        Sung(5.62, 1.60, 59.0, 0, 1, 1.5),
        Sung(7.25, 0.50, 57.0, 3, 0, 1.2),
        S(7.76, 0.18, 0.28),
        Sung(8.00, 1.90, 50.0, 4, 0, 0.7),
    ];
    let mut out = vec![0f32; 12 * RATE];
    let mut noise = Noise::new(7);
    for said in score {
        match said {
            Sung(from, long, note, a, b, loud) => {
                sing(&mut out, from, long, note + up, [a, b], loud, &mut noise)
            }
            S(from, long, loud) => {
                let (mut a, mut b) = (Pole::default(), Pole::default());
                shaped(&mut out, from, long, 0.02, |_| {
                    let x = noise.next();
                    loud * 0.8 * (a.next(x, 6_400.0, 1_800.0) + 0.8 * b.next(x, 9_200.0, 3_000.0))
                });
            }
            P(from, loud) => {
                let mut low = Low::default();
                shaped(&mut out, from, 0.09, 0.012, |t| {
                    let puff = (TAU * 38.0 * t).sin() * (-t / 0.03).exp();
                    loud * (puff + 3.0 * low.next(noise.next(), 200.0))
                });
            }
            Breath(from, long, loud) => {
                let mut a = Pole::default();
                shaped(&mut out, from, long, 0.12, |_| {
                    loud * 1.2 * a.next(noise.next(), 2_600.0, 2_500.0)
                });
            }
        }
    }
    to_peak(&mut out, 0.5);
    out
}

/// Adds a sound that swells and fades over `edge` seconds.
fn shaped(out: &mut [f32], from: f32, long: f32, edge: f32, mut sound: impl FnMut(f32) -> f32) {
    let first = (from * SR) as usize;
    let frames = (long * SR) as usize;
    for (i, x) in out[first..first + frames].iter_mut().enumerate() {
        let t = i as f32 / SR;
        let level = (t / edge).min((long - t) / edge).clamp(0.0, 1.0);
        *x += level * level * (3.0 - 2.0 * level) * sound(t);
    }
}

fn sing(
    out: &mut [f32],
    from: f32,
    long: f32,
    note: f32,
    vowel: [usize; 2],
    loud: f32,
    noise: &mut Noise,
) {
    let (mut phase, mut before, mut drift) = (0f32, 0f32, 0f32);
    let mut poles = [Pole::default(); 5];
    let mut soft = Low::default();
    // A louder voice closes its cords faster and is brighter.
    let bright = 1_400.0 + 3_600.0 * loud.min(1.5);
    shaped(out, from, long, 0.045, |t| {
        drift += 0.0004 * noise.next() - 0.0002 * drift;
        // It slides up to its note, and a long one gets a vibrato.
        let scoop = -0.8 * (-t / 0.05).exp();
        let vibrato = 0.45 * ((t - 0.35) / 0.4).clamp(0.0, 1.0) * (TAU * 5.6 * t).sin();
        let f = hz(note + scoop + vibrato + drift);
        phase = (phase + f / SR).fract();
        // The flow of air: it opens slowly and closes fast. Its slope is what is heard.
        let (open, shut) = (0.42, 0.16);
        let flow = if phase < open {
            0.5 * (1.0 - (PI * phase / open).cos())
        } else if phase < open + shut {
            (0.5 * PI * (phase - open) / shut).cos()
        } else {
            0.0
        };
        let slope = (flow - before) * SR / f / 8.0;
        before = flow;
        let source = soft.next(slope, bright) + 0.012 * noise.next() * (0.3 + flow);
        let along = (t / long).clamp(0.0, 1.0);
        let (a, b) = (VOWELS[vowel[0]], VOWELS[vowel[1]]);
        // (What is above the fifth resonance: little, and not nothing.)
        let mut mouth = 0.05 * source;
        for (i, pole) in poles.iter_mut().enumerate() {
            let at = a[i] + (b[i] - a[i]) * along * along;
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            mouth += sign * PARTS[i] * pole.next(source, at, WIDTHS[i]);
        }
        loud * mouth
    });
}

// ----- strings --------------------------------------------------------------

/// A plucked string as a pickup hears it.
struct Plucked {
    line: Vec<f32>,
    at: usize,
    /// The rest of the period, for an all-pass.
    rest: f32,
    last: f32,
    out: f32,
    loss: Low,
    keep: f32,
    damp: f32,
}

impl Plucked {
    /// `dies`: seconds to a thousandth of its level; `bright`: how high the pick's stroke
    /// reaches, Hz.
    fn pluck(note: f32, dies: f32, bright: f32, noise: &mut Noise) -> Plucked {
        let period = SR / hz(note) - 0.5;
        let whole = (period - 0.2) as usize;
        let frames = whole.max(4);
        // The string is pulled to a corner a seventh of the way along and let go.
        let corner = 0.14;
        let mut soft = Low::default();
        let line: Vec<f32> = (0..frames)
            .map(|i| {
                let x = i as f32 / frames as f32;
                let step = if x < corner {
                    1.0 / corner
                } else {
                    -1.0 / (1.0 - corner)
                };
                soft.next(step * 0.14 + 0.25 * noise.next(), bright)
            })
            .collect();
        let mean = line.iter().sum::<f32>() / frames as f32;
        let line = line.iter().map(|x| x - mean).collect();
        let d = period - whole as f32;
        Plucked {
            line,
            at: 0,
            rest: (1.0 - d) / (1.0 + d),
            last: 0.0,
            out: 0.0,
            loss: Low::default(),
            keep: 0.001f32.powf(1.0 / (dies * hz(note))),
            damp: bright,
        }
    }

    fn next(&mut self) -> f32 {
        let x = self.line[self.at];
        self.out = self.rest * (x - self.out) + self.last;
        self.last = x;
        // (What the bridge and the finger take from the highs at each turn.)
        let dull = self.loss.next(self.out, self.damp * 2.5);
        self.line[self.at] = self.keep * (0.7 * self.out + 0.3 * dull);
        self.at = (self.at + 1) % self.line.len();
        x
    }
}

/// From, seconds; until; the notes (0 the lowest string's own); seconds to die; how loud; how bright.
type Stroke<'a> = (f32, f32, &'a [f32], f32, f32, f32);

fn strings(seconds: usize, strokes: &[Stroke<'_>], pickup: f32, peak: f32) -> Vec<f32> {
    let mut out = vec![0f32; seconds * RATE];
    let mut noise = Noise::new(23);
    for &(from, until, notes, dies, loud, bright) in strokes {
        for (i, note) in notes.iter().enumerate() {
            // A strum takes its time.
            let first = ((from + 0.011 * i as f32) * SR) as usize;
            let last = ((until * SR) as usize).min(out.len());
            let mut string = Plucked::pluck(*note, dies, bright, &mut noise);
            for (n, x) in out[first..last].iter_mut().enumerate() {
                // The hand comes down on it at the end.
                let left = (last - first - n) as f32 / (0.012 * SR);
                *x += loud * left.min(1.0) * string.next();
            }
        }
    }
    // The coil and the cable: a resonance, and nothing much above it.
    let (mut a, mut b) = (Pole::default(), Low::default());
    for x in &mut out {
        *x = 0.75 * b.next(*x, pickup) + 0.5 * a.next(*x, pickup, pickup * 0.7);
    }
    to_peak(&mut out, peak);
    out
}

const E: &[f32] = &[40.0, 47.0, 52.0, 56.0, 59.0, 64.0];
const G: &[f32] = &[43.0, 47.0, 50.0, 55.0, 59.0, 67.0];
const POWER: &[f32] = &[40.0, 47.0, 52.0];

/// Fifteen seconds of an electric guitar straight from its pickup, with a peak of -6 dB: single
/// notes, two open chords, damped strokes, a fast riff, one low chord that rings from second 9 to
/// second 14, and silence.
pub fn guitar() -> Vec<f32> {
    let mut strokes: Vec<Stroke<'_>> = vec![
        (0.10, 0.60, &[52.0], 4.0, 0.7, 3_500.0),
        (0.60, 1.10, &[55.0], 4.0, 0.7, 3_500.0),
        (1.10, 1.60, &[57.0], 4.0, 0.8, 3_500.0),
        (1.60, 2.60, &[64.0], 3.5, 0.8, 4_000.0),
        (2.70, 4.10, E, 5.0, 0.6, 3_000.0),
        (4.10, 5.50, G, 5.0, 0.6, 3_000.0),
    ];
    for i in 0..8 {
        let at = 5.6 + 0.18 * i as f32;
        strokes.push((at, at + 0.15, POWER, 0.35, 0.9, 1_100.0));
    }
    const RIFF: [&[f32]; 12] = [
        &[52.0],
        &[55.0],
        &[57.0],
        &[59.0],
        &[57.0],
        &[55.0],
        &[52.0],
        &[50.0],
        &[52.0],
        &[59.0],
        &[62.0],
        &[64.0],
    ];
    for (i, note) in RIFF.into_iter().enumerate() {
        let at = 7.2 + 0.125 * i as f32;
        strokes.push((at, at + 0.12, note, 3.0, 0.8, 3_500.0));
    }
    strokes.push((9.0, 14.0, POWER, 6.0, 0.9, 3_000.0));
    strings(15, &strokes, 3_400.0, 0.5)
}

/// Eight seconds of a bass guitar with a peak of -6 dB, the last silent.
pub fn bass() -> Vec<f32> {
    const LINE: [&[f32]; 6] = [&[28.0], &[35.0], &[38.0], &[40.0], &[33.0], &[31.0]];
    let mut strokes: Vec<Stroke<'_>> = Vec::new();
    for (i, note) in LINE.iter().cycle().take(14).enumerate() {
        let at = 0.1 + 0.35 * i as f32;
        let loud = [1.0, 0.7, 0.85][i % 3];
        strokes.push((at, at + 0.32, note, 5.0, loud, 1_800.0));
    }
    strokes.push((5.0, 7.0, LINE[0], 7.0, 1.0, 1_800.0));
    strings(8, &strokes, 2_600.0, 0.5)
}

/// Hiss of this level (RMS, dB), alike on both sides.
pub fn hiss(seconds: usize, db: f32) -> Vec<f32> {
    let mut noise = Noise::new(99);
    let level = 10f32.powf(db / 20.0) * 3f32.sqrt();
    (0..seconds * RATE).map(|_| level * noise.next()).collect()
}

/// A tone that fades in and out.
pub fn tone(seconds: f32, hz: f32, level: f32) -> Vec<f32> {
    let frames = (seconds * SR) as usize;
    let edge = 0.01 * SR;
    (0..frames)
        .map(|i| {
            let ends = (i as f32 / edge).min((frames - i) as f32 / edge).min(1.0);
            level * ends * (TAU * hz * i as f32 / SR).sin()
        })
        .collect()
}
