use super::*;
use crate::modules::{kit, EffectNode, ModuleNode};
use crate::traits::StereoEffect;
use std::f64::consts::TAU;

const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

fn node(rate: f32, settings: &[(&str, f32)]) -> EffectNode<Equalizer> {
    let mut node = EffectNode::new(&Context {
        sample_rate: rate,
        block_size: 128,
        seed: 1,
    });
    settings
        .iter()
        .for_each(|(key, value)| set(&mut node, key, *value));
    node
}

fn set(node: &mut EffectNode<Equalizer>, key: &str, value: f32) {
    node.set_param(Equalizer::SPEC.param_index(key).expect(key), value);
}

fn run(node: &mut EffectNode<Equalizer>, x: &[f32]) -> Vec<f32> {
    let (mut left, mut right) = (x.to_vec(), x.to_vec());
    for (l, r) in left.chunks_mut(128).zip(right.chunks_mut(128)) {
        node.process_stereo(l, r);
    }
    assert_eq!(left, right);
    left
}

fn sine(hz: f64, rate: f32, level: f64, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (level * (TAU * hz * i as f64 / rate as f64).sin()) as f32)
        .collect()
}

/// The gain at some frequencies, in dB, from the response to an impulse.
fn gains(rate: f32, settings: &[(&str, f32)], at: &[f64]) -> Vec<f64> {
    let mut impulse = vec![0.0; rate as usize];
    impulse[0] = 1.0;
    let response = run(&mut node(rate, settings), &impulse);
    at.iter()
        .map(|hz| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, y) in response.iter().enumerate() {
                let (s, c) = (TAU * hz * i as f64 / rate as f64).sin_cos();
                re += *y as f64 * c;
                im += *y as f64 * s;
            }
            10.0 * (re * re + im * im).log10()
        })
        .collect()
}

/// The circuits' own curves (the audio equaliser cookbook's prototypes).
fn bell(hz: f64, f0: f64, db: f64, q: f64) -> f64 {
    let (a, w) = (10f64.powf(db / 40.0), hz / f0);
    let side = |b: f64| (1.0 - w * w).powi(2) + (b * w).powi(2);
    10.0 * (side(a / q) / side(1.0 / (a * q))).log10()
}

fn low_shelf(hz: f64, f0: f64, db: f64) -> f64 {
    let (a, w) = (10f64.powf(db / 40.0), hz / f0);
    let b2 = 2.0 * a * w * w;
    let num = (a - w * w).powi(2) + b2;
    let den = (1.0 - a * w * w).powi(2) + b2;
    10.0 * (a * a * num / den).log10()
}

const POINTS: [f64; 12] = [
    25.0, 60.0, 120.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 7_000.0, 10_000.0, 13_000.0,
    16_000.0,
];

fn close(what: &str, got: &[f64], want: impl Fn(f64) -> f64, within: f64) {
    for (hz, got) in POINTS.iter().zip(got) {
        let want = want(*hz);
        assert!(
            (got - want).abs() < within,
            "{what} at {hz} Hz: {got:.2} dB for {want:.2}"
        );
    }
}

#[test]
fn the_curves_are_the_analogue_ones_at_every_sample_rate() {
    for rate in RATES {
        for db in [-15.0, -4.0, 6.0, 12.0] {
            let gain = db as f32;
            for (f0, q) in [
                (100.0, 0.7),
                (1_000.0, 0.4),
                (5_000.0, 4.0),
                (12_000.0, 1.0),
            ] {
                let settings = [
                    ("mid2_freq", f0 as f32),
                    ("mid2_gain", gain),
                    ("mid2_q", q as f32),
                ];
                let got = gains(rate, &settings, &POINTS);
                let what = format!("{rate}: bell {db} dB at {f0}, Q {q}");
                close(&what, &got, |hz| bell(hz, f0, db, q), 1.0);
            }
            for f0 in [60.0, 300.0, 1_000.0] {
                let settings = [("low_freq", f0 as f32), ("low_gain", gain)];
                let got = gains(rate, &settings, &POINTS);
                let what = format!("{rate}: low shelf {db} dB at {f0}");
                close(&what, &got, |hz| low_shelf(hz, f0, db), 0.2);
            }
            for f0 in [1_500.0, 7_000.0, 14_000.0] {
                let settings = [("high_freq", f0 as f32), ("high_gain", gain)];
                let got = gains(rate, &settings, &POINTS);
                let what = format!("{rate}: high shelf {db} dB at {f0}");
                // The low shelf mirrored.
                close(&what, &got, |hz| low_shelf(f0 * f0 / hz, f0, db), 0.6);
            }
        }
        let got = gains(rate, &[("low_cut", 120.0)], &POINTS);
        let butterworth = |w: f64| -10.0 * (1.0 + w.powi(4)).log10();
        close("low cut", &got, |hz| butterworth(120.0 / hz), 0.05);
        let got = gains(rate, &[("high_cut", 9_000.0)], &POINTS);
        close("high cut", &got, |hz| butterworth(hz / 9_000.0), 0.8);
    }
}

