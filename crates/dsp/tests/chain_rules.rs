//! What every effect of a chain keeps to: at rest it changes nothing, a setting that moves does
//! not click, nothing grows and no garbage stays, whatever the rate, the settings and the size of
//! the blocks.

mod chain_kit;

use chain_kit::*;

/// The modules this is asked of.
const ALL: [&str; 5] = ["loudness", "gate", "de_esser", "transients", "bands"];

/// With nothing to do each gives what it was given, bit for bit.
#[test]
fn at_rest_nothing_is_changed() {
    let (left, right) = (noise(-3.0, 1.0, RATE, 3), sung(-6.0));
    let right = &right[..left.len()];
    for (name, settings) in [
        ("gate", &[("range_db", 0.0)][..]),
        ("gate", &[("ratio", 1.0)]),
        ("de_esser", &[("range_db", 0.0)]),
        ("transients", &[]),
    ] {
        let mut node = module(name, RATE, settings);
        let out = play(node.as_stereo_effect().unwrap(), &left, right, |_, _| {});
        assert!(out[0] == left && out[1] == right, "{name}");
    }
    let mut node = smooth(-30.0, 1.0, 1.0, 50.0, RATE);
    let out = play(&mut node, &left, right, |_, _| {});
    assert!(out[0] == left && out[1] == right, "compressor");
}

/// The least and the most of every setting but the first, which switches it on.
fn ends(name: &str) -> Vec<(&'static str, f32, f32)> {
    let mut node = module(name, RATE, &[]);
    let params = node.as_module().unwrap().spec().params;
    let ends = params[1..]
        .iter()
        .map(|p| (p.key, p.min as f32, p.max as f32));
    ends.collect()
}

fn roughest(x: &[f32]) -> f32 {
    let bend = |w: &[f32]| (w[2] - 2.0 * w[1] + w[0]).abs();
    x.windows(3).map(bend).fold(0.0f32, f32::max)
}

/// Every setting goes to either end while a low tone plays: the roughest moment near it is
/// compared with what there is at rest before and after.
#[test]
fn a_setting_that_changes_does_not_click() {
    let tone = sine(110.0, -8.0, 3.0, RATE);
    let at = 72_000 / 128 * 128;
    for name in ALL {
        for (key, least, most) in ends(name) {
            for value in [least, most] {
                let mut node = module(name, RATE, &[]);
                let mut out = tone.clone();
                for (block, x) in out.chunks_mut(128).enumerate() {
                    if block * 128 == at {
                        set(node.as_mut(), key, value);
                    }
                    let mut other = x.to_vec();
                    let effect = node.as_stereo_effect().unwrap();
                    effect.process_stereo(x, &mut other);
                }
                let rest = roughest(&out[at - 24_000..at]).max(roughest(&out[at + 48_000..]));
                let near = roughest(&out[at - 2..at + 36_000]);
                // A step of a thousandth would be more.
                assert!(
                    near < 2.0 * rest + 3e-4,
                    "{name}, {key} to {value}: {near} against {rest}"
                );
            }
        }
    }
}

/// Whatever the settings and the rate, noise comes out as a sound; and what is no number is
/// gone with its block.
#[test]
fn nothing_grows_and_no_garbage_stays() {
    for rate in [22_050.0, 48_000.0, 192_000.0] {
        let mut sound = noise(-6.0, 0.4, rate, 77);
        let half = sound.len() / 2 / 128 * 128;
        sound[half + 5] = f32::NAN;
        sound[half + 300] = 1e9;
        sound[half + 700] = f32::NEG_INFINITY;
        for name in ALL {
            let ends = ends(name);
            for turn in 0..2 * ends.len() + 2 {
                // One setting at an end, or all of them.
                let settings: Vec<(&str, f32)> = (ends.iter().enumerate())
                    .filter(|(i, _)| turn / 2 == *i || turn / 2 == ends.len())
                    .map(|(_, (key, least, most))| {
                        (*key, if turn % 2 == 0 { *least } else { *most })
                    })
                    .collect();
                let mut node = module(name, rate, &settings);
                let effect = node.as_stereo_effect().unwrap();
                let mut out = sound.clone();
                for x in out.chunks_mut(128) {
                    let mut other = x.to_vec();
                    effect.process_stereo(x, &mut other);
                    assert!(effect.reduction_db().is_finite() && effect.reduction_db() >= 0.0);
                }
                let level = |x: &[f32]| x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                let most = ends
                    .iter()
                    .filter(|(key, ..)| key.contains("gain") || *key == "level");
                let allowed = 24.0 + most.fold(0.0, |sum: f32, (_, _, most)| sum.max(*most));
                let before = db(level(&out[..half]));
                assert!(
                    before < allowed,
                    "{name} at {rate}, {settings:?}: {before} dB"
                );
                // From the block after the last of it.
                let after = &out[half + 768..];
                assert!(after.iter().all(|x| x.is_finite()), "{name}, {settings:?}");
                let after = db(level(&after[after.len() / 2..]));
                assert!(
                    after < allowed,
                    "{name} at {rate}, {settings:?}: {after} dB"
                );
            }
        }
    }
}

#[test]
fn the_size_of_the_blocks_does_not_matter() {
    let (left, right) = (sung(-6.0), noise(-20.0, 1.25, RATE, 4));
    for name in ALL {
        let mut node = module(name, RATE, &[]);
        let uneven = play(node.as_stereo_effect().unwrap(), &left, &right, |_, _| {});
        let mut node = module(name, RATE, &[]);
        let mut even = [left.clone(), right.clone()];
        let [l, r] = &mut even;
        for (l, r) in l.chunks_mut(128).zip(r.chunks_mut(128)) {
            node.as_stereo_effect().unwrap().process_stereo(l, r);
        }
        assert!(even == uneven, "{name}");
    }
}

/// Not run while there is silence, and told so, each goes on as one that was run all the time.
#[test]
fn waking_is_never_having_slept() {
    let strokes = |i: usize| ((i / 24_000) % 2 == 0) as u8 as f32;
    let sound = noise(-6.0, 3.0, RATE, 8);
    let sound: Vec<f32> = (sound.iter().enumerate())
        .map(|(i, x)| x * strokes(i))
        .collect();
    for name in ALL {
        let run = |sleeps: bool| {
            let settings: &[(&str, f32)] = match name {
                "transients" => &[("attack", 60.0), ("sustain", 60.0)],
                "loudness" => &[("gain_db", 6.0)],
                _ => &[],
            };
            let mut node = module(name, RATE, settings);
            let effect = node.as_stereo_effect().unwrap();
            let (mut out, mut asleep) = (sound.clone(), 0);
            for x in out.chunks_mut(128) {
                let silent = x.iter().all(|x| *x == 0.0);
                // (A filter's tail is over after 50 ms.)
                asleep = if silent { asleep + x.len() } else { 0 };
                if sleeps && asleep > 2_400 {
                    effect.skip(x.len());
                    continue;
                }
                let mut other = x.to_vec();
                effect.process_stereo(x, &mut other);
            }
            out
        };
        let (awake, slept) = (run(false), run(true));
        let apart = awake
            .iter()
            .zip(&slept)
            .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        println!("{name}: {:.1} dB apart", db(apart.max(1e-10)));
        assert!(apart < 1e-4, "{name}: {apart}");
    }
}
