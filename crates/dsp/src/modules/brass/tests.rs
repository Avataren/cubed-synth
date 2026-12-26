use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

/// Instruments by their tube, bore, bell, cup, lips and brightness.
const TRUMPET: [f32; 6] = [1.48, 0.5, 0.9, 0.4, 0.3, 0.6];
const HORN: [f32; 6] = [3.9, 0.4, 1.7, 0.5, 0.2, 0.35];
const TROMBONE: [f32; 6] = [2.9, 0.8, 1.05, 0.4, 0.4, 0.75];
const TUBA: [f32; 6] = [5.9, 0.45, 1.9, 0.35, 0.45, 0.8];

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

fn of(horn: [f32; 6], more: &[(usize, f32)]) -> Vec<(usize, f32)> {
    let settings = [TUBE, BORE, BELL, CUP, LIPS, BRIGHTNESS];
    let mut set: Vec<(usize, f32)> = settings.into_iter().zip(horn).collect();
    set.extend(more);
    set
}

struct Rig {
    node: Brass,
    rate: f32,
}

impl Rig {
    fn new(rate: f32, seed: u64, set: &[(usize, f32)]) -> Rig {
        let mut node = Brass::new(&Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed,
        });
        for (index, value) in set {
            node.set_param(*index, *value);
        }
        Rig { node, rate }
    }

    /// `on` seconds of a note and `off` seconds after it, both sides.
    fn note(&mut self, key: f32, velocity: f32, on: f32, off: f32) -> [Vec<f32>; 2] {
        let last = (on * self.rate) as usize;
        self.play(on + off, |i| (key, velocity, i < last))
    }

    /// `seconds` of what `what` says of each frame: the key, the velocity and the gate.
    fn play(&mut self, seconds: f32, what: impl Fn(usize) -> (f32, f32, bool)) -> [Vec<f32>; 2] {
        let mut sides = [Vec::new(), Vec::new()];
        for start in (0..(seconds * self.rate) as usize).step_by(BLOCK) {
            let at = |i: usize| what(start + i);
            let lanes: [(PortId, [f32; BLOCK]); 3] = [
                (
                    PortId::GlobalFrequency,
                    std::array::from_fn(|i| hz(at(i).0)),
                ),
                (
                    PortId::CombinedGate,
                    std::array::from_fn(|i| at(i).2 as u32 as f32),
                ),
                (PortId::GlobalVelocity, std::array::from_fn(|i| at(i).1)),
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
            sides[0].extend(l);
            sides[1].extend(r);
        }
        sides
    }
}

/// The loudness of both sides together, in dB, from one second to another.
fn level(sides: &[Vec<f32>; 2], rate: f32, from: f32, to: f32) -> f32 {
    let part = |x: &Vec<f32>| {
        let x = &x[(from * rate) as usize..(to * rate) as usize];
        x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32
    };
    10.0 * (part(&sides[0]) + part(&sides[1]) + 1e-20).log10()
}

/// The power around `hz` by steps of 1 Hz, in the second half of a sound.
fn spectrum(x: &[f32], from: f32, to: f32) -> Vec<(f32, f32)> {
    let x = &x[x.len() / 2..];
    let turn = std::f64::consts::TAU / x.len() as f64;
    let at = |hz: usize| {
        let step = std::f64::consts::TAU * hz as f64 / RATE as f64;
        // (Goertzel's way to one line of a spectrum.)
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for (i, x) in x.iter().enumerate() {
            let window = 0.5 - 0.5 * (turn * i as f64).cos();
            (a, b) = (*x as f64 * window + 2.0 * step.cos() * a - b, a);
        }
        (hz as f32, (a * a + b * b - 2.0 * step.cos() * a * b) as f32)
    };
    (from as usize..=to as usize).map(at).collect()
}

fn sum(spectrum: &[(f32, f32)]) -> f32 {
    spectrum.iter().map(|(_, power)| power).sum()
}

/// The power of a partial, in dB.
fn partial(x: &[f32], hz: f32) -> f32 {
    10.0 * (sum(&spectrum(x, hz - 6.0, hz + 6.0)) + 1e-20).log10()
}

/// Middle of a partial, in cents from where it should be.
fn off(x: &[f32], hz: f32) -> f32 {
    let lines = spectrum(x, hz * 0.97, hz * 1.03);
    let middle = lines.iter().map(|(hz, power)| hz * power).sum::<f32>() / sum(&lines);
    1200.0 * (middle / hz).log2()
}