#[test]
fn flat_is_the_very_same_sound() {
    let mut rng = kit::Rng::new(1);
    let mut noise: Vec<f32> = (0..9_600).map(|_| rng.bipolar()).collect();
    noise[100] = -0.0;
    noise[101] = 1e-40;
    let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    let mut eq = node(48_000.0, &[("low_freq", 300.0), ("mid1_q", 5.0)]);
    assert_eq!(bits(&run(&mut eq, &noise)), bits(&noise));
    // ... and is so again after everything has been moved and put back.
    let moved = [
        ("low_gain", 9.0),
        ("mid1_gain", -9.0),
        ("mid2_gain", 5.0),
        ("high_gain", 9.0),
        ("low_cut", 200.0),
        ("high_cut", 3_000.0),
        ("level", -3.0),
        ("low_cut_slope", 2.0),
        ("high_cut_slope", 1.0),
        ("low_q", 1.5),
        ("mid3_gain", 6.0),
        ("mid4_gain", -6.0),
    ];
    moved
        .iter()
        .for_each(|(key, value)| set(&mut eq, key, *value));
    assert_ne!(run(&mut eq, &noise), noise);
    for param in Equalizer::SPEC.params.iter().skip(1) {
        set(&mut eq, param.key, param.default as f32);
    }
    run(&mut eq, &vec![0.0; 24_000]);
    assert_eq!(bits(&run(&mut eq, &noise)), bits(&noise));
}

#[test]
fn a_cut_undoes_a_boost() {
    let boost = [("low_gain", 9.0), ("mid1_gain", 12.0), ("high_gain", 7.0)];
    let cut = boost.map(|(key, db): (&str, f32)| (key, -db));
    let mut rng = kit::Rng::new(2);
    let noise: Vec<f32> = (0..9_600).map(|_| 0.1 * rng.bipolar()).collect();
    let there = run(&mut node(44_100.0, &boost), &noise);
    let back = run(&mut node(44_100.0, &cut), &there);
    for (x, y) in noise.iter().zip(&back) {
        assert!((x - y).abs() < 1e-5, "{x} became {y}");
    }
}

#[test]
fn turning_a_knob_does_not_click() {
    // Every setting from one side to the other under a low tone, whose own
    // steps are small: what is above 2 kHz is what the change adds.
    let rate = 48_000.0;
    let tone = sine(110.0, rate, 0.5, 48_000);
    let cases = [
        ("low_gain", -12.0, 12.0),
        ("low_freq", 40.0, 800.0),
        ("mid1_gain", 12.0, -12.0),
        ("mid1_freq", 60.0, 5_000.0),
        ("mid1_q", 0.3, 8.0),
        ("high_gain", 0.0, 12.0),
        ("low_cut", 10.0, 300.0),
        ("low_cut", 300.0, 10.0),
        ("high_cut", 22_000.0, 1_000.0),
        ("high_cut", 1_000.0, 22_000.0),
        ("level", 6.0, -18.0),
        ("mid3_gain", -12.0, 12.0),
        ("mid4_freq", 60.0, 5_000.0),
        ("mid4_q", 0.3, 8.0),
        ("low_q", 0.3, 2.0),
        ("high_q", 2.0, 0.3),
        ("low_cut_slope", 0.0, 2.0),
        ("low_cut_slope", 2.0, 1.0),
        ("high_cut_slope", 1.0, 0.0),
        ("high_cut_slope", 0.0, 2.0),
    ];
    for (key, from, to) in cases {
        let mut eq = node(rate, &[("low_gain", 6.0), ("mid1_gain", 6.0)]);
        if key.ends_with("slope") {
            set(&mut eq, "low_cut", 90.0);
            set(&mut eq, "high_cut", 2_000.0);
        }
        if key.starts_with("mid4") {
            set(&mut eq, "mid4_gain", 9.0);
        }
        if key == "high_q" {
            set(&mut eq, "high_gain", 9.0);
        }
        set(&mut eq, key, from);
        run(&mut eq, &tone);
        set(&mut eq, key, to);
        let out = run(&mut eq, &tone);
        // Fourth differences: 0 for anything that bends smoothly.
        let rough = out
            .windows(5)
            .map(|w| (w[0] - 4.0 * w[1] + 6.0 * w[2] - 4.0 * w[3] + w[4]).abs())
            .fold(0.0f32, f32::max);
        // (The tone peaks at up to 2; a step 60 dB under that would be 1e-2.)
        assert!(rough < 2e-3, "{key} from {from} to {to}: {rough}");
    }
}

