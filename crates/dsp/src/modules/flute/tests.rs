//! What a flute has to do: speak, on its note, evenly, and stop.

use super::super::blow_rig::{center, energy, over, part, peak, Rig};
use super::Flute;
use std::f64::consts::TAU;

const RATE: f32 = 48_000.0;

type Set = &'static [(&'static str, f32)];

/// A steady hand, for what is measured.
const STEADY: Set = &[("waver", 0.0), ("air", 0.0), ("gain", 1.0)];
const OPEN: Set = &[];
const STOPPED: Set = &[("pipe", 1.0), ("aim", 0.0)];
const BOTTLE: Set = &[
    ("pipe", 1.0),
    ("aim", 0.4),
    ("ring", 0.0),
    ("gap", 0.15),
    ("lowest", 45.0),
];
const RINGING: Set = &[("ring", 1.0), ("focus", 1.0), ("gap", 0.7), ("aim", 0.8)];

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

fn rig(rate: f32, set: &[(&str, f32)], key: f32) -> Rig<Flute> {
    let all: Vec<_> = STEADY.iter().chain(set).copied().collect();
    let mut rig = Rig::new(rate, &all);
    rig.hz = hz(key);
    rig
}

/// A held note once it stands.
fn stands(rate: f32, set: &[(&str, f32)], key: f32, velocity: f32) -> Vec<f32> {
    let mut rig = rig(rate, set, key);
    rig.blow(velocity, 0.6);
    rig.hold(0.3)
}

/// How far off `hz` the partial there is, in cents, by how its phase moves on.
fn cents(x: &[f32], hz: f32, rate: f32) -> f32 {
    let half = x.len() / 2;
    let angle = |from: usize| {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for i in 0..half {
            let window = 1.0 - (TAU * (i as f64 + 0.5) / half as f64).cos();
            let at = TAU * hz as f64 * (from + i) as f64 / rate as f64;
            re += window * x[from + i] as f64 * at.cos();
            im -= window * x[from + i] as f64 * at.sin();
        }
        im.atan2(re)
    };
    let turned = (angle(half) - angle(0)) / TAU;
    let off = (turned - turned.round()) * rate as f64 / half as f64;
    (1200.0 * (1.0 + off / hz as f64).log2()) as f32
}

#[test]
fn it_speaks_its_own_note_in_tune() {
    for (name, set) in [
        ("open", OPEN),
        ("stopped", STOPPED),
        ("bottle", BOTTLE),
        ("ringing", RINGING),
    ] {
        for rate in [44_100.0, RATE, 96_000.0] {
            for key in (36..=100).step_by(8) {
                let key = key as f32;
                for velocity in [0.3, 1.0] {
                    let x = stands(rate, set, key, velocity);
                    let off = cents(&x, hz(key), rate);
                    assert!(off.abs() < 5.0, "{name} {key} {velocity}: {off} cents");
                    let under = over(part(&x, hz(key), rate), energy(&x) / 4.0);
                    assert!(under > -12.0, "{name} {key} {velocity}: {under} dB");
                }
            }
        }
    }
}

#[test]
fn a_stopped_pipe_has_odd_partials_only() {
    let even = |set| {
        let x = stands(RATE, set, 67.0, 0.8);
        over(part(&x, 2.0 * hz(67.0), RATE), part(&x, hz(67.0), RATE))
    };
    assert!(even(STOPPED) < -45.0, "{}", even(STOPPED));
    assert!(even(OPEN) > -25.0, "{}", even(OPEN));
}

#[test]
fn every_key_is_as_loud() {
    for set in [OPEN, STOPPED, BOTTLE] {
        let levels: Vec<f32> = (48..=100)
            .step_by(3)
            .map(|key| over(energy(&stands(RATE, set, key as f32, 0.8)), 1.0))
            .collect();
        let (low, high) = levels
            .iter()
            .fold((1e9f32, -1e9f32), |(l, h), x| (l.min(*x), h.max(*x)));
        // (By energy, not by ear: which hears the high ones louder.)
        assert!(high - low < 5.0, "{levels:?}");
    }
}

