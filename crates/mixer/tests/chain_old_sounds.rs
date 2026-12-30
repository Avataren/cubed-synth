//! The effects as they sounded before a track could have them: every kind there was, in
//! every mode, at its defaults and with its settings moved while it plays, and the two
//! synth modules that got more parameters. A hash that changes is a song that changes.

use cubed_dsp::catalog::ParamKind;
use cubed_dsp::modules;
use cubed_dsp::seed::with_deterministic;
use cubed_mixer::effects::{Effect, EffectKind};

const RATE: f32 = 48_000.0;
const FRAMES: usize = 32_768;
/// Uneven, so that whatever runs in chunks also runs its remainders.
const BLOCKS: [usize; 5] = [128, 97, 128, 31, 3];

/// Two sines and noise, with a loud stretch in the middle.
fn signal() -> [Vec<f32>; 2] {
    let mut seed = 0x1234_5678_u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    let mut sides = [Vec::with_capacity(FRAMES), Vec::with_capacity(FRAMES)];
    for i in 0..FRAMES {
        let t = i as f32 / RATE;
        let loud = (FRAMES / 3..FRAMES / 2).contains(&i);
        let gain = if loud { 2.5 } else { 1.0 };
        for (side, (level, hz)) in sides.iter_mut().zip([(0.6, 220.0), (0.5, 330.0)]) {
            let tone = level * (std::f32::consts::TAU * hz * t).sin();
            side.push(gain * (tone + 0.1 * noise()));
        }
    }
    sides
}

