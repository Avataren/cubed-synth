//! What the instrument does beside the plain notes: bent keys, a fast noise, and how coarsely
//! it counts.

use super::*;

/// A modulator whose level falls up the keyboard, played by a host that says `key`.
fn scaled(key: Option<f32>, note: f32, later: f32) -> f64 {
    let mut p = Player::sine();
    p.op(2, "level", 70.0);
    p.op(2, "ratio", 5.0);
    p.op(2, "key_level", 99.0);
    p.node.note(&Note {
        frequency: &[0.0],
        key,
        count: 0,
        beat: Beat::default(),
        touch: Default::default(),
        phrase: Default::default(),
    });
    p.on(hz(note), 1.0).play(0.1);
    let at = hz(note + later);
    let x = p.on(at, 1.0).play(0.5);
    db(partial(&x[4_800..], 6.0 * at as f64, RATE))
}

#[test]
fn a_level_goes_by_the_key_that_was_struck() {
    let plain = scaled(Some(72.0), 72.0, 0.0);
    for (note, later, how) in [
        (71.98, 0.0, "two cents flat"),
        (72.0, -2.0, "bent down once it sounds"),
        (60.0, 12.0, "a glide from an octave below"),
    ] {
        let is = scaled(Some(72.0), note, later);
        assert!((is - plain).abs() < 0.1, "{how}: {is:.2}, not {plain:.2}");
    }
    // A host that does not know the key: the nearest to the pitch at the start.
    assert!((scaled(None, 71.8, 0.2) - plain).abs() < 0.1);
    let (lower, higher) = (scaled(Some(60.0), 72.0, 0.0), scaled(Some(84.0), 72.0, 0.0));
    assert!(
        lower > plain + 5.0 && higher < plain - 5.0,
        "{lower:.1} {plain:.1} {higher:.1}"
    );
}

/// One note at a time, played without letting go: no new attack, and the levels of the new key.
#[test]
fn a_note_that_is_carried_on_has_the_levels_of_its_new_key() {
    let mut p = Player::sine();
    p.op(2, "level", 70.0);
    p.op(2, "ratio", 5.0);
    p.op(2, "key_level", 99.0);
    let told = |p: &mut Player, key: f32, count: u32| {
        p.node.note(&Note {
            frequency: &[0.0],
            key: Some(key),
            count,
            beat: Beat::default(),
            touch: Default::default(),
            phrase: Default::default(),
        })
    };
    let high = hz(84.0);
    let sixth = |p: &mut Player| db(partial(&p.play(0.5)[4_800..], 6.0 * high as f64, RATE));
    told(&mut p, 60.0, 3);
    p.on(hz(60.0), 1.0).play(0.2);
    told(&mut p, 84.0, 3);
    let carried = sixth(p.on(high, 1.0));
    let alone = scaled(Some(84.0), 84.0, 0.0);
    assert!((carried - alone).abs() < 0.2, "{carried:.2}, {alone:.2}");
}

/// Its numbers come up to 13,500 times a second, several in a segment.
#[test]
fn the_noise_of_the_lfo_is_as_fast_as_the_instruments() {
    for speed in [60.0, 84.0, 92.0, 99.0] {
        let mut p = Player::sine();
        p.set("lfo_wave", 3.0);
        p.set("lfo_speed", speed);
        p.set("lfo_pitch", 99.0);
        p.set("lfo_pitch_sense", 7.0);
        let wobble = &mut p.node.voice.wobble;
        let (mut last, mut changes) = (0.0, 0);
        let segments = (CHIP_RATE / 16.0) as usize;
        for _ in 0..segments {
            let most = wobble.segment(0.0);
            assert_eq!((most.pitch, most.level), (0.0, 0.0));
            assert_eq!(wobble.runs().iter().map(|r| r.length).sum::<usize>(), 16);
            for run in wobble.runs() {
                changes += (run.bend != last) as usize;
                last = run.bend;
            }
        }
        let (is, meant) = (changes as f64, laws::lfo_speed(speed, true) as f64);
        assert!((is / meant - 1.0).abs() < 0.01, "{speed}: {is} of {meant}");
    }
}

/// White up to the top: a pitch that is moved so fast has as much at 9 kHz as a draw that often
/// has, where one draw a segment had 8 dB less.
#[test]
fn a_fast_noise_reaches_the_top() {
    let mut p = Player::sine();
    for (key, value) in [("lfo_wave", 3.0), ("lfo_speed", 99.0), ("lfo_level", 60.0)] {
        p.set(key, value);
    }
    p.set("lfo_level_sense", 1.0);
    p.op(1, "tremolo", 1.0);
    p.on(500.0, 1.0).play(0.1);
    let x = p.play(2.0);
    let band = |from: f64| {
        let lines = (0..60).map(|i| partial(&x[..48_000], from + 20.0 * i as f64, RATE).powi(2));
        10.0 * lines.sum::<f64>().log10()
    };
    let falls = band(2_000.0) - band(9_000.0);
    // sin(x)/x of a number held for 1/13,546 s has 6.0 dB between the two.
    assert!((4.0..8.5).contains(&falls), "{falls:.1} dB");
}