#[test]
fn harder_is_louder_and_brighter() {
    for set in [OPEN, STOPPED] {
        let [soft, hard] = [0.25, 1.0].map(|v| stands(RATE, set, 67.0, v));
        assert!(over(energy(&hard), energy(&soft)) > 6.0);
        assert!(center(&hard, RATE) > 1.15 * center(&soft, RATE));
    }
}

/// Without a tongue, from close by, a low note jumps up; the tongue keeps it down.
#[test]
fn near_lips_overblow_it() {
    let up = |set: Set| {
        let mut rig = rig(RATE, set, 55.0);
        // (A setting that was turned takes a moment to get there.)
        rig.rest(0.3);
        rig.blow(0.8, 0.6);
        let x = rig.hold(0.3);
        over(part(&x, 2.0 * hz(55.0), RATE), part(&x, hz(55.0), RATE))
    };
    let (near, tongued) = (
        up(&[("gap", 0.0), ("tongue", 0.0)]),
        up(&[("gap", 0.4), ("tongue", 0.8)]),
    );
    assert!(near > 10.0 && tongued < 0.0, "{near} {tongued}");
}

/// The rush of air is there before the tone, and only then.
#[test]
fn air_comes_before_the_tone() {
    let start = |chiff: f32| {
        let mut rig = rig(RATE, &[("chiff", chiff), ("chiff_time", 0.02)], 72.0);
        let x = rig.blow(0.9, 0.5);
        // Between two partials of the note.
        let hiss = |from: f32, to: f32| {
            let x = &x[(from * RATE) as usize..(to * RATE) as usize];
            [2.5, 3.5, 4.5]
                .map(|h| part(x, h * hz(72.0), RATE))
                .iter()
                .sum::<f32>()
                / (to - from)
        };
        (hiss(0.01, 0.04), hiss(0.3, 0.4))
    };
    let (none, much) = (start(0.0), start(1.0));
    assert!(over(much.0, none.0) > 6.0, "{none:?} {much:?}");
    assert!(over(much.0, much.1) > 20.0, "{none:?} {much:?}");
}

/// Air that is heard at the lips is brighter than what went through the pipe, and the note
/// stays what it is.
#[test]
fn air_beside_the_pipe_is_not_dulled() {
    let held = |beside: f32| {
        let set = [("air", 0.4), ("hiss", 12_000.0), ("beside", beside)];
        let mut rig = rig(RATE, &set, 72.0);
        rig.blow(0.8, 0.4);
        let x = rig.hold(0.4);
        let high = [12.5, 13.5, 14.5].map(|h| part(&x, h * hz(72.0), RATE));
        (high.iter().sum::<f32>(), part(&x, hz(72.0), RATE))
    };
    let (none, much) = (held(0.0), held(1.0));
    assert!(over(much.0, none.0) > 6.0, "{none:?} {much:?}");
    assert!(over(much.1, none.1).abs() < 0.5, "{none:?} {much:?}");
}

/// High notes can be made purer or richer than low ones.
#[test]
fn high_notes_are_as_rich_as_they_are_built() {
    let rich = |purer: f32| {
        let set = [("lowest", 60.0), ("focus", 0.6), ("purer", purer)];
        let x = stands(RATE, &set, 84.0, 0.8);
        over(part(&x, 3.0 * hz(84.0), RATE), part(&x, hz(84.0), RATE))
    };
    let [pure, even, full] = [1.0, 0.0, -1.0].map(rich);
    assert!(pure < even - 3.0 && even < full, "{pure} {even} {full}");
}

