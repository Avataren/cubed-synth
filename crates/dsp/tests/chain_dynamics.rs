//! The effects of a chain that follow the level: their curves, their times, and what they leave
//! alone. Measured on tones, noise and three made-up tracks.

mod chain_kit;

use chain_kit::*;
use cubed_dsp::nodes::TruePeak;
use cubed_dsp::StereoEffect;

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

/// Up a stair of levels and down again: the gate opens at its threshold and closes 4 dB under it.
#[test]
fn the_gate_keeps_to_its_curve() {
    let (threshold, ratio, range) = (-38.5, 3.0, 24.0);
    let mut node = module(
        "gate",
        RATE,
        &[
            ("threshold_db", threshold),
            ("ratio", ratio),
            ("range_db", range),
            ("release_ms", 50.0),
        ],
    );
    let up: Vec<f32> = (-60..=0).step_by(3).map(|level| level as f32).collect();
    let stair: Vec<f32> = up.iter().chain(up.iter().rev()).copied().collect();
    let tone = sine(1_000.0, 0.0, stair.len() as f32, RATE);
    let second = RATE as usize;
    let x: Vec<f32> = (tone.iter().enumerate())
        .map(|(i, x)| x * amplitude(stair[i / second]))
        .collect();
    let out = play(node.as_stereo_effect().unwrap(), &x, &x, |_, _| {});
    let mut worst = 0.0f32;
    for (i, level) in stair.iter().enumerate() {
        let end = &out[0][i * second + 3 * second / 4..(i + 1) * second];
        let taken = level - db(end.iter().fold(0.0f32, |m, x| m.max(x.abs())));
        let falling = i >= up.len();
        let open = *level > threshold - if falling { 4.0 } else { 0.0 };
        let wanted = if open {
            0.0
        } else {
            ((threshold - level) * (ratio - 1.0)).min(range)
        };
        worst = worst.max((taken - wanted).abs());
        assert!((taken - wanted).abs() < 0.2, "{level}: {taken} {wanted}");
    }
    println!("off the curve by at most {worst:.3} dB");
}

#[test]
fn the_gate_keeps_its_times() {
    for rate in [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for (attack, hold, release) in [(1.0, 40.0, 120.0), (10.0, 0.0, 30.0), (30.0, 200.0, 200.0)]
        {
            let settings = [
                ("attack_ms", attack),
                ("hold_ms", hold),
                ("release_ms", release),
            ];
            let mut node = module("gate", rate, &settings);
            let effect = node.as_stereo_effect().unwrap();
            let [open, close] = step_answer(effect, -60.0, -10.0, rate);
            let measured = [time_of(&open, rate), time_of(&close, rate) - hold];
            println!(
                "{rate}: {attack} is {:.2} ms, {hold} and {release} are {hold} and {:.1} ms",
                measured[0], measured[1]
            );
            assert!((measured[0] - attack).abs() < (0.1 * attack).max(0.4));
            // The level itself is held for 5 to 10 ms.
            let late = measured[1] - release;
            assert!(late > -0.1 * release && late < 10.4 + 0.1 * release);
        }
    }
}

#[test]
fn the_gate_opens_for_its_key() {
    let pad = sine(300.0, -12.0, 1.0, RATE);
    let mut key = sine(2_000.0, -10.0, 1.0, RATE);
    key[24_000..].fill(0.0);
    let mut node = module(
        "gate",
        RATE,
        &[("release_ms", 30.0), ("key_low_hz", 1_000.0)],
    );
    let effect = node.as_stereo_effect().unwrap();
    let mut taken = Vec::new();
    for (pad, key) in pad.chunks(128).zip(key.chunks(128)) {
        let (mut l, mut r) = (pad.to_vec(), pad.to_vec());
        effect.process_keyed(&mut l, &mut r, (key, key));
        taken.push(effect.reduction_db());
    }
    assert!(taken[100..180].iter().all(|db| *db == 0.0));
    assert!((taken[370] - 24.0).abs() < 0.1, "{}", taken[370]);
}

