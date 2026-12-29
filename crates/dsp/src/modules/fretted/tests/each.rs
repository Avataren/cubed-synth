//! Each fret under the string, for one round of hits.

use super::*;

/// A bass whose string is torn off the frets, and one that a thumb slaps.
const TORN: [(usize, f32); 14] = [
    (LOW, 28.0),
    (POSITION, 0.105),
    (HARDNESS, 0.826),
    (PICKUP, 0.138),
    (TONE, 1_812.0),
    (PEAK, 0.131),
    (DAMPING, 0.28),
    (DECAY, 7.5),
    (STIFFNESS, 0.337),
    (VELOCITY, 0.93),
    (ACTION, 0.087),
    (CLATTER, 0.048),
    (IMPACT, 1.0),
    (TOP, 1.0),
];
const THUMB: [(usize, f32); 9] = [
    (LOW, 28.0),
    (POSITION, 0.353),
    (HARDNESS, 0.0),
    (STRIKE, 0.75),
    (ANGLE, 0.95),
    (ACTION, 0.111),
    (CLATTER, 0.005),
    (IMPACT, 1.0),
    (TOP, 1.0),
];

fn each(set: &[(usize, f32)], more: &[(usize, f32)]) -> Vec<(usize, f32)> {
    [set, &[(FRETS, 1.0)], more].concat()
}

/// How often the loudest of a note's first partials swings in its first tenth of a second, in
/// cents off where it is once the frets are out of the way.
fn starts(x: &[f32], key: f32) -> f32 {
    let strongest = |from: f32, n: f32| {
        let cents = (-60..=85).map(|c| 2.0 * c as f32);
        let at = |c: &f32| line_at(x, RATE, from, 0.09, n * hz(key) * (c / 1200.0).exp2()).0;
        let (most, best) = cents.fold((0.0, 0.0), |(most, best), c| {
            let size = at(&c);
            if size > most {
                (size, c)
            } else {
                (most, best)
            }
        });
        (most, best)
    };
    let first = [1.0, 2.0, 3.0, 4.0].map(|n| (strongest(0.0, n), strongest(0.4, n)));
    let loudest = first.iter().fold(0.0f64, |m, (now, _)| m.max(now.0));
    first
        .iter()
        .filter(|(now, _)| now.0 > 0.1 * loudest)
        .map(|(now, then)| (now.1 - then.1).abs())
        .fold(0.0, f32::max)
}

/// Hits that go on shorten the string trip by trip; one round of them leaves the note in tune.
#[test]
fn a_note_that_hits_each_fret_starts_in_tune() {
    for (set, keys) in [
        (&TORN[..], [40.0, 45.0, 52.0]),
        (&THUMB[..], [33.0, 40.0, 45.0]),
    ] {
        for key in keys {
            for velocity in [0.47, 0.8, 1.0] {
                let x = Rig::new(RATE, 1, &each(set, &[])).note(key, velocity, 0.7, 0.0);
                let cents = starts(&x, key);
                assert!(cents < 16.0, "key {key}, {velocity}: {cents} cents");
                let held = off(&x, RATE, 0.35, hz(key));
                assert!(held.abs() < 6.0, "key {key}, {velocity}: {held} cents");
            }
        }
    }
}

/// The frets are the crack: without them the same stroke is dull, and a soft one is anyway.
#[test]
fn the_frets_make_the_crack() {
    let crack = |frets: &[(usize, f32)], velocity: f32| {
        let set = [&TORN[..], &[(TONE, 6_000.0), (SCRATCH, 0.0)], frets].concat();
        let x = Rig::new(RATE, 2, &set).note(40.0, velocity, 0.4, 0.0);
        above(&x, 2_000.0, 0.004, 0.06)
    };
    let hits = crack(&[(FRETS, 1.0)], 1.0);
    let clear = crack(&[(FRETS, 1.0), (ACTION, 1.0)], 1.0);
    assert!(hits > clear + 8.0, "{hits} dB, clear of them {clear}");
    let soft = crack(&[(FRETS, 1.0)], 0.2);
    assert!(hits > soft + 6.0, "{hits} dB, soft {soft}");
}

