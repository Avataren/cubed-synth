use super::*;
use crate::modules::{EffectNode, ModuleNode};
use crate::traits::StereoEffect;

const HZ: f32 = 48_000.0;

fn node(settings: &[(&str, f32)]) -> EffectNode<Tremolo> {
    let ctx = Context {
        sample_rate: HZ,
        block_size: 128,
        seed: 1,
    };
    let mut node = EffectNode::new(&ctx);
    for (key, value) in settings {
        set(&mut node, key, *value);
    }
    node
}

fn set(node: &mut EffectNode<Tremolo>, key: &str, value: f32) {
    node.set_param(Tremolo::SPEC.param_index(key).expect(key), value);
}

/// The gain of both sides over `frames` frames in blocks of `size`; `beat` says where the song is
/// from each frame on.
fn gains(
    node: &mut EffectNode<Tremolo>,
    frames: usize,
    size: usize,
    beat: impl Fn(usize) -> Beat,
) -> [Vec<f32>; 2] {
    let mut sides = [vec![1.0; frames], vec![1.0; frames]];
    let [left, right] = &mut sides;
    for from in (0..frames).step_by(size) {
        let to = (from + size).min(frames);
        node.beat(&beat(from));
        node.process_stereo(&mut left[from..to], &mut right[from..to]);
    }
    sides
}

/// 120 beats a minute from a place in the song on.
fn song(place: f64) -> impl Fn(usize) -> Beat {
    move |frame| Beat::running(120.0, place, HZ).after(frame)
}

fn power(x: &[f32]) -> f64 {
    x.iter().map(|x| *x as f64 * *x as f64).sum::<f64>() / x.len() as f64
}

#[test]
fn the_power_stays_whatever_the_depth_and_the_shape() {
    for depth in [0.25, 0.5, 1.0] {
        for shape in [0.0, 0.5, 1.0] {
            for spread in [0.0, 180.0] {
                let set = [("depth", depth), ("shape", shape), ("spread", spread)];
                // Eight waves of a quarter of a second.
                for side in gains(&mut node(&set), 96_000, 128, song(0.0)) {
                    let db = 10.0 * power(&side).log10();
                    assert!(db.abs() < 0.02, "{depth} {shape} {spread}: {db} dB");
                }
            }
        }
    }
    // The peaks of the designed values.
    for (depth, up) in [(0.5, 2.26), (1.0, 4.26)] {
        let [left, _] = gains(&mut node(&[("depth", depth)]), 12_000, 128, song(0.0));
        let most = 20.0 * left.iter().fold(0.0f32, |m, x| m.max(*x)).log10();
        assert!((most - up).abs() < 0.02, "{depth}: {most} dB");
    }
}

#[test]
fn it_is_loudest_on_the_beat_however_far_the_song_is() {
    // An hour into a song at an odd tempo.
    let bpm = 133.7;
    let beat = |frame: usize| Beat::running(bpm, 8_000.0, HZ).after(frame);
    let [left, right] = gains(&mut node(&[("spread", 180.0)]), 96_000, 128, beat);
    let wave = 0.5 * 60.0 / bpm * HZ as f64;
    for turn in 0..4 {
        let at = (turn as f64 * wave).round() as usize;
        let half = ((turn as f64 + 0.5) * wave).round() as usize;
        let most = left.iter().fold(0.0f32, |m, x| m.max(*x));
        assert!(
            left[at] > most - 1e-3 && right[half] > most - 1e-3,
            "{turn}"
        );
        // The other side is where this one is half a wave later.
        assert!(right[at] < 0.51 * most, "{turn}");
    }
}

#[test]
fn a_rate_of_its_own_keeps_time_without_a_song() {
    let set = [("tempo_sync", 0.0), ("rate", 8.0), ("depth", 1.0)];
    let [left, _] = gains(&mut node(&set), 48_000, 128, |_| Beat::untold(HZ));
    // The dips, one a wave.
    let dips = (1..left.len() - 1)
        .filter(|&i| left[i] < 1e-3 && left[i] <= left[i - 1] && left[i] < left[i + 1])
        .count();
    assert_eq!(dips, 8);
}

#[test]
fn the_block_size_is_not_in_the_sound() {
    let render = |size: usize| {
        let mut node = node(&[("depth", 0.8), ("shape", 0.4)]);
        let mut out = gains(&mut node, 9_600, size, song(3.0))[0].clone();
        set(&mut node, "depth", 0.3);
        set(&mut node, "spread", 90.0);
        out.extend(gains(&mut node, 9_600, size, song(3.4))[1].iter());
        out
    };
    let whole = render(128);
    for size in [1, 31, 100] {
        let parts = render(size);
        let far = whole.iter().zip(&parts).map(|(a, b)| (a - b).abs());
        let far = far.fold(0.0f32, f32::max);
        assert!(far < 1e-6, "blocks of {size}: {far}");
    }
}

/// The sharpest corner in the gain. A step of a thousandth would be 3e-3.
fn corner(x: &[f32]) -> f32 {
    let fourth = |w: &[f32]| w[0] - 4.0 * w[1] + 6.0 * w[2] - 4.0 * w[3] + w[4];
    x.windows(5).fold(0.0, |m, w| m.max(fourth(w).abs()))
}

#[test]
fn no_setting_and_no_jump_of_the_song_clicks() {
    for (key, value) in [
        ("depth", 1.0),
        ("depth", 0.0),
        ("shape", 1.0),
        ("spread", 180.0),
        ("division", 9.0),
        ("division", 15.0),
        ("tempo_sync", 0.0),
    ] {
        let mut node = node(&[]);
        let mut sides = gains(&mut node, 9_600, 128, song(0.0));
        set(&mut node, key, value);
        for (side, more) in sides
            .iter_mut()
            .zip(gains(&mut node, 9_600, 128, song(0.4)))
        {
            side.extend(more);
            let there = corner(side);
            assert!(there < 3e-3, "{key} to {value}: {there}");
        }
    }
    // A loop that goes back in the middle of a block, to another place and tempo.
    let back = |frame: usize| {
        let beat = Beat::running(120.0, 4.0, HZ);
        beat.then(5_000, Beat::running(90.0, 0.7, HZ)).after(frame)
    };
    for shape in [0.0, 1.0] {
        let mut node = node(&[("depth", 1.0), ("shape", shape)]);
        let [left, _] = gains(&mut node, 24_000, 128, back);
        assert!(corner(&left) < 3e-3, "{shape}: {}", corner(&left));
        // ... and it is on the new beat soon after.
        let on = |frame: usize| 0.7 + (frame - 5_000) as f64 / HZ as f64 * 1.5;
        let peak = (6_000..24_000)
            .find(|f| (on(*f) * 2.0).fract() < 1e-4)
            .unwrap();
        assert!(left[peak] > 1.4, "{shape}: {}", left[peak]);
    }
}

#[test]
fn without_depth_the_sound_is_the_very_same() {
    let mut node = node(&[("depth", 0.0)]);
    for side in gains(&mut node, 4_800, 128, song(0.0)) {
        assert!(side.iter().all(|x| *x == 1.0));
    }
    // Also after it has been used.
    set(&mut node, "depth", 0.7);
    gains(&mut node, 4_800, 128, song(0.1));
    set(&mut node, "depth", 0.0);
    gains(&mut node, 24_000, 128, song(0.2));
    let [left, _] = gains(&mut node, 4_800, 128, song(0.3));
    assert!(left.iter().all(|x| *x == 1.0));
}