#[test]
fn the_lowest_band_is_as_clean_as_the_others() {
    // 30 Hz at 96 kHz, where a plain biquad in f32 hisses.
    let rate = 96_000.0;
    let settings = [("low_freq", 30.0), ("low_gain", 12.0), ("low_cut", 20.0)];
    let n = 96_000;
    let out = run(&mut node(rate, &settings), &sine(1_000.0, rate, 0.5, n));
    // Take the tone away: what is left is the filter's own noise.
    let half = &out[n / 2..];
    let (mut s, mut c) = (0.0, 0.0);
    let angle = |i: usize| TAU * 1_000.0 * i as f64 / rate as f64;
    for (i, y) in half.iter().enumerate() {
        s += *y as f64 * angle(i).sin() * 2.0 / half.len() as f64;
        c += *y as f64 * angle(i).cos() * 2.0 / half.len() as f64;
    }
    let rest = half.iter().enumerate().map(|(i, y)| {
        let tone = s * angle(i).sin() + c * angle(i).cos();
        (*y as f64 - tone).powi(2)
    });
    let db = 10.0 * (rest.sum::<f64>() / half.len() as f64 / (0.5 * (s * s + c * c))).log10();
    assert!(db < -115.0, "{db}");
}

/// What the curve on the screen is drawn from, with the settings by name.
fn drawn(rate: f32, settings: &[(&str, f32)], hz: &[f64]) -> Vec<f64> {
    let spec = Equalizer::SPEC;
    let mut values: Vec<f32> = spec.params.iter().map(|p| p.default as f32).collect();
    for (key, value) in settings {
        values[spec.param_index(key).expect(key)] = *value;
    }
    let hz: Vec<f32> = hz.iter().map(|hz| *hz as f32).collect();
    let db = crate::modules::response("equalizer", &values, rate, &hz).unwrap();
    db.iter().map(|db| *db as f64).collect()
}

/// The circuits' curves with a Q of their own.
fn shelf(hz: f64, f0: f64, db: f64, q: f64) -> f64 {
    let (a, w) = (10f64.powf(db / 40.0), hz / f0);
    let b2 = a * w * w / (q * q);
    let num = (a - w * w).powi(2) + b2;
    let den = (1.0 - a * w * w).powi(2) + b2;
    10.0 * (a * a * num / den).log10()
}

fn sixty_points() -> Vec<f64> {
    (0..60)
        .map(|i| 20.0 * 800f64.powf(i as f64 / 59.0))
        .collect()
}

#[test]
fn the_drawn_curve_is_the_one_that_is_heard() {
    let all = [
        ("low_cut", 60.0),
        ("low_cut_slope", 2.0),
        ("low_gain", 5.0),
        ("low_freq", 200.0),
        ("low_q", 1.6),
        ("mid1_gain", -7.0),
        ("mid3_gain", 9.0),
        ("mid3_q", 6.0),
        ("mid4_gain", -4.0),
        ("high_gain", 3.0),
        ("high_q", 0.4),
        ("high_cut", 12_000.0),
        ("high_cut_slope", 1.0),
        ("level", -2.0),
    ];
    for rate in RATES {
        for settings in [&all[..], &all[2..5], &all[..2], &all[11..13], &[]] {
            let heard = gains(rate, settings, &POINTS);
            let drawn = drawn(rate, settings, &POINTS);
            for ((hz, heard), drawn) in POINTS.iter().zip(heard).zip(drawn) {
                // (Sixty dB down the other bands' noise is in the measurement.)
                let off = (heard - drawn).abs();
                assert!(
                    off < 0.01 || (heard < -60.0 && off < 0.3),
                    "{rate} {hz} Hz: {heard:.3} dB, drawn {drawn:.3}"
                );
            }
        }
    }
    // One that is switched off is a straight line, and only a filter has a curve.
    let off = crate::modules::response("equalizer", &[0.0, 500.0], 48_000.0, &[100.0]);
    assert_eq!(off, Some(vec![0.0]));
    assert_eq!(
        crate::modules::response("amp", &[], 48_000.0, &[100.0]),
        None
    );
}