/// FNV-1a over the samples' bits of what `play` makes of the signal, block by block; it is
/// told the frame.
fn hash(mut play: impl FnMut(usize, &mut [f32], &mut [f32])) -> u64 {
    let [mut left, mut right] = signal();
    let (mut at, mut turn) = (0, 0);
    while at < FRAMES {
        let to = (at + BLOCKS[turn % BLOCKS.len()]).min(FRAMES);
        play(at, &mut left[at..to], &mut right[at..to]);
        (at, turn) = (to, turn + 1);
    }
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for sample in left.iter().chain(&right) {
        for byte in sample.to_bits().to_le_bytes() {
            h = (h ^ byte as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// `kind` with `set`, and with `turned` from the middle on.
fn of_kind(kind: EffectKind, set: &[(&str, f32)], turned: &[(&str, f32)]) -> u64 {
    let mut effect = Effect::new(kind);
    for (key, value) in set {
        assert!(effect.set(key, *value), "{key}");
    }
    let mut insert = with_deterministic(7, || effect.build(RATE, 128));
    let mut waits = true;
    hash(|at, left, right| {
        if waits && at >= FRAMES / 2 {
            waits = false;
            for (key, value) in turned {
                insert.set_param(kind.param(key).expect(key), *value);
            }
        }
        insert.process(left, right);
    })
}

/// The same for a synth's module.
fn of_module(name: &str, set: &[(&str, f32)], turned: &[(&str, f32)]) -> u64 {
    let spec = modules::spec_of(name).expect("a module");
    let mut node = with_deterministic(7, || modules::build(name, RATE, 128)).expect("a module");
    let turn = |settings: &[(&str, f32)], node: &mut Box<dyn cubed_dsp::AudioNode>| {
        for (key, value) in settings {
            let index = spec.param_index(key).expect("a parameter");
            node.as_module().unwrap().set_param(index, *value);
        }
    };
    turn(set, &mut node);
    let mut waits = true;
    hash(|at, left, right| {
        if waits && at >= FRAMES / 2 {
            waits = false;
            turn(turned, &mut node);
        }
        node.as_stereo_effect().unwrap().process_stereo(left, right);
    })
}

/// The number of modes a kind had when this was written.
fn modes(kind: EffectKind) -> usize {
    match kind {
        EffectKind::Limiter => 3,
        EffectKind::Motion => 5,
        EffectKind::TapeDelay => 2,
        EffectKind::Reverb
        | EffectKind::Compressor
        | EffectKind::Chorus
        | EffectKind::Saturation
        | EffectKind::Bitcrusher => 2,
        _ => 1,
    }
}

/// The kinds there were, and the parameters each had: later ones are not turned here.
const OLD_KINDS: usize = 15;
fn old_params(kind: EffectKind) -> usize {
    match kind {
        EffectKind::Compressor => 7,
        _ => kind.params().len(),
    }
}

const KINDS: &[(&str, usize, u64, u64)] = &[
    ("reverb", 0, 0x9d9a_9590_97b4_0cf6, 0x2bd2_84b5_2077_7ec1),
    ("reverb", 1, 0x9d9a_9590_97b4_0cf6, 0x2bd2_84b5_2077_7ec1),
    ("delay", 0, 0x2744_ccb5_c868_0ec4, 0x04ab_73c1_2ef1_de3b),
    ("low_pass", 0, 0x0f72_c053_d887_2a46, 0xba40_65f5_b7fb_5452),
    ("high_pass", 0, 0xa49b_966d_0e6c_2dce, 0xd929_30f1_9008_de62),
    (
        "compressor",
        0,
        0x2460_73d4_5564_d3bb,
        0x4cad_80b7_2482_31ca,
    ),
    (
        "compressor",
        1,
        0x12bc_0613_1669_e1c7,
        0x4861_79b2_acc7_6669,
    ),
    ("limiter", 0, 0xf000_f26a_ae31_303f, 0x3afd_640f_281d_c21e),
    ("limiter", 1, 0xb4dc_4e59_8edb_9519, 0x855f_6538_f1d1_cbfd),
    ("limiter", 2, 0xf422_3fab_330e_a348, 0x900e_4420_62cd_cb6b),
    ("chorus", 0, 0xb150_8f71_51fa_836c, 0xe8ad_f92e_b2eb_48bc),
    ("chorus", 1, 0xf8a5_2dc3_c18b_1d9e, 0x5f18_2ec6_a657_da4a),
    (
        "saturation",
        0,
        0xb61b_86c3_69e3_4ba0,
        0xe6b2_eaa8_89c4_6c93,
    ),
    (
        "saturation",
        1,
        0x9a43_7dd6_1620_da8f,
        0x7114_d254_85b0_6271,
    ),
    (
        "bitcrusher",
        0,
        0x9b5f_e9ff_c4de_c16d,
        0xe242_27f9_95b0_e5dc,
    ),
    (
        "bitcrusher",
        1,
        0x4f05_2154_396a_af0d,
        0x29ae_a5a0_718b_a9f7,
    ),
    ("eq", 0, 0x5639_923e_6b01_ad61, 0x4e74_fd5a_205b_f44c),
    ("space", 0, 0x6359_47b8_bf72_95d5, 0x4f87_7b4a_5540_c2fd),
    ("motion", 0, 0x1405_8e61_247d_e971, 0xa57b_9f36_ee8c_f3b7),
    ("motion", 1, 0x43d8_0ba7_51af_1f87, 0x4dad_d170_29fd_8d3c),
    ("motion", 2, 0xc0c5_120f_ecbe_901f, 0x49cd_2d6e_a10e_624e),
    ("motion", 3, 0xaadc_f324_e308_022b, 0xa36f_2716_4131_f2e2),
    ("motion", 4, 0x05aa_d285_b898_ab43, 0x12b1_ef6c_c5bc_8d09),
    (
        "tape_delay",
        0,
        0x275b_351a_f62a_aa8e,
        0xf4a1_8a20_8b06_6b01,
    ),
    (
        "tape_delay",
        1,
        0xb884_3c36_48cb_c266,
        0x69b2_64d8_9666_a199,
    ),
    ("rotary", 0, 0xfd54_beb4_c9cb_186d, 0x046d_e855_eda4_8806),
    ("amp", 0, 0xd046_6d7b_64f3_3619, 0x313f_19d5_e55e_6e4d),
];

const MODULES: &[(&str, &[(&str, f32)], &[(&str, f32)], u64)] = &[
    ("equalizer", &[], &[], 0x5639_923e_6b01_ad61),
    (
        "equalizer",
        &[("low_cut", 80.0), ("mid1_gain", 6.0)],
        &[("low_cut", 10.0)],
        0xa62f_8e9c_b7f5_5e86,
    ),
    (
        "equalizer",
        &[("high_cut", 9_000.0)],
        &[("high_cut", 3_000.0), ("level", -6.0)],
        0x1b49_c962_f110_04e1,
    ),
    (
        "equalizer",
        &[
            ("low_gain", 4.0),
            ("mid1_gain", -7.0),
            ("mid2_gain", 5.0),
            ("high_gain", -3.0),
        ],
        &[
            ("low_freq", 300.0),
            ("mid2_q", 6.0),
            ("mid1_freq", 1_000.0),
            ("high_gain", 9.0),
        ],
        0x3bff_7a0f_4228_b7ec,
    ),
    ("stereo_width", &[], &[], 0x1620_843a_21d0_37c1),
    (
        "stereo_width",
        &[("width", 1.4), ("bassMono", 150.0)],
        &[("width", 0.2)],
        0x36cf_8659_a35d_0d66,
    ),
    (
        "stereo_width",
        &[("width", 0.0)],
        &[("width", 2.0), ("bassMono", 400.0)],
        0xf8eb_50ad_2a35_7c2f,
    ),
];

#[test]
fn every_kind_there_was_sounds_as_it_did() {
    let mut changed = Vec::new();
    let mut found = Vec::new();
    for kind in EffectKind::ALL.into_iter().take(OLD_KINDS) {
        for mode in 0..modes(kind) {
            let set = [("mode", mode as f32)];
            let set = if modes(kind) > 1 { &set[..] } else { &[] };
            let plain = of_kind(kind, set, &[]);
            // Every number a third of the way up its range. (The equaliser is off there.)
            let way = if kind == EffectKind::Eq {
                0.6
            } else {
                1.0 / 3.0
            };
            let turned: Vec<(&str, f32)> = kind.params()[..old_params(kind)]
                .iter()
                .filter(|p| p.name != "mode")
                .map(|p| (p.name, p.min + (p.max - p.min) * way))
                .collect();
            let moved = of_kind(kind, set, &turned);
            found.push((kind.name(), mode, plain, moved));
        }
    }
    for (name, mode, plain, moved) in &found {
        println!("    (\"{name}\", {mode}, {plain:#018x}, {moved:#018x}),");
        if !KINDS.contains(&(name, *mode, *plain, *moved)) {
            changed.push(format!("{name} {mode}"));
        }
    }
    assert_eq!(found.len(), KINDS.len());
    assert!(changed.is_empty(), "sounds changed: {changed:?}");
}

#[test]
fn the_synth_modules_sound_as_they_did() {
    let mut changed = Vec::new();
    for (name, set, turned, golden) in MODULES {
        let got = of_module(name, set, turned);
        println!("{name} {set:?} {turned:?}: {got:#018x}");
        if got != *golden {
            changed.push(format!("{name} {set:?} {turned:?}: {got:#018x}"));
        }
    }
    assert!(changed.is_empty(), "sounds changed: {changed:#?}");
    // The parameters they had stand where they stood.
    let keys = |name: &str, n: usize| -> Vec<&str> {
        let params = modules::spec_of(name).unwrap().params;
        assert!(params[..n].iter().all(|p| p.kind != ParamKind::Enum));
        params[..n].iter().map(|p| p.key).collect()
    };
    assert_eq!(
        keys("equalizer", 14).join(" "),
        "active low_cut low_freq low_gain mid1_freq mid1_gain mid1_q mid2_freq mid2_gain \
         mid2_q high_freq high_gain high_cut level"
    );
    assert_eq!(keys("stereo_width", 3).join(" "), "active width bassMono");
}

/// Only in a chain may a sound be 36 dB louder than elsewhere. On a bus and in a patch the limits
/// against garbage are where they always were, so nothing that ever ran into one sounds different.
#[test]
fn a_bus_keeps_its_limits() {
    for (kind, held) in [
        (EffectKind::Space, 16.0),
        (EffectKind::Motion, 16.0),
        (EffectKind::TapeDelay, 16.0),
        (EffectKind::Rotary, 0.0),
    ] {
        let mut dry = Effect::new(kind);
        assert!(dry.set("mix", 0.0));
        let play = |mut insert: Box<dyn cubed_mixer::Insert>| {
            let (mut left, mut right) = ([120.0; 128], [120.0; 128]);
            insert.process(&mut left, &mut right);
            left[64]
        };
        assert_eq!(play(dry.build(48_000.0, 128)), held, "{kind:?} on a bus");
        assert_eq!(play(dry.build_for_chain(48_000.0, 128)), 120.0, "{kind:?}");
    }
}
