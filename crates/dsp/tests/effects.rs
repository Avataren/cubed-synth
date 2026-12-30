//! What the effects promise beyond their golden outputs: a setting that changes while
//! they sound neither clicks nor cuts a tail, one that sleeps wakes as if it had never
//! slept, nothing that is no number stays in them, and the newer modes do what their
//! names say.

use cubed_dsp::effect_stack::EffectStack;
use cubed_dsp::impulse_generator::ImpulseResponseGenerator;
use cubed_dsp::nodes::{
    Chorus, Compressor, Convolver, Delay, Freeverb, Limiter, LimiterMode, Saturation,
};
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::{AudioNode, StereoEffect};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
/// Uneven blocks, as a host has them at the end of a song.
const UNEVEN: [usize; 5] = [128, 97, 128, 31, 3];

fn noise(n: usize, mut seed: u32) -> Vec<f32> {
    std::iter::repeat_with(|| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    })
    .take(n)
    .collect()
}

fn sine(hz: f32, gain: f32, n: usize) -> Vec<f32> {
    let step = std::f64::consts::TAU * hz as f64 / RATE as f64;
    (0..n)
        .map(|i| (gain as f64 * (step * i as f64).sin()) as f32)
        .collect()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, x| m.max(x.abs()))
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| (x * x) as f64).sum::<f64>() / x.len() as f64).sqrt() as f32
}

fn db(ratio: f32) -> f32 {
    20.0 * ratio.max(1e-12).log10()
}

/// Runs `input` through on both sides, with `edit(node, block)` before each block, and
/// returns the left side.
fn run<N: StereoEffect>(
    node: &mut N,
    input: &[f32],
    mut edit: impl FnMut(&mut N, usize),
) -> Vec<f32> {
    let (mut left, mut right) = (input.to_vec(), input.to_vec());
    let blocks = left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK));
    for (block, (left, right)) in blocks.enumerate() {
        edit(node, block);
        node.process_stereo(left, right);
    }
    left
}

/// The level of a pure tone's harmonics and everything else against the tone, in dB.
fn residue(x: &[f32], hz: f32) -> f32 {
    // Least squares of a sine and a cosine; whole periods make them orthogonal.
    let step = std::f64::consts::TAU * hz as f64 / RATE as f64;
    let (mut s, mut c, mut all) = (0.0, 0.0, 0.0);
    for (i, x) in x.iter().enumerate() {
        let x = *x as f64;
        s += x * (step * i as f64).sin();
        c += x * (step * i as f64).cos();
        all += x * x;
    }
    let tone = 2.0 * (s * s + c * c) / x.len() as f64;
    (10.0 * ((all - tone).max(1e-30) / tone).log10()) as f32
}

/// How rough a signal is: the biggest second difference. A sine's is tiny, a step's is
/// the step.
fn kink(x: &[f32]) -> f32 {
    x.windows(3)
        .fold(0.0, |m, w| m.max((w[2] - 2.0 * w[1] + w[0]).abs()))
}

