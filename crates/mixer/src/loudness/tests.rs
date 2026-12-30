//! The test signals of EBU Tech 3341 and Tech 3342 (November 2023), made here from their
//! description. Left out: case 6 (five channels), and the cases that are recordings (7 and
//! 8 of Tech 3341, 5 and 6 of Tech 3342).

use std::f64::consts::TAU;

use super::*;

/// The uneven blocks a sound comes in.
const BLOCKS: [usize; 5] = [128, 97, 128, 31, 3];

/// A sine of `hz` on both sides in steps of (seconds, dBFS), the phase going through.
fn steps(hz: f64, rate: f64, steps: &[(f64, f64)]) -> Vec<f32> {
    let mut out = Vec::new();
    let mut end = 0.0;
    for (seconds, level) in steps {
        end += seconds;
        while (out.len() as f64) < (end * rate).round() {
            let phase = hz / rate * out.len() as f64;
            out.push((gain(*level) * (TAU * phase).sin()) as f32);
        }
    }
    out
}

/// Feeds the live path, and gives `each` the figures after every hop.
fn play(sound: &[f32], rate: f64, mut each: impl FnMut(&LoudnessMeter)) {
    let mut sums = HopSums::new(rate as f32);
    let mut meter = LoudnessMeter::new();
    let mut at = 0;
    for size in BLOCKS.into_iter().cycle() {
        if at >= sound.len() {
            return;
        }
        let block = &sound[at..(at + size).min(sound.len())];
        sums.run(block, block, |hop| {
            // As it crosses from one thread to another.
            meter.take(&Hop::from_array(hop.to_array()));
            each(&meter);
        });
        at += size;
    }
}

fn table_of(sound: &[f32], rate: f64) -> LoudnessTable {
    let mut table = LoudnessTable::new(rate as f32);
    for block in sound.chunks(4_096) {
        table.run(block, block);
    }
    table
}

#[track_caller]
fn near(what: &str, got: f32, wanted: f64, within: f64) {
    println!("{what}: {:+.3}", got as f64 - wanted);
    assert!(
        (got as f64 - wanted).abs() <= within,
        "{what}: {got} is not {wanted} within {within}"
    );
}

const RATES: [f64; 3] = [44_100.0, 48_000.0, 96_000.0];

#[test]
fn the_filters_are_the_standards_at_48_khz() {
    let filters = Weighting::new(48_000.0);
    let [shelf, high_pass] = &filters.stages;
    let near = |got: f64, wanted: f64| {
        assert!((got - wanted).abs() < 1e-11, "{got} is not {wanted}");
    };
    let b = [1.53512485958697, -2.69169618940638, 1.19839281085285];
    for (got, wanted) in shelf.b.iter().zip(b) {
        near(*got, wanted);
    }
    near(shelf.a[0], -1.69065929318241);
    near(shelf.a[1], 0.73248077421585);
    for (got, wanted) in high_pass.b.iter().zip([1.0, -2.0, 1.0]) {
        near(*got, wanted);
    }
    near(high_pass.a[0], -1.99004745483398);
    near(high_pass.a[1], 0.99007225036621);
}

/// The gain in dB at `hz`.
fn response(filters: &Weighting, hz: f64, rate: f64) -> f64 {
    let w = TAU * hz / rate;
    // The power of a polynomial in 1/z on the unit circle.
    let power = |p: [f64; 3]| {
        let re = p[0] + p[1] * w.cos() + p[2] * (2.0 * w).cos();
        let im = p[1] * w.sin() + p[2] * (2.0 * w).sin();
        re * re + im * im
    };
    let of = |s: &Biquad| power(s.b) / power([1.0, s.a[0], s.a[1]]);
    10.0 * filters.stages.iter().map(of).product::<f64>().log10()
}

#[test]
fn the_filters_answer_alike_at_every_rate() {
    let standard = Weighting::new(48_000.0);
    for (rate, within) in [
        (22_050.0, 0.04),
        (32_000.0, 0.02),
        (44_100.0, 0.01),
        (88_200.0, 0.01),
        (96_000.0, 0.01),
        (192_000.0, 0.01),
    ] {
        let filters = Weighting::new(rate);
        let mut hz: f64 = 20.0;
        while hz < 20_000f64.min(0.45 * rate) {
            let off = response(&filters, hz, rate) - response(&standard, hz, 48_000.0);
            assert!(off.abs() < within, "{hz:.0} Hz at {rate}: {off:.4} dB");
            hz *= 1.1;
        }
    }
}

