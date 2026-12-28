//! The sound-effect modules do what the physics they are named after does.
#![cfg(feature = "native-host")]

use std::f64::consts::TAU;

use cubed_dsp::graph::{ModulationSource, ModulationTransformation, ModulationType};
use cubed_dsp::modules;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::{AudioNode, Inputs, Outputs, PortId};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

struct Player {
    node: Box<dyn AudioNode>,
    kind: &'static str,
    rate: f32,
    velocity: f32,
    output: PortId,
}

impl Player {
    fn new(kind: &'static str, seed: u64, params: &[(&str, f32)]) -> Player {
        Player::at(RATE, kind, seed, params)
    }

    fn at(rate: f32, kind: &'static str, seed: u64, params: &[(&str, f32)]) -> Player {
        let mut player = Player {
            node: with_deterministic(seed, || modules::build(kind, rate, BLOCK)).unwrap(),
            kind,
            rate,
            velocity: 1.0,
            output: PortId::AudioOutput0,
        };
        for (key, value) in params {
            player.set(key, *value);
        }
        player
    }

    fn set(&mut self, key: &str, value: f32) {
        let spec = modules::spec_of(self.kind).unwrap();
        let index = spec.param_index(key).expect(key);
        self.node.as_module().unwrap().set_param(index, value);
    }

    /// The output over `seconds` with the gate up or down, `speed` at the
    /// first control input.
    fn play(&mut self, seconds: f32, gate: bool, speed: impl Fn(f32) -> f32) -> Vec<f32> {
        let mut out = Vec::new();
        let gate = [gate as u8 as f32; BLOCK];
        let velocity = [self.velocity; BLOCK];
        for block in 0..(seconds * self.rate) as usize / BLOCK {
            let control: Vec<f32> = (0..BLOCK)
                .map(|i| speed((block * BLOCK + i) as f32 / self.rate))
                .collect();
            let source = |buffer| {
                [ModulationSource {
                    buffer,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }]
            };
            let (gates, controls) = (source(&gate[..]), source(&control[..]));
            let velocities = source(&velocity[..]);
            let mut inputs = Inputs::new();
            inputs.insert(PortId::CombinedGate, &gates);
            inputs.insert(PortId::GlobalVelocity, &velocities);
            inputs.insert(PortId::ParamMod1, &controls);
            let mut heard = [0.0; BLOCK];
            let mut outputs = Outputs::new();
            outputs.insert(self.output, &mut heard);
            self.node.process(&inputs, &mut outputs, BLOCK);
            out.extend(heard);
        }
        out
    }

    fn hold(&mut self, seconds: f32) -> Vec<f32> {
        self.play(seconds, true, |_| 0.0)
    }
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

/// The level at `hz` in dB, through a window whose sides are 90 dB down.
fn level(x: &[f32], hz: f64) -> f64 {
    let n = x.len() as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, s) in x.iter().enumerate() {
        let p = TAU * i as f64 / n;
        let w = 0.35875 - 0.48829 * p.cos() + 0.14128 * (2.0 * p).cos() - 0.01168 * (3.0 * p).cos();
        let q = TAU * hz * i as f64 / RATE as f64;
        re += *s as f64 * w * q.cos();
        im += *s as f64 * w * q.sin();
    }
    20.0 * ((re * re + im * im).sqrt() / (0.35875 * 0.5 * n))
        .max(1e-9)
        .log10()
}

/// 3000 rpm at half speed, with every stroke alike.
fn smooth_engine(params: &[(&str, f32)]) -> Vec<f32> {
    let mut all = vec![
        ("idle", 1_000.0),
        ("redline", 5_000.0),
        ("rpm", 0.5),
        ("load", 0.8),
        ("rough", 0.0),
        ("noise", 0.0),
        ("clatter", 0.0),
        ("intake", 0.0),
        ("gain", 1.0),
    ];
    all.extend_from_slice(params);
    Player::new("engine", 3, &all).hold(3.0).split_off(48_000)
}

