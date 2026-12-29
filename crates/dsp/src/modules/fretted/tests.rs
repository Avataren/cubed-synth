use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::touch::Reached;

mod each;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
/// A bass of four strings, picked over its pickup.
const BASS: [(usize, f32); 4] = [
    (LOW, 28.0),
    (POSITION, 0.2),
    (TONE, 3_000.0),
    (ACTION, 0.75),
];

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

struct Rig {
    node: Fretted,
    rate: f32,
}

impl Rig {
    fn new(rate: f32, seed: u64, set: &[(usize, f32)]) -> Rig {
        let mut node = Fretted::new(&Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed,
        });
        for (index, param) in Fretted::SPEC.params.iter().enumerate() {
            node.set_param(index, param.default as f32);
        }
        for (index, value) in set {
            node.set_param(*index, *value);
        }
        Rig { node, rate }
    }

    /// `seconds` of what is played: key, gate and velocity at every moment.
    fn play(&mut self, seconds: f32, at: impl Fn(f32) -> (f32, bool, f32)) -> Vec<f32> {
        let mut out = Vec::new();
        for start in (0..(seconds * self.rate) as usize).step_by(BLOCK) {
            let of = |i: usize| at((start + i) as f32 / self.rate);
            let lanes: [(PortId, [f32; BLOCK]); 3] = [
                (
                    PortId::GlobalFrequency,
                    std::array::from_fn(|i| hz(of(i).0)),
                ),
                (
                    PortId::CombinedGate,
                    std::array::from_fn(|i| of(i).1 as u32 as f32),
                ),
                (PortId::GlobalVelocity, std::array::from_fn(|i| of(i).2)),
            ];
            let sources = lanes.each_ref().map(|(_, lane)| {
                [ModulationSource {
                    buffer: lane,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }]
            });
            let mut inputs = Inputs::new();
            for ((port, _), source) in lanes.iter().zip(&sources) {
                inputs.insert(*port, source);
            }
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut l);
            outputs.insert(PortId::AudioOutput1, &mut r);
            self.node.render(&inputs, &mut outputs, BLOCK);
            out.extend(l.iter().zip(r).map(|(l, r)| 0.5 * (l + r)));
        }
        out
    }

    fn note(&mut self, key: f32, velocity: f32, on: f32, off: f32) -> Vec<f32> {
        self.play(on + off, |t| (key, t < on, velocity))
    }
}

/// The loudness in dB from one second to another.
fn level(x: &[f32], rate: f32, from: f32, to: f32) -> f32 {
    let x = &x[(from * rate) as usize..(to * rate) as usize];
    let power = x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32;
    10.0 * (power + 1e-20).log10()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, x| m.max(x.abs()))
}

/// What there is of `hz` in a stretch of sound (through a window): size and phase.
fn line_at(x: &[f32], rate: f32, from: f32, seconds: f32, hz: f32) -> (f64, f64) {
    let first = (from * rate) as usize;
    let n = (seconds * rate) as usize;
    let step = std::f64::consts::TAU * hz as f64 / rate as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for i in 0..n {
        let window = 1.0 - (std::f64::consts::TAU * i as f64 / n as f64).cos();
        let (sin, cos) = (step * (first + i) as f64).sin_cos();
        let x = window * x[first + i] as f64 / n as f64;
        re += x * cos;
        im -= x * sin;
    }
    (re.hypot(im), im.atan2(re))
}

/// How many cents a partial that should be at `hz` is off, from how its phase runs away.
fn off(x: &[f32], rate: f32, from: f32, hz: f32) -> f32 {
    let (window, apart) = (0.25, 0.05);
    let (_, one) = line_at(x, rate, from, window, hz);
    let (_, two) = line_at(x, rate, from + apart, window, hz);
    let tau = std::f64::consts::TAU;
    let turn = (two - one + 3.0 * tau / 2.0).rem_euclid(tau) - tau / 2.0;
    1200.0 * (1.0 + turn as f32 / tau as f32 / apart / hz).log2()
}

/// How much of a sound is above `hz`, against all of it, in dB.
fn above(x: &[f32], hz: f32, from: f32, to: f32) -> f32 {
    let c = 1.0 - (-std::f32::consts::TAU * hz / RATE).exp();
    let (mut one, mut two) = (0.0, 0.0);
    let high = x.iter().map(|x| {
        one += c * (x - one);
        two += c * (x - one - two);
        x - one - two
    });
    let high: Vec<f32> = high.collect();
    level(&high, RATE, from, to) - level(x, RATE, from, to)
}

