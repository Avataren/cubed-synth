use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

struct Rig {
    node: Section,
    rate: f32,
}

impl Rig {
    fn new(rate: f32, seed: u64, set: &[(usize, f32)]) -> Rig {
        let mut node = Section::new(&Context {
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
        let mut sides = [Vec::new(), Vec::new()];
        let last = (on * self.rate) as usize;
        for start in (0..((on + off) * self.rate) as usize).step_by(BLOCK) {
            let gate: [f32; BLOCK] = std::array::from_fn(|i| (start + i < last) as u32 as f32);
            let lanes = [
                (PortId::GlobalFrequency, [hz(key); BLOCK]),
                (PortId::CombinedGate, gate),
                (PortId::GlobalVelocity, [velocity; BLOCK]),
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

/// Power by frequency in steps of 1 Hz, of one second from the first on.
fn spectrum(x: &[f32], from: f32, to: f32) -> Vec<(f32, f32)> {
    let x = &x[RATE as usize..2 * RATE as usize];
    let at = |hz: usize| {
        let step = std::f64::consts::TAU * hz as f64 / RATE as f64;
        // (Goertzel's way to one line of a spectrum.)
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for (i, x) in x.iter().enumerate() {
            let window = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / RATE as f64).cos();
            (a, b) = (*x as f64 * window + 2.0 * step.cos() * a - b, a);
        }
        (hz as f32, (a * a + b * b - 2.0 * step.cos() * a * b) as f32)
    };
    (from as usize..=to as usize).map(at).collect()
}

fn sum(spectrum: &[(f32, f32)]) -> f32 {
    spectrum.iter().map(|(_, power)| power).sum()
}

/// Middle of a partial, in cents from where it should be.
fn off(x: &[f32], hz: f32) -> f32 {
    let lines = spectrum(x, hz * 0.96, hz * 1.04);
    let middle = lines.iter().map(|(hz, power)| hz * power).sum::<f32>() / sum(&lines);
    1200.0 * (middle / hz).log2()
}

#[test]
fn a_section_is_in_tune() {
    for key in [52.0, 69.0, 88.0] {
        let cents = (0..4).map(|seed| {
            let [left, _] = Rig::new(RATE, seed, &[]).note(key, 0.7, 2.0, 0.0);
            // The second partial, which is as wide in cents and wider in Hz.
            off(&left, 2.0 * hz(key))
        });
        let mean = cents.sum::<f32>() / 4.0;
        assert!(mean.abs() < 5.0, "key {key}: {mean} cents off");
    }
}

#[test]
fn every_key_is_about_as_loud_and_repeated_notes_are_not_far_apart() {
    let mut all = Vec::new();
    for key in (36..=96).step_by(5) {
        let mut rig = Rig::new(RATE, 3, &[]);
        let short: Vec<f32> = (0..8)
            .map(|_| level(&rig.note(key as f32, 0.7, 0.15, 1.35), RATE, 0.0, 0.4))
            .collect();
        let most = short.iter().fold(f32::MIN, |a, b| a.max(*b));
        let least = short.iter().fold(f32::MAX, |a, b| a.min(*b));
        assert!(most - least < 5.5, "key {key}: {short:?}");
        assert!(short[0] != short[1]);
        all.push(short.iter().sum::<f32>() / short.len() as f32);
    }
    let most = all.iter().fold(f32::MIN, |a, b| a.max(*b));
    let least = all.iter().fold(f32::MAX, |a, b| a.min(*b));
    assert!(most - least < 5.0, "{all:?}");
}

/// What is between the partials is not a hiss under the note.
#[test]
fn there_is_no_noise_beside_the_strings() {
    let [left, _] = Rig::new(RATE, 1, &[]).note(57.0, 0.7, 2.0, 0.0);
    let (mut tone, mut noise) = (0.0, 0.0);
    for partial in 1..=20 {
        let at = |x: f32| (partial as f32 + x) * hz(57.0);
        tone += sum(&spectrum(&left, at(-0.3), at(0.3)));
        // (Of the whole gap: a little of it, times what the rest is wider.)
        noise += sum(&spectrum(&left, at(0.46), at(0.54))) / 0.08;
    }
    let under = 10.0 * (noise / tone).log10();
    assert!(under < -25.0, "{under} dB");
}

#[test]
fn harder_is_louder_and_brighter() {
    let bright = |velocity: f32| {
        let sides = Rig::new(RATE, 2, &[]).note(60.0, velocity, 2.0, 0.0);
        let high = sum(&spectrum(&sides[0], 3_000.0, 3_600.0));
        let low = sum(&spectrum(&sides[0], 200.0, 800.0));
        (level(&sides, RATE, 1.0, 2.0), 10.0 * (high / low).log10())
    };
    let (soft, hard) = (bright(0.3), bright(1.0));
    assert!(hard.0 > soft.0 + 10.0, "{soft:?} {hard:?}");
    assert!(hard.1 > soft.1 + 3.0, "{soft:?} {hard:?}");
}

#[test]
fn the_desks_play_in_octaves() {
    let share = |parts: f32| {
        let set = [(PARTS, parts), (SPREAD, 0.0), (DRIFT, 0.0), (VIBRATO, 0.0)];
        let [left, right] = Rig::new(RATE, 4, &set).note(69.0, 0.7, 2.0, 0.0);
        let near = |hz: f32| {
            let near = |x: &[f32]| sum(&spectrum(x, hz - 8.0, hz + 8.0));
            near(&left) + near(&right)
        };
        near(220.0) / near(440.0)
    };
    assert!(share(0.0) < 1e-3, "{}", share(0.0));
    assert!(share(1.0) > 0.1, "{}", share(1.0));
    assert!(share(2.0) > 0.1, "{}", share(2.0));
}

/// One player's trembling bow stops at every turn; a section of them is never silent.
#[test]
fn a_tremolo_trembles() {
    let deepest = |tremolo: f32, players: f32, seed: u64| {
        let set = [(TREMOLO, tremolo), (COUNT, players), (VIBRATO, 0.0)];
        let sides = Rig::new(RATE, seed, &set).note(72.0, 0.7, 3.0, 0.0);
        let at = |i: usize| i as f32 * 0.01;
        let steps = (100..299).map(|i| level(&sides, RATE, at(i), at(i + 1)));
        let steps = steps.collect::<Vec<f32>>();
        let mean = steps.iter().sum::<f32>() / steps.len() as f32;
        mean - steps.iter().fold(f32::MAX, |a, b| a.min(*b))
    };
    let still = deepest(0.0, 1.0, 6);
    assert!(still < 3.0, "{still}");
    let one = deepest(1.0, 1.0, 6);
    assert!(one > 10.0, "{one}");
    // (Now and then all desks turn at once: the middle one of nine notes.)
    let mut all: [f32; 9] = std::array::from_fn(|seed| deepest(1.0, 12.0, seed as u64));
    all.sort_by(f32::total_cmp);
    assert!(all[4] < 11.0, "{all:?}");
}

#[test]
fn the_highest_and_lowest_notes_hold_at_any_rate() {
    for rate in [8_000.0, 22_050.0, 44_100.0, 96_000.0, 192_000.0] {
        for key in [12.0, 36.0, 96.0, 127.0] {
            let mut rig = Rig::new(rate, 9, &[]);
            let sides = rig.note(key, 1.0, 0.6, 2.5);
            let peak = |x: &Vec<f32>| x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            let most = peak(&sides[0]).max(peak(&sides[1]));
            assert!(most < 1.5, "{rate} Hz, key {key}: {most}");
            if key < 100.0 {
                let held = level(&sides, rate, 0.3, 0.6);
                assert!(held > -32.0, "{rate} Hz, key {key}: {held} dB");
            }
            let after = level(&sides, rate, 2.6, 3.0);
            assert!(after < -90.0, "{rate} Hz, key {key}: {after} dB after it");
        }
    }
}

/// Every setting at one end or the other, notes that come before the last one is over, and
/// pitches no string has.
#[test]
fn no_setting_and_no_pitch_breaks_it() {
    let specs = Section::SPEC.params;
    for corner in 0..48u32 {
        // (All low, all high, then a mixture.)
        let high = |i: usize| match corner {
            0 => false,
            1 => true,
            _ => (corner.wrapping_mul(0x9E37_79B9) >> (i % 29)) & 1 == 1,
        };
        let ends = specs.iter().enumerate().skip(1).map(|(i, spec)| {
            let end = if high(i) { spec.max } else { spec.min };
            (i, end as f32)
        });
        let mut rig = Rig::new(48_000.0, corner as u64, &ends.collect::<Vec<_>>());
        for key in [
            60.0,
            -200.0,
            72.0,
            300.0,
            f32::NAN,
            31.0,
            f32::INFINITY,
            64.0,
        ] {
            let sides = rig.note(key, 1.0, 0.05, 0.02);
            let sound = sides.iter().flatten();
            let peak = sound.fold(0.0f32, |most, x| {
                if x.is_finite() {
                    most.max(x.abs())
                } else {
                    f32::MAX
                }
            });
            // (Sixteen players on exactly one note at four times the usual gain make 26.)
            assert!(peak < 40.0, "corner {corner}, key {key}: {peak}");
        }
        rig.node.reset();
        rig.node.set_param(RELEASE, 0.1);
        let sides = rig.note(60.0, 0.8, 0.2, 1.5);
        let after = level(&sides, RATE, 1.5, 1.7);
        assert!(after < -90.0, "corner {corner}: {after} dB after it");
    }
}