/// Edits every setting of an effect while a low sine plays, and compares the roughest
/// moment around the edit with what the effect has at rest before and after it.
#[test]
fn a_setting_that_changes_does_not_click() {
    const AT: usize = 750;
    fn check<N: StereoEffect>(name: &str, mut node: N, edit: impl Fn(&mut N)) {
        let out = run(
            &mut node,
            &sine(110.0, 0.5, 1_500 * BLOCK),
            |node, block| {
                if block == AT {
                    edit(node);
                }
            },
        );
        let at = AT * BLOCK;
        let rest = kink(&out[at - 200 * BLOCK..at]).max(kink(&out[at + 500 * BLOCK..]));
        let near = kink(&out[at - 2..at + 400 * BLOCK]);
        println!("{name}: {near:.2e} near the edit, {rest:.2e} at rest");
        // A step of a thousandth (-60 dB) would be more.
        assert!(
            near < 2.0 * rest + 3e-4,
            "{name} clicks: {near} against {rest}"
        );
    }

    let delay = || Delay::new(RATE, 2_000.0, 350.0, 0.5, 0.3);
    check("delay mix", delay(), |n| n.set_mix(0.9));
    check("delay feedback", delay(), |n| n.set_feedback(0.95));
    check("delay time", delay(), |n| n.set_delay_ms(353.7));
    check("delay time to none", delay(), |n| n.set_delay_ms(0.0));

    let reverb = || Freeverb::new(RATE, 0.8, 0.5, 0.3, 1.0, 1.0);
    check("reverb dry", reverb(), |n| n.set_dry(0.2));
    check("reverb wet", reverb(), |n| n.set_wet(1.0));
    check("reverb width", reverb(), |n| n.set_width(0.0));
    check("reverb room", reverb(), |n| n.set_room_size(0.2));
    check("reverb damping", reverb(), |n| n.set_damp(0.95));

    for clean in [false, true] {
        let chorus = || {
            let mut chorus = Chorus::new(RATE, 65.0, 15.0, 5.0, 0.5, 0.2, 0.4, 90.0);
            chorus.set_clean(clean);
            chorus
        };
        check("chorus mix", chorus(), |n| n.set_mix(1.0));
        check("chorus delay", chorus(), |n| n.set_base_delay_ms(20.0));
        check("chorus depth", chorus(), |n| n.set_depth_ms(1.0));
        check("chorus feedback", chorus(), |n| n.set_feedback(0.7));
        check("chorus phase", chorus(), |n| {
            n.set_stereo_phase_offset_deg(270.0)
        });
        check("chorus rate", chorus(), |n| n.set_rate_hz(2.0));
        check("chorus mode", chorus(), |n| n.set_clean(!clean));
    }

    for smooth in [false, true] {
        let compressor = || {
            let mut comp = Compressor::new(RATE, -12.0, 4.0, 10.0, 80.0, 3.0, 1.0);
            comp.set_smooth(smooth);
            comp
        };
        check("compressor threshold", compressor(), |n| {
            n.set_threshold_db(-40.0)
        });
        check("compressor ratio", compressor(), |n| n.set_ratio(20.0));
        check("compressor makeup", compressor(), |n| {
            n.set_makeup_gain_db(12.0)
        });
        check("compressor mix", compressor(), |n| n.set_mix(0.0));
        check("compressor mode", compressor(), |n| n.set_smooth(!smooth));
        check("compressor knee", compressor(), |n| n.set_knee_db(24.0));
        check("compressor auto", compressor(), |n| n.set_auto_gain(true));
        check("compressor from", compressor(), |n| n.set_key_low_hz(500.0));
        check("compressor to", compressor(), |n| n.set_key_high_hz(60.0));
        check("compressor heard", compressor(), |n| {
            n.set_key_low_hz(200.0);
            n.listen(true);
        });
    }

    let modes = [
        LimiterMode::Classic,
        LimiterMode::Brickwall,
        LimiterMode::TruePeak,
    ];
    for from in modes {
        let limiter = || {
            let mut limiter = Limiter::new(RATE, -8.0, 0.1, 50.0, 1.5, true);
            limiter.set_mode(from);
            limiter
        };
        check("limiter threshold", limiter(), |n| {
            n.set_threshold_db(-20.0)
        });
        for to in modes {
            check(&format!("limiter {from:?} to {to:?}"), limiter(), |n| {
                n.set_mode(to)
            });
        }
    }

    let ir = || with_deterministic(1, || ImpulseResponseGenerator::new(RATE).plate(0.5, 0.6));
    check("convolver mix", Convolver::new(ir(), BLOCK, RATE), |n| {
        n.set_wet_level(1.0)
    });
}

