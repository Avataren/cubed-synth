//! Four made-up tracks, a few seconds each, at the level a chain brings a track to: the 95th
//! percentile of the peaks of each 10 ms is -8 dBFS. A kit, a voice, a held chord and a guitar
//! straight from the string.

use std::f32::consts::TAU;

/// The left and the right side.
pub type Sides = [Vec<f32>; 2];

pub const NAMES: [&str; 4] = ["kit", "voice", "chord", "guitar"];
const SECONDS: usize = 4;

/// Noise from a fixed seed, -1 to 1.
pub struct Noise(pub u32);

impl Noise {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    }
}

/// A resonance: a two-pole band-pass at `hz` of the width `wide`, 1 at its middle.
struct Band {
    a: [f32; 2],
    gain: f32,
    y: [f32; 2],
    x: [f32; 2],
}

impl Band {
    fn new(hz: f32, wide: f32, rate: f32) -> Band {
        let w = TAU * hz.min(0.45 * rate) / rate;
        let alpha = (0.5 * TAU * wide / rate).min(0.9);
        let scale = 1.0 / (1.0 + alpha);
        Band {
            a: [2.0 * w.cos() * scale, -(1.0 - alpha) * scale],
            gain: alpha * scale,
            y: [0.0; 2],
            x: [0.0; 2],
        }
    }

