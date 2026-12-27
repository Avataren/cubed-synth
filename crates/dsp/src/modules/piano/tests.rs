use super::*;

use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::{ModuleNode, VoiceNode};
use crate::traits::AudioNode;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

/// The node with a keyboard in front of it.
struct Rig {
    node: VoiceNode<Piano>,
    rate: f32,
    hz: f32,
    velocity: f32,
    gate: bool,
}

impl Rig {
    fn new(rate: f32, settings: &[(usize, f32)]) -> Rig {
        let ctx = Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed: 5,
        };
        let mut rig = Rig {
            node: VoiceNode::new(&ctx),
            rate,
            hz: 220.0,
            velocity: 0.8,
            gate: false,
        };
        for (index, value) in settings {
            rig.set(*index, *value);
        }
        rig
    }

    fn set(&mut self, index: usize, value: f32) {
        ModuleNode::set_param(&mut self.node, index, value);
    }

    /// Both sides of the next `seconds`.
    fn play(&mut self, seconds: f32) -> [Vec<f32>; 2] {
        let blocks = (seconds * self.rate / BLOCK as f32).round() as usize;
        let mut out = [Vec::new(), Vec::new()];
        let gate = [self.gate as u8 as f32; BLOCK];
        let (hz, velocity) = ([self.hz; BLOCK], [self.velocity; BLOCK]);
        let source = |buffer| {
            [ModulationSource {
                buffer,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }]
        };
        let sources = [
            (PortId::GlobalFrequency, source(&hz[..])),
            (PortId::CombinedGate, source(&gate[..])),
            (PortId::GlobalVelocity, source(&velocity[..])),
        ];
        let mut inputs = Inputs::new();
        for (port, source) in &sources {
            inputs.insert(*port, source);
        }
        for _ in 0..blocks {
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left);
            outputs.insert(PortId::AudioOutput1, &mut right);
            self.node.process(&inputs, &mut outputs, BLOCK);
            out[0].extend_from_slice(&left);
            out[1].extend_from_slice(&right);
        }
        out
    }

    /// A key from the first frame on, on strings that are still.
    fn note(&mut self, key: f32, velocity: f32, seconds: f32) -> [Vec<f32>; 2] {
        self.gate = false;
        AudioNode::reset(&mut self.node);
        self.play(0.05);
        self.hz = hz(key);
        self.velocity = velocity;
        self.gate = true;
        self.play(seconds)
    }
}

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

fn mono([left, right]: &[Vec<f32>; 2]) -> Vec<f32> {
    left.iter().zip(right).map(|(l, r)| 0.5 * (l + r)).collect()
}

/// How much of a pitch there is in `x`, under a window without edges.
fn at(x: &[f32], hz: f32, rate: f32) -> f32 {
    let (mut re, mut im, mut all) = (0.0f64, 0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        let t = i as f64 / x.len() as f64;
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * t).cos();
        let angle = std::f64::consts::TAU * hz as f64 * i as f64 / rate as f64;
        re += w * *v as f64 * angle.cos();
        im += w * *v as f64 * angle.sin();
        all += w;
    }
    ((re * re + im * im).sqrt() * 2.0 / all) as f32
}

/// The strongest pitch within `cents` of `hz`, as cents from it.
fn off(x: &[f32], hz: f32, cents: f32) -> f32 {
    let steps = (-60..=60).map(|i| i as f32 * cents / 60.0);
    let loud = |c: &f32| at(x, hz * (c / 1200.0).exp2(), RATE);
    steps.max_by(|a, b| loud(a).total_cmp(&loud(b))).unwrap()
}

/// The middle of the spectrum by power, in octaves over 1 Hz.
fn brightness(x: &[f32], rate: f32) -> f32 {
    let steps: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
    (rms(&steps) / rms(x) * rate / std::f32::consts::TAU).log2()
}

#[test]
fn every_key_is_as_loud_as_its_neighbours() {
    for exciter in [0.0, 1.0] {
        let mut rig = Rig::new(RATE, &[(VEL_LEVEL, 0.0), (EXCITER, exciter)]);
        let levels: Vec<f32> = (24..=104)
            .map(|key| db(rms(&mono(&rig.note(key as f32, 0.6, 0.4)))))
            .collect();
        for (i, five) in levels.windows(5).enumerate() {
            let around = (five[0] + five[1] + five[3] + five[4]) / 4.0;
            let odd = five[2] - around;
            assert!(odd.abs() < 3.0, "key {}: {odd} dB, {exciter}", i + 26);
        }
    }
}

