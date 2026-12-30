//! What the tests of the effects of a chain share: sounds to play and ways to play them.
#![allow(dead_code)]

use cubed_dsp::nodes::Compressor;
use cubed_dsp::{modules, AudioNode, StereoEffect};

pub const RATE: f32 = 48_000.0;
/// The uneven blocks everything is played in.
pub const BLOCKS: [usize; 5] = [128, 97, 128, 31, 3];

pub fn db(x: f32) -> f32 {
    20.0 * x.log10()
}

pub fn amplitude(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn sine(hz: f32, level_db: f32, seconds: f32, rate: f32) -> Vec<f32> {
    let step = hz as f64 / rate as f64;
    let at = |i: usize| (std::f64::consts::TAU * (step * i as f64).fract()).sin() as f32;
    (0..(seconds * rate) as usize)
        .map(|i| amplitude(level_db) * at(i))
        .collect()
}

/// White noise with peaks at `level_db`.
pub fn noise(level_db: f32, seconds: f32, rate: f32, seed: u32) -> Vec<f32> {
    let mut seed = seed.wrapping_mul(0x9e37_79b9) | 1;
    (0..(seconds * rate) as usize)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            amplitude(level_db) * (seed as i32 as f32 / 2_147_483_648.0)
        })
        .collect()
}

pub fn module(name: &str, rate: f32, settings: &[(&str, f32)]) -> Box<dyn AudioNode> {
    let mut node = modules::build_insert(name, rate, 128).expect("a module");
    for (key, value) in settings {
        set(node.as_mut(), key, *value);
    }
    node
}

pub fn set(node: &mut dyn AudioNode, key: &str, value: f32) {
    let module = node.as_module().expect("a module");
    let index = module.spec().param_index(key).expect("a parameter");
    module.set_param(index, value);
}

/// Plays both sides through `effect`; `each` sees the effect after every block.
pub fn play(
    effect: &mut dyn StereoEffect,
    left: &[f32],
    right: &[f32],
    mut each: impl FnMut(&mut dyn StereoEffect, usize),
) -> [Vec<f32>; 2] {
    let mut out = [left.to_vec(), right.to_vec()];
    let mut at = 0;
    for size in BLOCKS.into_iter().cycle() {
        if at >= left.len() {
            break;
        }
        let end = (at + size).min(left.len());
        let [l, r] = &mut out;
        effect.process_stereo(&mut l[at..end], &mut r[at..end]);
        each(effect, end);
        at = end;
    }
    out
}

pub fn smooth(threshold: f32, ratio: f32, attack: f32, release: f32, rate: f32) -> Compressor {
    let mut node = Compressor::new(rate, threshold, ratio, attack, release, 0.0, 1.0);
    node.set_smooth(true);
    node
}

/// A vowel, 200 Hz with its overtones, and in the middle of it for a quarter of a second an s:
/// noise that rises with the frequency.
pub fn sung(level_db: f32) -> Vec<f32> {
    let frames = (1.25 * RATE) as usize;
    let mut vowel = vec![0.0f32; frames];
    for k in 1..20 {
        let tone = sine(200.0 * k as f32, -9.0 * (k as f32).log2(), 1.25, RATE);
        vowel.iter_mut().zip(&tone).for_each(|(x, tone)| *x += tone);
    }
    let hiss = noise(0.0, 1.25, RATE, 21);
    let loudest = vowel.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    (0..frames)
        .map(|i| {
            let ess = (24_000..36_000).contains(&i) as u8 as f32;
            let hiss = if i > 1 {
                hiss[i] - 2.0 * hiss[i - 1] + hiss[i - 2]
            } else {
                0.0
            };
            amplitude(level_db) * (vowel[i] / loudest * (1.0 - 0.9 * ess) + 0.12 * ess * hiss)
        })
        .collect()
}