#[test]
fn a_tone_reads_what_the_standard_says() {
    // BS.1770-5: 997 Hz at full scale on one side is -3.01.
    let sine = steps(997.0, 48_000.0, &[(3.0, 0.0)]);
    let silence = vec![0.0; sine.len()];
    let mut one_side = LoudnessTable::new(48_000.0);
    one_side.run(&sine, &silence);
    near("one side", one_side.measured().lufs, -3.01, 0.01);
    // Tech 3341, 2.9: 1 kHz at -18 dBFS on both sides is -18.
    let both = table_of(&steps(1_000.0, 48_000.0, &[(3.0, -18.0)]), 48_000.0);
    near("both sides", both.measured().lufs, -18.0, 0.05);
}

/// Cases 1 to 5: the integrated loudness of tones, with parts the gates leave out.
#[test]
fn ebu_3341_1_to_5() {
    let cases: [(u8, &[(f64, f64)], f64); 5] = [
        (1, &[(20.0, -23.0)], -23.0),
        (2, &[(20.0, -33.0)], -33.0),
        (3, &[(10.0, -36.0), (60.0, -23.0), (10.0, -36.0)], -23.0),
        (
            4,
            &[
                (10.0, -72.0),
                (10.0, -36.0),
                (60.0, -23.0),
                (10.0, -36.0),
                (10.0, -72.0),
            ],
            -23.0,
        ),
        (5, &[(20.0, -26.0), (20.1, -20.0), (20.0, -26.0)], -23.0),
    ];
    for (case, parts, wanted) in cases {
        // (One rate for the long ones; the short ones at all.)
        let rates = if case <= 2 { &RATES[..] } else { &RATES[1..2] };
        for rate in rates {
            let sound = steps(1_000.0, *rate, parts);
            let mut last = MasterMeter::default();
            play(&sound, *rate, |meter| last = meter.read());
            near(&format!("case {case}"), last.integrated, wanted, 0.1);
            let measured = table_of(&sound, *rate).measured();
            near(&format!("case {case}, table"), measured.lufs, wanted, 0.1);
            assert!((measured.lufs - last.integrated).abs() < 0.03);
            if case <= 2 {
                near("momentary", last.momentary, wanted, 0.1);
                near("short", last.short, wanted, 0.1);
            }
        }
    }
}

/// Cases 9 and 12: a level that goes up and down inside the window reads the same all the
/// time.
#[test]
fn ebu_3341_9_and_12() {
    for rate in RATES {
        let sound = steps(1_000.0, rate, &[(1.34, -20.0), (1.66, -30.0)].repeat(5));
        let (mut hops, mut off) = (0, 0.0f32);
        play(&sound, rate, |meter| {
            hops += 1;
            if hops >= 300 {
                off = off.max((meter.read().short + 23.0).abs());
            }
        });
        near("case 9", off, 0.0, 0.1);
        let sound = steps(1_000.0, rate, &[(0.18, -20.0), (0.22, -30.0)].repeat(25));
        let (mut hops, mut off) = (0, 0.0f32);
        play(&sound, rate, |meter| {
            hops += 1;
            if hops >= 40 {
                off = off.max((meter.read().momentary + 23.0).abs());
            }
        });
        near("case 12", off, 0.0, 0.1);
    }
}