#[test]
fn it_is_in_tune_from_one_end_to_the_other() {
    for (set, keys) in [(&[][..], 40..=100), (&BASS[..], 24..=72)] {
        for key in keys.step_by(7) {
            let mut rig = Rig::new(RATE, 1, set);
            let x = rig.note(key as f32, 0.5, 1.2, 0.0);
            let cents = off(&x, RATE, 0.7, hz(key as f32));
            assert!(cents.abs() < 3.5, "key {key}: {cents} cents");
        }
    }
    // At other rates, bent, muted, and as a harmonic.
    for rate in [22_050.0, 44_100.0, 96_000.0] {
        let x = Rig::new(rate, 1, &[]).note(64.0, 0.5, 1.2, 0.0);
        let cents = off(&x, rate, 0.7, hz(64.0));
        assert!(cents.abs() < 3.5, "{rate}: {cents}");
    }
    let mut rig = Rig::new(RATE, 1, &[]);
    let x = rig.play(2.0, |t| {
        (57.0 + 2.0 * (4.0 * t - 1.0).clamp(0.0, 1.0), true, 0.6)
    });
    let cents = off(&x, RATE, 1.5, hz(59.0));
    assert!(cents.abs() < 3.5, "bent: {cents}");
    let x = Rig::new(RATE, 1, &[(MUTE, 0.4)]).note(45.0, 0.5, 0.8, 0.0);
    let cents = off(&x, RATE, 0.1, hz(45.0));
    assert!(cents.abs() < 6.0, "muted: {cents}");
    for n in 2..=5 {
        let x = Rig::new(RATE, 1, &[(HARMONIC, n as f32)]).note(71.0, 0.5, 1.2, 0.0);
        let cents = off(&x, RATE, 0.7, hz(71.0));
        assert!(cents.abs() < 3.5, "harmonic {n}: {cents}");
    }
}

#[test]
fn a_hard_pluck_starts_sharp_and_sinks() {
    let x = Rig::new(RATE, 1, &[(TENSION, 1.0)]).note(40.0, 1.0, 3.0, 0.0);
    let (first, last) = (off(&x, RATE, 0.02, hz(40.0)), off(&x, RATE, 2.6, hz(40.0)));
    assert!(first > last + 15.0 && first < 130.0, "{first} {last}");
    assert!(last.abs() < 12.0, "{last}");
}

#[test]
fn every_key_is_about_as_loud_and_no_stroke_is_like_the_last() {
    for (set, keys) in [(&[][..], 40..=88), (&BASS[..], 28..=60)] {
        let mut all = Vec::new();
        for key in keys.step_by(4) {
            let mut rig = Rig::new(RATE, 3, set);
            let strokes: Vec<f32> = (0..5)
                .map(|_| level(&rig.note(key as f32, 0.7, 0.3, 0.7), RATE, 0.0, 0.3))
                .collect();
            let least = strokes.iter().fold(f32::MAX, |a, b| a.min(*b));
            let most = strokes.iter().fold(f32::MIN, |a, b| a.max(*b));
            assert!(most - least < 2.0, "key {key}: {strokes:?}");
            assert!(strokes[0] != strokes[1]);
            all.push(strokes.iter().sum::<f32>() / 5.0);
        }
        let least = all.iter().fold(f32::MAX, |a, b| a.min(*b));
        let most = all.iter().fold(f32::MIN, |a, b| a.max(*b));
        assert!(most - least < 5.0, "{all:?}");
        for pair in all.windows(2) {
            assert!((pair[1] - pair[0]).abs() < 2.5, "{all:?}");
        }
    }
}

#[test]
fn harder_is_louder_and_brighter() {
    for set in [&[][..], &BASS[..]] {
        let of = |velocity: f32| {
            let x = Rig::new(RATE, 2, set).note(45.0, velocity, 0.5, 0.0);
            (level(&x, RATE, 0.0, 0.4), above(&x, 1_500.0, 0.01, 0.2))
        };
        let steps = [0.1, 0.35, 0.7, 1.0].map(of);
        for pair in steps.windows(2) {
            assert!(pair[1].0 > pair[0].0 + 1.5, "{steps:?}");
            assert!(pair[1].1 > pair[0].1 + 0.4, "{steps:?}");
        }
        assert!(steps[3].1 > steps[0].1 + 5.0, "{steps:?}");
    }
}