/// Setting anything of a delay or a reverb again, to what it was or to something else,
/// leaves its tail alone: `set_active(true)` comes with every edit.
#[test]
fn an_edit_leaves_the_tail() {
    let mut click = vec![0.0; 40 * BLOCK];
    click[0] = 1.0;

    let mut delay = Delay::new(RATE, 2_000.0, 50.0, 0.5, 0.5);
    let out = run(&mut delay, &click, |delay, block| {
        if block == 10 {
            delay.set_feedback(0.4);
            delay.set_active(true);
        }
    });
    assert_eq!(out[2_400], 0.5, "the echo that was on its way");

    let mut reverb = Freeverb::new(RATE, 0.9, 0.2, 1.0, 0.0, 1.0);
    let out = run(&mut reverb, &click, |reverb, block| {
        if block == 20 {
            reverb.set_wet(0.9);
            reverb.set_active(true);
        }
    });
    let (before, after) = (rms(&out[15 * BLOCK..20 * BLOCK]), rms(&out[20 * BLOCK..]));
    assert!(after > 0.3 * before, "{after} after {before}");
}

/// Switched off and on again later, an effect does not play what it had left.
#[test]
fn off_and_on_starts_afresh() {
    let mut input = noise(100 * BLOCK, 3);
    input.resize(1_500 * BLOCK, 0.0);
    for (name, make) in EFFECTS {
        let out = stacked(
            &mut stack(make()),
            &input,
            &[BLOCK],
            |node, block| match block {
                90 => node.set_active(false),
                130 => node.set_active(true),
                _ => {}
            },
        );
        assert!(peak(&out[130 * BLOCK..]) < 1e-9, "{name}");
    }
}

/// Echoes of less than four samples come after that time, not after two seconds.
#[test]
fn a_very_short_delay_is_short() {
    for samples in 0..6 {
        let ms = samples as f32 * 1_000.0 / RATE - 1e-4;
        let mut delay = Delay::new(RATE, 2_000.0, ms.max(0.0), 0.0, 1.0);
        let mut click = vec![0.0; 100_000];
        click[200] = 1.0;
        let out = run(&mut delay, &click, |_, _| {});
        let at: Vec<usize> = (0..out.len()).filter(|&i| out[i] != 0.0).collect();
        assert_eq!(at, [200 + samples], "a delay of {samples} samples");
    }
}

/// A stack with one effect, run on the left side only.
fn stack(node: Box<dyn AudioNode>) -> EffectStack {
    let mut stack = EffectStack::new(BLOCK);
    stack.add_effect(node);
    stack
}

fn stacked(
    stack: &mut EffectStack,
    input: &[f32],
    blocks: &[usize],
    mut edit: impl FnMut(&mut dyn AudioNode, usize),
) -> Vec<f32> {
    let mut out = [vec![0.0; input.len()], vec![0.0; input.len()]];
    let (mut at, mut block) = (0, 0);
    while at < input.len() {
        let n = blocks[block % blocks.len()].min(input.len() - at);
        edit(stack.effects[0].node.as_mut(), block);
        let [left, right] = &mut out;
        let input = &input[at..at + n];
        stack.process_audio(input, input, &mut left[at..at + n], &mut right[at..at + n]);
        (at, block) = (at + n, block + 1);
    }
    out[0].clone()
}