#[test]
fn an_engine_sounds_at_its_firing_rate_and_unevenness_halves_it() {
    // Four strokes: a cylinder fires every other turn, so 25 Hz is one cylinder's.
    let four = smooth_engine(&[("cylinders", 4.0)]);
    let firing = level(&four, 100.0);
    assert!(firing > -30.0, "{firing}");
    for half in [25.0, 50.0, 75.0, 125.0, 150.0] {
        assert!(
            level(&four, half) < firing - 70.0,
            "{half} Hz in an even four"
        );
    }
    let twin = smooth_engine(&[("cylinders", 2.0), ("cycle", 1.0)]);
    assert!(level(&twin, 100.0) > -30.0, "a two-stroke fires every turn");
    assert!(level(&twin, 50.0) < -80.0);
    // Every other stroke late: the pair's rate comes in.
    let uneven = smooth_engine(&[("cylinders", 4.0), ("uneven", 0.5)]);
    assert!(level(&uneven, 50.0) > firing - 20.0);
    assert!(level(&uneven, 25.0) < firing - 70.0);
    // Eight cylinders fire at 200 Hz; a cross-plane's burble is at the odd halves.
    let eight = smooth_engine(&[("cylinders", 8.0)]);
    let burble = smooth_engine(&[("cylinders", 8.0), ("layout", 2.0)]);
    assert!(level(&eight, 75.0) < -80.0);
    assert!(level(&burble, 75.0) > level(&burble, 200.0) - 20.0);
    let boxer = smooth_engine(&[("cylinders", 4.0), ("headers", 3.0)]);
    assert!(level(&boxer, 50.0) > firing - 30.0, "unequal headers");
}

#[test]
fn a_screaming_engine_does_not_fold_back() {
    let x = smooth_engine(&[
        ("cylinders", 12.0),
        ("redline", 20_000.0),
        ("rpm", 18.0 / 19.0),
        ("load", 1.0),
    ]);
    // 19000 rpm: 1900 Hz. What folds back from harmonic 26 lands at 1400.
    let tone = level(&x, 1_900.0);
    for folded in [1_400.0, 500.0, 2_400.0, 3_300.0] {
        let there = level(&x, folded);
        assert!(there < tone - 80.0, "{folded} Hz: {there} under {tone}");
    }
}

#[test]
fn a_game_that_steps_the_speed_is_not_heard_to() {
    let sweep = |stepped: bool| {
        let mut p = Player::new(
            "engine",
            3,
            &[
                ("rough", 0.0),
                ("noise", 0.0),
                ("clatter", 0.0),
                ("load", 0.8),
            ],
        );
        p.play(2.0, true, |t| {
            let t = if stepped {
                (t * 60.0).floor() / 60.0
            } else {
                t
            };
            t * 0.5
        })
    };
    let jump = |x: &[f32]| x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(jump(&sweep(true)) < 1.05 * jump(&sweep(false)));
}

/// What is over 5 kHz against all of it, in dB.
fn hiss(x: &[f32]) -> f64 {
    let fall = (-(TAU as f32) * 5_000.0 / RATE).exp();
    let mut low = [0.0f32; 2];
    let over = x.iter().map(|x| {
        low[0] += (1.0 - fall) * (x - low[0]);
        low[1] += (1.0 - fall) * (x - low[0] - low[1]);
        (x - low[0] - low[1]) as f64
    });
    let over: f64 = over.map(|x| x * x).sum();
    10.0 * (over / x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>()).log10()
}

/// The old one lies under a hiss from its intake and its knock, at any speed; the clean one is
/// as loud, and what it has of highs under load are its strokes'.
#[test]
fn a_clean_engine_does_not_hiss() {
    for (rpm, load) in [(0.0, 0.1), (0.3, 0.4), (0.8, 0.3)] {
        let play = |quality: f32| {
            let set = [("rpm", rpm), ("load", load), ("cylinders", 8.0)];
            let set = [&set[..], &[("quality", quality), ("edge", 0.4)]].concat();
            Player::new("engine", 3, &set).hold(3.0).split_off(48_000)
        };
        let (old, clean) = (play(0.0), play(1.0));
        let (before, after) = (hiss(&old), hiss(&clean));
        assert!(
            after < before - 8.0,
            "{rpm}, {load}: {before:.1} dB, {after:.1} dB"
        );
        let louder = 20.0 * (rms(&clean) / rms(&old)).log10();
        assert!(louder.abs() < 2.0, "{rpm}, {load}: {louder:.1} dB");
    }
}

#[test]
fn an_engine_stops_when_it_is_switched_off() {
    let mut p = Player::new("engine", 3, &[("start", 1.0)]);
    let on = p.hold(2.0);
    assert!(
        rms(&on[72_000..]) > 1.5 * rms(&on[4_800..19_200]),
        "it cranks, then runs"
    );
    assert!(p.node.keeps_sounding());
    let off = p.play(3.0, false, |_| 0.0);
    assert!(rms(&off[..9_600]) > 1e-3, "it runs down");
    assert!(!p.node.keeps_sounding() && off[120_000..].iter().all(|x| *x == 0.0));
}

#[test]
fn an_engine_without_a_starter_runs_at_once_and_still_runs_down() {
    let mut p = Player::new("engine", 3, &[("start", 1.0), ("starter", 0.0)]);
    let on = p.hold(2.0);
    // The whine of the starter is at 420 Hz and its octave, for the first half second.
    let cranked = Player::new("engine", 3, &[("start", 1.0)]).hold(2.0);
    let whine = |x: &[f32]| level(&x[4_800..24_000], 840.0) - level(&x[4_800..24_000], 800.0);
    assert!(whine(&cranked) > 20.0, "{}", whine(&cranked));
    assert!(whine(&on) < 12.0, "{}", whine(&on));
    assert!(rms(&on[2_400..19_200]) > 0.6 * rms(&on[72_000..]));
    let off = p.play(3.0, false, |_| 0.0);
    assert!(rms(&off[..9_600]) > 1e-3, "it runs down");
    assert!(!p.node.keeps_sounding());
}

