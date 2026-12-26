//! What a tape and a digital echo do, without a song.

use super::*;
use crate::modules::lines::measure::*;

/// Everything open, nothing uneven: only the time and the feedback are left.
const PLAIN: [(&str, f32); 5] = [
    ("mix", 1.0),
    ("low_cut", 20.0),
    ("high_cut", OPEN),
    ("wow", 0.0),
    ("drive", 0.0),
];

fn with(more: &[(&'static str, f32)]) -> Vec<(&'static str, f32)> {
    PLAIN.iter().chain(more).copied().collect()
}

#[test]
fn a_digital_echo_repeats_sample_for_sample() {
    let rate = 48_000.0;
    // No echo falls on another: every one stands alone.
    let x = blip(rate, 700.0, 0.05, 1.0);
    let settings = with(&[("mode", 1.0), ("time", 100.0), ("feedback", 1.0)]);
    // The gentlest low cut would still take a little of the sound.
    let mut delay = build::<TapeDelay>(rate, &settings);
    delay.control();
    delay.coefs[0] = Ramp::default();
    delay.pos = 0;
    let [left, right] = run(&mut delay, &both(x.clone()));
    for round in 1..9 {
        let at = round * 4800;
        for i in 0..2400 {
            // What is as good as a denormal is flushed; the rest is the same.
            let y = left[at + i];
            let x = if x[i].abs() > 1e-15 { x[i] } else { 0.0 };
            assert!(y == x, "round {round}, {i}: {y:e} for {x:e}");
        }
    }
    assert_eq!(left, right);
}

#[test]
fn the_echoes_come_on_time_and_fade_by_the_feedback() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for mode in [0.0, 1.0] {
            let x = blip(rate, 2000.0, 0.02, 0.8);
            let settings = with(&[("mode", mode), ("time", 100.0), ("feedback", 0.5)]);
            let [y, _] = play::<TapeDelay>(rate, &settings, &both(x.clone()));
            let mut before = 1.0;
            for round in 1..6 {
                let start = (round as f32 * 0.1 * rate) as usize;
                let length = (0.02 * rate) as usize;
                // Where it fits best is where it is.
                let fit = |shift: i32| -> f64 {
                    let y = &y[(start as i32 + shift) as usize..][..length];
                    y.iter().zip(&x).map(|(y, x)| (y * x) as f64).sum()
                };
                let best = (-20..=20).max_by(|a, b| fit(*a).total_cmp(&fit(*b)));
                let late = best.expect("a place");
                assert!(
                    late.abs() <= 1,
                    "{rate}, mode {mode}, {round}: late by {late}"
                );
                let level = fit(late) / power(&x[..length]) / length as f64;
                let ratio = level / before;
                let want = if round == 1 { 1.0 } else { 0.5 };
                assert!(
                    (ratio / want - 1.0).abs() < 0.03,
                    "{rate}, mode {mode}, {round}: {ratio}"
                );
                before = level;
            }
        }
    }
}

/// Every round loses the same of its highs, at every sample rate.
#[test]
fn the_repeats_darken_at_the_same_pace_at_every_rate() {
    let darken = |rate: f32, hz: f64| {
        let settings = [
            ("mix", 1.0),
            ("mode", 1.0),
            ("time", 100.0),
            ("feedback", 0.9),
        ];
        let x = blip(rate, hz, 0.04, 0.7);
        let [y, _] = play::<TapeDelay>(rate, &settings, &both(x));
        let round = |k: f32| power(&y[(k * 0.1 * rate) as usize..][..(0.06 * rate) as usize]);
        db(round(5.0) / round(1.0)) / 4.0
    };
    // One pole each at 120 Hz and 6 kHz, and the feedback of 0.9.
    let want = |hz: f64| {
        let low = (120.0 / hz).powi(2);
        let high = (hz / 6000.0).powi(2);
        -db(1.0 + low) - db(1.0 + high) + db(0.81)
    };
    for hz in [200.0, 1000.0, 6000.0, 12_000.0] {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let got = darken(rate, hz);
            assert!(
                (got - want(hz)).abs() < 0.9,
                "{hz} Hz at {rate}: {got} dB a round for {}",
                want(hz)
            );
        }
    }
}

