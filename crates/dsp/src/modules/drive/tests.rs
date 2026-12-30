use super::super::shaper::probe::{corner, db, level_at, peak, rms, sine, Take, RATE};
use super::*;
use crate::traits::PortId;

const NAMES: [&str; 3] = ["Tape", "Tube", "Clip"];

fn play(rate: f32, set: &[(&str, f32)], turn: &[(usize, &str, f32)], x: &[f32]) -> Vec<f32> {
    let take = Take {
        module: "drive",
        rate,
        set,
        turn,
        inputs: &[(PortId::AudioInput0, x), (PortId::AudioInput1, x)],
    };
    let [left, right] = take.play();
    assert_eq!(left, right);
    left
}

/// The RMS of a sine that peaks at -8 dBFS, where a chain brings the peaks of a track.
fn nominal() -> f32 {
    0.398_107_17 * std::f32::consts::FRAC_1_SQRT_2
}

/// What of a sine at `hz` comes back at frequencies that are not its harmonics, against the
/// loudest thing in the sound, in dB: the worst line under 20 kHz, and the worst of all.
fn folded(rate: f32, set: &[(&str, f32)], hz: f32) -> [f32; 2] {
    const FRAMES: usize = 1 << 13;
    let cycles = (hz / rate * FRAMES as f32) as usize | 1;
    let turn = cycles as f64 / FRAMES as f64;
    let y = play(rate, set, &[], &sine(turn, nominal(), 3 * FRAMES));
    let y = &y[2 * FRAMES..];
    let mut lines = vec![0.0f64; FRAMES / 2];
    for (k, line) in lines.iter_mut().enumerate() {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in y.iter().enumerate() {
            let turn = std::f64::consts::TAU * ((k * i) % FRAMES) as f64 / FRAMES as f64;
            re += *v as f64 * turn.cos();
            im += *v as f64 * turn.sin();
        }
        *line = (re * re + im * im).sqrt();
    }
    let loudest = lines.iter().fold(0.0f64, |m, l| m.max(*l));
    let off = |up_to: f32| {
        let last = (up_to / rate * FRAMES as f32) as usize;
        let lines = lines.iter().enumerate().take(last);
        let off = lines.filter(|(k, _)| *k > 0 && k % cycles != 0);
        db((off.fold(0.0f64, |m, (_, l)| m.max(*l)) / loudest) as f32)
    };
    [off(20_000.0f32.min(0.5 * rate)), off(0.5 * rate)]
}

/// A bright sound driven hard. The curve makes harmonics that lie over half the rate: those the
/// half-band filter has room to take out are gone. Between 20 kHz and half the rate its edge is
/// too wide for it (the fifth harmonic of 5 kHz comes back at 23 kHz, 25 to 30 dB down), and at
/// 44.1 kHz that edge reaches down to 19 kHz.
#[test]
fn what_folds_back_stays_under_the_sound() {
    for (kind, drive, hz, rate, most) in [
        (0, 9.0, 1_244.0, 48_000.0, -100.0),
        (1, 9.0, 1_244.0, 48_000.0, -100.0),
        (2, 9.0, 1_244.0, 48_000.0, -80.0),
        (0, 20.0, 5_000.0, 48_000.0, -60.0),
        (1, 20.0, 5_000.0, 48_000.0, -60.0),
        (2, 20.0, 5_000.0, 48_000.0, -55.0),
        (0, 20.0, 5_000.0, 44_100.0, -45.0),
        (1, 20.0, 5_000.0, 44_100.0, -44.0),
        (2, 20.0, 5_000.0, 44_100.0, -40.0),
        (0, 20.0, 5_000.0, 96_000.0, -90.0),
        (1, 20.0, 5_000.0, 96_000.0, -90.0),
        (2, 20.0, 5_000.0, 96_000.0, -75.0),
    ] {
        let set = [("kind", kind as f32), ("drive", drive)];
        let [heard, all] = folded(rate, &set, hz);
        let name = NAMES[kind];
        assert!(heard < most, "{name} {drive} dB, {hz} at {rate}: {heard}");
        assert!(all < -23.0, "{name} {drive} dB, {hz} at {rate}: {all}");
    }
}