/// The middle of the power's spread over the spectrum, from zero crossings.
fn brightness(x: &[f32]) -> f32 {
    let crossings = x.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0));
    crossings.count() as f32 * RATE / (2.0 * x.len() as f32)
}

#[test]
fn an_explosion_darkens_never_repeats_and_ends() {
    let mut p = Player::new("blast", 5, &[("rumble", 0.0), ("gain", 1.0)]);
    let first = p.hold(3.0);
    let tail = p.play(6.0, false, |_| 0.0);
    assert!(brightness(&first[..4_800]) > 2.0 * brightness(&first[24_000..33_600]));
    assert!(rms(&first[..9_600]) > 5.0 * rms(&first[96_000..105_600]));
    assert!(!p.node.keeps_sounding() && tail[tail.len() - 1] == 0.0);
    let second = p.hold(3.0);
    let n = 14_400;
    let dot: f32 = (0..n).map(|i| first[i] * second[i]).sum();
    let alike = dot / (n as f32 * rms(&first[..n]) * rms(&second[..n]));
    assert!(alike < 0.8, "two explosions, {alike} alike");
    for size in [0.0, 1.0] {
        for drive in [0.0, 1.0] {
            let all = [
                ("size", size),
                ("drive", drive),
                ("width", 0.0),
                ("crack", 1.0),
                ("tear", 1.0),
                ("gain", 1.0),
            ];
            let x = Player::new("blast", 6, &all).hold(1.5);
            let peak = x.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(peak < 1.15, "{peak}");
        }
    }
}

#[test]
fn grains_come_as_often_as_asked_and_in_runs_when_clustered() {
    let count = |cluster: f32| {
        let all = [
            ("density", 20.0),
            ("cluster", cluster),
            ("ring", 1.0),
            ("tone", 0.0),
            ("range", 0.0),
            ("spread", 0.0),
            ("pitch", 5_000.0),
            ("width", 0.0),
            ("gain", 1.0),
        ];
        let x = Player::new("particles", 9, &all).hold(60.0);
        // Peaks a millisecond, and those that stand up out of the one before.
        let peaks: Vec<f32> = x
            .chunks(48)
            .map(|c| c.iter().fold(0.0f32, |m, s| m.max(s.abs())))
            .collect();
        let starts: Vec<f32> = peaks
            .windows(2)
            .map(|w| (w[1] > 0.02 && w[1] > 2.0 * w[0]) as u8 as f32)
            .collect();
        let halves: Vec<f32> = starts.chunks(500).map(|c| c.iter().sum()).collect();
        let mean = halves.iter().sum::<f32>() / halves.len() as f32;
        let spread = halves.iter().map(|h| (h - mean).powi(2)).sum::<f32>() / halves.len() as f32;
        (2.0 * mean, spread / mean)
    };
    let (rate, spread) = count(0.0);
    assert!((rate - 20.0).abs() < 2.0, "{rate} a second");
    assert!((spread - 1.0).abs() < 0.35, "chance has {spread}, not 1");
    let (rate, spread) = count(0.8);
    assert!(
        (10.0..32.0).contains(&rate) && spread > 3.0,
        "{rate} {spread}"
    );
}

#[test]
fn a_rotor_has_its_blades_and_nothing_folded_back() {
    let all = [
        ("speed", 1.0),
        ("low", 100.0),
        ("high", 7_000.0),
        ("blades", 5.0),
        ("tone", 1.0),
        ("sharp", 1.0),
        ("uneven", 0.0),
        ("jet", 0.0),
        ("gain", 1.0),
    ];
    let x = Player::new("rotor", 4, &all).hold(2.0).split_off(48_000);
    // Harmonic 4 of 7 kHz would fold back to 20 kHz, 5 to 13, 6 to 6.
    for folded in [6_000.0, 13_000.0, 20_000.0] {
        assert!(level(&x, folded) < -75.0, "{folded}");
    }
    assert!(rms(&x) > 0.1);
}

/// The sharpest corner: next to nothing for a low tone, however loud.
fn corner(x: &[f32]) -> f32 {
    let bends = x.windows(4).map(|w| w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0]);
    bends.fold(0.0, |m, d| m.max(d.abs()))
}