type Make = (&'static str, fn() -> Box<dyn AudioNode>);

/// Every effect with each of its algorithms.
const EFFECTS: [Make; 12] = [
    ("stereo width", || {
        let mut width = cubed_dsp::modules::build("stereo_width", RATE, BLOCK).unwrap();
        width.as_module().unwrap().set_param(2, 200.0);
        width
    }),
    ("chorus", || {
        Box::new(Chorus::new(RATE, 65.0, 15.0, 5.0, 0.5, 0.3, 0.5, 90.0))
    }),
    ("clean chorus", || {
        let mut chorus = Chorus::new(RATE, 65.0, 15.0, 5.0, 0.5, 0.3, 0.5, 90.0);
        chorus.set_clean(true);
        Box::new(chorus)
    }),
    ("delay", || {
        Box::new(Delay::new(RATE, 500.0, 120.0, 0.3, 0.3))
    }),
    ("reverb", || {
        Box::new(Freeverb::new(RATE, 0.5, 0.5, 0.3, 0.7, 1.0))
    }),
    ("convolver", || {
        Box::new(Convolver::new(noise(3_000, 5), BLOCK, RATE))
    }),
    ("long convolver", || {
        Box::new(Convolver::new(noise(20_000, 5), BLOCK, RATE))
    }),
    ("limiter", || {
        Box::new(Limiter::new(RATE, -6.0, 0.1, 50.0, 1.5, true))
    }),
    ("true peak limiter", || {
        let mut limiter = Limiter::new(RATE, -6.0, 0.1, 50.0, 1.5, true);
        limiter.set_mode(LimiterMode::TruePeak);
        Box::new(limiter)
    }),
    ("compressor", || {
        Box::new(Compressor::new(RATE, -20.0, 4.0, 10.0, 80.0, 3.0, 0.5))
    }),
    ("smooth compressor", || {
        let mut comp = Compressor::new(RATE, -20.0, 4.0, 10.0, 80.0, 3.0, 0.5);
        comp.set_smooth(true);
        Box::new(comp)
    }),
    ("saturation", || Box::new(Saturation::new(2.0, 0.5))),
];

/// An effect in the stack sleeps when it holds no sound. What it plays when one comes
/// is what it would have played awake.
#[test]
fn waking_is_never_having_slept() {
    let mut input = noise(20 * BLOCK, 3);
    input.resize(input.len() + 1_200 * BLOCK + 77, 0.0);
    let second = input.len();
    input.extend(noise(100 * BLOCK, 4));
    for (name, make) in EFFECTS {
        let mut awake = make();
        let effect = awake.as_stereo_effect().expect("an insert");
        let (mut left, mut right) = (input.clone(), input.clone());
        let (mut at, mut block) = (0, 0);
        while at < input.len() {
            let n = UNEVEN[block % UNEVEN.len()].min(input.len() - at);
            effect.process_stereo(&mut left[at..at + n], &mut right[at..at + n]);
            (at, block) = (at + n, block + 1);
        }
        let slept = stacked(&mut stack(make()), &input, &UNEVEN, |_, _| {});
        let worst = slept[second..]
            .iter()
            .zip(&left[second..])
            .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        println!("{name}: {worst:e} apart");
        assert!(worst < 1e-6, "{name} wakes {worst} apart");
    }
}

/// An echo that cannot be heard because the mix is down still goes round. It must not
/// be kept for later: turned up a minute after, it would answer something long gone.
#[test]
fn a_hidden_tail_dies_all_the_same() {
    let mut input = noise(200 * BLOCK, 3);
    input.resize(8_000 * BLOCK, 0.0);
    let mut delay = stack(Box::new(Delay::new(RATE, 500.0, 120.0, 0.6, 0.0)));
    let out = stacked(&mut delay, &input, &[BLOCK], |node, block| {
        if block == 7_000 {
            let delay = node.as_any_mut().downcast_mut::<Delay>().unwrap();
            delay.set_mix(1.0);
        }
    });
    assert!(peak(&out[7_000 * BLOCK..]) < 1e-6);

    // One that still has something to say is heard at once, asleep or not.
    let mut delay = stack(Box::new(Delay::new(RATE, 2_000.0, 1_900.0, 0.9, 0.0)));
    let out = stacked(&mut delay, &input, &[BLOCK], |node, block| {
        if block == 1_000 {
            let delay = node.as_any_mut().downcast_mut::<Delay>().unwrap();
            delay.set_mix(1.0);
        }
    });
    assert!(peak(&out[1_000 * BLOCK..3_000 * BLOCK]) > 0.5);
}

/// A sleeping effect that is edited wakes on the new setting, without a sound.
#[test]
fn an_edit_in_its_sleep_makes_no_sound() {
    let mut input = noise(20 * BLOCK, 3);
    input.resize(1_500 * BLOCK, 0.0);
    let quiet = 1_000 * BLOCK;
    for (name, make) in EFFECTS {
        let mut stack = stack(make());
        let out = stacked(&mut stack, &input, &[BLOCK], |node, block| {
            if block != 1_000 {
                return;
            }
            let any = node.as_any_mut();
            if let Some(n) = any.downcast_mut::<Chorus>() {
                n.set_mix(1.0);
                n.set_base_delay_ms(30.0);
                n.set_clean(name == "chorus");
            } else if let Some(n) = any.downcast_mut::<Delay>() {
                n.set_mix(1.0);
                n.set_delay_ms(490.0);
            } else if let Some(n) = any.downcast_mut::<Freeverb>() {
                n.set_room_size(0.99);
                n.set_wet(1.0);
            } else if let Some(n) = any.downcast_mut::<Convolver>() {
                n.set_wet_level(1.0);
            } else if let Some(n) = any.downcast_mut::<Limiter>() {
                n.set_threshold_db(-24.0);
                n.set_mode(LimiterMode::Brickwall);
            } else if let Some(n) = any.downcast_mut::<Compressor>() {
                n.set_makeup_gain_db(24.0);
                n.set_smooth(name == "compressor");
            }
        });
        assert!(
            peak(&out[quiet..]) < 1e-6,
            "{name}: {}",
            peak(&out[quiet..])
        );
    }
}

/// A sample that is no number, or infinite, is gone with the block it came in, and the
/// effect sounds on as if there had been silence.
#[test]
fn garbage_does_not_stay() {
    for garbage in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX] {
        for (name, make) in EFFECTS {
            let mut input = sine(220.0, 0.25, 400 * BLOCK);
            input[50 * BLOCK + 7] = garbage;
            let out = stacked(&mut stack(make()), &input, &[BLOCK], |_, _| {});
            assert!(out.iter().all(|x| x.is_finite()), "{name} with {garbage}");
            if garbage != f32::MAX {
                assert!(peak(&out) < 4.0, "{name} with {garbage}: {}", peak(&out));
            }
            // ... and by itself, as a host's insert: it recovers without a reset.
            let mut node = make();
            let node = node.as_stereo_effect().unwrap();
            let (mut left, mut right) = (input.clone(), input);
            for (l, r) in left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK)) {
                node.process_stereo(l, r);
            }
            let end = &left[left.len() - 20 * BLOCK..];
            assert!(end.iter().all(|x| x.is_finite()), "{name} keeps {garbage}");
            assert!(rms(end) > 0.02, "{name} is mute after {garbage}");
        }
    }
}