/// The tension beats with the two directions of a string, and the length with the tension: a line
/// that is read faster and slower must not live on that.
#[test]
fn a_long_note_loses_its_highs_and_never_finds_them_again() {
    let hard = [(TENSION, 1.0), (TURN, 1.0), (DAMPING, 0.2), (DECAY, 60.0)];
    for key in [40.0, 48.0, 52.0, 64.0] {
        for stiffness in [0.0, 0.5] {
            let set = [&hard[..], &[(STIFFNESS, stiffness)]].concat();
            let x = Rig::new(RATE, 2, &set).note(key, 1.0, 6.0, 0.0);
            let highs = |at: f32| {
                let whole = level(&x, RATE, at, at + 0.5);
                whole + above(&x, 6_000.0, at, at + 0.5)
            };
            let all = [0.5, 2.0, 3.5, 5.4].map(highs);
            for pair in all.windows(2) {
                assert!(pair[1] < pair[0] + 1.0, "key {key}, {stiffness}: {all:?}");
            }
        }
    }
}

/// The two directions a string swings in: a fall that is fast first and slow behind it.
#[test]
fn a_note_falls_fast_and_then_slowly() {
    for key in [40.0, 52.0, 64.0] {
        let x = Rig::new(RATE, 2, &[(TURN, 0.6)]).note(key, 0.5, 5.0, 0.0);
        let falls = |at: f32| level(&x, RATE, at, at + 0.4) - level(&x, RATE, at + 1.0, at + 1.4);
        let (early, late) = (falls(0.0), falls(3.4));
        assert!(
            early > 1.3 * late && late > 0.5,
            "key {key}: {early} {late}"
        );
    }
}

/// The neck takes the most of a wide swing, and only of its beginning.
#[test]
fn a_hard_stroke_falls_deeper_at_first_than_a_soft_one() {
    let falls = |prompt: f32, velocity: f32| {
        let set = [&BASS[..], &[(PROMPT, prompt), (ANGLE, 0.7)]].concat();
        let x = Rig::new(RATE, 1, &set).note(38.0, velocity, 2.6, 0.0);
        let level = |at: f32| level(&x, RATE, at, at + 0.1);
        (level(0.02) - level(0.2), level(2.2) - level(2.38))
    };
    let (without, _) = falls(0.0, 1.0);
    let ((soft, _), (hard, late)) = (falls(0.5, 0.2), falls(0.5, 1.0));
    assert!(hard > without + 2.5, "{hard} dB, without {without}");
    assert!(hard > soft + 1.0, "{hard} dB when hard, {soft} when soft");
    assert!(late < 0.5 * hard, "{late} dB late, {hard} at first");
}

/// Neither the frets, nor the palm, nor a thumb that hits as hard as it can give the string
/// more than they take.
#[test]
fn what_touches_the_string_only_takes() {
    for wood in [0.0, 1.0] {
        for (strike, impact) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let set = [
                (BOARD, wood),
                (ACTION, 0.0),
                (CLATTER, 1.0),
                (STRIKE, strike),
                (IMPACT, impact),
                (SCRATCH, 0.0),
                (TENSION, 0.0),
                (LOW, 28.0),
            ];
            let mut rig = Rig::new(RATE, 2, &set);
            let mut last = f32::MAX;
            for beat in 0..50 {
                let mut most = 0.0f32;
                for _ in 0..16 {
                    rig.play(BLOCK as f32 / RATE, |_| (31.0, true, 1.0));
                    most = most.max(rig.node.core.power());
                }
                assert!(beat < 2 || most < 1.01 * last, "{beat}: {last} {most}");
                last = most;
            }
            assert!(last < 0.02, "{last}");
        }
    }
}

#[test]
fn a_string_low_over_the_frets_clatters() {
    let bright = |set: &[(usize, f32)]| {
        let all = [&BASS[..], &[(HARDNESS, 0.3), (SCRATCH, 0.0)][..], set].concat();
        let x = Rig::new(RATE, 2, &all).note(33.0, 0.9, 1.0, 0.0);
        above(&x, 800.0, 0.1, 0.4)
    };
    let free = bright(&[(CLATTER, 0.0)]);
    let low = bright(&[(CLATTER, 0.8), (ACTION, 0.4)]);
    let wood = bright(&[(CLATTER, 0.8), (ACTION, 0.4), (BOARD, 1.0)]);
    assert!(low > free + 8.0, "{free} {low}");
    assert!(wood > free + 5.0, "{free} {wood}");
}

