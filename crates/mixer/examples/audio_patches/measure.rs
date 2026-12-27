//! Plays a patch with an input, block by block as a host does, and says in numbers what came out.

use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::automation::AutomationFrame;
use serde_json::Value;

use super::signals::RATE;

pub const BLOCK: usize = 128;
const SR: f32 = RATE as f32;

pub struct Stereo {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

/// The engine of an audio track: one voice that is held open, as the track's tape holds it.
pub struct Rig {
    engine: AudioEngine,
    frame: AutomationFrame,
}

impl Rig {
    pub fn new(patch: &Value) -> Rig {
        let mut engine = AudioEngine::new_with_block_size(SR, 4, BLOCK);
        let voices = engine.init_with_patch(&patch.to_string());
        let voices = voices.expect("a patch that loads");
        let mut frame = AutomationFrame::with_dimensions(voices, 4, BLOCK);
        frame.set_voice_values(0, 1.0, 440.0, 1.0, 1.0);
        let mut rig = Rig { engine, frame };
        // The gate has opened before anybody sings.
        rig.play(&vec![0.0; RATE / 10], None);
        rig
    }

    /// The patch with its macros set to these.
    pub fn with_macros(patch: &Value, macros: [f32; 4]) -> Rig {
        let mut patch = patch.clone();
        patch["synthState"]["macros"]["values"] = serde_json::json!(macros);
        Rig::new(&patch)
    }

    /// `right`: another sound on the right side. What is less than a block at the end is left out.
    pub fn play(&mut self, left: &[f32], right: Option<&[f32]>) -> Stereo {
        let right = right.unwrap_or(left);
        let frames = left.len() / BLOCK * BLOCK;
        let mut out = Stereo {
            left: vec![0.0; frames],
            right: vec![0.0; frames],
        };
        for at in (0..frames).step_by(BLOCK) {
            let block = at..at + BLOCK;
            self.engine
                .set_input(&left[block.clone()], &right[block.clone()]);
            self.engine.fill_macro_values(&mut self.frame);
            self.engine.process_with_frame(
                &self.frame,
                1.0,
                &mut out.left[block.clone()],
                &mut out.right[block],
            );
        }
        out
    }
}

pub fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

pub fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| (x * x) as f64).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32
}

impl Stereo {
    pub fn peak(&self) -> f32 {
        let both = self.left.iter().chain(&self.right);
        both.fold(0f32, |a, x| a.max(x.abs()))
    }

    pub fn is_finite(&self) -> bool {
        self.left.iter().chain(&self.right).all(|x| x.is_finite())
    }

    pub fn part(&self, from: f32, to: f32) -> Stereo {
        let at = |t: f32| ((t * SR) as usize).min(self.left.len());
        Stereo {
            left: self.left[at(from)..at(to)].to_vec(),
            right: self.right[at(from)..at(to)].to_vec(),
        }
    }

    pub fn rms(&self) -> f32 {
        ((rms(&self.left).powi(2) + rms(&self.right).powi(2)) / 2.0).sqrt()
    }

    /// The mean of each side against its RMS, the larger, in dB.
    pub fn offset(&self) -> f32 {
        let side = |x: &[f32]| {
            let mean = x.iter().map(|x| *x as f64).sum::<f64>() / x.len() as f64;
            db(mean.abs() as f32) - db(rms(x))
        };
        side(&self.left).max(side(&self.right))
    }

    /// Integrated loudness in LUFS, by ITU-R BS.1770-4 (its filters as given for 48 kHz).
    pub fn loudness(&self) -> f32 {
        let sides = [k_weighted(&self.left), k_weighted(&self.right)];
        let (window, step) = (RATE * 4 / 10, RATE / 10);
        let mut blocks = Vec::new();
        let mut at = 0;
        while at + window <= self.left.len() {
            let part = |x: &[f32]| (rms(&x[at..at + window]) as f64).powi(2);
            blocks.push(part(&sides[0]) + part(&sides[1]));
            at += step;
        }
        let level = |power: f64| -0.691 + 10.0 * power.max(1e-12).log10();
        let over = |gate: f64| {
            let loud: Vec<f64> = blocks
                .iter()
                .copied()
                .filter(|p| level(*p) > gate)
                .collect();
            loud.iter().sum::<f64>() / loud.len().max(1) as f64
        };
        let relative = level(over(-70.0)) - 10.0;
        level(over(relative.max(-70.0))) as f32
    }

    /// The loudest twentieth of a second, RMS in dB, from a time to another.
    pub fn loudest(&self, from: f32, to: f32) -> f32 {
        let part = self.part(from, to);
        let sides = part
            .left
            .chunks(RATE / 20)
            .zip(part.right.chunks(RATE / 20));
        let power = sides.map(|(l, r)| (rms(l).powi(2) + rms(r).powi(2)) / 2.0);
        db(power.fold(0.0, f32::max).sqrt())
    }
}

/// As loud as each part of a sound is heard: BS.1770's two filters.
pub fn k_weighted(x: &[f32]) -> Vec<f32> {
    let shelf = [
        1.53512485958697,
        -2.69169618940638,
        1.19839281085285,
        -1.69065929318241,
        0.73248077421585,
    ];
    let cut = [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621];
    biquad(&biquad(x, shelf), cut)
}

/// `[b0, b1, b2, a1, a2]`
fn biquad(x: &[f32], [b0, b1, b2, a1, a2]: [f64; 5]) -> Vec<f32> {
    let (mut s1, mut s2) = (0f64, 0f64);
    let step = |x: &f32| {
        let x = *x as f64;
        let y = b0 * x + s1;
        s1 = b1 * x - a1 * y + s2;
        s2 = b2 * x - a2 * y;
        y as f32
    };
    x.iter().map(step).collect()
}

/// How strong a frequency is in a sound (amplitude), under a Blackman window.
pub fn at_hz(x: &[f32], hz: f32) -> f32 {
    let w = std::f64::consts::TAU / x.len() as f64;
    let (mut re, mut im) = (0f64, 0f64);
    for (i, x) in x.iter().enumerate() {
        let t = w * i as f64;
        let window = 0.42 - 0.5 * t.cos() + 0.08 * (2.0 * t).cos();
        let phase = std::f64::consts::TAU * hz as f64 * i as f64 / RATE as f64;
        re += *x as f64 * window * phase.cos();
        im += *x as f64 * window * phase.sin();
    }
    (2.0 * (re * re + im * im).sqrt() / (0.42 * x.len() as f64)) as f32
}