    fn next(&mut self, x: f32) -> f32 {
        let y = self.gain * (x - self.x[1]) + self.a[0] * self.y[0] + self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// Harmonics of `phase` up to a quarter of the rate, each half as loud an octave up.
fn saw(phase: f32, hz: f32, rate: f32) -> f32 {
    let most = ((0.25 * rate.min(48_000.0) / hz) as usize).min(40);
    (1..=most)
        .map(|k| (TAU * (phase * k as f32).fract()).sin() / k as f32)
        .sum()
}

fn kit(rate: f32) -> Sides {
    let mut noise = Noise(1);
    let mut hat = Band::new(9_000.0, 5_000.0, rate);
    let mut rattle = Band::new(3_000.0, 4_000.0, rate);
    let mut phase = 0.0f32;
    let frames = SECONDS * rate as usize;
    let mut sides = [Vec::with_capacity(frames), Vec::with_capacity(frames)];
    for i in 0..frames {
        // 120 beats a minute: kick on one and three, snare on two and four, hats in eighths.
        let beat = i as f32 / rate * 2.0;
        let since = |every: f32, from: f32| ((beat - from).rem_euclid(every)) * 0.5;
        let (kick, snare, tick) = (since(2.0, 0.0), since(2.0, 1.0), since(0.5, 0.0));
        phase = (phase + (45.0 + 110.0 * (-kick / 0.03).exp()) / rate).fract();
        let kick = (-kick / 0.12).exp() * (TAU * phase).sin();
        let body = (-snare / 0.05).exp() * (TAU * 190.0 * snare).sin();
        let white = noise.next();
        let snare = 0.4 * body + 1.4 * (-snare / 0.06).exp() * rattle.next(white);
        let hat = 0.5 * (-tick / 0.025).exp() * hat.next(white);
        sides[0].push(kick + snare + 0.7 * hat);
        sides[1].push(kick + snare + 1.0 * hat);
    }
    sides
}

fn voice(rate: f32) -> Sides {
    const NOTES: [f32; 8] = [220.0, 246.9, 261.6, 293.7, 329.6, 293.7, 261.6, 220.0];
    let mut noise = Noise(2);
    let mut formants = [(700.0, 90.0), (1_150.0, 110.0), (2_800.0, 160.0)]
        .map(|(hz, wide)| Band::new(hz, wide, rate));
    let mut hiss = Band::new(7_500.0, 3_000.0, rate);
    let mut phase = 0.0f32;
    let mut out = Vec::new();
    for i in 0..SECONDS * rate as usize {
        let t = i as f32 / rate;
        let (note, into) = ((t * 2.0) as usize % NOTES.len(), (t * 2.0).fract() * 0.5);
        let vibrato = 1.0 + 0.008 * (TAU * 5.5 * t).sin();
        let hz = NOTES[note] * vibrato;
        phase = (phase + hz / rate).fract();
        // A syllable: an s, the vowel, a gap.
        let s = (into / 0.01).min(1.0) * ((0.08 - into) / 0.02).clamp(0.0, 1.0);
        let vowel = ((into - 0.07) / 0.04).clamp(0.0, 1.0) * ((0.44 - into) / 0.05).clamp(0.0, 1.0);
        let throat = saw(phase, hz, rate);
        let sung: f32 = formants
            .iter_mut()
            .zip([1.0, 0.6, 0.35])
            .map(|(f, gain)| gain * f.next(throat))
            .sum();
        out.push(vowel * (sung + 0.15 * throat) + 0.35 * s * hiss.next(noise.next()));
    }
    [out.clone(), out]
}

fn chord(rate: f32) -> Sides {
    let notes = [110.0, 164.8, 220.0, 277.2];
    let mut sides = [Vec::new(), Vec::new()];
    let mut low = [[0.0f32; 2]; 2];
    let coef = 1.0 - (-TAU * 2_500.0 / rate).exp();
    for i in 0..SECONDS * rate as usize {
        let t = i as f32 / rate;
        for (side, detune) in [0.9985, 1.0015].into_iter().enumerate() {
            let sound: f32 = notes
                .iter()
                .map(|hz| saw((t * hz * detune).fract(), *hz, rate))
                .sum();
            let [a, b] = &mut low[side];
            *a += coef * (sound - *a);
            *b += coef * (*a - *b);
            sides[side].push(*b * (t / 0.15).min(1.0));
        }
    }
    sides
}

/// Strings that are plucked (Karplus and Strong): a strummed chord every half a second.
fn guitar(rate: f32) -> Sides {
    const CHORDS: [[f32; 4]; 2] = [[110.0, 164.8, 220.0, 277.2], [98.0, 146.8, 196.0, 246.9]];
    let mut noise = Noise(3);
    let mut out = vec![0.0f32; SECONDS * rate as usize];
    let every = (0.5 * rate) as usize;
    for strum in 0..SECONDS * 2 {
        for (string, hz) in CHORDS[strum / 2 % 2].into_iter().enumerate() {
            let from = strum * every + (string as f32 * 0.008 * rate) as usize;
            let period = rate / hz - 0.5;
            let whole = period as usize;
            let part = period.fract();
            // The pluck: noise with its top taken off at every rate alike.
            let coef = 1.0 - (-TAU * 3_500.0 / rate).exp();
            let mut dull = 0.0;
            let mut line: Vec<f32> = (0..whole + 2)
                .map(|_| {
                    dull += coef * (noise.next() - dull);
                    dull
                })
                .collect();
            let size = line.len();
            for i in 0..every.min(out.len().saturating_sub(from)) {
                let read = |back: usize| line[(i + size - back) % size];
                let one = read(whole) + part * (read(whole + 1) - read(whole));
                let two = read(whole - 1) + part * (read(whole) - read(whole - 1));
                let y = 0.996 * (0.5 * one + 0.5 * two);
                line[i % size] = y;
                let end = ((every - i) as f32 / (0.005 * rate)).min(1.0);
                out[from + i] += y * end;
            }
        }
    }
    [out.clone(), out]
}

/// The peaks of each 10 ms that are over -60 dBFS: the one that 95 of a hundred do not pass.
pub fn loud_level(sides: &Sides, rate: f32) -> f32 {
    let hop = (0.01 * rate) as usize;
    let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let mut peaks: Vec<f32> = (sides[0].chunks(hop).zip(sides[1].chunks(hop)))
        .map(|(l, r)| peak(l).max(peak(r)))
        .filter(|p| *p > 1e-3)
        .collect();
    peaks.sort_by(f32::total_cmp);
    peaks[(peaks.len() * 95 / 100).min(peaks.len() - 1)]
}

/// The four tracks in the order of [`NAMES`], at the nominal level.
pub fn tracks(rate: f32) -> Vec<Sides> {
    let mut all = vec![kit(rate), voice(rate), chord(rate), guitar(rate)];
    for sides in &mut all {
        let gain = 10f32.powf(-8.0 / 20.0) / loud_level(sides, rate);
        for x in sides.iter_mut().flatten() {
            *x *= gain;
        }
    }
    all
}