#[test]
fn the_de_esser_takes_the_s_and_leaves_the_vowel() {
    let mut taken = Vec::new();
    for level in [0.0, -20.0] {
        let mut node = module("de_esser", RATE, &[]);
        let (x, mut most) = (sung(level - 8.0), [0.0f32; 2]);
        play(node.as_stereo_effect().unwrap(), &x, &x, |effect, at| {
            let ess = (24_000..46_000).contains(&at);
            most[ess as usize] = most[ess as usize].max(effect.reduction_db());
        });
        println!(
            "at {level} dB: vowel {:.2} dB, s {:.2} dB",
            most[0], most[1]
        );
        assert!(most[0] < 0.5, "vowel: {}", most[0]);
        assert!(most[1] > 3.0, "s: {}", most[1]);
        taken.push(most[1]);
    }
    assert!((taken[0] - taken[1]).abs() < 0.5, "{taken:?}");
}

/// What it does to a sound is a high shelf of the depth it says.
#[test]
fn the_de_esser_is_a_shelf() {
    let mut worst = 0.0f32;
    for rate in [22_050.0, 48_000.0, 192_000.0] {
        for hz in [6_000.0, 7_000.0, 9_000.0, 10_500.0] {
            let mut node = module(
                "de_esser",
                rate,
                &[("range_db", 6.0), ("threshold_db", -30.0)],
            );
            let tone = sine(hz, -10.0, 0.5, rate);
            let out = play(node.as_stereo_effect().unwrap(), &tone, &tone, |_, _| {});
            let rms = |x: &[f32]| x.iter().map(|x| (x * x) as f64).sum::<f64>();
            let half = tone.len() / 2;
            let got = 10.0 * (rms(&out[0][half..]) / rms(&tone[half..])).log10();
            let bent = |hz: f64| (std::f64::consts::PI * hz / rate as f64).tan();
            let w2 = (bent(hz as f64) / bent(5_500.0)).powi(2);
            let gain = 10f64.powf(-6.0 / 20.0);
            let above = (1.0 - gain * w2).powi(2) + 2.0 * gain * w2;
            let wanted = 10.0 * (above / ((1.0 - w2).powi(2) + 2.0 * w2)).log10();
            worst = worst.max((got - wanted).abs() as f32);
            assert!((got - wanted).abs() < 0.05, "{rate}, {hz}: {got} {wanted}");
        }
    }
    println!("off the shelf by at most {worst:.4} dB");
}

#[test]
fn the_bands_add_up_to_what_came_in() {
    let mut worst = 0.0f32;
    for rate in [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for (low, high) in [(60.0, 1_500.0), (160.0, 3_500.0), (500.0, 10_000.0)] {
            for hz in [
                30.0, 60.0, 110.0, 160.0, 300.0, 500.0, 1_000.0, 1_500.0, 3_500.0, 6_000.0,
                10_000.0,
            ] {
                let settings = [("low_hz", low), ("high_hz", high), ("ratio", 1.0)];
                let mut node = module("bands", rate, &settings);
                let tone = sine(hz, -6.0, 0.6, rate);
                let out = play(node.as_stereo_effect().unwrap(), &tone, &tone, |_, _| {});
                // Whole waves of any of these: the last 0.1 s.
                let end = tone.len() - (0.1 * rate) as usize;
                let power = |x: &[f32]| x.iter().map(|x| (x * x) as f64).sum::<f64>();
                let change = 10.0 * (power(&out[0][end..]) / power(&tone[end..])).log10() as f32;
                worst = worst.max(change.abs());
                assert!(change.abs() < 0.01, "{rate}, {low}, {high}, {hz}: {change}");
            }
        }
    }
    println!("off by at most {worst:.4} dB");
}