#[test]
fn it_ends_with_the_breath() {
    for key in [36.0, 72.0, 100.0] {
        let mut rig = rig(RATE, &[("release", 0.1)], key);
        let x = rig.blow(1.0, 0.4);
        let tail = rig.rest(0.8);
        assert!(rig.is_done(), "{key}");
        // It fades rather than stops.
        let last = tail.iter().rposition(|x| *x != 0.0).unwrap_or(0);
        let end = peak(&tail[last.saturating_sub(200)..=last]);
        assert!(over(end * end, peak(&x).powi(2)) < -44.0, "{key}: {end}");
    }
}

/// The tongue stops a note, whatever still swings in the pipe: two notes with a gap between them
/// are two notes.
#[test]
fn a_short_release_is_heard_as_one() {
    for (set, key) in [(OPEN, 60.0), (OPEN, 84.0), (RINGING, 84.0), (STOPPED, 72.0)] {
        let mut rig = rig(RATE, set, key);
        rig.set("release", 0.04);
        rig.blow(0.8, 0.4);
        let x = rig.hold(0.1);
        let tail = rig.rest(0.05);
        let after = |ms: f32| {
            let from = (ms * 0.001 * RATE) as usize;
            over(
                energy(&tail[from..from + 480]),
                energy(&x) * 480.0 / x.len() as f32,
            )
        };
        assert!(after(15.0) < -20.0, "{key}: {} dB", after(15.0));
        assert!(after(0.0) > -12.0, "{key}: {} dB", after(0.0));
    }
}

/// What a tongue lets go of is the note itself: no blow on the pipe goes before it, and it does
/// not sag after it.
#[test]
fn a_tongued_note_begins_as_what_it_will_be() {
    for (set, key) in [(OPEN, 60.0), (OPEN, 84.0), (STOPPED, 72.0)] {
        let mut rig = rig(RATE, set, key);
        rig.set("tongue", 0.8);
        rig.set("chiff", 0.0);
        rig.set("accent", 0.0);
        let x = rig.blow(0.9, 0.4);
        let steady = peak(&x[(0.3 * RATE) as usize..]);
        let cycle = (RATE / hz(key)) as usize;
        assert!(peak(&x[..cycle / 12]) < 0.15 * steady, "{key}");
        let mut before = 0.0;
        for x in x[..12 * cycle].chunks_exact(2 * cycle) {
            let now = peak(x);
            assert!(now > 0.85 * before && now < 1.15 * steady, "{key}");
            before = now;
            let push = x.iter().sum::<f32>() / x.len() as f32;
            assert!(push.abs() < 0.12 * now, "{key}: {push} of {now}");
        }
        assert!(before > 0.6 * steady, "{key}");
    }
}

/// A key that is pressed while the last still sounds in the same voice: the wave goes on in a
/// pipe of another length.
#[test]
fn it_moves_on_to_another_note() {
    let mut rig = rig(RATE, OPEN, 60.0);
    let before = peak(&rig.blow(0.8, 0.4));
    for key in [67.0, 79.0, 55.0] {
        rig.hz = hz(key);
        let passing = rig.hold(0.25);
        assert!(peak(&passing) < 2.0 * before, "{key}");
        let x = rig.hold(0.25);
        let off = cents(&x, hz(key), RATE);
        assert!(off.abs() < 6.0, "{key}: {off} cents");
        assert!(
            over(part(&x, hz(key), RATE), energy(&x) / 4.0) > -12.0,
            "{key}"
        );
    }
}

#[test]
fn a_vibrato_moves_pitch_and_loudness() {
    let swing = |vibrato: f32| {
        let mut rig = rig(RATE, &[("vibrato", vibrato), ("vibrato_rate", 5.0)], 72.0);
        rig.blow(0.8, 1.0);
        let x = rig.hold(1.0);
        let (mut pitch, mut loud) = ((1e9f32, -1e9f32), (1e9f32, -1e9f32));
        for x in x.as_chunks::<2400>().0 {
            let (c, l) = (cents(x, hz(72.0), RATE), over(energy(x), 1.0));
            pitch = (pitch.0.min(c), pitch.1.max(c));
            loud = (loud.0.min(l), loud.1.max(l));
        }
        (pitch.1 - pitch.0, loud.1 - loud.0)
    };
    let (still, much) = (swing(0.0), swing(0.5));
    assert!(still.0 < 3.0 && still.1 < 0.3, "{still:?}");
    assert!((10.0..45.0).contains(&much.0), "{much:?}");
    assert!((0.8..6.0).contains(&much.1), "{much:?}");
}

