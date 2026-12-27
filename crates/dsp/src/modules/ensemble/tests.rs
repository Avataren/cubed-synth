use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

struct Rig {
    node: Ensemble,
    rate: f32,
}

impl Rig {
    fn new(rate: f32, seed: u64, set: &[(usize, f32)]) -> Rig {
        let mut node = Ensemble::new(&Context {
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

/// How far the partials of a note are off, each counted by its power.
fn cents(sides: &[Vec<f32>; 2], hz: f32) -> f32 {
    let (mut sum_of, mut weight) = (0.0, 0.0);
    for number in 1..=4 {
        let at = number as f32 * hz;
        let power = sum(&spectrum(&sides[0], at * 0.97, at * 1.03)).sqrt();
        sum_of += power * off(&sides[0], at);
        weight += power;
    }
    sum_of / weight
}

#[test]
fn a_section_is_in_tune() {
    for key in [40.0, 57.0, 69.0, 88.0, 96.0] {
        let all =
            (0..4).map(|seed| cents(&Rig::new(RATE, seed, &[]).note(key, 0.7, 2.0, 0.0), hz(key)));
        let mean = all.sum::<f32>() / 4.0;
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
        assert!(most - least < 5.0, "key {key}: {short:?}");
        assert!(short[0] != short[1]);
        all.push(short.iter().sum::<f32>() / short.len() as f32);
    }
    let most = all.iter().fold(f32::MIN, |a, b| a.max(*b));
    let least = all.iter().fold(f32::MAX, |a, b| a.min(*b));
    assert!(most - least < 5.0, "{all:?}");
}

/// What is between the partials against what is in them, in dB, over the second from `from`.
fn between(x: &[f32], hz: f32) -> f32 {
    let (mut tone, mut noise) = (0.0, 0.0);
    for partial in 1..=20 {
        let at = |x: f32| (partial as f32 + x) * hz;
        tone += sum(&spectrum(x, at(-0.3), at(0.3)));
        // (Of the whole gap: a little of it, times what the rest is wider.)
        noise += sum(&spectrum(x, at(0.44), at(0.56))) / 0.12;
    }
    10.0 * (noise / tone).log10()
}

/// The bows are heard as they catch the strings, and not as a hiss under the note.
#[test]
fn bows_scrape_and_then_the_strings_sing() {
    // (The test's spectrum is that of its second second.)
    let begins = |scrape: f32| {
        let set = [(SCRAPE, scrape), (SETTLE, 0.2), (ATTACK, 0.05)];
        let [left, _] = Rig::new(RATE, 1, &set).note(57.0, 0.7, 2.0, 0.0);
        let mut late = vec![0.0; RATE as usize];
        late.extend(&left[..(0.25 * RATE) as usize]);
        late.resize(2 * RATE as usize, 0.0);
        (between(&late, hz(57.0)), between(&left, hz(57.0)))
    };
    let (start, held) = begins(1.0);
    assert!(held < -25.0, "{held} dB under a held note");
    let (clean, _) = begins(0.0);
    assert!(start > clean + 3.0, "{start} dB, without a scrape {clean}");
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
    assert!(hard.1 > soft.1 + 2.0, "{soft:?} {hard:?}");
}

/// The next note of a tied line begins on bows that are on their strings: there is no hole
/// between two notes, and none in one that is struck again.
#[test]
fn a_tied_note_carries_on() {
    let mut rig = Rig::new(RATE, 5, &[]);
    let first = rig.note(60.0, 0.7, 1.0, 0.03);
    let next = rig.note(62.0, 0.7, 1.0, 0.0);
    let held = level(&first, RATE, 0.6, 1.0);
    for step in 0..10 {
        let at = 0.02 * step as f32;
        let now = level(&next, RATE, at, at + 0.04);
        assert!(now > held - 9.0, "{at} s on: {now} dB after {held}");
    }
}

/// Both sides are as loud, and what is lost when they are one is little.
#[test]
fn two_sides_make_one() {
    for key in [40.0, 55.0, 70.0, 85.0] {
        let sides = Rig::new(RATE, 7, &[]).note(key, 0.7, 3.0, 0.0);
        let one: Vec<f32> = sides[0]
            .iter()
            .zip(&sides[1])
            .map(|(l, r)| 0.5 * (l + r))
            .collect();
        let of = |x: &Vec<f32>| level(&[x.clone(), x.clone()], RATE, 0.5, 3.0);
        let (left, right, one) = (of(&sides[0]), of(&sides[1]), of(&one));
        assert!((left - right).abs() < 2.5, "key {key}: {left} and {right}");
        let mean = 0.5 * (left + right);
        assert!(one > mean - 3.0, "key {key}: {one} of {mean}");
    }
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
    let specs = Ensemble::SPEC.params;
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
            // (Two dozen players on exactly one note at four times the usual gain.)
            assert!(peak < 40.0, "corner {corner}, key {key}: {peak}");
        }
        rig.node.reset();
        rig.node.set_param(RELEASE, 0.1);
        let sides = rig.note(60.0, 0.8, 0.2, 1.5);
        let after = level(&sides, RATE, 1.5, 1.7);
        assert!(after < -90.0, "corner {corner}: {after} dB after it");
    }
}

/// How far the level of a held note goes up and down, in dB: steps of 50 ms, the mean of a few
/// notes.
fn wandering(set: &[(usize, f32)]) -> f32 {
    let mut all = 0.0;
    for seed in 0..4 {
        let sides = Rig::new(RATE, seed, set).note(67.0, 0.7, 5.0, 0.0);
        let steps: Vec<f32> = (0..80)
            .map(|step| 0.8 + step as f32 * 0.05)
            .map(|from| level(&sides, RATE, from, from + 0.05))
            .collect();
        let mean = steps.iter().sum::<f32>() / steps.len() as f32;
        let square = steps.iter().map(|x| (x - mean).powi(2)).sum::<f32>();
        all += (square / steps.len() as f32).sqrt() / 4.0;
    }
    all
}

#[test]
fn players_who_breathe_together_and_do_not_heed_each_other_move_more() {
    let still = wandering(&[(HEED, 1.0), (BREATH, 0.0)]);
    let alive = wandering(&[(HEED, 0.0), (BREATH, 1.0)]);
    assert!(alive > still + 0.3, "{alive} dB against {still}");
    // It is a section, and no tremolo.
    assert!(alive < 4.0, "{alive} dB up and down");
}

#[test]
fn a_note_is_there_soon_after_its_key() {
    // With an arm of 80 ms: half as loud as it gets within twice that, at the top and at the
    // bottom.
    for key in [36.0, 60.0, 88.0] {
        let late = (0..4)
            .map(|seed| {
                let sides = Rig::new(RATE, seed, &[(ATTACK, 0.08)]).note(key, 0.7, 1.2, 0.0);
                level(&sides, RATE, 0.1, 0.16) - level(&sides, RATE, 0.4, 1.2)
            })
            .sum::<f32>()
            / 4.0;
        assert!(
            late > -6.0,
            "key {key}: {late} dB after a tenth of a second"
        );
    }
}

#[test]
fn a_lighter_bow_loses_more_edge_than_fundamental() {
    let bands = |pressure| {
        let set = [(BOW_PRESSURE, pressure), (BOW, 1.2), (BREATH, 0.0)];
        let [left, _] = Rig::new(RATE, 4, &set).note(60.0, 0.8, 2.0, 0.0);
        [
            sum(&spectrum(&left, 245.0, 275.0)),
            sum(&spectrum(&left, 3000.0, 3600.0)),
        ]
    };
    let [base, edge] = bands(0.0);
    let [held, soft] = bands(1.0);
    assert!(held > 0.8 * base);
    assert!(soft / held < 0.6 * edge / base);
}