/// Cases 10 and 13, 11 and 14: one tone as long as the window, wherever it starts. The
/// first pair is twenty files, the second one sound with twenty tones of rising level.
#[test]
fn ebu_3341_10_11_13_14() {
    let rate = 48_000.0;
    for i in 0..20 {
        // Case 10: 3 s, i times 0.15 s after the start.
        let from = i as f64 * 0.15;
        let sound = steps(
            1_000.0,
            rate,
            &[(from, -200.0), (3.0, -23.0), (1.0, -200.0)],
        );
        let mut most = f32::MIN;
        play(&sound, rate, |meter| most = most.max(meter.read().short));
        near(&format!("case 10, {i}"), most, -23.0, 0.1);
        // Case 13: 0.4 s, i times 0.02 s after the start.
        let from = i as f64 * 0.02;
        let sound = steps(
            1_000.0,
            rate,
            &[(from, -200.0), (0.4, -23.0), (1.0, -200.0)],
        );
        let mut most = f32::MIN;
        play(&sound, rate, |meter| {
            most = most.max(meter.read().momentary);
        });
        near(&format!("case 13, {i}"), most, -23.0, 0.1);
    }
    // The worst place for a tone is half a hop off.
    let sound = steps(
        1_000.0,
        rate,
        &[(0.205, -200.0), (0.4, -23.0), (1.0, -200.0)],
    );
    let mut most = f32::MIN;
    play(&sound, rate, |meter| {
        most = most.max(meter.read().momentary);
    });
    near("half a hop off", most, -23.0, 0.1);

    for (case, window, offset) in [(11, 3.0, 0.15), (14, 0.4, 0.02)] {
        let mut parts = Vec::new();
        let mut ends = Vec::new();
        let mut end = 0.0;
        for i in 0..20 {
            let from = i as f64 * offset;
            let rest = 1.0f64.min(window) + offset * 20.0 - from;
            parts.extend([(from, -200.0), (window, -38.0 + i as f64), (rest, -200.0)]);
            end += from + window + rest;
            ends.push(end);
        }
        let sound = steps(1_000.0, rate, &parts);
        let (mut hops, mut tone, mut most) = (0, 0, f32::MIN);
        play(&sound, rate, |meter| {
            let read = meter.read();
            most = most.max(if case == 11 {
                read.short
            } else {
                read.momentary
            });
            hops += 1;
            if hops as f64 / 100.0 >= ends[tone] - 1e-6 && tone < 19 {
                // Each tone is 1 dB over the last, so the highest so far is its own.
                near(
                    &format!("case {case}, {tone}"),
                    most,
                    -38.0 + tone as f64,
                    0.1,
                );
                tone += 1;
            }
        });
        near(&format!("case {case}, 19"), most, -19.0, 0.1);
        assert_eq!(tone, 19);
    }
}

/// Cases 15 to 19: tones whose samples never fall on their peaks.
#[test]
fn ebu_3341_15_to_19() {
    for (case, part, degrees, level, wanted) in [
        (15, 4.0, 0.0, 0.5, -6.0),
        (16, 4.0, 45.0, 0.5, -6.0),
        (17, 6.0, 60.0, 0.5, -6.0),
        (18, 8.0, 67.5, 0.5, -6.0),
        (19, 4.0, 45.0, 1.41, 3.0),
    ] {
        let x: Vec<f32> = (0..48_000)
            .map(|i| {
                // (The tone fades in, or its first sample is a step.)
                let fade = (i as f64 / 480.0).min(1.0);
                (level * fade * (TAU * (i as f64 / part + degrees / 360.0)).sin()) as f32
            })
            .collect();
        true_peak_is(case, &x, wanted);
    }
}

#[track_caller]
fn true_peak_is(case: u8, x: &[f32], wanted: f64) {
    let table = table_of(x, 48_000.0).measured().true_peak as f64;
    let mut live = 0.0;
    play(x, 48_000.0, |meter| live = meter.read().true_peak as f64);
    for got in [table, live] {
        let off = got - wanted;
        assert!((-0.4..=0.2).contains(&off), "case {case}: {got:.2} dBTP");
    }
    println!("case {case}: {:+.2} dB", table - wanted);
}

