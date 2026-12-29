use super::bank::{Chunk, Drives, Edge, Lanes, GRID, TOUCHED, WIDE};
use super::*;
use crate::modules::kit::{exp2, Rng};

use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::{ModuleNode, VoiceNode};
use crate::traits::AudioNode;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn source(buffer: &[f32]) -> [ModulationSource<'_>; 1] {
    [ModulationSource {
        buffer,
        amount: 1.0,
        mod_type: ModulationType::Additive,
        transformation: ModulationTransformation::None,
    }]
}

/// The node with a keyboard in front of it.
struct Rig {
    node: VoiceNode<Plucked>,
    rate: f32,
    hz: f32,
    velocity: f32,
    gate: bool,
    /// Played into it, and put on one of its inputs.
    input: Option<fn(usize) -> f32>,
    pushed: Option<(PortId, f32)>,
    /// What the hands do to it.
    touch: Touch,
    clock: usize,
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
            input: None,
            pushed: None,
            touch: Touch::NONE,
            clock: 0,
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
        for _ in 0..blocks {
            let mut heard = [0.0; BLOCK];
            if let Some(input) = self.input {
                let from = self.clock;
                (0..BLOCK).for_each(|i| heard[i] = input(from + i));
            }
            self.clock += BLOCK;
            let (port, push) = self.pushed.unwrap_or((PortId::ParamMod1, 0.0));
            let pushed = [push; BLOCK];
            let sources = [
                (PortId::GlobalFrequency, source(&hz[..])),
                (PortId::CombinedGate, source(&gate[..])),
                (PortId::GlobalVelocity, source(&velocity[..])),
                (port, source(&pushed[..])),
                (PortId::AudioInput0, source(&heard[..])),
            ];
            let used = if self.input.is_some() { 5 } else { 4 };
            let mut inputs = Inputs::new();
            for (port, source) in &sources[..used] {
                inputs.insert(*port, source);
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut outputs = Outputs::new();
            let note = Note {
                frequency: &hz,
                key: None,
                count: 0,
                beat: Default::default(),
                touch: self.touch,
                phrase: Default::default(),
            };
            AudioNode::note(&mut self.node, &note);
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
        self.play(0.02);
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

/// The level as ears weigh it, roughly: the lows count less.
fn heard(x: &[f32]) -> f32 {
    let (mut low, cut) = (0.0, kit::one_pole(150.0, RATE));
    let high = |x: &f32| {
        low += cut * (x - low);
        x - low
    };
    rms(&x.iter().map(high).collect::<Vec<_>>())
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
fn off(x: &[f32], hz: f32, cents: f32, rate: f32) -> f32 {
    let steps = (-40..=40).map(|i| i as f32 * cents / 40.0);
    let loud = |c: &f32| at(x, hz * (c / 1200.0).exp2(), rate);
    steps.max_by(|a, b| loud(a).total_cmp(&loud(b))).unwrap()
}

/// The middle of the spectrum by power, in octaves over 1 Hz.
fn brightness(x: &[f32], rate: f32) -> f32 {
    let steps: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
    (rms(&steps) / rms(x) * rate / std::f32::consts::TAU).log2()
}

/// Every body, as `(exciter, body)`.
fn instruments() -> impl Iterator<Item = [(usize, f32); 2]> {
    (0..2 * bodies::KINDS.len()).map(|i| {
        let (exciter, body) = (i % 2, i / 2);
        [(EXCITER, exciter as f32), (BODY_TYPE, body as f32)]
    })
}

#[test]
fn every_key_is_as_loud_as_its_neighbours() {
    for of in instruments() {
        let mut rig = Rig::new(RATE, &[(VEL_LEVEL, 0.0), of[0], of[1], (VARIATION, 0.0)]);
        let levels: Vec<f32> = (28..=96)
            .map(|key| db(heard(&mono(&rig.note(key as f32, 0.6, 0.3)))))
            .collect();
        for (i, five) in levels.windows(5).enumerate() {
            let around = (five[0] + five[1] + five[3] + five[4]) / 4.0;
            let odd = five[2] - around;
            let most = if of[0].1 > 0.0 { 3.9 } else { 2.5 };
            assert!(odd.abs() < most, "key {}: {odd} dB, {of:?}", i + 30);
        }
    }
}

#[test]
fn every_body_is_in_tune_over_the_keyboard() {
    for of in instruments() {
        let mut rig = Rig::new(RATE, &[of[0], of[1], (VARIATION, 0.0), (TENSION, 0.0)]);
        let mut sum = 0.0;
        let keys = [
            28.0, 36.0, 43.0, 50.0, 55.0, 60.0, 64.0, 69.0, 74.0, 81.0, 88.0, 96.0,
        ];
        for key in keys {
            let x = mono(&rig.note(key, 0.6, 0.7));
            let cents = off(&x[1200..], hz(key), 24.0, RATE);
            assert!(cents.abs() < 5.0, "key {key}: {cents} cents, {of:?}");
            sum += cents.abs() / keys.len() as f32;
        }
        assert!(sum < 2.0, "{sum} cents, {of:?}");
    }
}

#[test]
fn harder_is_louder_and_brighter() {
    for exciter in [0.0, 1.0] {
        let mut rig = Rig::new(RATE, &[(EXCITER, exciter), (VARIATION, 0.0)]);
        for key in [40.0, 52.0, 64.0, 76.0] {
            let mut last = (-200.0, 0.0);
            for velocity in [0.1, 0.35, 0.65, 1.0] {
                let x = mono(&rig.note(key, velocity, 0.15));
                let now = (db(rms(&x)), brightness(&x, RATE));
                assert!(
                    now.0 > last.0 + 2.0,
                    "key {key}, {velocity}: {now:?} {last:?}"
                );
                assert!(
                    now.1 > last.1 + 0.02,
                    "key {key}, {velocity}: {now:?} {last:?}"
                );
                last = now;
            }
        }
    }
}

#[test]
fn nothing_sounds_until_it_is_played_and_it_ends() {
    let mut rig = Rig::new(RATE, &[(RELEASE, 0.4)]);
    assert_eq!(peak(&rig.play(0.2)[0]), 0.0);
    assert!(!AudioNode::keeps_sounding(&rig.node));
    let x = rig.note(60.0, 0.8, 0.5);
    assert!(peak(&x[0]) > 0.02);
    rig.gate = false;
    rig.play(0.1);
    assert!(AudioNode::keeps_sounding(&rig.node));
    let x = rig.play(3.0);
    assert!(!AudioNode::keeps_sounding(&rig.node));
    assert_eq!(peak(&x[0][130_000..]), 0.0);
}

/// The string that is let go of a second time takes over from the ringing one without a step.
#[test]
fn a_note_starts_over_and_ends_without_a_click() {
    for (exciter, key) in [(0.0, 45.0), (0.0, 67.0), (1.0, 60.0)] {
        let quiet = [
            (VARIATION, 0.0),
            (NOISE, 0.0),
            (RELEASE_NOISE, 0.0),
            (KNOCK, 0.0),
            (HARDNESS, 0.1),
        ];
        let mut rig = Rig::new(RATE, &quiet);
        rig.set(EXCITER, exciter);
        let step = |x: &[f32]| {
            x.windows(3)
                .map(|w| (w[0] - 2.0 * w[1] + w[2]).abs())
                .fold(0.0, f32::max)
        };
        let first = step(&rig.note(key, 0.7, 0.3)[0]);
        rig.gate = false;
        let last = step(&rig.play(0.3)[0]);
        assert!(last < 1.1 * first, "{key} ends: {last} {first}");
        rig.note(key, 0.7, 0.3);
        rig.gate = false;
        rig.play(BLOCK as f32 / RATE);
        rig.gate = true;
        for other in [key, key + 5.0] {
            rig.hz = hz(other);
            let again = step(&rig.play(0.2)[0]);
            assert!(again < 2.5 * first, "{key} again: {again} {first}");
            rig.gate = false;
            rig.play(BLOCK as f32 / RATE);
            rig.gate = true;
        }
    }
}

#[test]
fn no_two_strokes_are_alike_and_a_seed_plays_the_same() {
    let play = || {
        let mut rig = Rig::new(RATE, &[]);
        let first = mono(&rig.note(60.0, 0.7, 0.2));
        (first, mono(&rig.note(60.0, 0.7, 0.2)))
    };
    let (first, second) = play();
    assert_eq!((&first, &second), (&play().0, &play().1));
    let apart: Vec<f32> = first.iter().zip(&second).map(|(a, b)| a - b).collect();
    assert!(rms(&apart) > 0.02 * rms(&first));
    assert!((db(rms(&first)) - db(rms(&second))).abs() < 2.0);
}

#[test]
fn it_sounds_alike_at_every_sample_rate() {
    for exciter in [0.0, 1.0] {
        let settings = [
            (EXCITER, exciter),
            (VARIATION, 0.0),
            (NOISE, 0.0),
            (DAMPING, 0.7),
        ];
        let level = |rate: f32| {
            let mut rig = Rig::new(rate, &settings);
            let x = mono(&rig.note(57.0, 0.7, 0.4));
            let cents = off(&x[x.len() / 20..], 220.0, 20.0, rate);
            (db(rms(&x)), cents)
        };
        let usual = level(RATE);
        for rate in [8_000.0, 22_050.0, 44_100.0, 96_000.0, 192_000.0] {
            let (now, cents) = level(rate);
            let most = if rate < 10_000.0 { 2.0 } else { 1.0 };
            assert!((now - usual.0).abs() < most, "{rate}: {now} {}", usual.0);
            assert!(cents.abs() < 4.0, "{rate}: {cents}");
        }
    }
}

/// Whatever is turned to wherever while it plays, it stays within bounds, and it goes silent.
#[test]
fn no_setting_makes_it_run_away() {
    let params = Plucked::SPEC.params;
    let mut rng = Rng::new(77);
    let ports = [
        PortId::FrequencyMod,
        PortId::DetuneMod,
        PortId::ParamMod1,
        PortId::ParamMod2,
        PortId::ParamMod3,
        PortId::ParamMod4,
        PortId::AttackMod,
        PortId::ResonanceMod,
    ];
    for round in 0..160 {
        let rate = [8_000.0, 44_100.0, 48_000.0, 192_000.0][round % 4];
        let mut rig = Rig::new(rate, &[]);
        let end = |rng: &mut Rng, index: usize| {
            let (low, high) = (params[index].min as f32, params[index].max as f32);
            match rng.unit() {
                x if x < 0.2 => low,
                x if x > 0.8 => high,
                x => low + (high - low) * (x - 0.2) / 0.6,
            }
        };
        for index in 1..GAIN {
            let value = end(&mut rng, index);
            rig.set(index, value);
        }
        if round % 5 == 4 {
            rig.input = Some(|i| if i % 97 < 48 { 1.0 } else { -1.0 });
        }
        let mut most = 0.0f32;
        for step in 0..12 {
            rig.hz = hz(12.0 + 115.0 * rng.unit());
            rig.velocity = rng.unit();
            rig.gate = step % 3 != 2;
            let wild = [f32::NAN, f32::INFINITY, -1e9, 3.0, -0.7, 0.4][step % 6];
            rig.pushed = Some((ports[(round + step) % ports.len()], wild));
            let turned = 1 + (rng.unit() * (GAIN - 1) as f32) as usize;
            let value = end(&mut rng, turned);
            rig.set(turned, value);
            for side in rig.play(0.06) {
                assert!(side.iter().all(|x| x.is_finite()), "round {round}");
                most = most.max(peak(&side));
            }
        }
        assert!(most < 12.0, "round {round}: {most}");
        rig.gate = false;
        rig.pushed = None;
        rig.input = None;
        // (Strings are what they were when they were struck, until they are struck again.)
        rig.set(RELEASE, 0.05);
        rig.set(EXCITER, 0.0);
        rig.gate = true;
        rig.play(0.05);
        rig.gate = false;
        rig.play(2.5);
        let left = peak(&rig.play(0.1)[0]);
        assert!(
            left < 1e-3,
            "round {round}: {left} is left at {} Hz",
            rig.hz
        );
    }
}

/// What the string has: every partial's swing, by what it weighs.
fn energy(chunks: &[Chunk]) -> f32 {
    let mut sum = 0.0;
    for chunk in chunks {
        let mut one = *chunk;
        for i in 0..WIDE {
            if one.kick[i] == 0.0 {
                continue;
            }
            let angle = std::f32::consts::TAU * one.hz[i] / RATE;
            let weight = one.read[i] / one.kick[i] * angle.sin().powi(2);
            one.stretch = [0.0; WIDE];
            one.stretch[i] = weight;
            sum += one.settle();
        }
    }
    sum
}

#[test]
fn the_edge_never_gives_more_than_it_takes() {
    let mut rng = Rng::new(3);
    for round in 0..60 {
        let mut chunks = [Chunk::EMPTY; TOUCHED];
        let base = 60.0 * exp2(5.0 * rng.unit());
        let place = 0.004 * exp2(6.9 * rng.unit());
        for n in 0..TOUCHED * WIDE {
            let (chunk, i) = (&mut chunks[n / WIDE], n % WIDE);
            chunk.hz[i] = base * (n + 1) as f32;
            chunk.loss[i] = 0.0;
            let angle = std::f32::consts::PI * (n + 1) as f32 * place;
            let there = angle.sin() / angle;
            if chunk.hz[i] < 0.42 * RATE {
                (chunk.read[i], chunk.kick[i]) = (there, there * angle * angle);
                chunk.push[0][0][i] = 0.3 * rng.bipolar() / (n + 1) as f32;
            }
        }
        chunks
            .iter_mut()
            .for_each(|c| c.tune(1.0, [0.0; 3], 1.0 / RATE));
        let mut edge = Edge::default();
        (edge.hard, edge.gives, edge.gap) = (rng.unit(), 1.0, 0.3 * rng.bipolar());
        let mut one = [0.0; GRID];
        one[0] = 1.0;
        let drives = Drives {
            hands: [&one, &one],
            shake: &one,
        };
        edge.run(
            &mut chunks,
            Some(&drives),
            None,
            &mut [Lanes::splat(0.0); GRID],
        );
        let first = energy(&chunks);
        let mut most = 0.0f32;
        for _ in 0..1500 {
            edge.run(&mut chunks, None, None, &mut [Lanes::splat(0.0); GRID]);
            most = most.max(energy(&chunks));
        }
        assert!(
            most < 1.03 * first + 2e-5,
            "round {round}: {first} {most} {edge:?}"
        );
    }
}

/// Wood that gives way at every pitch: a deep fall at first, and the string goes on along the top.
#[test]
fn a_bridge_that_gives_way_takes_the_first_sound_and_leaves_the_second() {
    // The fall of a note in dB, in its first quarter of a second and in one much later.
    let falls = |prompt: f32, key: f32| {
        let mut rig = Rig::new(RATE, &[(PROMPT, prompt), (DECAY, 14.0), (KNOCK, 0.0)]);
        let x = mono(&rig.note(key, 0.7, 2.6));
        let level = |from: f32| {
            let from = (from * RATE) as usize;
            db(rms(&x[from..from + RATE as usize / 10]))
        };
        let brisk = at(&x[..RATE as usize / 4], hz(key), RATE);
        (level(0.03) - level(0.28), level(2.0) - level(2.25), brisk)
    };
    for key in [45.0, 57.0, 69.0] {
        let ((old, _, was), (new, late, is)) = (falls(0.0, key), falls(0.7, key));
        assert!(
            new > old + 2.0,
            "key {key}: {new} dB at first, without {old}"
        );
        assert!(
            late < 0.6 * new,
            "key {key}: {late} dB late, {new} at first"
        );
        // The strokes stay about as loud.
        assert!(db(is / was).abs() < 5.0, "key {key}: {}", db(is / was));
    }
}

/// A body too small for the lows gives less of them, in the string and in the knock, and leaves
/// what is far above as it was.
#[test]
fn a_small_body_leaves_the_lows_out() {
    let play = |low_cut: f32| {
        let set = [(LOW_CUT, low_cut), (VARIATION, 0.0), (NOISE, 0.0)];
        mono(&Rig::new(RATE, &set).note(45.0, 0.7, 1.0))
    };
    let (whole, small) = (play(0.0), play(250.0));
    let partial = |x: &[f32], n: f32| at(&x[4_800..9_600], n * hz(45.0), RATE);
    let less = |n: f32| db(partial(&small, n) / partial(&whole, n));
    assert!(less(1.0) < less(8.0) - 10.0, "{} {}", less(1.0), less(8.0));
    assert!(less(2.0) < less(8.0) - 4.0, "{} {}", less(2.0), less(8.0));
    let above = less(8.0) - less(12.0);
    assert!(above.abs() < 1.5, "{above}");
    // The strokes stay about as loud.
    assert!(db(heard(&small) / heard(&whole)).abs() < 4.0);
}

/// The winding takes the highs of the low strings, and what is above them stays as it was.
#[test]
fn wound_strings_lose_their_highs_and_plain_ones_do_not() {
    let late = |wound: f32, key: f32| {
        let set = [(WOUND, wound), (DAMPING, 0.2), (VARIATION, 0.0)];
        let x = mono(&Rig::new(RATE, &set).note(key, 0.7, 1.0));
        brightness(&x[12_000..36_000], RATE)
    };
    let (wound, plain) = (late(0.6, 40.0), late(0.0, 40.0));
    assert!(wound < plain - 0.2, "{wound} {plain}");
    assert!((late(0.6, 64.0) - late(0.0, 64.0)).abs() < 1e-3);
}

/// Highs that fall at first: a twentieth of a second after the stroke the high partials are
/// further down than the first one, which stays the note it was.
#[test]
fn highs_that_fall_at_first_leave_the_note_as_it_was() {
    let play = |quick: f32| {
        let set = [
            (QUICK, quick),
            (DAMPING, 0.1),
            (VARIATION, 0.0),
            (NOISE, 0.0),
        ];
        mono(&Rig::new(RATE, &set).note(64.0, 0.7, 2.0))
    };
    let (even, quick) = (play(0.0), play(1.0));
    // How much less there is of a partial. (Stiff strings have them sharp.)
    let less = |from: usize, n: f32| {
        let of = |x: &[f32]| {
            let (x, near) = (&x[from..from + 12_000], n * hz(64.0));
            at(x, near * (off(x, near, 60.0, RATE) / 1200.0).exp2(), RATE)
        };
        db(of(&even) / of(&quick))
    };
    let first = less(2_400, 1.0);
    let highs = (6..12).map(|n| less(2_400, n as f32)).sum::<f32>() / 6.0;
    assert!(first < 2.0 && highs > first + 2.0, "{first} {highs}");
    assert!(less(60_000, 1.0) < 8.0);
}

/// A string on a curved bridge: its highs last, and it stays in tune and as loud.
#[test]
fn a_curved_bridge_makes_it_buzz() {
    let settings = [
        (DAMPING, 0.3),
        (VARIATION, 0.0),
        (GAP, -0.02),
        (HARDNESS, 0.3),
    ];
    let play = |key: f32, buzz: f32| {
        let mut rig = Rig::new(RATE, &settings);
        rig.set(BUZZ, buzz);
        mono(&rig.note(key, 0.8, 1.5))
    };
    for key in [40.0, 52.0, 64.0] {
        let (clean, buzzed) = (play(key, 0.0), play(key, 1.0));
        let part = 7_200..14_400;
        let more = brightness(&buzzed[part.clone()], RATE) - brightness(&clean[part], RATE);
        assert!(more > 0.5, "{key}: {more}");
        let cents = off(&buzzed[2400..], hz(key), 24.0, RATE);
        assert!(cents.abs() < 5.0, "{key}: {cents}");
        let louder = db(heard(&buzzed[..12_000]) / heard(&clean[..12_000]));
        assert!(louder.abs() < 5.0, "{key}: {louder}");
    }
}

/// Strings of a course a little apart beat, slowly for a few cents.
#[test]
fn a_course_beats_and_octave_strings_are_an_octave_up() {
    let part = |settings: &[(usize, f32)], hz: f32| {
        let mut rig = Rig::new(RATE, &[(STRINGS, 2.0), (VARIATION, 0.0), (EXCITER, 1.0)]);
        rig.set(LOAD, 0.0);
        rig.set(BODY_TYPE, 0.0);
        settings.iter().for_each(|(i, v)| rig.set(*i, *v));
        let x = mono(&rig.note(57.0, 0.7, 2.0));
        x.chunks(4800).map(|x| at(x, hz, RATE)).collect::<Vec<_>>()
    };
    let dips = |x: &[f32]| x.windows(3).filter(|w| w[1] < 0.8 * w[0].min(w[2])).count();
    assert_eq!(dips(&part(&[(SPREAD, 0.0)], 440.0)), 0);
    // 12 cents at 440 Hz: three beats a second.
    let beats = dips(&part(&[(SPREAD, 12.0)], 440.0));
    assert!((4..=7).contains(&beats), "{beats}");
    let most = |below: f32, hz: f32| peak(&part(&[(OCTAVE_BELOW, below), (SPREAD, 9.0)], hz));
    let second = |below: f32| most(below, 440.0) / most(below, 220.0);
    let (with, without) = (second(300.0), second(100.0));
    assert!(with > 1.5 * without, "{with} {without}");
}

#[test]
fn a_hand_goes_on_as_long_as_the_key_is_down() {
    let settings = [(TREMOLO, 8.0), (DECAY, 0.3), (VARIATION, 0.2), (MUTE, 0.5)];
    let mut rig = Rig::new(RATE, &settings);
    let strokes = |x: &[f32]| {
        let levels: Vec<f32> = x.chunks(960).map(rms).collect();
        let rises = |w: &&[f32]| w[1] > w[0] && w[1] >= w[2] && w[1] > 1e-3;
        levels.windows(3).filter(rises).count()
    };
    let count = strokes(&mono(&rig.note(64.0, 0.7, 2.0)));
    assert!((14..=17).contains(&count), "{count}");
    rig.gate = false;
    assert_eq!(strokes(&mono(&rig.play(1.0))[2400..]), 0);
    // One that begins slowly does not wait for its first slow stroke when it is hurried on.
    let mut rig = Rig::new(RATE, &settings);
    rig.node.set_param(TREMOLO, 0.5);
    rig.note(64.0, 0.7, 0.1);
    rig.node.set_param(TREMOLO, 8.0);
    let count = strokes(&mono(&rig.play(1.0)));
    assert!((6..=9).contains(&count), "{count}");
}

#[test]
fn the_wind_plays_as_long_as_it_blows() {
    let settings = [
        (EXCITER, 2.0),
        (HARDNESS, 0.5),
        (RELEASE, 0.5),
        (BODY_TYPE, 0.0),
    ];
    let mut rig = Rig::new(RATE, &settings);
    let x = mono(&rig.note(45.0, 0.8, 8.0));
    let level = |s: usize| db(rms(&x[s * 48_000..][..48_000]));
    for s in 2..8 {
        assert!((-50.0..-8.0).contains(&level(s)), "{s}: {}", level(s));
    }
    rig.gate = false;
    let x = mono(&rig.play(6.0));
    assert!(peak(&x[260_000..]) < 1e-4);
}

#[test]
fn a_sound_makes_the_strings_ring() {
    let mut rig = Rig::new(RATE, &[(RELEASE, 4.0), (DAMPING, 0.2)]);
    let tone = |i: usize| 0.3 * sin_cycle_at(i, 220.0);
    rig.hz = 220.0;
    rig.input = Some(tone);
    rig.play(3.0);
    let level = db(rms(&mono(&rig.play(0.2))));
    assert!((-40.0..0.0).contains(&level), "{level}");
    rig.input = None;
    let left = db(rms(&mono(&rig.play(0.2))));
    assert!(left > level - 12.0, "{left} {level}");
}

fn sin_cycle_at(i: usize, hz: f32) -> f32 {
    (std::f64::consts::TAU * hz as f64 * i as f64 / RATE as f64).sin() as f32
}

/// A finger that comes down on the ringing string or leaves it is a note, as loud as it is asked
/// for; a pitch that jumps without a word of it is a retuned string, as it always was.
#[test]
fn a_finger_on_the_neck_strikes_the_string() {
    let set = [(VEL_LEVEL, 0.0), (BODY_TYPE, 2.0), (DAMPING, 0.156)];
    let mut rig = Rig::new(RATE, &set);
    let level = |x: &[Vec<f32>; 2]| db(heard(&mono(x)[..7_200]));
    let picked = level(&rig.note(62.0, 0.8, 0.3));
    let mut next = |to: f32, touch: Touch| {
        rig.touch = Touch::NONE;
        rig.note(60.0, 0.8, 5.0);
        (rig.touch, rig.hz) = (touch, hz(to));
        level(&rig.play(0.3)) - picked
    };
    let finger = |force: u8, louder: f32| Touch {
        reached: Reached::Hammered,
        fingered: true,
        force,
        louder,
        ..Touch::NONE
    };
    let retuned = next(62.0, Touch::NONE);
    let (up, down) = (next(62.0, finger(100, 0.0)), next(58.0, finger(100, 0.0)));
    let soft = next(62.0, finger(100, -1.0));
    assert!((-10.0..-2.0).contains(&up), "{up}");
    assert!((-7.0..1.0).contains(&down), "{down}");
    assert!((soft - up + 6.0).abs() < 2.0, "{soft} against {up}");
    assert!(retuned < up - 8.0, "{retuned} against {up}");
}
