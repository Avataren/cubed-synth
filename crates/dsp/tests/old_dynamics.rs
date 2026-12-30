//! The compressor and the limiter as songs, patches and layouts know them: a change to either
//! that alters a single bit at the settings there were fails here. The hashes were recorded
//! before the compressor got its knee, its key filters and its own make-up, and the limiter its
//! finest mode.

use cubed_dsp::nodes::{Compressor, Limiter, LimiterMode};
use cubed_dsp::StereoEffect;

const RATE: f32 = 48_000.0;
const FRAMES: usize = 48_000;
const BLOCKS: [usize; 5] = [128, 97, 128, 31, 3];

/// Tones and noise, with a loud stretch, a quiet one and silence.
fn signal() -> [Vec<f32>; 2] {
    let mut seed = 0x1234_5678_u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    let mut sides = [Vec::new(), Vec::new()];
    for i in 0..FRAMES {
        let t = i as f32 / RATE;
        let level = match i * 6 / FRAMES {
            0 | 5 => 1.0,
            1 => 2.5,
            2 => 0.05,
            3 => 0.0,
            _ => 1.6,
        };
        for (side, hz) in sides.iter_mut().zip([90.0, 330.0]) {
            side.push(level * (0.6 * (std::f32::consts::TAU * hz * t).sin() + 0.2 * noise()));
        }
    }
    sides
}

/// FNV-1a over the bits of what `effect` makes of the signal; `turn` is called half way.
fn hash<E: StereoEffect>(mut effect: E, turn: impl Fn(&mut E)) -> u64 {
    let [mut left, mut right] = signal();
    let (mut at, mut turned) = (0, false);
    for size in BLOCKS.into_iter().cycle() {
        if at >= FRAMES {
            break;
        }
        if at >= FRAMES / 2 && !turned {
            turn(&mut effect);
            turned = true;
        }
        let end = (at + size).min(FRAMES);
        effect.process_stereo(&mut left[at..end], &mut right[at..end]);
        at = end;
    }
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for sample in left.iter().chain(&right) {
        for byte in sample.to_bits().to_le_bytes() {
            h = (h ^ byte as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

#[track_caller]
fn same(name: &str, got: u64, golden: u64) {
    println!("{name}: {got:#018x}");
    assert_eq!(got, golden, "{name} has changed: {got:#018x}");
}

fn compressor(smooth: bool, ratio: f32, makeup: f32, mix: f32) -> Compressor {
    let mut comp = Compressor::new(RATE, -18.0, ratio, 10.0, 120.0, makeup, mix);
    comp.set_smooth(smooth);
    comp
}

#[test]
fn the_compressor_is_the_one_it_was() {
    let still = |_: &mut Compressor| {};
    same(
        "classic",
        hash(compressor(false, 4.0, 0.0, 1.0), still),
        0x6e12_c994_205d_536f,
    );
    same(
        "smooth",
        hash(compressor(true, 4.0, 0.0, 1.0), still),
        0x68a7_f3f5_b981_6ed9,
    );
    same(
        "made up",
        hash(compressor(true, 2.5, 6.0, 0.7), still),
        0xac5b_a21b_5fc4_aec0,
    );
    let turned = hash(compressor(true, 3.0, 0.0, 1.0), |comp| {
        comp.set_threshold_db(-30.0);
        comp.set_ratio(8.0);
        comp.set_attack_ms(1.0);
        comp.set_release_ms(40.0);
        comp.set_makeup_gain_db(3.0);
        comp.set_mix(0.5);
    });
    same("turned", turned, 0xc31d_a5a2_5e46_b4ee);
    let changed = hash(compressor(false, 4.0, 0.0, 1.0), |comp| {
        comp.set_smooth(true)
    });
    same("changed", changed, 0x73df_67ab_23d7_cba9);
}

#[test]
fn the_limiter_is_the_one_it_was() {
    let limiter = |mode| {
        let mut limiter = Limiter::new(RATE, -3.0, 0.1, 80.0, 1.5, true);
        limiter.set_mode(mode);
        limiter
    };
    let still = |_: &mut Limiter| {};
    same(
        "classic",
        hash(limiter(LimiterMode::Classic), still),
        0x3209_6d09_8662_9b51,
    );
    same(
        "brick wall",
        hash(limiter(LimiterMode::Brickwall), still),
        0xd608_0150_6ab7_2b75,
    );
    same(
        "true peak",
        hash(limiter(LimiterMode::TruePeak), still),
        0xea06_c34c_7c95_b5cd,
    );
    let turned = hash(limiter(LimiterMode::Brickwall), |limiter| {
        limiter.set_threshold_db(-9.0);
        limiter.set_release_ms(300.0);
        limiter.set_mode(LimiterMode::TruePeak);
    });
    same("turned", turned, 0x386c_8bc0_6bb5_e83e);
    let changed = hash(limiter(LimiterMode::Classic), |limiter| {
        limiter.set_mode(LimiterMode::TruePeak);
    });
    same("changed", changed, 0x1c41_3c9e_935e_238d);
}