#[test]
fn the_middle_is_in_tune_and_high_partials_are_sharp() {
    let mut rig = Rig::new(RATE, &[]);
    for key in [40.0, 48.0, 55.0, 60.0, 64.0, 69.0, 76.0] {
        let x = mono(&rig.note(key, 0.6, 1.2));
        let cents = off(&x[4800..], hz(key), 20.0);
        assert!(cents.abs() < 5.0, "key {key}: {cents} cents");
    }
    let x = mono(&rig.note(45.0, 0.8, 1.0));
    let tenth = off(&x[..24_000], 10.0 * hz(45.0), 60.0);
    assert!((3.0..40.0).contains(&tenth), "{tenth}");
    let mut limp = Rig::new(RATE, &[(STIFFNESS, 0.0)]);
    let x = mono(&limp.note(45.0, 0.8, 1.0));
    let tenth = off(&x[..24_000], 10.0 * hz(45.0), 60.0);
    assert!(tenth.abs() < 4.0, "{tenth}");
}

/// Quick at first and slow afterwards, and the high partials gone before the low ones.
#[test]
fn a_note_dies_in_two_stages_and_darkens() {
    let mut rig = Rig::new(RATE, &[]);
    for key in [52.0, 60.0, 67.0, 72.0] {
        let x = mono(&rig.note(key, 0.7, 4.0));
        let level = |s: f32| db(rms(&x[(s * RATE) as usize..][..4800]));
        let first = (level(0.05) - level(0.45)) / 0.4;
        let second = level(1.0) - level(2.0);
        assert!(
            first > 1.5 * second && second > 0.5,
            "{key}: {first} {second}"
        );
        let early = brightness(&x[2400..12_000], RATE);
        let late = brightness(&x[72_000..96_000], RATE);
        assert!(late < early - 0.1, "{key}: {early} {late}");
    }
}

#[test]
fn harder_is_louder_and_brighter_and_a_quill_does_not_care() {
    let mut rig = Rig::new(RATE, &[]);
    for key in [28.0, 48.0, 60.0, 72.0] {
        let mut last = (-200.0, -10.0);
        for velocity in [0.1, 0.3, 0.55, 0.8, 1.0] {
            let x = mono(&rig.note(key, velocity, 0.3));
            let now = (db(rms(&x)), brightness(&x, RATE));
            assert!(now.0 > last.0 + 1.0, "{key} {velocity}: {now:?} {last:?}");
            assert!(now.1 > last.1 + 0.01, "{key} {velocity}: {now:?} {last:?}");
            last = now;
        }
    }
    let mut rig = Rig::new(
        RATE,
        &[(EXCITER, 1.0), (VEL_HARDNESS, 0.0), (VEL_LEVEL, 0.0)],
    );
    let [soft, hard] = [0.1, 1.0].map(|v| mono(&rig.note(60.0, v, 0.3)));
    assert!((db(rms(&soft)) - db(rms(&hard))).abs() < 0.5);
    let [soft, hard] = [soft, hard].map(|x| brightness(&x, RATE));
    assert!((soft - hard).abs() < 0.1, "{soft} {hard}");
}

/// A host without velocities gets a full note, but not one struck with all one's might.
#[test]
fn untold_it_is_struck_neither_softly_nor_hard() {
    let mut rig = Rig::new(RATE, &[(VARIATION, 0.0)]);
    let [soft, untold, hard] = [0.1, 0.0, 1.0].map(|v| {
        let x = mono(&rig.note(60.0, v, 0.3));
        (db(rms(&x)), brightness(&x, RATE))
    });
    assert!((untold.0 - hard.0).abs() < 2.0, "{untold:?} {hard:?}");
    assert!(
        untold.1 > soft.1 + 0.1 && untold.1 < hard.1 - 0.1,
        "{untold:?}"
    );
}

/// The noise of the blow is soon gone and never near as loud as the note.
#[test]
fn the_blow_is_heard_under_the_first_moment_only() {
    for (exciter, key) in [(0.0, 60.0), (0.0, 84.0), (0.0, 100.0), (1.0, 60.0)] {
        let [bare, with] = [0.0, 0.5].map(|knock| {
            let mut rig = Rig::new(RATE, &[(EXCITER, exciter), (KNOCK, knock)]);
            mono(&rig.note(key, 0.7, 1.0))
        });
        let blow: Vec<f32> = bare.iter().zip(&with).map(|(a, b)| b - a).collect();
        let under = |from: usize, to: usize| db(rms(&blow[from..to])) - db(rms(&bare[..4800]));
        let (first, later) = (under(0, 2400), under(24_000, 28_800));
        assert!(first > -45.0 && first < -8.0, "{key}: {first}");
        assert!(later < first - 20.0, "{key}: {first} {later}");
    }
}