/// An operator with a slow release is not hurried by a faster reverb rate.
#[test]
fn the_reverb_rate_never_hurries_a_release() {
    let after = |release: u8, reverb: f32| {
        let mut p = Player::sine();
        p.envelope(1, [31, 0, 15, 0, release]);
        p.set("reverb", reverb);
        p.on(300.0, 1.0).play(0.1);
        *levels(&p.off().play(1.0)).last().unwrap()
    };
    assert!((after(4, 7.0) - after(4, 0.0)).abs() < 0.01);
    assert!(after(9, 3.0) > after(9, 0.0) + 20.0);
}

/// What the chip's counting adds to a tone is 55 to 80 dB below it, and the tone stays what it
/// was. A quiet tone has more of it: the smallest steps are the same for all.
#[test]
fn it_counts_as_coarsely_as_the_chip() {
    let play = |converter: f32, level: f32| {
        let mut p = Player::sine();
        p.op(1, "level", level);
        p.set("converter", converter);
        p.on(440.0, 1.0).play(0.1);
        p.play(1.0)
    };
    let rest = |x: &[f32]| {
        let tone = partial(x, 440.0, RATE);
        // Without its first partial, by its own sine.
        let (mut s, mut c) = (0.0, 0.0);
        let at = |i: usize| TAU * 440.0 * i as f64 / RATE as f64;
        for (i, v) in x.iter().enumerate() {
            s += *v as f64 * at(i).sin();
            c += *v as f64 * at(i).cos();
        }
        let (s, c) = (2.0 * s / x.len() as f64, 2.0 * c / x.len() as f64);
        let left = x.iter().enumerate();
        let left = left.map(|(i, v)| (*v as f64 - s * at(i).sin() - c * at(i).cos()).powi(2));
        db((2.0 * left.sum::<f64>() / x.len() as f64).sqrt() / tone)
    };
    let (fine, coarse) = (play(0.0, 99.0), play(1.0, 99.0));
    let same = db(partial(&fine, 440.0, RATE) / partial(&coarse, 440.0, RATE));
    assert!(same.abs() < 0.05, "{same:.3} dB");
    let (exact, loud, soft) = (rest(&fine), rest(&coarse), rest(&play(1.0, 40.0)));
    assert!(exact < -80.0, "{exact:.1}");
    assert!((-70.0..-52.0).contains(&loud), "{loud:.1}");
    assert!((-46.0..-28.0).contains(&soft), "{soft:.1}");
}

/// A note that is over leaves nothing behind in the converter.
#[test]
fn a_coarse_note_ends_in_silence() {
    let mut p = Player::sine();
    p.set("converter", 1.0);
    p.set("width", 1.0);
    p.set("algorithm", 5.0);
    p.op(3, "level", 90.0);
    p.on(440.0, 1.0).play(0.2);
    let (left, right) = p.off().sides(2.0);
    for side in [left, right] {
        assert!(side[..2_000].iter().any(|x| x.abs() > 0.01));
        assert!(side[90_000..].iter().all(|x| *x == 0.0));
    }
}

/// Several nodes in a patch share a keyboard: each has its keys, or takes turns with the others.
#[test]
fn it_plays_its_keys_and_its_turn() {
    let loud = |settings: &[(&str, f32)], key: f32, count: u32| {
        let mut p = Player::sine();
        for (name, value) in settings {
            p.set(name, *value);
        }
        p.node.note(&Note {
            frequency: &[0.0],
            key: Some(key),
            count,
            beat: Beat::default(),
            touch: Default::default(),
            phrase: Default::default(),
        });
        rms(&p.on(hz(key), 1.0).play(0.2)) > 0.1
    };
    let low = [("key_high", 59.0)];
    assert!(loud(&low, 59.0, 0) && !loud(&low, 60.0, 0));
    // The key is the one that was struck, not the one that is meant.
    assert!(loud(&[("key_high", 59.0), ("transpose", 12.0)], 59.0, 0));
    let outside = [("key_low", 72.0), ("key_high", 48.0)];
    for (key, plays) in [(48.0, true), (49.0, false), (71.0, false), (72.0, true)] {
        assert_eq!(loud(&outside, key, 0), plays, "{key}");
    }
    let second = [("turns", 3.0), ("turn", 2.0)];
    let heard: Vec<bool> = (0..6).map(|n| loud(&second, 60.0, n)).collect();
    assert_eq!(heard, [false, true, false, false, true, false]);
}

#[test]
fn a_side_can_have_it_alone() {
    for (pan, sides) in [(0.0, [1.0, 1.0]), (-1.0, [1.0, 0.0]), (0.8, [0.2, 1.0])] {
        let mut p = Player::sine();
        p.set("pan", pan);
        let (left, right) = p.on(440.0, 1.0).sides(0.5);
        let full = 0.45 / 2.0f64.sqrt();
        for (side, meant) in [left, right].iter().zip(sides) {
            let is = rms(&side[12_000..]) / full;
            assert!((is - meant).abs() < 0.01, "pan {pan}: {is:.3}");
        }
    }
}