/// A slapped string: the thumb throws it on the frets.
const SLAP: [(usize, f32); 7] = [
    (LOW, 28.0),
    (STRIKE, 1.0),
    (HARDNESS, 0.1),
    (SCRATCH, 0.0),
    (POSITION, 0.45),
    (ACTION, 0.0),
    (CLATTER, 0.2),
];

#[test]
fn impact_excites_the_winding_only_on_contact() {
    let play = |impact, velocity| {
        let set = [
            &SLAP[..],
            &[(CLATTER, 0.01), (RASP, 0.18), (IMPACT, impact)],
        ]
        .concat();
        Rig::new(RATE, 5, &set).note(36.0, velocity, 0.5, 0.0)
    };
    assert_eq!(play(0.0, 0.05), play(1.0, 0.05));
    let crack = |impact| above(&play(impact, 0.9), 3_500.0, 0.006, 0.035);
    assert!(crack(0.06) > crack(0.0) + 6.0);
}

/// Compare the same audible band at each rate, averaging over several strokes.
#[test]
fn fret_rasp_keeps_its_level_across_sample_rates() {
    let set = [
        &SLAP[..],
        &[
            (CLATTER, 0.01),
            (RASP, 0.25),
            (IMPACT, 0.05),
            (TONE, 9000.0),
        ],
    ]
    .concat();
    let crack = |rate| {
        let mut power = 0.0;
        for seed in 1..=4 {
            let x = Rig::new(rate, seed, &set).note(36.0, 0.9, 0.05, 0.0);
            for bin in 80..160 {
                let hz = bin as f32 / 0.02;
                power += line_at(&x, rate, 0.005, 0.02, hz).0.powi(2);
            }
        }
        10.0 * power.log10()
    };
    let reference = crack(RATE);
    for rate in [44_100.0, 96_000.0, 192_000.0] {
        let change = crack(rate) - reference;
        assert!(change.abs() < 2.0, "{rate} Hz: {change} dB");
    }
}

/// The thumb is soft and only the winding on the frets is not: first a thump, then the crack, and
/// then the tone.
#[test]
fn a_slap_thumps_and_then_cracks() {
    for key in [28.0, 38.0, 50.0] {
        let slap = |rasp: f32, velocity: f32| {
            let all = [&SLAP[..], &[(RASP, rasp)]].concat();
            Rig::new(RATE, 5, &all).note(key, velocity, 0.6, 0.0)
        };
        let (dull, rough) = (slap(0.0, 0.8), slap(0.35, 0.8));
        let crack = |x: &[f32]| above(x, 3_500.0, 0.008, 0.03);
        assert!(crack(&rough) > crack(&dull) + 6.0, "key {key}");
        let (thump, later) = (
            above(&rough, 3_500.0, 0.0, 0.004),
            above(&rough, 3_500.0, 0.25, 0.5),
        );
        assert!(crack(&rough) > thump + 6.0, "key {key}: {thump}");
        assert!(crack(&rough) > later + 6.0, "key {key}: {later}");
        // A soft one hardly does.
        let soft = slap(0.35, 0.25);
        assert!(crack(&rough) > crack(&soft) + 3.0, "key {key}");
        // It is a colour, not a louder note.
        let more = level(&rough, RATE, 0.0, 0.5) - level(&dull, RATE, 0.0, 0.5);
        assert!(more.abs() < 3.0, "key {key}: {more} dB");
    }
}

/// However hard and long the string lies on the frets, what it does to itself there stays small.
#[test]
fn a_rasp_cannot_feed_itself() {
    for rate in [44_100.0, 48_000.0, 192_000.0] {
        let hard = [(RASP, 1.0), (RASP_TIME, 0.3), (CLATTER, 1.0), (DECAY, 60.0)];
        let all = [&SLAP[..], &hard[..]].concat();
        let x = Rig::new(rate, 3, &all).note(28.0, 1.0, 2.0, 0.0);
        assert!(peak(&x) < 6.0, "{rate} Hz: {}", peak(&x));
        assert!(
            level(&x, rate, 1.5, 2.0) < level(&x, rate, 0.0, 0.5),
            "{rate} Hz"
        );
    }
}

