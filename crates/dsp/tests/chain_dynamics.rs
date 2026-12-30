//! The effects of a chain that follow the level: their curves, their times, and what they leave
//! alone. Measured on tones, noise and three made-up tracks.

use cubed_dsp::nodes::{Compressor, TruePeak};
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

/// What the curve of a compressor or a gate is compared with: the level that comes out for a
/// tone of `level_db` after two seconds.
fn level_after(effect: &mut dyn StereoEffect, level_db: f32) -> f32 {
    let tone = sine(1_000.0, level_db, 2.0, RATE);
    let out = play(effect, &tone, &tone, |_, _| {});
    db(out[0][80_000..].iter().fold(0.0f32, |m, x| m.max(x.abs())))
}

fn smooth(threshold: f32, ratio: f32, attack: f32, release: f32, rate: f32) -> Compressor {
    let mut node = Compressor::new(rate, threshold, ratio, attack, release, 0.0, 1.0);
    node.set_smooth(true);
    node
}

#[test]
fn the_compressor_keeps_to_its_curve() {
    let mut worst = 0.0f32;
    for (threshold, ratio, knee) in [
        (-18.0, 4.0, 6.0),
        (-30.0, 2.0, 0.0),
        (-24.0, 20.0, 24.0),
        (-12.0, 1.5, 12.0),
    ] {
        for level in (-60..=0).step_by(3).map(|level| level as f32) {
            let mut node = smooth(threshold, ratio, 10.0, 120.0, RATE);
            node.set_knee_db(knee);
            let over = level - threshold;
            let bent = match () {
                _ if 2.0 * over <= -knee => 0.0,
                _ if 2.0 * over >= knee => over,
                _ => (over + knee / 2.0).powi(2) / (2.0 * knee),
            };
            let wanted = bent * (1.0 - 1.0 / ratio);
            let taken = level - level_after(&mut node, level);
            worst = worst.max((taken - wanted).abs());
            assert!(
                (taken - wanted).abs() < 0.2,
                "{level}: {taken}, not {wanted}"
            );
            assert!((node.reduction_db() - wanted).abs() < 0.2);
        }
    }
    println!("off the curve by at most {worst:.3} dB");
}

/// The gain, in dB, a constant sound is given that jumps to `high` and back to `low` (dB).
fn step_answer(effect: &mut dyn StereoEffect, low: f32, high: f32, rate: f32) -> [Vec<f32>; 2] {
    let half = rate as usize;
    let mut x = vec![amplitude(low); 3 * half];
    x[half..2 * half].fill(amplitude(high));
    let out = play(effect, &x, &x, |_, _| {});
    let gain: Vec<f32> = out[0].iter().zip(&x).map(|(y, x)| db(y / x)).collect();
    [gain[half..2 * half].to_vec(), gain[2 * half..].to_vec()]
}

/// The milliseconds until `gain` has gone 63 % of its way.
fn time_of(gain: &[f32], rate: f32) -> f32 {
    let (from, to) = (gain[0], gain[gain.len() - 1]);
    let part = 1.0 - (-1.0f32).exp();
    let there = |g: &&f32| (**g - from) / (to - from) >= part;
    let frames = gain.iter().take_while(|g| !there(g)).count();
    frames as f32 * 1e3 / rate
}

#[test]
fn the_compressor_keeps_its_times() {
    for rate in [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for (attack, release) in [(1.0, 60.0), (10.0, 120.0), (50.0, 200.0)] {
            let mut node = smooth(-24.0, 4.0, attack, release, rate);
            let [down, up] = step_answer(&mut node, -34.0, -4.0, rate);
            // A level is held for 5 to 10 ms before it is let go, and the attack is behind the
            // release: it takes its time on the way back, too.
            let measured = (time_of(&down, rate), time_of(&up, rate) - attack);
            println!(
                "{rate}: {attack} is {:.2} ms, {release} is {:.1} ms",
                measured.0, measured.1
            );
            assert!((measured.0 - attack).abs() < (0.1 * attack).max(0.4));
            let late = measured.1 - release;
            assert!(late > -0.1 * release && late < 10.4 + 0.1 * release);
        }
    }
}

