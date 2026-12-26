use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use std::f64::consts::TAU;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

type Set = &'static [(usize, f32)];

/// What somebody would build, and the keys they would play it on.
const OBOE: Set = &[];
const BASSOON: Set = &[
    (THROAT, 0.65),
    (HOLES, 550.0),
    (BELL, 0.1),
    (STRENGTH, 0.6),
    (LIP, 0.8),
    (LOWEST, 34.0),
    (REGISTER, 53.0),
];
const CLARINET: Set = &[
    (REED, 0.0),
    (BORE, 0.0),
    (HOLES, 1100.0),
    (BELL, 0.3),
    (STRENGTH, 0.8),
    (LIP, 0.7),
    (LOWEST, 50.0),
    (REGISTER, 70.0),
];
const TENOR: Set = &[
    (REED, 0.0),
    (THROAT, 0.8),
    (HOLES, 680.0),
    (BELL, 0.25),
    (STRENGTH, 0.2),
    (LIP, 0.3),
    (LOWEST, 44.0),
    (REGISTER, 63.0),
];
const HALF_CONE: Set = &[(REED, 0.0), (BORE, 0.6)];
const ACCORDION: Set = &[(REED, 2.0), (COUNT, 3.0), (HOLES, 2500.0)];
const SHO: Set = &[(REED, 2.0), (COUNT, 1.0), (TUBE, 0.8), (BORE, 0.0)];
const ALL: [(&str, Set, f32, f32); 7] = [
    ("oboe", OBOE, 58.0, 94.0),
    ("bassoon", BASSOON, 34.0, 77.0),
    ("clarinet", CLARINET, 50.0, 94.0),
    ("tenor saxophone", TENOR, 44.0, 78.0),
    ("half a cone", HALF_CONE, 48.0, 90.0),
    ("accordion", ACCORDION, 41.0, 96.0),
    ("mouth organ", SHO, 60.0, 90.0),
];

fn hz(key: f32) -> f32 {
    hz_of(key)
}

/// A moment of a performance: the pitch, whether the key is down, how hard.
type Now = (f32, bool, f32);

struct Rig {
    node: Reed,
    rate: f32,
    clock: usize,
}

impl Rig {
    fn new(rate: f32, set: &[(usize, f32)]) -> Rig {
        let mut node = Reed::new(&Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed: 5,
        });
        // A steady hand, for what is measured.
        for (index, value) in [(GAIN, 1.0), (WAVER, 0.0), (AIR, 0.0)].iter().chain(set) {
            node.set_param(*index, *value);
        }
        Rig {
            node,
            rate,
            clock: 0,
        }
    }

    /// The next `seconds` of a score, which is told the time: both sides.
    fn sides(&mut self, seconds: f32, score: impl Fn(f32) -> Now) -> [Vec<f32>; 2] {
        let mut out = [Vec::new(), Vec::new()];
        let end = self.clock + (seconds * self.rate) as usize;
        while self.clock < end {
            let at = |i: usize| (self.clock + i) as f32 / self.rate;
            let now: [Now; BLOCK] = std::array::from_fn(|i| score(at(i)));
            let lanes = [
                (PortId::GlobalFrequency, now.map(|n| n.0)),
                (PortId::CombinedGate, now.map(|n| n.1 as u8 as f32)),
                (PortId::GlobalVelocity, now.map(|n| n.2)),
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
            let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left);
            outputs.insert(PortId::AudioOutput1, &mut right);
            self.node.render(&inputs, &mut outputs, BLOCK);
            drop(outputs);
            out[0].extend_from_slice(&left);
            out[1].extend_from_slice(&right);
            self.clock += BLOCK;
        }
        out
    }

    fn play(&mut self, seconds: f32, score: impl Fn(f32) -> Now) -> Vec<f32> {
        let [left, _] = self.sides(seconds, score);
        left
    }
}

fn held(key: f32, velocity: f32) -> impl Fn(f32) -> Now {
    move |_| (hz(key), true, velocity)
}