/// However low and hard they are and however it is struck, they only take.
#[test]
fn each_fret_only_takes() {
    for action in [0.0, 0.3] {
        for (strike, clatter, impact) in [
            (0.0, 0.0, 1.0),
            (1.0, 0.0, 1.0),
            (0.0, 1.0, 1.0),
            (1.0, 1.0, 0.3),
            (0.0, 1.0, 0.0),
        ] {
            for key in [28.0, 43.0, 64.0] {
                let set = [
                    (FRETS, 1.0),
                    (ACTION, action),
                    (CLATTER, clatter),
                    (STRIKE, strike),
                    (IMPACT, impact),
                    (SCRATCH, 0.0),
                    (TENSION, 0.0),
                    (LOW, 28.0),
                ];
                let mut rig = Rig::new(RATE, 2, &set);
                // (Over some trips the power that is looked at is that of all the string.)
                let mut last = f32::MAX;
                for beat in 0..30 {
                    let mut most = 0.0f32;
                    for _ in 0..16 {
                        rig.play(BLOCK as f32 / RATE, |_| (key, true, 1.0));
                        most = most.max(rig.node.core.power());
                    }
                    assert!(beat < 2 || most < 1.01 * last, "{beat}: {last} {most}");
                    last = most;
                }
            }
        }
    }
}

/// What nobody hears is not worked out: a round that is over costs nothing, and one that has no
/// end would.
#[test]
fn the_round_ends() {
    for (action, key) in [(0.0, 28.0), (0.087, 28.0), (1.0, 28.0), (0.0, 72.0)] {
        let set = each(&TORN, &[(ACTION, action)]);
        let mut rig = Rig::new(RATE, 1, &set);
        rig.play(4.5 / hz(key) + 0.01, |_| (key, true, 1.0));
        assert!(rig.node.core.frets_are_over(), "action {action}, key {key}");
    }
}

/// A slide, a bend and a finger that comes down while the string still lies on the frets.
#[test]
fn the_left_hand_may_move_in_the_middle_of_a_hit() {
    let steep = |x: &[f32]| {
        let steps = x.windows(2).map(|w| (w[1] - w[0]).abs());
        steps.fold(0.0f32, f32::max)
    };
    for set in [&TORN[..], &THUMB[..]] {
        let still = Rig::new(RATE, 1, &each(set, &[])).note(33.0, 1.0, 0.6, 0.0);
        let ways: [(&str, fn(f32) -> f32); 4] = [
            ("a slide up", |t| 33.0 + 12.0 * (t / 0.02).min(1.0)),
            ("a slide down", |t| 45.0 - 12.0 * (t / 0.02).min(1.0)),
            ("a bend", |t| 33.0 + 2.0 * (t / 0.03).min(1.0)),
            ("a finger", |t| if t < 0.007 { 33.0 } else { 38.0 }),
        ];
        for (name, way) in ways {
            let mut rig = Rig::new(RATE, 1, &each(set, &[]));
            let x = rig.play(1.2, |t| (way(t), true, 1.0));
            assert!(peak(&x) < 1.6 * peak(&still), "{name}: {}", peak(&x));
            assert!(steep(&x) < 2.0 * steep(&still), "{name}: {}", steep(&x));
            let to = way(1.0);
            let cents = off(&x, RATE, 0.8, hz(to));
            assert!(cents.abs() < 8.0, "{name}: {cents} cents");
        }
    }
}

/// The fifth stroke on a string that rings is like the first.
#[test]
fn strokes_in_a_row_stay_alike() {
    for set in [&TORN[..], &THUMB[..]] {
        let mut rig = Rig::new(RATE, 3, &each(set, &[]));
        let strokes: Vec<(f32, f32)> = (0..8)
            .map(|_| {
                let x = rig.play(0.125, |t| (33.0, t > 0.004, 0.9));
                (level(&x, RATE, 0.0, 0.12), above(&x, 2_000.0, 0.005, 0.1))
            })
            .collect();
        for s in &strokes[1..] {
            assert!((s.0 - strokes[1].0).abs() < 2.5, "{strokes:?}");
            assert!((s.1 - strokes[1].1).abs() < 4.0, "{strokes:?}");
        }
    }
}

/// What is lost near the end of hearing is lost, and the note keeps its pitch.
#[test]
fn a_loss_at_the_top_takes_the_highs_and_not_the_pitch() {
    let play = |top: f32, rate: f32| {
        let more = [(TONE, 12_000.0), (TOP, top), (SCRATCH, 0.0), (DAMPING, 0.0)];
        let set = [&BASS[..], &more].concat();
        Rig::new(rate, 1, &set).note(40.0, 0.9, 1.4, 0.0)
    };
    let highs = |x: &[f32]| line_at(x, RATE, 0.15, 0.2, 61.0 * hz(40.0)).0.log10() as f32 * 20.0;
    let (with, without) = (highs(&play(1.0, RATE)), highs(&play(0.0, RATE)));
    assert!(with < without - 6.0, "{with} dB, {without} without");
    for rate in [22_050.0, 48_000.0, 96_000.0] {
        for top in [0.0, 0.5, 1.0] {
            let cents = off(&play(top, rate), rate, 0.9, hz(40.0));
            assert!(cents.abs() < 3.0, "{rate} Hz, {top}: {cents} cents");
        }
    }
}