#[test]
fn every_instrument_is_in_tune() {
    for (name, horn, keys) in [
        ("trumpet", TRUMPET, [52.0, 67.0, 84.0]),
        ("horn", HORN, [36.0, 57.0, 77.0]),
        ("trombone", TROMBONE, [40.0, 58.0, 72.0]),
        ("tuba", TUBA, [28.0, 41.0, 60.0]),
    ] {
        for key in keys {
            for velocity in [0.3, 1.0] {
                let mut rig = Rig::new(RATE, 5, &of(horn, &[]));
                let [left, _] = rig.note(key, velocity, 2.0, 0.0);
                let cents = off(&left, 3.0 * hz(key));
                assert!(cents.abs() < 5.0, "{name}, key {key}: {cents} cents off");
            }
        }
    }
}

#[test]
fn every_key_is_as_loud_as_its_neighbours_and_repeated_notes_are_alike() {
    for (name, horn) in [("trumpet", TRUMPET), ("horn", HORN), ("tuba", TUBA)] {
        let mut all = Vec::new();
        for key in (27..=96).step_by(3) {
            let mut rig = Rig::new(RATE, 3, &of(horn, &[]));
            let short: Vec<f32> = (0..4)
                .map(|_| level(&rig.note(key as f32, 0.7, 0.25, 0.45), RATE, 0.0, 0.3))
                .collect();
            let most = short.iter().fold(f32::MIN, |a, b| a.max(*b));
            let least = short.iter().fold(f32::MAX, |a, b| a.min(*b));
            assert!(most - least < 4.0, "{name}, key {key}: {short:?}");
            assert!(short[0] != short[1]);
            all.push(short.iter().sum::<f32>() / short.len() as f32);
        }
        for near in all.windows(3) {
            let away = near[1] - 0.5 * (near[0] + near[2]);
            assert!(away.abs() < 2.5, "{name}: {all:?}");
        }
    }
}

#[test]
fn the_breath_stays_under_the_tone() {
    let set = of(HORN, &[(BREATH, 0.25)]);
    let [left, _] = Rig::new(RATE, 1, &set).note(57.0, 0.7, 2.0, 0.0);
    let (mut tone, mut noise) = (0.0, 0.0);
    for partial in 1..=20 {
        let at = |x: f32| (partial as f32 + x) * hz(57.0);
        tone += sum(&spectrum(&left, at(-0.3), at(0.3)));
        // (Of the whole gap: a little of it, times what the rest is wider.)
        noise += sum(&spectrum(&left, at(0.46), at(0.54))) / 0.08;
    }
    let under = 10.0 * (noise / tone).log10();
    assert!(under < -28.0, "{under} dB");
}

#[test]
fn harder_is_louder_and_brighter() {
    for (name, horn, key) in [
        ("trumpet", TRUMPET, 65.0),
        ("horn", HORN, 60.0),
        ("trombone", TROMBONE, 53.0),
        ("tuba", TUBA, 40.0),
    ] {
        let of_it = |velocity: f32| {
            let sides = Rig::new(RATE, 2, &of(horn, &[])).note(key, velocity, 1.0, 0.0);
            let high = (2_000.0 / hz(key)).round();
            let [low, high] = [2.0, high].map(|n| partial(&sides[0], n * hz(key)));
            (level(&sides, RATE, 0.5, 1.0), high - low)
        };
        let all = [0.2, 0.5, 1.0].map(of_it);
        for (soft, hard) in all.iter().zip(&all[1..]) {
            assert!(hard.0 > soft.0 + 3.0, "{name}: {all:?}");
            assert!(hard.1 > soft.1 + 2.0, "{name}: {all:?}");
        }
    }
}

/// A key that takes over from one that is held: the lips slide there, the breath goes on.
#[test]
fn a_slur_arrives_in_tune_without_a_gap() {
    for (from, to) in [(60.0, 67.0), (67.0, 60.0), (55.0, 79.0)] {
        let mut rig = Rig::new(RATE, 4, &of(TRUMPET, &[(SLUR, 0.1)]));
        let over = RATE as usize / 2;
        let sides = rig.play(2.0, |i| (if i < over { from } else { to }, 0.8, true));
        let cents = off(&sides[0], 2.0 * hz(to));
        assert!(cents.abs() < 5.0, "{from} to {to}: {cents} cents off");
        let steps = (15..90).map(|i| level(&sides, RATE, i as f32 * 0.02, (i + 1) as f32 * 0.02));
        let least = steps.fold(f32::MAX, f32::min);
        let held = level(&sides, RATE, 1.0, 2.0);
        assert!(least > held - 12.0, "{from} to {to}: {least} of {held}");
    }
}