/// Switching an effect of the stack on or off is a crossfade, and what it starts with
/// is faded in too.
#[test]
fn switching_an_effect_does_not_click() {
    let input = sine(110.0, 0.5, 1_500 * BLOCK);
    let rough = kink(&input);
    for (name, make) in EFFECTS {
        let mut node = make();
        node.set_active(false);
        let out = stacked(
            &mut stack(node),
            &input,
            &[BLOCK],
            |node, block| match block {
                500 => node.set_active(true),
                // Off again before it is all there, on again before it is gone.
                1_000 => node.set_active(false),
                1_002 => node.set_active(true),
                1_100 => node.set_active(false),
                _ => {}
            },
        );
        assert_eq!(out[..500 * BLOCK], input[..500 * BLOCK], "{name} is off");
        assert_eq!(
            out[1_105 * BLOCK..],
            input[1_105 * BLOCK..],
            "{name} is off"
        );
        let steady = kink(&out[800 * BLOCK..1_000 * BLOCK]).max(rough);
        let worst = kink(&out[499 * BLOCK..]);
        println!("{name}: {worst:.2e}, {steady:.2e} at rest");
        // Turning round half way is a corner in the sound, at most 1.5 / 512 of what
        // the effect changes in it a sample. A step would be a hundred times that.
        assert!(
            worst < 2.0 * steady + 2e-3,
            "{name}: {worst} against {steady}"
        );
    }
}