#[test]
fn above_1_it_swells_into_a_drone_that_is_bounded_and_has_no_dc() {
    let rate = 48_000.0;
    let mut x = noise(48_000 * 30, 3, 0.5);
    x[24_000..].fill(0.0);
    for (mode, loudest) in [(0.0, 1.2), (1.0, 2.6)] {
        for time in [20.0, 250.0] {
            let settings = [
                ("mix", 1.0),
                ("mode", mode),
                ("time", time),
                ("feedback", 1.1),
            ];
            let [y, _] = play::<TapeDelay>(rate, &settings, &both(x.clone()));
            assert!(peak(&y) < loudest, "mode {mode}, {time} ms: {}", peak(&y));
            let end = &y[y.len() - 96_000..];
            let level = power(end).sqrt();
            assert!(level > 0.1, "mode {mode}, {time} ms: {level}");
            let mean = end.iter().map(|x| *x as f64).sum::<f64>() / end.len() as f64;
            assert!(mean.abs() < 0.01 * level, "dc {mean}");
        }
    }
}

/// The loop must not make a sound out of its own rounding.
#[test]
fn silence_stays_silence_even_above_1() {
    let settings = with(&[("time", 1.0), ("feedback", 1.1)]);
    for mode in [0.0, 1.0] {
        let mut settings = settings.clone();
        settings.push(("mode", mode));
        let [y, _] = play::<TapeDelay>(48_000.0, &settings, &both(silent(96_000)));
        assert_eq!(peak(&y), 0.0);
    }
}

#[test]
fn a_new_time_on_tape_bends_the_pitch_and_lands_on_it() {
    let rate = 48_000.0;
    let x = sine(rate, 880.0, 4.0, 0.3);
    // Half the time: the tape runs at twice the speed until it is there.
    for (from, to, bent) in [(400.0, 200.0, 1200.0), (200.0, 400.0, -1200.0)] {
        let mut delay = build::<TapeDelay>(rate, &with(&[("time", from), ("feedback", 0.0)]));
        let first = run(&mut delay, &both(x[..96_000].to_vec()));
        set(&mut delay, "time", to);
        let [y, _] = run(&mut delay, &both(x[96_000..].to_vec()));
        let pitch = |at: f32| {
            let y = &y[(at * rate) as usize..][..3000];
            cents(tone(y, rate, 300.0, 2500.0), 880.0)
        };
        assert!((pitch(0.09) - bent).abs() < 30.0, "{}", pitch(0.09));
        assert!(pitch(1.5).abs() < 0.5, "{}", pitch(1.5));
        // No step anywhere: a bent sine has nothing far above it.
        let before = peak(&band(&first[0], rate, 5000.0, 20_000.0)[48_000..90_000]);
        let click = peak(&band(&y, rate, 5000.0, 20_000.0)[1000..90_000]);
        assert!(click < before + 0.002, "{click} for {before}");
    }
}

#[test]
fn no_setting_clicks() {
    let rate = 48_000.0;
    let x = sine(rate, 220.0, 3.0, 0.5);
    let changes = [
        ("time", 500.0),
        ("time", 100.0),
        ("right_time", 0.6),
        ("feedback", 1.0),
        ("ping_pong", 1.0),
        ("wow", 1.0),
        ("low_cut", 600.0),
        ("high_cut", 1500.0),
        ("mix", 0.0),
        ("mode", 1.0),
        ("mode", 0.0),
    ];
    for mode in [0.0, 1.0] {
        for (key, value) in changes {
            let settings = [
                ("mode", mode),
                ("time", 300.0),
                ("mix", 0.7),
                ("drive", 0.0),
                ("feedback", 0.4),
            ];
            let mut delay = build::<TapeDelay>(rate, &settings);
            run(&mut delay, &both(x[..96_000].to_vec()));
            set(&mut delay, key, value);
            let [y, _] = run(&mut delay, &both(x[96_000..].to_vec()));
            let click = peak(&band(&y, rate, 4000.0, 20_000.0)[1000..40_000]);
            assert!(click < 0.004, "mode {mode}, {key} {value}: {click}");
        }
    }
}