#[test]
fn the_level_stays_whatever_the_drive() {
    for (kind, name) in NAMES.iter().enumerate() {
        for drive in [0.0, 4.5, 9.0, 20.0, 30.0] {
            for hz in [110.0, 440.0] {
                let set = [("kind", kind as f32), ("drive", drive)];
                let rest = MEASURE * std::f32::consts::FRAC_1_SQRT_2;
                let x = sine((hz / RATE) as f64, rest, 28_800);
                let y = play(RATE, &set, &[], &x);
                let level = db(rms(&y[9_600..]) / rest);
                assert!(level.abs() < 0.2, "{name} {drive} dB, {hz} Hz: {level} dB");
                assert!(peak(&y) < 0.35, "{name} {drive} dB: a peak of {}", peak(&y));
            }
        }
    }
}

#[test]
fn a_quiet_sound_keeps_its_treble() {
    for rate in [44_100.0f32, 48_000.0, 96_000.0] {
        for (kind, name) in NAMES.iter().enumerate() {
            let level = |hz: f32| {
                let turn = (hz / rate) as f64;
                let set = [("kind", kind as f32), ("drive", 0.0)];
                let y = play(rate, &set, &[], &sine(turn, 0.003, 19_200));
                db(level_at(&y[9_600..], turn) / 0.003)
            };
            let middle = level(1_000.0);
            for hz in [50.0, 5_000.0, 10_000.0, 15_000.0] {
                let off = level(hz) - middle;
                assert!(off.abs() < 0.25, "{name} at {rate}, {hz} Hz: {off} dB");
            }
        }
    }
}

#[test]
fn the_tube_has_even_harmonics_and_no_offset() {
    let turn = 100.0 / RATE as f64;
    let x = sine(turn, nominal(), 2 * RATE as usize);
    let second = |kind: f32| {
        let y = play(RATE, &[("kind", kind)], &[], &x);
        let late = &y[RATE as usize..];
        let offset = late.iter().map(|y| *y as f64).sum::<f64>() / late.len() as f64;
        assert!(
            db(offset.abs() as f32) < -60.0,
            "{kind}: an offset of {offset}"
        );
        db(level_at(late, 2.0 * turn) / nominal())
    };
    assert!(second(0.0) < -80.0 && second(2.0) < -80.0);
    assert!(second(1.0) > -30.0, "{} dB", second(1.0));
}

#[test]
fn the_dry_sound_is_the_input_a_little_later() {
    let mut rng = kit::Rng::new(3);
    let x: Vec<f32> = (0..9_600).map(|_| 0.5 * rng.bipolar()).collect();
    let y = play(RATE, &[("mix", 0.0), ("drive", 20.0)], &[], &x);
    assert_eq!(y[LATENCY..], x[..x.len() - LATENCY]);
    // The driven sound comes at the same time: they add up without a hole.
    for hz in [1_000.0, 6_000.0, 12_000.0] {
        let turn = (hz / RATE) as f64;
        let x = sine(turn, 0.003, 9_600);
        let both = play(
            RATE,
            &[("kind", 2.0), ("drive", 0.0), ("mix", 0.5)],
            &[],
            &x,
        );
        let level = db(level_at(&both[4_800..], turn) / 0.003);
        assert!(level.abs() < 0.15, "{hz} Hz: {level} dB");
    }
}

#[test]
fn turning_anything_makes_no_click() {
    let x = sine(110.0 / RATE as f64, 0.3, 19_200);
    // (Not where the sine goes through nothing: a step would not be seen.)
    for (key, value) in [
        ("kind", 1.0),
        ("kind", 2.0),
        ("drive", 30.0),
        ("drive", 0.0),
        ("tone", 1_000.0),
        ("mix", 0.0),
        ("level", -18.0),
    ] {
        let turned = corner(&play(RATE, &[], &[(9_700, key, value)], &x)[8_000..12_800]);
        // As sharp as the sound is by itself then. (The small number: where a smoothed setting
        // sets off, its slope jumps. A step 60 dB under the tone would be 1.3e-3.)
        let after = corner(&play(RATE, &[(key, value)], &[], &x)[8_000..12_800]);
        assert!(
            turned < 1.5 * after + 1e-3,
            "{key} {value}: {turned} {after}"
        );
    }
}