/// The clean chorus gives back the sound itself, and an echo with its highs.
#[test]
fn the_clean_chorus_is_clean() {
    let n = 400 * BLOCK;
    let settled = n - 48_000 / 2;
    // The echo alone, standing still, and moving as a chorus does.
    for hz in [100.0f32, 1_000.0, 5_000.0, 10_000.0, 15_000.0, 18_000.0] {
        let mut level = [0.0; 2];
        for clean in [false, true] {
            let mut chorus = Chorus::new(RATE, 65.0, 12.37, 0.0, 0.5, 0.0, 1.0, 90.0);
            chorus.set_clean(clean);
            let out = run(&mut chorus, &sine(hz, 0.5, n), |_, _| {});
            level[clean as usize] = db(rms(&out[settled..]) / rms(&sine(hz, 0.5, 24_000)));
        }
        println!(
            "{hz} Hz: classic {:.2} dB, clean {:.2} dB",
            level[0], level[1]
        );
        let allowed = if hz > 16_000.0 { 1.0 } else { 0.25 };
        assert!(level[1].abs() < allowed, "{} dB at {hz} Hz", level[1]);
    }
    // The dry sound is untouched, not filtered and not late.
    let input = noise(n, 8);
    let mut chorus = Chorus::new(RATE, 65.0, 15.0, 5.0, 0.5, 0.3, 0.0, 90.0);
    chorus.set_clean(true);
    assert_eq!(run(&mut chorus, &input, |_, _| {}), input);
    // Full feedback stays in bounds.
    let mut chorus = Chorus::new(RATE, 65.0, 1.0, 5.0, 0.5, 0.98, 1.0, 90.0);
    chorus.set_clean(true);
    let out = run(&mut chorus, &sine(100.0, 0.5, 3_000 * BLOCK), |_, _| {});
    assert!(peak(&out) < 30.0);
}

/// The reverb's damping and length do not depend on the device's rate, if so asked, and
/// at 48 kHz that changes nothing.
#[test]
fn a_rate_free_reverb_is_the_same_at_every_rate() {
    /// The level of a low-passed and a high-passed tail after a click, in dB.
    fn tail(rate: f32, rate_free: bool, from: f32) -> f32 {
        let mut reverb = Freeverb::new(rate, 0.85, 0.7, 1.0, 0.0, 1.0);
        reverb.set_rate_free(rate_free);
        // A tone burst that means the same at each rate.
        let n = (rate * 0.8) as usize;
        let burst = (rate * 0.05) as usize;
        let input: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / rate;
                let on = (i < burst) as u8 as f32;
                on * (std::f32::consts::TAU * 4_000.0 * t).sin()
            })
            .collect();
        let out = run(&mut reverb, &input, |_, _| {});
        let from = (from * rate) as usize;
        db(rms(&out[from..from + (0.2 * rate) as usize]))
    }
    let decay = |rate, free| tail(rate, free, 0.1) - tail(rate, free, 0.4);
    let home = decay(48_000.0, false);
    assert_eq!(home, decay(48_000.0, true));
    for rate in [44_100.0, 96_000.0, 192_000.0] {
        let (old, new) = (decay(rate, false) - home, decay(rate, true) - home);
        println!("{rate}: decay {old:+.1} dB off classic, {new:+.1} dB rate free");
        assert!(new.abs() < 0.12 * home, "{rate}: {new} of {home}");
    }
    let old = decay(96_000.0, false) - home;
    assert!(old.abs() > 0.2 * home, "the classic one is off by {old}");
}

/// Four times oversampled peak, with a longer filter than the limiter has.
fn true_peak(x: &[f32]) -> f32 {
    let half = 32i32;
    let mut most = peak(x);
    for i in half as usize..x.len() - half as usize {
        // Only where it can matter.
        if x[i].abs().max(x[i + 1].abs()) < 0.7 * most {
            continue;
        }
        for quarter in 1..4 {
            let f = quarter as f32 / 4.0;
            let mut sum = 0.0;
            for k in 1 - half..=half {
                let t = std::f32::consts::PI * (k as f32 - f);
                let window = (0.5 * t / half as f32).cos().powi(2);
                sum += x[(i as i32 + k) as usize] * window * t.sin() / t;
            }
            most = most.max(sum.abs());
        }
    }
    most
}