/// `seconds` of a held note once it stands.
fn note(rate: f32, set: &[(usize, f32)], key: f32, velocity: f32, seconds: f32) -> Vec<f32> {
    let mut rig = Rig::new(rate, set);
    rig.play(0.5, held(key, velocity));
    rig.play(seconds, held(key, velocity))
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |most, x| most.max(x.abs()))
}

/// Amplitude and phase of what is at `f` cycles a sample, under a Hann window squared.
fn at(x: &[f32], f: f64) -> (f64, f64) {
    let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
    for (i, sample) in x.iter().enumerate() {
        let window = 0.5 - 0.5 * (TAU * i as f64 / x.len() as f64).cos();
        let window = window * window;
        let (sin, cos) = (TAU * (f * i as f64).fract()).sin_cos();
        re += window * *sample as f64 * cos;
        im -= window * *sample as f64 * sin;
        sum += 0.5 * window;
    }
    ((re * re + im * im).sqrt() / sum, im.atan2(re))
}

/// How far the note is off, in cents, by how the strongest of its first partials turns.
fn cents(x: &[f32], hz: f32, rate: f32) -> f64 {
    let f = (hz / rate) as f64;
    let loudest = |n: &i32| (at(x, f * *n as f64).0 * 1e9) as i64;
    let n = (1..=4).max_by_key(loudest).unwrap() as f64;
    let mut now = f * n;
    for hop in [(3.0 / f) as usize, x.len() / 3] {
        let long = x.len() - x.len() / 3;
        let (a, b) = (at(&x[..long], now).1, at(&x[hop..hop + long], now).1);
        let turn = (b - a) / TAU - now * hop as f64;
        now += (turn - turn.round()) / hop as f64;
    }
    1200.0 * (now / (f * n)).log2()
}

/// How much more there is in the high partials (from the third on, and above 1.2 kHz) than in
/// the others, in dB.
fn edge(x: &[f32], hz: f32, rate: f32) -> f64 {
    let (mut high, mut low) = (1e-12, 1e-12);
    for n in 1..60 {
        let f = (n as f32 * hz / rate) as f64;
        if f < 0.45 {
            let power = at(x, f).0.powi(2);
            *if n > 2 && n as f32 * hz > 1200.0 {
                &mut high
            } else {
                &mut low
            } += power;
        }
    }
    10.0 * (high / low).log10()
}

fn keys(from: f32, to: f32, step: f32) -> impl Iterator<Item = f32> {
    (0..)
        .map(move |i| from + i as f32 * step)
        .take_while(move |k| *k <= to)
}

#[test]
fn the_quick_logarithm_is_one() {
    for i in 1..4000 {
        let x = 1e-6 * 1.01_f32.powi(i);
        let (quick, exact) = (super::bore::log2(x), x.log2());
        assert!((quick - exact).abs() < 4e-6, "{x}: {quick}, {exact}");
    }
}

#[test]
fn every_reed_is_in_tune_from_its_lowest_to_its_highest_key() {
    for (name, set, low, high) in ALL {
        for key in keys(low, high, 5.0) {
            for velocity in [0.1, 0.5, 1.0] {
                let mut set = set.to_vec();
                set.extend([(BEATING, 0.0), (SINK, 0.0)]);
                let x = note(RATE, &set, key, velocity, 0.4);
                let off = cents(&x, hz(key), RATE);
                assert!(
                    off.abs() < 5.0,
                    "{name}, key {key}, velocity {velocity}: {off:.1} cents off"
                );
            }
        }
    }
}