#[test]
fn dampers_stop_the_middle_soon_the_bass_later_and_the_top_not_at_all() {
    let mut rig = Rig::new(RATE, &[(RELEASE_NOISE, 0.0)]);
    let mut left = |key: f32| {
        let x = mono(&rig.note(key, 0.7, 0.5));
        rig.gate = false;
        let after = mono(&rig.play(0.4));
        db(rms(&after[9600..14_400])) - db(rms(&x[x.len() - 4800..]))
    };
    let (bass, middle, top) = (left(28.0), left(64.0), left(93.0));
    assert!(middle < -30.0, "{middle}");
    assert!(bass > middle + 8.0 && bass < -8.0, "{bass} {middle}");
    assert!(top > -15.0, "{top}");
}

#[test]
fn two_strikes_are_alike_but_not_the_same() {
    let mut rig = Rig::new(RATE, &[]);
    let first = mono(&rig.note(60.0, 0.7, 0.3));
    for _ in 0..8 {
        let next = mono(&rig.note(60.0, 0.7, 0.3));
        assert!(first != next);
        assert!((db(rms(&first)) - db(rms(&next))).abs() < 1.0);
        let (a, b) = (brightness(&first, RATE), brightness(&next, RATE));
        assert!((a - b).abs() < 0.15, "{a} {b}");
    }
}

/// The biggest step of a step: what a click is made of.
fn roughest(x: &[f32]) -> f32 {
    x.windows(3)
        .map(|w| (w[0] - 2.0 * w[1] + w[2]).abs())
        .fold(0.0, f32::max)
}

#[test]
fn strings_that_ring_are_struck_again_or_move_to_another_key_without_a_click() {
    for to in [60.0, 67.0, 36.0] {
        let mut rig = Rig::new(RATE, &[]);
        let one = rig.note(60.0, 0.9, 0.4);
        rig.gate = false;
        let gone = rig.play(0.03);
        rig.gate = true;
        rig.hz = hz(to);
        let again = rig.play(0.4);
        let usual = Rig::new(RATE, &[]).note(to, 0.9, 0.4);
        let limit = 1.5 * roughest(&one[0]).max(roughest(&usual[0]));
        let step = roughest(&gone[0]).max(roughest(&again[0]));
        assert!(step < limit, "to {to}: {step}, usually {limit}");
        // And it is the new key's note.
        let x = mono(&again);
        assert!(off(&x[7200..], hz(to), 30.0).abs() < 8.0);
    }
}

#[test]
fn the_pitch_follows_a_bend() {
    let mut rig = Rig::new(RATE, &[]);
    rig.note(57.0, 0.7, 0.3);
    rig.hz = hz(59.0);
    let x = mono(&rig.play(0.8));
    assert!(off(&x[4800..], hz(59.0), 40.0).abs() < 6.0);
}

/// Both sides together are as full as each: nothing is lost where they are added up.
#[test]
fn it_is_whole_in_mono() {
    let mut rig = Rig::new(RATE, &[(WIDTH, 1.0)]);
    for key in 28..=96 {
        let x = rig.note(key as f32, 0.7, 0.5);
        let both = (0.5 * (rms(&x[0]).powi(2) + rms(&x[1]).powi(2))).sqrt();
        let lost = db(both) - db(rms(&mono(&x)));
        assert!(lost < 2.0, "{key}: {lost}");
    }
}

/// The ears hear a string's partials apart, more in the treble than in the bass. All of it
/// cancels where the sides are added up, and at no width there is none.
#[test]
fn the_width_is_beside_the_sound_and_not_in_it() {
    let alike = |x: &[Vec<f32>; 2]| {
        let both: f32 = x[0].iter().zip(&x[1]).map(|(l, r)| l * r).sum();
        both / (x[0].len() as f32 * rms(&x[0]) * rms(&x[1]))
    };
    // (Nor is a key heard from its place on the keyboard then.)
    let still = [(VARIATION, 0.0), (PICKUP, 0.0)];
    let [mut wide, mut narrow] =
        [1.0, 0.0].map(|w| Rig::new(RATE, &[still[0], still[1], (WIDTH, w)]));
    for (key, less) in [(33.0, 0.99), (60.0, 0.95), (84.0, 0.9)] {
        let [a, b] = [&mut wide, &mut narrow].map(|rig| rig.note(key, 0.7, 0.4));
        assert!(alike(&a) < less, "{key}: {}", alike(&a));
        assert!(alike(&b) > 0.9999, "{key}: {}", alike(&b));
        let (a, b) = (mono(&a), mono(&b));
        let apart = a.iter().zip(&b).map(|(x, y)| x - y).collect::<Vec<_>>();
        assert!(
            rms(&apart) < 1e-3 * rms(&b),
            "{key}: {}",
            rms(&apart) / rms(&b)
        );
    }
}