#[test]
fn ping_pong_goes_from_side_to_side() {
    let rate = 48_000.0;
    let settings = with(&[
        ("mode", 1.0),
        ("time", 100.0),
        ("feedback", 0.7),
        ("ping_pong", 1.0),
    ]);
    let [l, r] = play::<TapeDelay>(rate, &settings, &both(blip(rate, 1000.0, 0.03, 1.0)));
    for round in 1..8 {
        let at = round * 4800;
        let [l, r] = [&l, &r].map(|x| peak(&x[at..at + 1500]));
        let (loud, quiet) = if round % 2 == 1 { (l, r) } else { (r, l) };
        let want = 0.5 * 0.7f32.powi(round as i32 - 1);
        assert!(
            (loud / want - 1.0).abs() < 0.05,
            "round {round}: {loud} for {want}"
        );
        assert!(quiet < 0.001, "round {round}: {quiet}");
    }
}

/// The wavering is a machine's: some cents, around the pitch.
#[test]
fn wow_wavers_around_the_pitch() {
    let rate = 48_000.0;
    let x = sine(rate, 1000.0, 14.0, 0.3);
    for (wow, low, high) in [(0.25, 0.8, 4.0), (1.0, 5.0, 14.0)] {
        let mut settings = with(&[("feedback", 0.0)]);
        settings.push(("wow", wow));
        let [y, _] = play::<TapeDelay>(rate, &settings, &both(x.clone()));
        let pitch = y[48_000..].chunks_exact(4096);
        let pitch: Vec<f64> = pitch
            .map(|y| cents(tone(y, rate, 900.0, 1100.0), 1000.0))
            .collect();
        let mean = pitch.iter().sum::<f64>() / pitch.len() as f64;
        let spread = pitch.iter().map(|p| (p - mean).powi(2)).sum::<f64>();
        let spread = (spread / pitch.len() as f64).sqrt();
        assert!(mean.abs() < 0.3 * spread + 0.2, "mean {mean} cents");
        assert!((low..high).contains(&spread), "wow {wow}: {spread} cents");
    }
}

#[test]
fn the_saturation_is_warm_and_does_not_fold() {
    let rate = 48_000.0;
    let hz = 3100.0;
    let mut settings = with(&[("time", 50.0), ("feedback", 0.0)]);
    settings.push(("drive", 18.0));
    let [y, _] = play::<TapeDelay>(rate, &settings, &both(sine(rate, hz, 1.5, 0.5)));
    let y = spectrum(&y[24_000..], rate);
    let all = between(&y, 20.0, 24_000.0);
    let part = |k: f64| between(&y, k * hz - 20.0, k * hz + 20.0) / all;
    // Odd overtones only, and well there.
    assert!((-20.0..-9.0).contains(&db(part(3.0))), "{}", db(part(3.0)));
    assert!(db(part(2.0)) < -90.0, "{}", db(part(2.0)));
    let own: f64 = (1..8).map(|k| part(k as f64)).sum();
    assert!(db((1.0 - own).max(0.0)) < -80.0, "{}", db(1.0 - own));
}

#[test]
fn a_reset_is_a_fresh_start() {
    for mode in [0.0, 1.0] {
        resets::<TapeDelay>(
            &[("time", 80.0)],
            &[("time", 90.0), ("mode", mode), ("wow", 1.0)],
        );
    }
}

#[test]
fn dry_is_untouched_and_a_tail_falls_asleep() {
    let rate = 48_000.0;
    let x = noise(48_000, 5, 0.5);
    let [y, _] = play::<TapeDelay>(rate, &[("mix", 0.0)], &both(x.clone()));
    assert_eq!(x, y);
    let mut delay = build::<TapeDelay>(rate, &[("mix", 1.0), ("feedback", 0.5)]);
    run(&mut delay, &both(x.clone()));
    run(&mut delay, &both(silent(48_000 * 16)));
    assert!(delay.silence as f32 > 2.1 * rate);
    // And wakes up.
    let [y, _] = run(&mut delay, &both(x));
    assert!(power(&y) > 0.01);
}