#[test]
fn it_sounds_the_same_at_any_sample_rate() {
    for (name, set, low, high) in ALL {
        let key = 0.5 * (low + high);
        let mut set = set.to_vec();
        set.extend([(BEATING, 0.0), (SINK, 0.0)]);
        let level = db(rms(&note(RATE, &set, key, 0.7, 0.4)));
        for rate in [8_000.0, 22_050.0, 44_100.0, 96_000.0, 192_000.0] {
            let x = note(rate, &set, key, 0.7, 0.4);
            let (off, other) = (cents(&x, hz(key), rate), db(rms(&x)));
            assert!(off.abs() < 5.0, "{name} at {rate} Hz: {off:.1} cents off");
            assert!(
                (other - level).abs() < 3.0,
                "{name} at {rate} Hz: {other:.1} dB, not {level:.1}"
            );
        }
    }
}

#[test]
fn harder_is_louder_and_brighter() {
    for (name, set, low, high) in ALL {
        // (One tongue: how two of them beat just now is another matter.)
        let set = [set, &[(COUNT, 1.0)]].concat();
        for part in [0.25, 0.5] {
            let key = (low + part * (high - low)).round();
            let sound = |velocity: f32| {
                let x = note(RATE, &set, key, velocity, 0.4);
                (db(rms(&x)), edge(&x, hz(key), RATE))
            };
            let steps = [0.15, 0.5, 1.0].map(sound);
            for pair in steps.windows(2) {
                let ((soft, dark), (loud, bright)) = (pair[0], pair[1]);
                assert!(loud > soft + 2.5, "{name} {key}: {soft:.1}, {loud:.1} dB");
                // (What is neither cylinder nor cone may keep its colour in the upper half.)
                let more = if name == "half a cone" { -0.5 } else { 0.5 };
                assert!(
                    bright > dark + more,
                    "{name} {key}: high partials {dark:.1}, {bright:.1} dB"
                );
            }
        }
    }
}

#[test]
fn keys_and_settings_are_equally_loud() {
    let settings: [&[(usize, f32)]; 9] = [
        &[],
        &[(LIP, 0.0)],
        &[(LIP, 1.0)],
        &[(BELL, 1.0)],
        &[(HOLES, 3000.0)],
        &[(CHAMBER, 0.0)],
        &[(FACING, 1.0)],
        &[(BORE, 0.2)],
        &[(STRENGTH, 1.0)],
    ];
    for (name, set, low, high) in ALL {
        for more in settings {
            for key in keys(low, high, 9.0) {
                let mut set = set.to_vec();
                set.extend(more);
                set.push((COUNT, 1.0));
                let level = db(rms(&note(RATE, &set, key, 1.0, 0.3)));
                assert!(
                    (-18.5..-10.0).contains(&level),
                    "{name} {more:?}, key {key}: {level:.1} dB"
                );
            }
        }
    }
}

/// The first time the level over a cycle or more is within 6 dB of what it will be.
fn speaks(x: &[f32], key: f32) -> f32 {
    let long = ((1.0 / hz(key)).max(0.004) * RATE) as usize;
    let end = rms(&x[x.len() / 2..]);
    let there = |c: &[f32]| rms(c) > 0.5 * end;
    let first = x.chunks(long).position(there).unwrap();
    (first * long) as f32 / RATE
}

#[test]
fn every_note_speaks_at_once() {
    for (name, set, low, high) in ALL {
        for key in keys(low, high, 6.0) {
            for velocity in [0.05, 0.4, 1.0] {
                let mut set = set.to_vec();
                set.extend([(ATTACK, 0.01), (TONGUE, 0.8)]);
                let x = Rig::new(RATE, &set).play(0.5, held(key, velocity));
                let after = speaks(&x, key);
                // A big free reed takes its time.
                let most = 0.035 + 4.5 / hz(key) + if set[0] == (REED, 2.0) { 0.03 } else { 0.0 };
                assert!(
                    after < most,
                    "{name}, key {key}, velocity {velocity}: {:.0} ms",
                    after * 1e3
                );
            }
        }
    }
}