/// The brick wall holds, whatever comes; in between the samples too if asked.
#[test]
fn the_brick_wall_holds() {
    let mut drums = noise(300 * BLOCK, 2);
    for (i, x) in drums.iter_mut().enumerate() {
        *x *= 3.0 * (-((i % 9_600) as f32) / 900.0).exp();
    }
    let mut square = sine(130.0, 1.0, 300 * BLOCK);
    square.iter_mut().for_each(|x| *x = 2.0 * x.signum());
    // Its samples lie at 0.7 of the wave they stand for.
    let between: Vec<f32> = (0..300 * BLOCK)
        .map(|i| 1.4 * (std::f32::consts::FRAC_PI_2 * i as f32 + 0.785).sin())
        .collect();
    let ceiling = 10f32.powf(-1.0 / 20.0);
    for (name, input) in [("drums", drums), ("square", square), ("fs/4", between)] {
        for mode in [
            LimiterMode::Classic,
            LimiterMode::Brickwall,
            LimiterMode::TruePeak,
        ] {
            let mut limiter = Limiter::new(RATE, -1.0, 0.1, 50.0, 1.5, true);
            limiter.set_mode(mode);
            let out = run(&mut limiter, &input, |_, _| {});
            let (samples, whole) = (peak(&out), true_peak(&out));
            println!(
                "{name}, {mode:?}: {:+.2} dB over, {:+.2} dB true peak",
                db(samples / ceiling),
                db(whole / ceiling)
            );
            if mode != LimiterMode::Classic {
                assert!(samples <= ceiling, "{name}: {samples}");
            }
            if mode == LimiterMode::TruePeak {
                // White noise up to the last hertz is the hardest there is.
                assert!(db(whole / ceiling) < 0.5, "{name}: {whole}");
            }
        }
    }
    // Below the ceiling it is a wire, as late as the classic one.
    let input = noise(50 * BLOCK, 6)
        .iter()
        .map(|x| x * 0.4)
        .collect::<Vec<_>>();
    let mut limiter = Limiter::new(RATE, -1.0, 0.1, 50.0, 1.5, true);
    limiter.set_mode(LimiterMode::TruePeak);
    let out = run(&mut limiter, &input, |_, _| {});
    assert_eq!(out[72..], input[..input.len() - 72]);
}

/// The smooth compressor's times are what they say, its curve is the one asked for, and
/// it leaves a bass note a bass note.
#[test]
fn the_smooth_compressor_is_smooth() {
    let make = |smooth, attack, release| {
        let mut comp = Compressor::new(RATE, -20.0, 4.0, attack, release, 0.0, 1.0);
        comp.set_smooth(smooth);
        comp
    };
    // 10 dB over at 4:1 leaves 2.5 dB; far below the threshold nothing happens.
    let loud = sine(1_000.0, 10f32.powf(-10.0 / 20.0), 48_000);
    let out = run(&mut make(true, 10.0, 80.0), &loud, |_, _| {});
    let gain = db(rms(&out[24_000..]) / rms(&loud[24_000..]));
    assert!((gain + 7.5).abs() < 0.2, "{gain} dB");
    let soft = sine(1_000.0, 0.05, 48_000);
    assert_eq!(run(&mut make(true, 10.0, 80.0), &soft, |_, _| {}), soft);

    // A bass note's distortion.
    let bass = sine(50.0, 0.7, 96_000);
    let mut dirt = [0.0; 2];
    for smooth in [false, true] {
        let out = run(&mut make(smooth, 5.0, 60.0), &bass, |_, _| {});
        dirt[smooth as usize] = residue(&out[48_000..], 50.0);
    }
    println!("50 Hz: classic {:.1} dB, smooth {:.1} dB", dirt[0], dirt[1]);
    assert!(dirt[1] < dirt[0] - 12.0 && dirt[1] < -45.0, "{dirt:?}");

    // How long until 63 % of the reduction is there, and gone again.
    let mut step = sine(2_000.0, 0.02, 24_000);
    step.extend(sine(2_000.0, 0.7, 48_000));
    step.extend(sine(2_000.0, 0.02, 72_000));
    for (attack, release) in [(2.0, 50.0), (30.0, 300.0)] {
        let out = run(&mut make(true, attack, release), &step, |_, _| {});
        let gain = |at: usize| db(rms(&out[at..at + 24]) / rms(&step[at..at + 24]));
        let full = gain(70_000);
        let ms = |i: usize| i as f32 * 24.0 / 48.0;
        let down = (0..)
            .find(|i| gain(24_000 + i * 24) < 0.632 * full)
            .unwrap();
        let up = (0..)
            .find(|i| gain(72_000 + i * 24) > 0.368 * full)
            .unwrap();
        println!(
            "asked {attack} and {release} ms, got {} and {}",
            ms(down),
            ms(up)
        );
        assert!((ms(down) - attack).abs() < 1.5 + 0.2 * attack);
        assert!((ms(up) - 10.0 - release).abs() < 5.0 + 0.2 * release);
    }
}

