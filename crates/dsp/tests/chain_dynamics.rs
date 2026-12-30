//! The effects of a chain that follow the level: their curves, their times, and what they leave
//! alone. Measured on tones, noise and three made-up tracks.

use cubed_dsp::nodes::TruePeak;
use cubed_dsp::{modules, AudioNode, StereoEffect};

const RATE: f32 = 48_000.0;
/// The uneven blocks everything is played in.
const BLOCKS: [usize; 5] = [128, 97, 128, 31, 3];

fn db(x: f32) -> f32 {
    20.0 * x.log10()
}

fn amplitude(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

fn sine(hz: f32, level_db: f32, seconds: f32, rate: f32) -> Vec<f32> {
    let step = hz as f64 / rate as f64;
    let at = |i: usize| (std::f64::consts::TAU * (step * i as f64).fract()).sin() as f32;
    (0..(seconds * rate) as usize)
        .map(|i| amplitude(level_db) * at(i))
        .collect()
}

/// White noise with peaks at `level_db`.
fn noise(level_db: f32, seconds: f32, rate: f32, seed: u32) -> Vec<f32> {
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

fn module(name: &str, rate: f32, settings: &[(&str, f32)]) -> Box<dyn AudioNode> {
    let mut node = modules::build_insert(name, rate, 128).expect("a module");
    for (key, value) in settings {
        set(node.as_mut(), key, *value);
    }
    node
}

fn set(node: &mut dyn AudioNode, key: &str, value: f32) {
    let module = node.as_module().expect("a module");
    let index = module.spec().param_index(key).expect("a parameter");
    module.set_param(index, value);
}

/// Plays both sides through `effect`; `each` sees the effect after every block.
fn play(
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

fn true_peak(sides: &[Vec<f32>; 2]) -> f32 {
    let peak = TruePeak::new().run(&sides[0], &sides[1], 0.0);
    db(peak[0].max(peak[1]))
}

fn sample_peak(sides: &[Vec<f32>; 2]) -> f32 {
    db(sides.iter().flatten().fold(0.0, |m, x| x.abs().max(m)))
}

/// Tones a quarter and a sixth of the rate whose samples miss their peaks, a square wave with
/// all its overtones, noise in strokes and all along: 5 to 6 dB over the ceiling.
fn hard_to_limit(rate: f32) -> Vec<(&'static str, [Vec<f32>; 2])> {
    let missed = |part: f64, degrees: f64| -> Vec<f32> {
        (0..rate as usize)
            .map(|i| {
                let fade = (i as f32 / 480.0).min(1.0);
                let phase = std::f64::consts::TAU * (i as f64 / part + degrees / 360.0);
                2.0 * fade * phase.sin() as f32
            })
            .collect()
    };
    let square = |hz| -> Vec<f32> {
        let tone = sine(hz, 0.0, 1.0, rate);
        tone.iter().map(|x| 1.8 * x.signum()).collect()
    };
    let mut strokes = noise(9.0, 1.0, rate, 5);
    for (i, x) in strokes.iter_mut().enumerate() {
        *x *= (-((i % 9_600) as f32) / 900.0).exp();
    }
    vec![
        (
            "a quarter of the rate",
            [missed(4.0, 45.0), missed(4.0, 0.0)],
        ),
        (
            "a sixth of the rate",
            [missed(6.0, 60.0), missed(8.0, 67.5)],
        ),
        ("square", [square(130.0), square(1_000.0)]),
        ("strokes", [strokes.clone(), strokes]),
        (
            "noise",
            [noise(6.0, 1.0, rate, 1), noise(3.0, 1.0, rate, 2)],
        ),
    ]
}

/// The end of a mastered song: no sample over the ceiling, and nothing a meter reads between
/// them that is more than 0.05 dB over it.
#[test]
fn the_loudness_stage_holds_its_ceiling() {
    for rate in [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for (name, [left, right]) in hard_to_limit(rate) {
            let mut node = module("loudness", rate, &[("ceiling_db", -1.0), ("gain_db", 3.0)]);
            let effect = node.as_stereo_effect().unwrap();
            let mut most = 0.0f32;
            let out = play(effect, &left, &right, |effect, _| {
                most = most.max(effect.reduction_db());
            });
            let over = (sample_peak(&out) + 1.0, true_peak(&out) + 1.0);
            println!(
                "{rate} Hz, {name}: {:+.3} dB, true peak {:+.3} dB, {most:.1} dB taken",
                over.0, over.1
            );
            assert!(over.0 <= 0.0, "{name} at {rate}: {}", over.0);
            assert!(over.1 <= 0.05, "{name} at {rate}: {}", over.1);
            assert!((3.0..18.0).contains(&most), "{name}: {most} dB");
        }
    }
}

/// Under the ceiling and with no gain it is a wire, 1.5 ms long; a gain is that gain, and going
/// from one to another it does not click.
#[test]
fn the_loudness_stage_is_only_a_gain_under_its_ceiling() {
    let (left, right) = (noise(-9.0, 0.3, RATE, 3), sine(440.0, -6.0, 0.3, RATE));
    let mut node = module("loudness", RATE, &[("ceiling_db", 0.0)]);
    let out = play(
        node.as_stereo_effect().unwrap(),
        &left,
        &right,
        |effect, _| {
            assert_eq!(effect.reduction_db(), 0.0);
        },
    );
    assert_eq!(out[0][72..], left[..left.len() - 72]);
    assert_eq!(out[1][72..], right[..right.len() - 72]);

    let tone = sine(110.0, -30.0, 2.0, RATE);
    let mut node = module("loudness", RATE, &[("gain_db", -6.0)]);
    let whole = tone.len();
    let mut out = tone.clone();
    for (block, x) in out.chunks_mut(128).enumerate() {
        if block * 128 >= whole / 2 {
            set(node.as_mut(), "gain_db", 14.0);
        }
        let mut other = x.to_vec();
        node.as_stereo_effect()
            .unwrap()
            .process_stereo(x, &mut other);
    }
    let level = |x: &[f32]| db(x.iter().fold(0.0f32, |m, x| m.max(x.abs())));
    assert!((level(&out[10_000..40_000]) + 36.0).abs() < 0.01);
    assert!((level(&out[70_000..]) + 16.0).abs() < 0.01);
    // The roughest place is no rougher than the loud tone itself.
    let kink = |x: &[f32]| {
        let bend = |w: &[f32]| (w[2] - 2.0 * w[1] + w[0]).abs();
        x.windows(3).map(bend).fold(0.0f32, f32::max)
    };
    let (glide, rest) = (kink(&out[47_000..60_000]), kink(&out[70_000..]));
    assert!(glide < 1.2 * rest, "{glide} against {rest}");
}