#[test]
fn a_finger_on_the_middle_leaves_the_octave() {
    let x = Rig::new(RATE, 2, &[(HARMONIC, 2.0)]).note(52.0, 0.8, 1.5, 0.0);
    let own = line_at(&x, RATE, 0.5, 0.25, hz(52.0)).0;
    let under = line_at(&x, RATE, 0.5, 0.25, hz(40.0)).0;
    assert!(under < 0.03 * own, "{own} {under}");
}

/// A light one leaves some of the open string under the harmonic, which stays the loudest.
#[test]
fn a_light_finger_leaves_some_of_the_open_string() {
    let under = |touch: f32| {
        let x = Rig::new(RATE, 1, &[(HARMONIC, 4.0), (TOUCH, touch)]).note(64.0, 0.8, 1.0, 0.0);
        let at = |key: f32| line_at(&x, RATE, 0.3, 0.3, hz(key)).0 as f32;
        20.0 * (at(40.0) / at(64.0)).log10()
    };
    let (firm, light) = (under(1.0), under(0.5));
    assert!(light > firm + 8.0 && light < -6.0, "{firm} {light}");
}

/// The next note of a phrase is a finger on the ringing string, and in tune.
#[test]
fn a_tied_note_goes_on_without_a_stroke() {
    let phrase = |t: f32| (if (0.5..1.0).contains(&t) { 62.0 } else { 57.0 }, true, 0.7);
    let mut rig = Rig::new(RATE, 2, &[]);
    let x = rig.play(1.6, phrase);
    for (at, key) in [(0.62, 62.0), (1.2, 57.0)] {
        let cents = off(&x, RATE, at, hz(key));
        assert!(cents.abs() < 6.0, "key {key}: {cents}");
    }
    let stroke = level(&x, RATE, 0.0, 0.05);
    let (before, after) = (level(&x, RATE, 0.4, 0.5), level(&x, RATE, 0.52, 0.62));
    assert!(
        after > before - 6.0 && after < stroke + 3.0,
        "{stroke} {before} {after}"
    );
}

#[test]
fn it_dies_away_and_is_silent() {
    for (key, set) in [(28.0, &BASS[..]), (40.0, &[]), (76.0, &[(COURSE, 1.0)])] {
        let mut rig = Rig::new(RATE, 2, set);
        let x = rig.note(key, 1.0, 0.5, 2.5);
        assert!(
            level(&x, RATE, 0.9, 1.0) < level(&x, RATE, 0.3, 0.5) - 25.0,
            "{key}"
        );
        assert_eq!(peak(&x[(2.8 * RATE) as usize..]), 0.0, "key {key}");
        assert_eq!(peak(&rig.note(key, 1.0, 0.0, 0.1)), 0.0);
    }
}

/// An amplifier that feeds the string keeps it ringing, and no louder than that.
#[test]
fn feedback_holds_a_note() {
    for (key, partial) in [(40.0, 3.0), (57.0, 2.0), (76.0, 1.0)] {
        let set = [
            (FEED, 1.0),
            (FEED_PARTIAL, partial),
            (BLOOM, 0.6),
            (DECAY, 4.0),
        ];
        let x = Rig::new(RATE, 2, &set).note(key, 0.6, 10.0, 1.0);
        let steps: Vec<f32> = (5..19)
            .map(|i| level(&x, RATE, 0.5 * i as f32, 0.5 * (i + 1) as f32))
            .collect();
        let least = steps.iter().fold(f32::MAX, |a, b| a.min(*b));
        let most = steps.iter().fold(f32::MIN, |a, b| a.max(*b));
        assert!(least > -26.0 && most < -4.0, "key {key}: {steps:?}");
        assert!(most - least < 4.0, "key {key}: {steps:?}");
        let n = partial * hz(key);
        assert!(off(&x, RATE, 6.0, n).abs() < 12.0, "key {key}");
        assert!(level(&x, RATE, 10.8, 11.0) < -80.0);
    }
}

/// A string that is held aside stands still: a pickup right by the hand hears it let go, and
/// nothing before.
#[test]
fn a_pickup_by_the_hand_does_not_hear_it_hold() {
    let by = [
        (POSITION, 0.055),
        (PICKUP, 0.05),
        (HARDNESS, 0.9),
        (TONE, 8_000.0),
        (SCRATCH, 0.0),
    ];
    for rate in [44_100.0, 48_000.0] {
        for key in 45..=84 {
            let x = Rig::new(rate, 1, &by).note(key as f32, 0.5, 0.1, 0.0);
            let round = (rate / 150.0) as usize;
            let sums = x[..(0.04 * rate) as usize].windows(round);
            let low = sums.map(|w| w.iter().sum::<f32>().abs() / round as f32);
            let (low, most) = (low.fold(0.0f32, f32::max), peak(&x));
            assert!(low < 0.12 * most, "{rate} Hz, key {key}: {low} of {most}");
        }
    }
}