/// Each band has its curve and leaves the others alone.
#[test]
fn each_band_follows_its_own_level() {
    // (Not a quarter of the rate: the samples of such a tone can miss its peaks.)
    let loud = [(50.0, -16.0), (1_000.0, -18.0), (11_000.0, -28.0)];
    for (i, (hz, threshold)) in loud.into_iter().enumerate() {
        // The two others are there, but too soft for their bands.
        let mut x = sine(hz, -6.0, 2.0, RATE);
        for (other, (hz, _)) in loud.into_iter().enumerate() {
            if other != i {
                let soft = sine(hz, -40.0, 2.0, RATE);
                x.iter_mut().zip(&soft).for_each(|(x, soft)| *x += soft);
            }
        }
        let mut node = module("bands", RATE, &[("ratio", 2.0)]);
        let out = play(node.as_stereo_effect().unwrap(), &x, &x, |_, _| {});
        let gains = loud.map(|(hz, _)| {
            let level = |x: &[f32]| {
                let step = std::f64::consts::TAU * hz as f64 / RATE as f64;
                let sum = |f: fn(f64) -> f64| -> f64 {
                    let part = x[48_000..].iter().enumerate();
                    part.map(|(i, x)| *x as f64 * f(step * i as f64)).sum()
                };
                sum(f64::sin).hypot(sum(f64::cos))
            };
            20.0 * (level(&out[0]) / level(&x)).log10() as f32
        });
        println!("{hz} Hz loud: {gains:.2?} dB");
        for (band, gain) in gains.into_iter().enumerate() {
            let wanted = if band == i {
                (threshold + 6.0) / 2.0
            } else {
                0.0
            };
            assert!((gain - wanted).abs() < 0.3, "{hz}: {gains:?}, {wanted}");
        }
    }
}

/// Strokes that die away, loud ones and soft ones, with a pause before each.
#[test]
fn transients_moves_the_attack_or_what_rings() {
    let stroke = |level: f32| -> Vec<f32> {
        let tone = sine(400.0, level, 1.0, RATE);
        let shape = |i: usize| {
            let t = i as f32 / RATE - 0.4;
            if t < 0.0 {
                0.0
            } else {
                (t / 0.002).min(1.0) * (-t / 0.12).exp()
            }
        };
        tone.iter().enumerate().map(|(i, x)| x * shape(i)).collect()
    };
    // The change of the first 15 ms and of 150 to 250 ms after the start of the stroke, in dB.
    let change = |level: f32, attack: f32, sustain: f32| {
        let x = stroke(level);
        let mut node = module(
            "transients",
            RATE,
            &[("attack", attack), ("sustain", sustain)],
        );
        let out = play(node.as_stereo_effect().unwrap(), &x, &x, |_, _| {});
        [19_200..19_920, 26_400..31_200].map(|part| {
            let power = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
            0.5 * db(power(&out[0][part.clone()]) / power(&x[part]))
        })
    };
    for (attack, sustain) in [
        (100.0, 0.0),
        (-100.0, 0.0),
        (0.0, 100.0),
        (0.0, -100.0),
        (40.0, 0.0),
    ] {
        let (loud, soft) = (
            change(-6.0, attack, sustain),
            change(-30.0, attack, sustain),
        );
        println!("attack {attack}, sustain {sustain}: loud {loud:.1?} dB, soft {soft:.1?} dB");
        for (loud, soft) in loud.into_iter().zip(soft) {
            assert!((loud - soft).abs() < 0.5, "{loud} {soft}");
        }
        let [begins, rings] = loud;
        let (wanted, other) = if attack != 0.0 {
            (begins / attack, rings)
        } else {
            (rings / sustain, begins)
        };
        assert!(wanted > 0.05, "{attack} {sustain}: {loud:?}");
        assert!(other.abs() < 1.5, "{attack} {sustain}: {loud:?}");
    }
}