/// The convolver a synth starts with is only made when it is switched on: at once where
/// a patch is loaded, by another thread while it plays, and always the same.
#[test]
fn a_convolver_is_built_when_it_is_needed() {
    let recipe = with_deterministic(3, || {
        ImpulseResponseGenerator::new(RATE).plate_recipe(0.5, 0.6)
    });
    let ir = with_deterministic(3, || ImpulseResponseGenerator::new(RATE).plate(0.5, 0.6));
    assert_eq!(recipe.render(), ir);
    let input = noise(100 * BLOCK, 7);
    let expected = run(
        &mut Convolver::new(ir.clone(), BLOCK, RATE),
        &input,
        |_, _| {},
    );

    let mut loaded = Convolver::from_recipe(recipe, BLOCK, RATE);
    assert!(!loaded.is_active());
    assert_eq!(loaded.get_impulse_response_data().0, [ir]);
    loaded.set_active(true);
    loaded.prepare();
    assert_eq!(run(&mut loaded, &input, |_, _| {}), expected);

    // Dry until it is there; then it comes in without a click.
    let mut live = Convolver::from_recipe(recipe, BLOCK, RATE);
    live.set_active(true);
    let tone = sine(110.0, 0.5, BLOCK * 3_000);
    let (mut out, mut wet_from) = (Vec::new(), None);
    for (block, x) in tone.chunks(BLOCK).enumerate() {
        let (mut left, mut right) = (x.to_vec(), x.to_vec());
        live.process_stereo(&mut left, &mut right);
        if wet_from.is_none() {
            if left == x {
                std::thread::sleep(std::time::Duration::from_millis(1));
            } else {
                wet_from = Some(block);
            }
        }
        out.extend(left);
    }
    assert!(wet_from.is_some(), "nobody built it");
    assert!(kink(&out) < 2.0 * kink(&tone) + 3e-4);
}

/// The plate of two seconds, in two stages, is what the plain convolution gives; and a
/// convolver that is switched off and on again has forgotten what it heard.
#[test]
fn a_long_convolver_is_exact_and_forgets() {
    let ir = with_deterministic(5, || ImpulseResponseGenerator::new(RATE).plate(2.0, 0.6));
    let power = (ir.iter().map(|s| s * s).sum::<f32>() / ir.len() as f32).sqrt();
    let scale = 0.00125 / power;
    let mut convolver = Convolver::new(ir.clone(), BLOCK, RATE);
    convolver.set_wet_level(1.0);
    let input = noise(110_000, 11);
    let out = run(&mut convolver, &input, |_, _| {});
    let mut error = 0.0f64;
    let mut whole = 0.0f64;
    for at in (90_000..110_000).step_by(1_999) {
        let exact: f64 = (0..ir.len().min(at + 1))
            .map(|i| (ir[i] * scale) as f64 * input[at - i] as f64)
            .sum();
        error += (out[at] as f64 - exact).powi(2);
        whole += exact.powi(2);
    }
    let error = 10.0 * (error / whole).log10();
    println!("the error is {error:.1} dB");
    assert!(error < -110.0, "{error} dB");

    convolver.reset();
    let out = run(&mut convolver, &vec![0.0; 110_000], |_, _| {});
    assert_eq!(peak(&out), 0.0);
}