/// Cases 20 to 23: one louder cycle in a quiet tone, made at four times the rate and brought
/// down with its samples 0 to 3 places off its peak.
#[test]
fn ebu_3341_20_to_23() {
    // Eight cycles of a sixth of the rate at -6 dBFS around one of a quarter at 0.
    let mut high = Vec::new();
    let mut phase = 0.0f64;
    for i in 0..4 * 4_800 {
        let middle = 4 * 2_400;
        let inside = (middle..middle + 16).contains(&i);
        let level = if inside { 1.0 } else { 0.5 };
        // (In from nothing, out to nothing.)
        let edge = (i.min(4 * 4_800 - i) as f64 / 1_920.0).min(1.0);
        if i == middle {
            phase = 0.0;
        }
        high.push(level * edge * (TAU * phase).sin());
        phase += if inside { 1.0 / 16.0 } else { 1.0 / 24.0 };
    }
    // Down to 48 kHz through a long filter, flat to 20 kHz.
    let taps: Vec<f64> = (-256..=256)
        .map(|k| {
            let x = k as f64 / 4.0;
            let sinc = if k == 0 {
                1.0
            } else {
                (0.96 * TAU / 2.0 * x).sin() / (0.96 * TAU / 2.0 * x)
            };
            0.96 / 4.0 * sinc * (0.5 + 0.5 * (TAU / 2.0 * k as f64 / 257.0).cos())
        })
        .collect();
    for offset in 0..4 {
        let x: Vec<f32> = (0..4_800)
            .map(|i| {
                let centre = (4 * i + offset) as i64;
                let at = |k: usize| high.get((centre + k as i64 - 256) as usize).unwrap_or(&0.0);
                (0..taps.len()).map(|k| taps[k] * at(k)).sum::<f64>() as f32
            })
            .collect();
        true_peak_is(20 + offset as u8, &x, 0.0);
    }
}

/// Tech 3342, cases 1 to 4: the loudness range of tones.
#[test]
fn ebu_3342_1_to_4() {
    let cases: [(&[f64], f64); 4] = [
        (&[-20.0, -30.0], 10.0),
        (&[-20.0, -15.0], 5.0),
        (&[-40.0, -20.0], 20.0),
        (&[-50.0, -35.0, -20.0, -35.0, -50.0], 15.0),
    ];
    for (case, (levels, wanted)) in cases.into_iter().enumerate() {
        let parts: Vec<(f64, f64)> = levels.iter().map(|level| (20.0, *level)).collect();
        let sound = steps(1_000.0, 48_000.0, &parts);
        let mut range = None;
        let mut shown = f32::NAN;
        play(&sound, 48_000.0, |meter| {
            range = meter.range();
            shown = meter.read().range;
        });
        let range = range.expect("a range") as f32;
        near(&format!("3342 case {}", case + 1), range, wanted, 1.0);
        // Under a minute it is not shown.
        assert_eq!(shown.is_nan(), sound.len() < 60 * 48_000);
        if sound.len() >= 60 * 48_000 {
            near("shown", shown, range as f64, 1e-6);
            let table = table_of(&sound, 48_000.0).measured().range;
            near("table", table, range as f64, 0.05);
        }
    }
}

#[test]
fn the_sides_against_each_other() {
    let rate = 48_000.0;
    let one = steps(440.0, rate, &[(1.0, -12.0)]);
    let other: Vec<f32> = one.iter().map(|x| -0.5 * x).collect();
    let quarter: Vec<f32> = (0..one.len())
        .map(|i| (0.25 * (TAU * 440.0 / rate * i as f64).cos()) as f32)
        .collect();
    let correlation = |left: &[f32], right: &[f32]| {
        let mut sums = HopSums::new(rate as f32);
        let mut meter = LoudnessMeter::new();
        sums.run(left, right, |hop| meter.take(&hop));
        meter.read().correlation
    };
    near("alike", correlation(&one, &one), 1.0, 1e-4);
    near("against", correlation(&one, &other), -1.0, 1e-4);
    near("a quarter apart", correlation(&one, &quarter), 0.0, 1e-2);
    assert!(correlation(&one, &vec![0.0; one.len()]).is_nan());
}

#[test]
fn the_hops_do_not_depend_on_the_blocks_and_keep_time() {
    for rate in [22_050.0, 44_100.0, 48_000.0, 192_000.0] {
        let sound = steps(330.0, rate, &[(0.5, -10.0), (0.505, -30.0)]);
        let hops = |blocks: &[usize]| {
            let mut sums = HopSums::everywhere(rate as f32);
            let (mut hops, mut at) = (Vec::new(), 0);
            for size in blocks.iter().cycle() {
                if at >= sound.len() {
                    break;
                }
                let block = &sound[at..(at + size).min(sound.len())];
                sums.run(block, block, |hop| hops.push(hop));
                at += size;
            }
            hops
        };
        let whole = hops(&[sound.len()]);
        assert_eq!(whole.len(), 100, "at {rate}");
        for (a, b) in whole.iter().zip(hops(&BLOCKS)) {
            for (a, b) in a.to_array().into_iter().zip(b.to_array()) {
                assert!((a - b).abs() <= 1e-5 * a.abs().max(1e-6), "{a} {b}");
            }
        }
    }
}