/// Every setting anywhere, turned while it plays, at any rate.
#[test]
fn nothing_makes_it_run_away() {
    let mut rng = Rng::new(7);
    for round in 0..60 {
        let rate = [8_000.0, 22_050.0, 44_100.0, 48_000.0, 192_000.0][round % 5];
        let mut rig = Rig::new(rate, round as u64, &[]);
        let mut sets = std::collections::BTreeMap::new();
        for _ in 0..6 {
            for (index, param) in Fretted::SPEC.params.iter().enumerate().skip(1) {
                if index != GAIN && rng.unit() < 0.5 {
                    let at = [0.0, 1.0, rng.unit()][(3.0 * rng.unit()) as usize % 3];
                    rig.node.set_param(index, param.value_at(at));
                    sets.insert(param.key, param.value_at(at));
                }
            }
            let key = 127.0 * rng.unit();
            let other = 127.0 * rng.unit();
            let slides = rng.unit() < 0.3;
            let x = rig.play(0.15, |t| {
                let key = match t {
                    t if slides => key + (other - key) * t / 0.15,
                    t if t < 0.05 => key,
                    _ => other,
                };
                (key, t > 0.01 && t < 0.12, 1.0)
            });
            let most = peak(&x);
            assert!(
                most.is_finite() && most < 8.0,
                "round {round}, {rate} Hz, key {key} to {other}: {most} {sets:?}"
            );
        }
    }
}

/// A new stroke on a string that rings begins without a click: what still swings goes on
/// under the hand.
#[test]
fn a_stroke_on_a_ringing_string_does_not_click() {
    let mut rig = Rig::new(RATE, 2, &[(HARDNESS, 0.0), (SCRATCH, 0.0), (TONE, 1_000.0)]);
    let steep = |x: &[f32]| {
        let bend = x.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs());
        bend.fold(0.0f32, f32::max)
    };
    let first = rig.note(45.0, 0.8, 0.4, 0.0);
    // (The gate has to fall for a moment.)
    let next = rig.play(0.4, |t| (45.0, t > 0.003, 0.05));
    let most = steep(&next[..(0.01 * RATE) as usize]);
    assert!(most < 1.5 * steep(&first), "{} {most}", steep(&first));
}

#[test]
fn a_slide_stays_in_tune_and_gains_nothing() {
    let set = [&BASS[..], &[(TENSION, 1.0), (NEAR, 0.0), (SCRATCH, 0.0)]].concat();
    for (from, to) in [(28.0, 40.0), (40.0, 28.0), (33.0, 52.0)] {
        let mut rig = Rig::new(RATE, 1, &set);
        let x = rig.play(3.0, |t| {
            let way = ((t - 0.2) / 0.05).clamp(0.0, 1.0);
            (from + (to - from) * way, true, 0.9)
        });
        let levels = [0.3, 0.8, 1.3, 1.8, 2.3].map(|t| level(&x, RATE, t, t + 0.4));
        for pair in levels.windows(2) {
            assert!(pair[1] < pair[0] + 0.5, "{from} to {to}: {levels:?}");
        }
        // Its third partial is not further off than a stiff string has it.
        let cents = off(&x, RATE, 2.0, 3.0 * hz(to)) - off(&x, RATE, 2.0, hz(to));
        assert!(cents > -4.0 && cents < 12.0, "{from} to {to}: {cents}");
    }
}

#[test]
fn a_vibrato_does_not_scrape_but_a_slide_does() {
    let high = |wide: f32, slides: f32| {
        let mut rig = Rig::new(RATE, 1, &[(SCRATCH, 0.8), (DAMPING, 0.9)]);
        let x = rig.play(1.5, |t| {
            let way = ((t - 0.4) / 0.3).clamp(0.0, 1.0) * slides;
            let shake = wide * (std::f32::consts::TAU * 6.0 * t).sin();
            (45.0 + way + shake, true, 0.7)
        });
        level(&x, RATE, 0.4, 0.8) + above(&x, 6_000.0, 0.4, 0.8)
    };
    let (still, shaken, slid) = (high(0.0, 0.0), high(0.6, 0.0), high(0.0, 7.0));
    assert!(shaken < still + 6.0, "{still} {shaken}");
    assert!(slid > still + 12.0, "{still} {slid}");
}