/// How far a digital band is from the circuit's over the whole range, at sixty points up
/// to 16 kHz. The low end is exact; what is left is the last octave under half of 44.1 kHz,
/// where a filter of the second order runs out of numbers to bend.
#[test]
fn the_new_bands_are_the_analogue_ones_too() {
    let hz = sixty_points();
    let far = |settings: &[(&str, f32)], want: &dyn Fn(f64) -> f64| {
        let got = drawn(44_100.0, settings, &hz);
        let off = hz.iter().zip(got).map(|(hz, got)| (got - want(*hz)).abs());
        off.fold(0.0, f64::max)
    };
    for db in [-18.0, -6.0, 6.0, 18.0] {
        for (f0, q, most) in [
            (40.0, 0.2, 0.05),
            (400.0, 12.0, 0.05),
            (1_000.0, 0.9, 0.05),
            (2_500.0, 0.9, 0.3),
            (5_000.0, 0.9, 0.6),
            (5_000.0, 0.2, 0.85),
            (12_000.0, 2.0, 0.9),
            (16_000.0, 12.0, 1.2),
        ] {
            for (freq, gain, width) in [
                ("mid3_freq", "mid3_gain", "mid3_q"),
                ("mid4_freq", "mid4_gain", "mid4_q"),
            ] {
                let settings = [(freq, f0 as f32), (gain, db as f32), (width, q as f32)];
                let off = far(&settings, &|hz| bell(hz, f0, db, q));
                assert!(off < most, "bell {db} dB at {f0}, Q {q}: {off} dB off");
            }
        }
        for (q, low, high) in [(0.3, 0.1, 0.55), (1.0, 0.1, 0.55), (2.0, 0.1, 1.9)] {
            for f0 in [40.0, 300.0, 1_000.0] {
                let settings = [("low_freq", f0), ("low_gain", db), ("low_q", q)];
                let off = far(&settings.map(|(k, v)| (k, v as f32)), &|hz| {
                    shelf(hz, f0, db, q)
                });
                assert!(off < low, "low shelf {db} dB at {f0}, Q {q}: {off} dB off");
            }
            for f0 in [1_000.0, 3_000.0, 7_000.0, 18_000.0] {
                let settings = [("high_freq", f0), ("high_gain", db), ("high_q", q)];
                let off = far(&settings.map(|(k, v)| (k, v as f32)), &|hz| {
                    shelf(f0 * f0 / hz, f0, db, q)
                });
                assert!(
                    off < high,
                    "high shelf {db} dB at {f0}, Q {q}: {off} dB off"
                );
            }
        }
    }
}

#[test]
fn a_cut_is_as_steep_as_it_says() {
    for rate in [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for (slope, down) in [(0.0, 12.3), (1.0, 24.1), (2.0, 48.2)] {
            let check = |cut: &str, key: &str, f0: f64, outside: f64| {
                let settings = [(cut, f0 as f32), (key, slope)];
                let at = [f0, f0 / 1.02, f0 * 1.02, outside];
                let [here, a, b, far] = drawn(rate, &settings, &at)[..] else {
                    unreachable!()
                };
                assert!(
                    (here + 3.01).abs() < 0.02,
                    "{rate} {cut} {f0} {slope}: {here} dB at the knob"
                );
                assert!(
                    (a + 3.01) * (b + 3.01) < 0.0,
                    "{rate} {cut} {f0}: -3 dB is not within 2 %"
                );
                assert!(
                    (far + down).abs() < 0.5,
                    "{rate} {cut} {f0} {slope}: {far} dB an octave on"
                );
            };
            for f0 in [15.0, 30.0, 80.0, 250.0, 1_000.0] {
                check("low_cut", "low_cut_slope", f0, f0 / 2.0);
            }
            for f0 in [1_000.0, 2_500.0, 5_000.0] {
                if f0 < 0.12 * rate as f64 {
                    check("high_cut", "high_cut_slope", f0, f0 * 2.0);
                }
            }
        }
    }
}