/// A low, pure rotor, switched at once.
const HUM: &[(&str, f32)] = &[
    ("speed", 1.0),
    ("low", 100.0),
    ("high", 300.0),
    ("tone", 1.0),
    ("sharp", 0.0),
    ("uneven", 0.0),
    ("jet", 0.0),
    ("gain", 1.0),
];

#[test]
fn a_rotor_starts_stops_and_changes_its_blades_without_a_click() {
    for seed in 0..8 {
        let mut p = Player::new("rotor", seed, HUM);
        let start = p.hold(0.5);
        let steady = corner(&p.hold(0.5));
        p.set("blades", 40.0);
        let other = p.hold(0.5);
        let stop = p.play(0.5, false, |_| 0.0);
        assert!(!p.node.keeps_sounding() && stop[stop.len() - 1] == 0.0);
        for (what, x) in [("start", start), ("blades", other), ("stop", stop)] {
            let there = corner(&x);
            assert!(there < 12.0 * steady, "{what}: {there}, usually {steady}");
        }
    }
}

#[test]
fn a_rotor_whistles_as_loud_at_every_rate() {
    let whistle = |rate| {
        let all = [("tone", 0.0), ("jet", 1.0), ("whistle", 1.0)];
        rms(&Player::at(rate, "rotor", 4, &all).hold(4.0))
    };
    let (low, high) = (whistle(48_000.0), whistle(192_000.0));
    assert!((high / low - 1.0).abs() < 0.12, "{low} and {high}");
}

#[test]
fn what_was_set_while_a_machine_stood_still_is_there_when_it_starts() {
    let start = |kind, all: &[(&str, f32)], key, from: Option<f32>, to| {
        let mut p = Player::new(kind, 3, all);
        if let Some(from) = from {
            p.set(key, from);
            p.hold(0.5);
            p.play(1.0, false, |_| 0.0);
            assert!(!p.node.keeps_sounding());
        }
        p.set(key, to);
        p.hold(0.05)
    };
    let rotor = |from| {
        let all = [("tone", 1.0), ("jet", 0.0), ("speed", 0.0)];
        brightness(&start("rotor", &all, "low", from, 2_000.0))
    };
    let engine = |from| {
        let all = [
            ("noise", 0.0),
            ("clatter", 0.0),
            ("intake", 0.0),
            ("resonance", 0.0),
            ("rough", 0.0),
            ("muffler", 1.0),
            ("load", 0.0),
        ];
        rms(&start("engine", &all, "idle", from, 4_000.0))
    };
    let (used, new) = (rotor(Some(200.0)), rotor(None));
    assert!((used / new - 1.0).abs() < 0.05, "rotor: {used} for {new}");
    let (used, new) = (engine(Some(100.0)), engine(None));
    assert!((used / new - 1.0).abs() < 0.05, "engine: {used} for {new}");
}

#[test]
fn a_soft_note_does_not_cut_the_tail_of_a_loud_one() {
    let blast: &[_] = &[("blast", 0.0), ("rumble", 1.0), ("echoes", 0.0)];
    let bells: &[_] = &[
        ("mode", 1.0),
        ("ring", 1_500.0),
        ("tone", 1.0),
        ("pitch", 400.0),
    ];
    for (kind, params) in [("blast", blast), ("particles", bells)] {
        for seed in 0..8 {
            let mut p = Player::new(kind, seed, params);
            p.hold(0.7);
            let tail = p.play(0.1, false, |_| 0.0);
            p.velocity = 0.05;
            let next = p.hold(0.01);
            let usual = tail
                .windows(2)
                .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
            let step = (next[0] - tail[tail.len() - 1]).abs();
            assert!(step < 1.5 * usual, "{kind}: {step}, usually {usual}");
        }
    }
}

#[test]
fn an_explosion_without_a_rumble_ends_when_it_is_silent() {
    let all = [("rumble", 0.0), ("size", 1.0), ("decay", 3.0)];
    let mut p = Player::new("blast", 5, &all);
    let mut quiet = 0.0;
    while p.node.keeps_sounding() || quiet == 0.0 {
        let x = p.play(0.25, true, |_| 0.0);
        let still = x.iter().all(|s| s.abs() < 1e-5);
        quiet = if still { quiet + 0.25 } else { 0.0 };
        assert!(quiet < 4.0, "held for {quiet} s of nothing");
    }
}

#[test]
fn an_engine_never_misses_a_knock() {
    let all = [
        ("cylinders", 12.0),
        ("idle", 100.0),
        ("clatter", 1.0),
        ("intake", 0.0),
        ("noise", 0.0),
    ];
    let mut p = Player::at(192_000.0, "engine", 1, &all);
    p.output = PortId::AudioOutput3;
    // Ten a second.
    for (i, x) in p.hold(40.0).chunks(57_600).enumerate() {
        assert!(rms(x) > 1e-4, "none at {} s", i as f32 * 0.3);
    }
}