/// It hears the key and not itself; the key's filters let through what they say, down to 60 Hz
/// at 192 kHz.
#[test]
fn the_compressor_listens_to_its_key() {
    let pad = sine(300.0, -12.0, 1.0, RATE);
    let mut kick = sine(60.0, -4.0, 1.0, RATE);
    kick[24_000..].fill(0.0);
    let hiss = noise(-6.0, 1.0, RATE, 9);
    let kit: Vec<f32> = kick.iter().zip(&hiss).map(|(a, b)| a + b).collect();
    let ducked = |key: &[f32], low: f32, high: f32| -> [f32; 2] {
        let mut node = smooth(-24.0, 4.0, 5.0, 80.0, RATE);
        node.set_key_low_hz(low);
        node.set_key_high_hz(high);
        let mut most = [0.0f32; 2];
        for (block, (pad, key)) in pad.chunks(128).zip(key.chunks(128)).enumerate() {
            let (mut l, mut r) = (pad.to_vec(), pad.to_vec());
            node.process_keyed(&mut l, &mut r, (key, key));
            // The last quarter of either half.
            match block * 128 {
                18_000..24_000 => most[0] = most[0].max(node.reduction_db()),
                42_000.. => most[1] = most[1].max(node.reduction_db()),
                _ => {}
            }
        }
        most
    };
    let silent = ducked(&vec![0.0; pad.len()], 20.0, 20_000.0);
    assert_eq!(silent, [0.0; 2], "it hears its own sound");
    // 16 dB over the threshold at a ratio of 4 is 15 dB.
    let [with, without] = ducked(&kick, 20.0, 20_000.0);
    assert!(
        (with - 15.0).abs() < 0.2 && without < 0.2,
        "{with} {without}"
    );
    // Under 100 Hz there is the kick and next to nothing of the hiss.
    let [with, without] = ducked(&kit, 20.0, 100.0);
    println!("kick {with:.1} dB, hiss alone {without:.1} dB");
    assert!(with > 12.0 && without < 2.0, "{with} {without}");
    let [with, without] = ducked(&kit, 1_000.0, 20_000.0);
    assert!(
        (with - without).abs() < 0.5 && without > 8.0,
        "{with} {without}"
    );
}

#[test]
fn the_filters_of_the_key_are_right_at_every_rate() {
    let mut worst = 0.0f32;
    for rate in [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for (low, high) in [
            (20.0, 60.0),
            (20.0, 150.0),
            (60.0, 20_000.0),
            (1_000.0, 20_000.0),
        ] {
            for hz in [15.0, 30.0, 60.0, 120.0, 240.0, 1_000.0, 2_000.0] {
                let mut node = smooth(0.0, 1.0, 10.0, 100.0, rate);
                node.set_key_low_hz(low);
                node.set_key_high_hz(high);
                node.listen(true);
                let tone = sine(hz, -6.0, 1.0, rate);
                let silence = vec![0.0; tone.len()];
                let (mut l, mut r) = (silence.clone(), silence);
                for ((l, r), key) in l
                    .chunks_mut(128)
                    .zip(r.chunks_mut(128))
                    .zip(tone.chunks(128))
                {
                    node.process_keyed(l, r, (key, key));
                }
                let half = tone.len() / 2;
                let power = |x: &[f32]| x.iter().map(|x| (x * x) as f64).sum::<f64>();
                let got = 10.0 * (power(&l[half..]) / power(&tone[half..])).log10();
                // Butterworth, with the bend of the bilinear transform.
                let bent = |hz: f32| (std::f64::consts::PI * hz as f64 / rate as f64).tan();
                let mut wanted = 0.0;
                if low > 20.0 {
                    wanted -= 10.0 * (1.0 + (bent(low) / bent(hz)).powi(4)).log10();
                }
                if high < 20_000.0 {
                    wanted -= 10.0 * (1.0 + (bent(hz) / bent(high)).powi(4)).log10();
                }
                worst = worst.max((got - wanted).abs() as f32);
                assert!(
                    (got - wanted).abs() < 0.1,
                    "{rate}, {low}..{high}, {hz}: {got} {wanted}"
                );
            }
        }
    }
    println!("off by at most {worst:.4} dB");
}