#[test]
fn mutes_keep_the_lows_in_and_a_plunger_the_highs() {
    let of_it = |mute: usize, closed: f32| {
        let set = of(TRUMPET, &[(MUTE, mute as f32), (CLOSED, closed)]);
        let [left, _] = Rig::new(RATE, 6, &set).note(60.0, 0.8, 1.0, 0.0);
        [1.0, 10.0].map(|n| partial(&left, n * hz(60.0)))
    };
    let open = of_it(0, 1.0);
    let (straight, plunger) = (of_it(1, 1.0), [of_it(5, 0.0), of_it(5, 1.0)]);
    assert!(straight[0] < open[0] - 12.0, "{open:?} {straight:?}");
    assert!(straight[1] > open[1] - 8.0, "{open:?} {straight:?}");
    assert!(plunger[1][1] < plunger[0][1] - 12.0, "{plunger:?}");
}

#[test]
fn a_growl_is_a_voice_beside_the_note_and_a_flutter_trembles() {
    let of_it = |set: &[(usize, f32)]| {
        let set = of(TROMBONE, set);
        Rig::new(RATE, 7, &set).note(53.0, 0.8, 2.0, 0.0)
    };
    // The voice a fifth over the note, and with it what is an octave under it.
    let hum = |growl: f32| partial(&of_it(&[(GROWL, growl), (VOICE, 7.0)])[0], 1.5 * hz(53.0));
    let (without, with) = (hum(0.0), hum(0.8));
    assert!(with > without + 20.0, "{without} {with}");
    // From the softest to the loudest of the note's periods.
    let depth = |flutter: f32| {
        let sides = of_it(&[(FLUTTER, flutter)]);
        let period = 1.0 / hz(53.0);
        let (least, most) = (0..150)
            .map(|i| {
                level(
                    &sides,
                    RATE,
                    1.0 + i as f32 * period,
                    1.0 + (i + 1) as f32 * period,
                )
            })
            .fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
        most - least
    };
    let (still, rolled) = (depth(0.0), depth(1.0));
    assert!(still < 2.5 && rolled > still + 5.0, "{still} {rolled}");
}

#[test]
fn the_hardest_attack_has_no_crest_that_breaks() {
    // How sharply it turns at most: a wave that runs into the one before it buzzes at half
    // the sample rate.
    let sharpest = |x: &[f32]| {
        let turns = x.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs());
        turns.fold(0.0f32, f32::max)
    };
    for (tube, players) in [(1.48, 1.0), (4.5, 3.0), (5.9, 4.0)] {
        for key in [40.0, 54.0, 66.0, 78.0] {
            let horn = [tube, 1.0, 1.2, 0.2, 0.4, 0.9];
            let set = of(horn, &[(TONGUE, 1.0), (COUNT, players), (BREATH, 0.0)]);
            let sides = Rig::new(RATE, 3, &set).note(key, 1.0, 1.0, 0.0);
            let (start, rest) = sides[0].split_at((0.15 * RATE) as usize);
            let (start, rest) = (sharpest(start), sharpest(rest));
            assert!(start < 3.0 * rest, "tube {tube}, key {key}: {start} {rest}");
        }
    }
}

#[test]
fn four_players_are_as_loud_as_one_and_play_in_octaves() {
    let of_it = |players: f32, parts: f32| {
        let set = of(TROMBONE, &[(COUNT, players), (PARTS, parts)]);
        Rig::new(RATE, 8, &set).note(60.0, 0.8, 2.0, 0.0)
    };
    let loud = [1.0, 2.0, 4.0].map(|n| level(&of_it(n, 0.0), RATE, 0.3, 2.0));
    let most = loud.iter().fold(f32::MIN, |a, b| a.max(*b));
    let least = loud.iter().fold(f32::MAX, |a, b| a.min(*b));
    assert!(most - least < 4.0, "{loud:?}");
    let below = |parts: f32| {
        let [left, right] = of_it(4.0, parts);
        let at = |hz: f32| partial(&left, hz).max(partial(&right, hz));
        at(1.5 * hz(60.0)) - at(2.0 * hz(60.0))
    };
    assert!(
        below(0.0) < -30.0 && below(2.0) > -15.0,
        "{} {}",
        below(0.0),
        below(2.0)
    );
}