#[test]
fn a_slur_arrives_in_tune_and_never_stops() {
    for (name, set, low, _) in ALL {
        for leap in [1.0, 5.0, 12.0, 17.0] {
            let (from, to) = (low + 4.0, low + 4.0 + leap);
            let mut set = set.to_vec();
            set.extend([(BEATING, 0.0), (SINK, 0.0)]);
            let mut rig = Rig::new(RATE, &set);
            for (from, to) in [(from, to), (to, from)] {
                let start = rig.clock as f32 / RATE;
                let score = |t: f32| (hz(if t - start < 0.4 { from } else { to }), true, 0.7);
                let x = rig.play(0.8, score);
                let frames = |a: f32, b: f32| &x[(a * RATE) as usize..(b * RATE) as usize];
                let level = db(rms(frames(0.2, 0.38)));
                for start in 0..6 {
                    let t = 0.395 + 0.02 * start as f32;
                    let now = db(rms(frames(t, t + 0.04)));
                    assert!(now > level - 14.0, "{name} {from} to {to}: {now:.1} dB");
                }
                let off = cents(frames(0.6, 0.8), hz(to), RATE);
                assert!(off.abs() < 6.0, "{name} {from} to {to}: {off:.1} cents");
            }
        }
    }
}

/// The steepest step from one frame to the next.
fn step(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

#[test]
fn a_note_begins_without_a_crack() {
    for (name, set, low, high) in ALL {
        for key in keys(low, high, 7.0) {
            for velocity in [0.4, 1.0] {
                let mut set = set.to_vec();
                set.extend([(KEYS, 0.0), (ATTACK, 0.02)]);
                let x = Rig::new(RATE, &set).play(0.8, held(key, velocity));
                let half = x.len() / 2;
                let (first, later) = (step(&x[..half]), step(&x[half..]));
                assert!(
                    first < 2.5 * later + 0.01,
                    "{name}, key {key} at {velocity}: {first:.3}, later {later:.3}"
                );
            }
        }
    }
}

/// The sharpest corner of a wave.
fn kink(x: &[f32]) -> f32 {
    let bend = x.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs());
    bend.fold(0.0, f32::max)
}

#[test]
fn striking_again_and_letting_go_does_not_click() {
    for (name, set, low, high) in ALL {
        let key = (0.5 * (low + high)).round();
        let mut set = set.to_vec();
        set.push((KEYS, 0.0));
        let mut rig = Rig::new(RATE, &set);
        let steady = kink(&rig.play(0.5, held(key, 0.8))[(0.3 * RATE) as usize..]);
        let again = rig.play(0.3, |t| (hz(key + 2.0), t > 0.503, 0.8));
        let end = rig.play(0.3, |_| (hz(key + 2.0), false, 0.8));
        for (what, x) in [("again", again), ("the end", end)] {
            let most = kink(&x);
            assert!(
                most < 2.2 * steady + 0.004,
                "{name}, {what}: {most:.4}, and {steady:.4} while it is held"
            );
        }
    }
}

#[test]
fn it_ends_in_silence_and_says_so() {
    for (name, set, low, _) in ALL {
        let mut rig = Rig::new(RATE, set);
        rig.play(0.4, held(low + 7.0, 0.8));
        assert!(rig.node.keeps_sounding());
        rig.play(1.2, |_| (hz(low + 7.0), false, 0.8));
        let rest = rig.play(0.1, |_| (hz(low + 7.0), false, 0.8));
        assert!(!rig.node.keeps_sounding(), "{name} goes on");
        assert_eq!(peak(&rest), 0.0, "{name}");
    }
}

#[test]
fn a_vibrato_does_not_blow_on_when_the_breath_is_gone() {
    // The pitch swings on after the key is up: the last of the note only dies away.
    let wobble = |t: f32| hz(60.0) * exp2(0.03 * (TAU as f32 * 5.5 * t).sin());
    let mut rig = Rig::new(RATE, OBOE);
    rig.node.set_param(RELEASE, 1.0);
    let x = rig.play(2.2, |t| (wobble(t), t < 0.6, 0.8));
    let part = |a: f32, b: f32| rms(&x[(a * RATE) as usize..(b * RATE) as usize]);
    assert!(part(1.8, 2.2) < part(0.3, 0.6) * 5e-3);
}