/// A strike in a voice without its gate is heard, and in the end there is nothing.
#[test]
fn a_note_ends() {
    let mut rig = Rig::new(RATE, &[]);
    rig.note(60.0, 1.0, 0.5);
    rig.gate = false;
    assert!(rig.node.keeps_sounding());
    rig.play(3.0);
    assert!(!rig.node.keeps_sounding());
    assert_eq!(peak(&rig.play(0.1)[0]), 0.0);
}

#[test]
fn any_setting_at_any_rate_is_a_sound() {
    let params = Piano::SPEC.params;
    for rate in [8000.0, 44_100.0, 96_000.0, 192_000.0] {
        for (key, velocity) in [(0.0, 1.0), (24.0, 0.01), (60.0, 1.0), (127.0, 1.0)] {
            for end in 0..2 {
                let mut rig = Rig::new(rate, &[]);
                for exciter in [0.0, 1.0] {
                    for (index, param) in params.iter().enumerate().skip(2) {
                        let ends = [param.min as f32, param.max as f32];
                        rig.set(index, ends[(index + end) % 2]);
                    }
                    rig.set(EXCITER, exciter);
                    rig.set(GAIN, 1.0);
                    let struck = rig.note(key, velocity, 0.2);
                    rig.gate = false;
                    let after = rig.play(0.1);
                    for x in struck.iter().chain(&after) {
                        assert!(x.iter().all(|v| v.is_finite() && v.abs() < 20.0));
                    }
                }
            }
        }
    }
}

/// The same note at another rate is the same note.
#[test]
fn the_rate_changes_nothing_one_hears() {
    let [a, b] = [44_100.0, 96_000.0].map(|rate| {
        let x = mono(&Rig::new(rate, &[(VARIATION, 0.0)]).note(52.0, 0.8, 0.5));
        (db(rms(&x)), brightness(&x, rate))
    });
    assert!((a.0 - b.0).abs() < 0.5, "{a:?} {b:?}");
    assert!((a.1 - b.1).abs() < 0.1, "{a:?} {b:?}");
}

/// `cargo test --release -p cubed-dsp --lib piano::tests::cost -- --ignored --nocapture`
#[test]
#[ignore]
fn cost() {
    let mut rig = Rig::new(RATE, &[]);
    for key in [24.0, 36.0, 48.0, 60.0, 72.0, 84.0, 96.0] {
        let mut line = format!("key {key}:");
        for (from, to) in [(0.0, 0.1), (0.1, 0.5), (0.5, 1.5), (1.5, 4.0)] {
            let mut best = f64::MAX;
            for _ in 0..5 {
                rig.note(key, 0.7, from);
                let start = std::time::Instant::now();
                rig.play(to - from);
                let blocks = (to - from) as f64 * RATE as f64 / BLOCK as f64;
                best = best.min(start.elapsed().as_secs_f64() * 1e6 / blocks);
            }
            line += &format!("  {from}-{to} s {best:.2} us");
        }
        println!("{line}");
    }
}

/// What the first block of a note takes, in which its modes are set up.
#[test]
#[ignore]
fn blow_cost() {
    let mut rig = Rig::new(RATE, &[]);
    for key in [24.0, 36.0, 48.0, 60.0, 72.0, 84.0, 96.0] {
        let mut best = f64::MAX;
        for _ in 0..50 {
            rig.gate = false;
            AudioNode::reset(&mut rig.node);
            rig.play(0.01);
            rig.hz = hz(key);
            rig.gate = true;
            let start = std::time::Instant::now();
            rig.play(BLOCK as f32 / RATE);
            best = best.min(start.elapsed().as_secs_f64() * 1e6);
        }
        println!("key {key}: first block {best:.1} us");
    }
}

#[test]
fn the_board_builds_under_the_hammer_but_leaves_the_sustain_alone() {
    for rate in [32_000.0, 48_000.0, 96_000.0] {
        let play = |bloom| mono(&Rig::new(rate, &[(BLOOM, bloom)]).note(52.0, 0.7, 0.5));
        let (plain, board) = (play(0.0), play(1.0));
        let hit = (0.03 * rate) as usize;
        let held = (0.3 * rate) as usize;
        assert!(rms(&board[..hit]) < 0.85 * rms(&plain[..hit]));
        assert!((rms(&board[held..]) / rms(&plain[held..]) - 1.0).abs() < 0.01);
    }
}