#[test]
fn the_level_by_key_is_so_many_decibels_an_octave() {
    let level = |key: f32, by_key: f32| {
        let x = stands(RATE, &[("key_level", by_key)], key, 0.7);
        10.0 * energy(&x).log10()
    };
    for (key, turned) in [(48.0, 3.0), (60.0, 0.0), (84.0, -6.0)] {
        let got = level(key, -3.0) - level(key, 0.0);
        assert!((got - turned).abs() < 0.05, "{key}: {got} dB");
    }
}

/// Whatever it is set to, it stays within bounds and comes to an end.
#[test]
fn no_setting_makes_it_run_away() {
    let ends = |i: usize, spec: &crate::catalog::ParamSpec| {
        [spec.min as f32, spec.max as f32, spec.default as f32][i % 3]
    };
    use super::VoiceModule;
    for turn in 0..40usize {
        let set: Vec<(&str, f32)> = Flute::SPEC.params[1..]
            .iter()
            .enumerate()
            .filter(|(_, p)| !["gain", "release", "tune"].contains(&p.key))
            .map(|(i, p)| (p.key, ends(turn * (i + 3) / 2 + turn / 3 * i, p)))
            .collect();
        for key in [12.0, 60.0, 127.0] {
            let mut rig = Rig::<Flute>::new(RATE, &set);
            rig.hz = hz(key);
            let x = rig.blow(1.0, 0.3);
            assert!(
                x.iter().all(|x| x.is_finite()) && peak(&x) <= 2.5,
                "{set:?}"
            );
            rig.rest(1.0);
            assert!(rig.is_done(), "{set:?}");
        }
    }
}

/// A bottle without a tone's unsteadiness, and how loud its puff is.
fn puffs(rate: f32, key: f32, puff: f32, from: f32, seconds: f32) -> Vec<f32> {
    let set: Vec<_> = BOTTLE
        .iter()
        .copied()
        .chain([("chiff", 0.0), ("puff", puff)])
        .collect();
    let mut rig = rig(rate, &set, key);
    rig.blow(0.8, from);
    rig.hold(seconds)
}

#[test]
fn a_puff_rings_beside_the_note_and_is_gone() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for key in [55.0, 67.0, 79.0] {
            // Loudest after two fifths of its length, which is shorter for higher notes.
            let long = 0.18 * hz(60.0) / hz(key);
            let at = |puff: f32, from: f32| {
                let x = puffs(rate, key, puff, from * long, 0.5 * long.max(0.1));
                over(part(&x, 3.5 * hz(key), rate), part(&x, hz(key), rate))
            };
            let (with, without) = (at(0.9, 0.2), at(0.0, 0.2));
            assert!(
                with > without + 12.0,
                "{rate} {key}: {with} over {without} dB"
            );
            let (later, never) = (at(0.9, 6.0), at(0.0, 6.0));
            assert!(
                later < never + 3.0,
                "{rate} {key}: later {later}, else {never} dB"
            );
        }
    }
}

#[test]
fn without_a_puff_nothing_changes() {
    let render = |set: &[(&str, f32)]| {
        let all: Vec<_> = BOTTLE.iter().chain(set).copied().collect();
        let mut rig = rig(RATE, &all, 62.0);
        rig.blow(0.8, 0.2);
        rig.hold(0.2)
    };
    assert_eq!(
        render(&[]),
        render(&[("puff_pitch", 7.0), ("puff_time", 0.9)])
    );
}