#[test]
fn air_is_heard_beside_the_tone_and_stays_under_it() {
    for (name, set, low, high) in ALL {
        let key = (low + 0.4 * (high - low)).round();
        // Power that is no partial of the note.
        let rest = |air: f32| {
            let mut set = set.to_vec();
            set.extend([(AIR, air), (COUNT, 1.0)]);
            let x = note(RATE, &set, key, 0.7, 0.5);
            let all = rms(&x).powi(2) as f64;
            let f = (hz(key) / RATE) as f64;
            let between: f64 = (1..40)
                .filter(|n| (*n as f64 + 0.5) * f < 0.45)
                .map(|n| at(&x, (n as f64 + 0.5) * f).0.powi(2))
                .sum();
            10.0 * (between / all).log10()
        };
        let (none, some, much) = (rest(0.0), rest(0.1), rest(0.8));
        assert!(none < -55.0, "{name}: {none:.0} dB without any air");
        assert!(some > none + 6.0 && some < -40.0, "{name}: {some:.0} dB");
        assert!(much > some + 8.0, "{name}: {some:.0} dB, {much:.0} dB");
    }
}

#[test]
fn the_growl_shakes_the_note() {
    let shaken = |growl: f32| {
        let set = [(GROWL, growl), (GROWL_HZ, 40.0)];
        let x = note(RATE, &[TENOR, &set[..]].concat(), 60.0, 0.8, 0.5);
        let levels: Vec<f32> = x.chunks(384).map(rms).collect();
        let most = levels.iter().fold(0.0f32, |a, b| a.max(*b));
        db(most / levels.iter().fold(f32::MAX, |a, b| a.min(*b)))
    };
    let (none, much) = (shaken(0.0), shaken(0.8));
    assert!(much > none + 4.0, "{none:.1} dB, {much:.1} dB");
}

#[test]
fn hostile_settings_and_gestures_stay_in_bounds() {
    let spec = &Reed::SPEC;
    let mut rng = kit::Rng::new(9);
    for round in 0..60 {
        let rate = [8_000.0, 44_100.0, 48_000.0, 192_000.0][round % 4];
        let mut rig = Rig::new(rate, &[]);
        for step in 0..12 {
            for (index, param) in spec.params.iter().enumerate().skip(1) {
                if step == 0 || rng.unit() < 0.2 {
                    let at = rng.unit() * 1.4 - 0.2;
                    let value = param.sanitize(param.value_at(at.max(0.0).min(1.0)));
                    rig.node.set_param(index, value);
                }
            }
            let (low, wide) = (rng.unit() * 120.0, rng.unit() * 30.0);
            let (speed, gate) = (rng.unit() * 60.0, rng.unit());
            let x = rig.play(0.05, |t| {
                let sway = (t * speed * std::f32::consts::TAU).sin();
                (hz(low + wide * sway), (t * 9.0).fract() < gate, gate)
            });
            let most = peak(&x);
            assert!(most < 12.0, "round {round}, step {step}: {most}");
            assert!(x.iter().all(|x| x.is_finite()));
        }
    }
}

#[test]
fn a_long_note_stays_alive_and_even() {
    for (name, set, low, high) in ALL {
        let mut set = set.to_vec();
        set.extend([(WAVER, 0.25), (AIR, 0.08), (COUNT, 1.0)]);
        let x = note(RATE, &set, (0.5 * (low + high)).round(), 0.7, 8.0);
        let levels: Vec<f32> = x.chunks(4800).map(|c| db(rms(c))).collect();
        let most = levels.iter().fold(f32::MIN, |a, b| a.max(*b));
        let least = levels.iter().fold(f32::MAX, |a, b| a.min(*b));
        let between = most - least;
        assert!(
            between > 0.15 && between < 4.0,
            "{name}: {between:.2} dB between its loudest and softest"
        );
    }
}