/// The windings go by faster under a faster finger: what a slide adds to the note lies higher.
/// Without the setting every slide sounds the same.
#[test]
fn a_faster_slide_scrapes_higher() {
    let added = |follows: f32, seconds: f32| {
        let play = |scratch: f32| {
            let set = [(SCRATCH, scratch), (TENSION, 0.0), (SCRATCH_SPEED, follows)];
            Rig::new(RATE, 1, &set).play(1.4, |t| {
                let way = ((t - 0.4) / seconds).clamp(0.0, 1.0) * 7.0;
                (45.0 + way, true, 0.7)
            })
        };
        let (with, without) = (play(1.0), play(0.0));
        let own: Vec<f32> = with.iter().zip(&without).map(|(a, b)| a - b).collect();
        let to = 0.4 + seconds;
        [above(&own, 2_500.0, 0.42, to), level(&own, RATE, 0.42, to)]
    };
    let (slow, fast) = (added(1.0, 0.7), added(1.0, 0.12));
    let (as_ever, too) = (added(0.0, 0.7), added(0.0, 0.12));
    let (more, less) = (fast[0] - slow[0], too[0] - as_ever[0]);
    assert!(more > less + 5.0, "{slow:?} {fast:?}, {as_ever:?} {too:?}");
}

#[test]
fn settings_change_the_tone_and_not_the_level() {
    let loud = |set: &[(usize, f32)], key: f32| {
        level(
            &Rig::new(RATE, 1, set).note(key, 0.7, 0.4, 0.0),
            RATE,
            0.0,
            0.4,
        )
    };
    for key in [45.0, 64.0] {
        let bare = loud(&[], key);
        for (index, values) in [
            (ANGLE, &[0.0, 0.3, 1.0][..]),
            (BODY, &[0.1, 0.4, 0.5, 0.6, 1.0]),
            (HARDNESS, &[0.0, 1.0]),
            (SCRATCH, &[0.0, 1.0]),
        ] {
            for value in values {
                let it = loud(&[(index, *value)], key);
                assert!((it - bare).abs() < 4.5, "{index} at {value}: {it} {bare}");
            }
        }
    }
}

/// A tube for each string: more overtones, a longer note, and nothing that is not in tune.
#[test]
fn a_drive_of_its_own_thickens_a_note_and_holds_it() {
    let play = |drive: f32, key: f32| {
        let set = [(DRIVE, drive), (TONE, 2_600.0), (SCRATCH, 0.0)];
        Rig::new(RATE, 1, &set).note(key, 0.75, 1.6, 0.0)
    };
    for key in [45.0, 64.0, 84.0] {
        let (clean, driven) = (play(0.0, key), play(0.7, key));
        let falls = |x: &[f32]| level(x, RATE, 0.05, 0.15) - level(x, RATE, 1.3, 1.4);
        assert!(falls(&driven) < falls(&clean) - 2.0, "key {key}");
        let louder = level(&driven, RATE, 0.05, 0.4) - level(&clean, RATE, 0.05, 0.4);
        assert!(louder.abs() < 4.0, "key {key}: {louder} dB");
        // It brings overtones, and nothing beside them that folds back or stands still.
        let at = |x: &[f32], n: f32| line_at(x, RATE, 0.3, 0.5, n * hz(key)).0 as f32;
        assert!(at(&driven, 5.0) / at(&driven, 1.0) > 1.5 * at(&clean, 5.0) / at(&clean, 1.0));
        for beside in [0.5, 1.5, 2.5, 3.5, 0.02] {
            let apart = 20.0 * (at(&driven, beside) / at(&driven, 1.0)).log10();
            assert!(
                apart < -45.0,
                "key {key}, {beside} times its pitch: {apart} dB"
            );
        }
    }
}

#[test]
fn high_harmonics_ring_without_the_open_string() {
    for n in 2..=8 {
        let x = Rig::new(RATE, 1, &[(HARMONIC, n as f32)]).note(76.0, 0.7, 1.0, 0.0);
        let at = |hz: f32| 20.0 * line_at(&x, RATE, 0.3, 0.4, hz).0.log10();
        let (it, open) = (at(hz(76.0)), at(hz(76.0) / n as f32));
        assert!(open < it - 10.0, "{n}: {it} {open}");
    }
}