#[test]
fn silence_and_garbage_have_no_figures_and_leave_none() {
    let mut meter = LoudnessMeter::new();
    let mut sums = HopSums::new(48_000.0);
    sums.run(&[0.0; 48_000], &[0.0; 48_000], |hop| meter.take(&hop));
    let read = meter.read();
    for figure in [
        read.true_peak,
        read.momentary,
        read.short,
        read.integrated,
        read.range,
        read.correlation,
    ] {
        assert!(figure.is_nan(), "{read:?}");
    }
    sums.run(&[f32::NAN; 600], &[f32::INFINITY; 600], |hop| {
        assert_eq!(hop, Hop::default());
    });
    // After it the figures are those of the sound that follows.
    let sound = steps(1_000.0, 48_000.0, &[(3.0, -18.0)]);
    sums.run(&sound[..960], &sound[..960], |_| ());
    sums.run(&sound[960..], &sound[960..], |hop| {
        meter.take(&hop);
    });
    near("after it", meter.read().momentary, -18.0, 0.05);

    let empty = LoudnessTable::new(48_000.0);
    assert!(empty.measured().lufs.is_nan());
    let solved = empty.solve(&Target::default());
    assert!(solved.gain_db == 0.0 && solved.lufs.is_nan() && !solved.limited);
    assert_eq!(empty.input_db(), 0.0);
    assert_eq!(empty.line(0.0, &Target::default(), 3).0, [-70.0; 3]);
}

/// A song of 70 s: strokes that die away, louder in the middle.
fn strokes() -> Vec<f32> {
    let rate = 48_000.0;
    (0..70 * 48_000)
        .map(|i| {
            let t = i as f64 / rate;
            let level = if (20.0..50.0).contains(&t) { 0.4 } else { 0.15 };
            let since = t % 0.25;
            (level * (-since * 12.0).exp() * (TAU * 200.0 * t).sin()) as f32
        })
        .collect()
}

#[test]
fn the_gain_is_found_and_stops_at_the_most_the_limiter_may_take() {
    let table = table_of(&strokes(), 48_000.0);
    let mix = table.measured();
    // Without limiting the gain is the difference.
    let quiet = Target {
        target_lufs: mix.lufs + 2.0,
        ceiling_db: 0.0,
        ..Target::default()
    };
    let solved = table.solve(&quiet);
    near("gain", solved.gain_db, 2.0, 0.002);
    near("loudness", solved.lufs, quiet.target_lufs as f64, 0.002);
    near("peak", solved.true_peak, mix.true_peak as f64 + 2.0, 0.01);
    near("range", solved.range, mix.range as f64, 0.01);
    assert_eq!((solved.limited, solved.reduction_db), (false, 0.0));

    // A little louder than the peaks allow: reached, under the ceiling.
    let louder = Target {
        target_lufs: mix.lufs - mix.true_peak - 1.0 + 2.0,
        ..Target::default()
    };
    let solved = table.solve(&louder);
    near("loudness", solved.lufs, louder.target_lufs as f64, 0.002);
    assert!(solved.true_peak <= -1.0 + 1e-4 && !solved.limited);
    assert!((1.0..6.0).contains(&solved.reduction_db), "{solved:?}");
    assert_eq!(table.played(solved.gain_db, &louder), solved);

    // Far too loud: as far as the limiter may go, and the figure says so.
    let crushed = Target {
        target_lufs: -6.0,
        most_db: 4.0,
        ..Target::default()
    };
    let solved = table.solve(&crushed);
    near("reduction", solved.reduction_db, 4.0, 0.01);
    assert!(solved.limited && solved.lufs < -7.0, "{solved:?}");

    let (short, work) = table.line(solved.gain_db, &crushed, 70);
    assert_eq!((short.len(), work.len()), (70, 70));
    assert!(short[30] > short[10] + 3.0 && work[30] > work[10] + 2.0);
    near("the most", work[30], 4.0, 0.5);
    near("input", table.input_db(), -18.0 - mix.lufs as f64, 1e-4);
}