#[test]
fn it_is_silent_before_and_after_a_note_at_any_rate() {
    for rate in [8_000.0, 22_050.0, 44_100.0, 96_000.0, 192_000.0] {
        for key in [12.0, 36.0, 60.0, 96.0, 127.0] {
            let mut rig = Rig::new(rate, 9, &of(HORN, &[]));
            let before = rig.play(0.1, |_| (key, 1.0, false));
            assert!(before.iter().flatten().all(|x| *x == 0.0));
            let sides = rig.note(key, 1.0, 0.6, 1.4);
            let peak = sides.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak < 1.5, "{rate} Hz, key {key}: {peak}");
            if (36.0..100.0).contains(&key) {
                let held = level(&sides, rate, 0.3, 0.6);
                assert!(held > -35.0, "{rate} Hz, key {key}: {held} dB");
            }
            let after = level(&sides, rate, 1.8, 2.0);
            assert!(after < -100.0, "{rate} Hz, key {key}: {after} dB after it");
        }
    }
}

/// Whatever it is set to, also from one note to the next and while one sounds.
#[test]
fn no_setting_makes_it_run_away() {
    let mut dice = kit::Rng::new(11);
    let params = Brass::SPEC.params;
    for rate in [8_000.0, 48_000.0, 192_000.0] {
        let mut rig = Rig::new(rate, 10, &[]);
        for _ in 0..24 {
            for (index, p) in params.iter().enumerate().take(GAIN).skip(1) {
                let ends = [p.min, p.max, p.min + (p.max - p.min) * dice.unit() as f64];
                rig.node
                    .set_param(index, ends[(dice.unit() * 2.99) as usize] as f32);
            }
            let key = 127.0 * dice.unit();
            let sides = rig.play(0.15, |i| (key, 1.0, i as f32 > 0.02 * rate));
            let peak = sides.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak < 6.0, "{rate} Hz: {peak}");
            assert!(sides.iter().flatten().all(|x| x.is_finite()));
        }
    }
}

/// With an accent a note begins harder than it goes on, and brighter; without one it is what
/// it always was.
#[test]
fn an_accent_is_a_push_that_settles() {
    let start = |accent: f32| {
        let set = of(TROMBONE, &[(ACCENT, accent), (SETTLE, 0.08), (WIDTH, 0.0)]);
        let [x, _] = Rig::new(RATE, 3, &set).note(55.0, 0.7, 0.8, 0.0);
        let in_db = |of: fn(&[f32]) -> f32| {
            let part = |from: f32, to: f32| of(&x[(from * RATE) as usize..(to * RATE) as usize]);
            10.0 * (part(0.03, 0.09) / part(0.6, 0.8)).log10()
        };
        // Its power, and by that the power of how fast it changes.
        let power = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32;
        let edge = |x: &[f32]| {
            let (mut own, mut steps) = (0.0, 0.0);
            for x in x.windows(2) {
                own += x[0] * x[0];
                steps += (x[1] - x[0]) * (x[1] - x[0]);
            }
            steps / own
        };
        (in_db(power), in_db(edge))
    };
    let (none, much) = (start(0.0), start(0.6));
    assert!(much.0 > none.0 + 2.0, "{none:?} {much:?}");
    assert!(much.1 > none.1 + 2.0, "{none:?} {much:?}");
}

#[test]
fn the_level_by_key_is_so_many_decibels_an_octave() {
    let level = |key: f32, by_key: f32| {
        let set = of(TROMBONE, &[(KEY_LEVEL, by_key)]);
        let [x, _] = Rig::new(RATE, 3, &set).note(key, 0.7, 0.5, 0.0);
        10.0 * x.iter().map(|x| x * x).sum::<f32>().log10()
    };
    for (key, turned) in [(36.0, 6.0), (60.0, 0.0), (72.0, -3.0)] {
        let got = level(key, -3.0) - level(key, 0.0);
        assert!((got - turned).abs() < 0.05, "{key}: {got} dB");
    }
}