#[test]
fn a_string_that_swings_clear_of_the_frets_does_not_hear_them() {
    // Neither when it is plucked nor when its length changes is it to be moved nearer to them.
    let bent = |t: f32| 45.0 - (((t - 0.3) / 0.12).floor() + 1.0).max(0.0).min(6.0) * 0.6;
    for key in [33.0, 45.0] {
        let run = |clatter: f32, scratch: f32| {
            let set = [
                (LOW, 28.0),
                (CLATTER, clatter),
                (ACTION, 0.68),
                (SCRATCH, scratch),
            ];
            Rig::new(RATE, 5, &set).play(1.2, |t| (key - 45.0 + bent(t), t < 1.15, 0.8))
        };
        for scratch in [0.0, 0.01] {
            let (with, without) = (run(1.0, scratch), run(0.0, scratch));
            for from in [0.1, 0.4, 0.7, 1.0] {
                let less = level(&with, RATE, from, from + 0.1);
                let less = less - level(&without, RATE, from, from + 0.1);
                assert!(less.abs() < 1.0, "{key} {scratch} {from}: {less}");
            }
        }
    }
}

/// So short a string has no place of its own for each of the frets.
#[test]
fn frets_under_the_shortest_strings_do_no_harm() {
    for key in [100.0, 108.0, 116.0, 124.0] {
        for wood in [0.0, 1.0] {
            let set = [(ACTION, 0.0), (CLATTER, 1.0), (BOARD, wood)];
            let mut rig = Rig::new(RATE, 3, &set);
            let x = rig.note(key, 1.0, 0.3, 0.1);
            assert!(x.iter().all(|x| x.abs() < 4.0), "key {key}");
        }
    }
}

/// What a tab says of the next note: a finger comes down for it, or leaves the string.
fn finger(rig: &mut Rig, turn: u32, force: u8) {
    let touch = Touch {
        reached: Reached::Hammered,
        fingered: true,
        force,
        turn,
        ..Touch::NONE
    };
    rig.node.note(&Note {
        frequency: &[],
        key: None,
        count: turn,
        beat: Default::default(),
        touch,
        phrase: Default::default(),
    });
}

/// The wave goes on under the finger without a step: nothing is above the partials that was not
/// there before, whether the note before was a tab's or not.
#[test]
fn a_finger_takes_the_string_over_without_a_hiss() {
    let set = [(TONE, 8_000.0), (SCRATCH, 0.0)];
    for (key, to) in [(45.0, 47.0), (64.0, 65.0), (72.0, 69.0), (57.0, 52.0)] {
        let mut rig = Rig::new(RATE, 3, &set);
        let struck = rig.play(0.5, |_| (key, true, 0.8));
        finger(&mut rig, 1, 100);
        let next = rig.play(0.3, |_| (to, true, 0.8));
        let loud = level(&next, RATE, 0.0, 0.15) - level(&struck, RATE, 0.0, 0.15);
        let (was, is) = (
            above(&struck, 6_000.0, 0.0, 0.15),
            above(&next, 6_000.0, 0.0, 0.15),
        );
        println!("{key} to {to}: {loud:.1} dB, highs {was:.1} and {is:.1} dB");
        assert!((-9.0..3.0).contains(&loud), "{key} to {to}: {loud}");
        assert!(is < was - 3.0, "{key} to {to}: {is} after {was}");
    }
}

/// Fingers that come down anywhere, as fast as they like, at any rate.
#[test]
fn a_hand_in_a_hurry_does_no_harm() {
    let mut rng = Rng::new(11);
    for round in 0..40 {
        let rate = [8_000.0, 22_050.0, 44_100.0, 48_000.0, 192_000.0][round % 5];
        let mut rig = Rig::new(rate, round as u64, &[]);
        for (index, param) in Fretted::SPEC.params.iter().enumerate().skip(1) {
            if index != GAIN && rng.unit() < 0.3 {
                rig.node.set_param(index, param.value_at(rng.unit()));
            }
        }
        for turn in 0..60 {
            let key = 127.0 * rng.unit();
            finger(&mut rig, turn, (127.0 * rng.unit()) as u8);
            let x = rig.play(0.001 + 0.03 * rng.unit(), |_| (key, turn % 20 != 0, 1.0));
            let most = peak(&x);
            assert!(
                most.is_finite() && most < 8.0,
                "round {round}, {rate} Hz, key {key}: {most}"
            );
        }
    }
}
