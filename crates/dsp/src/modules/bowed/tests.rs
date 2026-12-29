use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::phrase::Before;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

struct Rig {
    node: Bowed,
    rate: f32,
    phrase: Phrase,
}

impl Rig {
    fn new(rate: f32, seed: u64, set: &[(usize, f32)]) -> Rig {
        let mut node = Bowed::new(&Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed,
        });
        for (index, value) in set {
            node.set_param(*index, *value);
        }
        let phrase = Phrase::default();
        Rig { node, rate, phrase }
    }

    /// `on` seconds of a note and `off` seconds after it, both sides.
    fn note(&mut self, key: f32, velocity: f32, on: f32, off: f32) -> [Vec<f32>; 2] {
        self.note_and(key, velocity, on, off, |_| ())
    }

    /// The same, with a look at the strings after every block.
    fn note_and(
        &mut self,
        key: f32,
        velocity: f32,
        on: f32,
        off: f32,
        mut look: impl FnMut(&Players),
    ) -> [Vec<f32>; 2] {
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
            self.node.note(&Note {
                frequency: &[],
                key: None,
                count: 0,
                beat: Default::default(),
                touch: Default::default(),
                phrase: self.phrase,
            });
            self.node.render(&inputs, &mut outputs, BLOCK);
            look(&self.node.players);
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

/// A bow that is laid on quickly scrapes; one that swells does not, and begins from nothing.
#[test]
fn a_bitten_note_begins_with_a_scrape_and_a_slow_one_from_nothing() {
    let begin = |bite: f32, attack: f32| {
        let set = [(BITE, bite), (ATTACK, attack)];
        let [left, _] = Rig::new(RATE, 5, &set).note(69.0, 0.7, 2.0, 0.0);
        // What lies between the first partials over 0.1 s, against them.
        let part = &left[..4_800];
        let at = |hz: f32| {
            let step = std::f32::consts::TAU * hz / RATE;
            let wave = |f: fn(f32) -> f32| {
                let x = part.iter().enumerate();
                x.map(|(i, x)| x * f(step * i as f32)).sum::<f32>()
            };
            wave(f32::cos).powi(2) + wave(f32::sin).powi(2)
        };
        let noise: f32 = (1..12).map(|p| at((p as f32 + 0.5) * hz(69.0))).sum();
        let tone: f32 = (1..12).map(|p| at(p as f32 * hz(69.0))).sum();
        let first = level(&[left.clone(), left.clone()], RATE, 0.0, 0.02);
        let held = level(&[left.clone(), left], RATE, 1.0, 2.0);
        (10.0 * (noise / tone).log10(), first - held)
    };
    let (soft, hard) = (begin(0.0, 0.03), begin(1.0, 0.03));
    assert!(hard.0 > soft.0 + 6.0, "{soft:?} {hard:?}");
    let slow = begin(0.1, 0.8);
    assert!(slow.1 < -25.0, "{slow:?}");
    assert!(hard.1 > -20.0, "{hard:?}");
}

/// However hard, soft, near or far the bow is, the string settles on its own note.
#[test]
fn no_bow_puts_a_string_out_of_tune() {
    let mut worst = (0.0f32, 0.0, 0.0, 0.0);
    for key in [40.0, 64.0, 81.0, 93.0] {
        for (force, place) in [(0.0, 0.5), (1.0, 0.5), (0.5, 0.0), (0.5, 1.0)] {
            let set = [
                (COUNT, 4.0),
                (FORCE, force),
                (PLACE, place),
                (SPREAD, 0.0),
                (DRIFT, 0.0),
                (VIBRATO, 0.0),
            ];
            let [left, _] = Rig::new(RATE, 7, &set).note(key, 0.75, 2.0, 0.0);
            let cents = off(&left, 2.0 * hz(key));
            if cents.abs() > worst.0.abs() {
                worst = (cents, key, force, place);
            }
        }
    }
    assert!(worst.0.abs() < 6.0, "{worst:?} (cents, key, force, place)");
}

/// One player has a body of many resonances: its partials swing as the vibrato moves them.
#[test]
fn a_single_player_is_as_loud_as_a_section_and_moves() {
    let set = [(COUNT, 1.0), (SPREAD, 0.0), (KIND, 1.0)];
    let one = Rig::new(RATE, 3, &set).note(69.0, 0.7, 2.0, 0.0);
    let all = Rig::new(RATE, 3, &[]).note(69.0, 0.7, 2.0, 0.0);
    let apart = level(&one, RATE, 1.0, 2.0) - level(&all, RATE, 1.0, 2.0);
    assert!(apart.abs() < 8.0, "{apart} dB");
    // Against the same bow under a still hand, whose slow ways are the same.
    let moves = [62.0, 65.0, 69.0, 72.0, 76.0].map(|key| {
        let [with, without] = [20.0, 0.0].map(|vibrato| {
            let set = [set[0], set[1], set[2], (VIBRATO, vibrato), (DRIFT, 0.0)];
            Rig::new(RATE, 3, &set).note(key, 0.7, 2.0, 0.0)
        });
        let at = |i: usize| i as f32 * 0.025;
        let step =
            |i| level(&with, RATE, at(i), at(i + 1)) - level(&without, RATE, at(i), at(i + 1));
        let steps: Vec<f32> = (40..79).map(step).collect();
        let mean = steps.iter().sum::<f32>() / steps.len() as f32;
        steps.iter().map(|x| (x - mean).abs()).sum::<f32>() / steps.len() as f32
    });
    let mean = moves.iter().sum::<f32>() / moves.len() as f32;
    assert!(mean > 0.4, "{moves:?}");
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
    // (A bow comes to its end now and then and turns.)
    assert!(still < 9.0, "{still}");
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
    let specs = Bowed::SPEC.params;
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

/// The strings of a high note have short lines: a hand that slides down them asks for more.
#[test]
fn a_note_may_slide_down_by_octaves() {
    let still = [(COUNT, 8.0), (SPREAD, 0.0), (DRIFT, 0.0), (VIBRATO, 0.0)];
    for (from, to) in [(96.0, 84.0), (84.0, 48.0), (60.0, 28.0), (28.0, 72.0)] {
        let mut rig = Rig::new(RATE, 5, &still);
        rig.note(from, 0.75, 0.3, 0.0);
        let [left, _] = rig.note(to, 0.75, 2.0, 0.0);
        let cents = off(&left, 2.0 * hz(to));
        assert!(cents.abs() < 6.0, "{from} to {to}: {cents} cents");
        let same = Rig::new(RATE, 5, &still).note(to, 0.75, 2.0, 0.0);
        let [slid, struck] = [&left, &same[0]].map(|x| sum(&spectrum(x, 20.0, 4000.0)));
        let apart = 10.0 * (slid / struck).log10();
        // (The body stays the one the note began with, and is weaker at another's notes.)
        assert!(apart.abs() < 12.0, "{from} to {to}: {apart} dB");
    }
}

#[test]
fn a_bow_that_leans_in_is_loudest_a_tenth_of_a_second_into_the_note() {
    // One player, whose arm takes 30 ms: with and without the swell after that.
    let swell = |accent: f32| {
        let one = [(COUNT, 1.0), (VIBRATO, 0.0), (DRIFT, 0.0)];
        let mut rig = Rig::new(RATE, 5, &one);
        rig.node.set_param(ATTACK, 0.03);
        rig.node.set_param(BITE, 0.0);
        rig.node.set_param(ACCENT, accent);
        let sides = rig.note(67.0, 0.7, 1.5, 0.0);
        level(&sides, RATE, 0.08, 0.16) - level(&sides, RATE, 0.9, 1.4)
    };
    let (still, leaning) = (swell(0.0), swell(1.0));
    assert!(
        still.abs() < 2.0,
        "{still} dB over the rest without a swell"
    );
    assert!(
        leaning > still + 2.0,
        "{leaning} dB with it, {still} without"
    );
}

/// Where the bow of a player ends, the turn is heard as a dip and not as a hole.
#[test]
fn a_long_note_only_dips_where_the_bow_turns() {
    let alone = [
        (COUNT, 1.0),
        (SPREAD, 0.0),
        (DRIFT, 0.0),
        (VIBRATO, 0.0),
        (STROKE, 2.0),
    ];
    for (instrument, key) in [(1.0, 64.0), (1.0, 80.0), (2.0, 60.0), (3.0, 45.0)] {
        for seed in 1..=3 {
            let mut rig = Rig::new(RATE, seed, &[&alone[..], &[(KIND, instrument)]].concat());
            let sides = rig.note(key, 0.7, 5.0, 0.0);
            let level = |at: usize| level(&sides, RATE, 0.02 * at as f32, 0.02 * (at + 2) as f32);
            let held: Vec<f32> = (25..247).map(level).collect();
            let mut middle = held.clone();
            middle.sort_by(f32::total_cmp);
            let middle = middle[middle.len() / 2];
            let deepest = held.iter().fold(f32::INFINITY, |a, x| a.min(*x)) - middle;
            assert!(deepest > -5.0, "key {key}, seed {seed}: {deepest} dB");
        }
    }
}

/// The walls do not send a deep note of one player back upside down at one ear: on one speaker
/// it would be gone. (These keys were the worst.)
#[test]
fn one_player_is_not_hollow() {
    for (kind, keys) in [
        (1.0, [75.0, 76.0, 77.0]),
        (2.0, [58.0, 66.0, 74.0]),
        (3.0, [38.0, 57.0, 58.0]),
    ] {
        let set = [(COUNT, 1.0), (KIND, kind), (ROOM, 0.45), (WIDTH, 0.5)];
        for key in keys {
            let [left, right] = Rig::new(RATE, 1, &set).note(key, 0.7, 2.0, 0.0);
            let from = (0.5 * RATE) as usize;
            let both = |a: &[f32], b: &[f32]| -> f32 {
                a[from..].iter().zip(&b[from..]).map(|(a, b)| a * b).sum()
            };
            let alike = both(&left, &right) / (both(&left, &left) * both(&right, &right)).sqrt();
            assert!(alike > 0.6, "{kind} {key}: {alike}");
        }
    }
}

/// How often a turn the string slips under the bow of a held note, in stretches of a tenth of a
/// second: once is a string's own motion, twice a thin, whistling one.
fn slips(set: &[(usize, f32)], key: f32, velocity: f32, seconds: f32, seed: u64) -> Vec<f32> {
    let mut rig = Rig::new(RATE, seed, set);
    assert_eq!(rig.node.players.tick, BLOCK);
    let mut under = Vec::new();
    rig.note_and(key, velocity, seconds, 0.0, |players| {
        under.extend(players.under_the_bow(BLOCK))
    });
    let turn = RATE / hz(key);
    let (mut last, mut starts) = (-turn, Vec::new());
    for i in 1..under.len() {
        // (What comes within a quarter of a turn is the same slip.)
        if under[i] < 0.0 && under[i - 1] >= 0.0 && i as f32 - last > 0.25 * turn {
            starts.push(i);
            last = i as f32;
        }
    }
    let part = (0.1 * RATE) as usize;
    (0..under.len() / part)
        .map(|k| {
            let here = starts.iter().filter(|i| **i / part == k).count();
            here as f32 * turn / part as f32
        })
        .collect()
}

/// One player as the General MIDI bank has it, with a still hand.
const SOLO: [(usize, f32); 9] = [
    (COUNT, 1.0),
    (SPREAD, 0.0),
    (STAGGER, 0.0),
    (VIBRATO, 0.0),
    (VELOCITY, 0.0),
    (BITE, 0.35),
    (ATTACK, 0.03),
    (ACCENT, 0.3),
    (RELEASE, 0.15),
];

/// However softly the deepest strings are played: the force goes with the speed.
#[test]
fn a_living_arm_lets_no_string_slip_twice() {
    let share = |more: &[(usize, f32)], key: f32, velocity: f32| {
        let set = [&SOLO[..], more].concat();
        let all = (0..4).flat_map(|seed| slips(&set, key, velocity, 2.3, seed).split_off(3));
        let all: Vec<f32> = all.collect();
        all.iter().filter(|x| **x > 1.3).count() as f32 / all.len() as f32
    };
    for (kind, key) in [
        (4.0, 28.0),
        (3.0, 36.0),
        (3.0, 43.0),
        (2.0, 48.0),
        (1.0, 55.0),
    ] {
        for velocity in [0.25, 0.6] {
            let bad = share(&[(KIND, kind), (ALIVE, 1.0)], key, velocity);
            assert!(bad < 0.04, "key {key}, velocity {velocity}: {bad}");
        }
    }
    // (A bow that is hardly pressed, far from the bridge, does: so it would be seen.)
    let light = [(KIND, 3.0), (FORCE, 0.0), (VEL_FORCE, 0.0), (PLACE, 1.0)];
    let starved = share(&light, 36.0, 0.3);
    assert!(starved > 0.1, "{starved}");
}

#[test]
fn a_living_arm_moves_a_held_note_and_leaves_its_pitch_alone() {
    // (200 Hz, for each piece of time to hold whole turns of it.)
    let key = 69.0 + 12.0 * (200.0f32 / 440.0).log2();
    let play = |alive: f32, seed: u64| {
        let set = [&SOLO[..], &[(ALIVE, alive), (KIND, 1.0), (DRIFT, 0.0)]].concat();
        Rig::new(RATE, seed, &set).note(key, 0.7, 3.0, 0.0)
    };
    // From one twentieth of a second to the next but one: what is quicker than a slow swell.
    let moves = |alive: f32| {
        let one = |seed| {
            let sides = play(alive, seed);
            let at = |i: usize| level(&sides, RATE, 0.05 * i as f32, 0.05 * (i + 1) as f32);
            let steps = (16..56).map(|i| (at(i + 2) - at(i)).powi(2));
            steps.sum::<f32>() / 40.0
        };
        ((0..4).map(one).sum::<f32>() / 4.0).sqrt()
    };
    let (still, alive) = (moves(0.0), moves(1.0));
    assert!(alive > 1.3 * still, "{still} dB, {alive} dB");
    assert!(alive < 1.5, "{alive} dB");
    let cents = off(&play(1.0, 5)[0], 2.0 * hz(key));
    assert!(cents.abs() < 6.0, "{cents}");
}

/// The place of a moving bow goes along with the length of the string.
#[test]
fn a_moving_bow_may_slide_too() {
    for (from, to) in [
        (96.0, 84.0),
        (84.0, 48.0),
        (60.0, 28.0),
        (28.0, 72.0),
        (57.0, 59.0),
    ] {
        let set = [&SOLO[..], &[(ALIVE, 1.0), (DRIFT, 0.0)]].concat();
        let mut rig = Rig::new(RATE, 5, &set);
        let before = rig.note(from, 0.75, 0.3, 0.0);
        let [left, _] = rig.note(to, 0.75, 2.0, 0.0);
        let cents = off(&left, 2.0 * hz(to));
        assert!(cents.abs() < 8.0, "{from} to {to}: {cents} cents");
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |most, x| most.max(x.abs()));
        let grown = peak(&left) / peak(&before[0]);
        assert!(grown < 3.0, "{from} to {to}: {grown}");
    }
}

/// What follows a long note begins softly and in tune, and what follows a short one, or nothing,
/// as it always did.
#[test]
fn a_stroke_after_a_long_one_begins_softly() {
    let after = |length: f32| Phrase {
        before: (length > 0.0).then_some(Before {
            rest: 0.0,
            length,
            harder: 0.0,
        }),
        passed: None,
    };
    for (kind, key) in [(1.0, 69.0), (3.0, 45.0)] {
        let play = |length: f32, breath: f32| {
            let set = [&SOLO[..], &[(BREATH, breath), (KIND, kind)]].concat();
            let mut rig = Rig::new(RATE, 3, &set);
            rig.phrase = after(length);
            rig.note(key, 0.7, 2.0, 0.0)
        };
        let plain = play(0.0, 1.0);
        assert!(plain == play(1.0, 0.0) && plain == play(0.2, 1.0));
        let soft = play(1.0, 1.0);
        let less =
            |from: f32, to: f32| level(&soft, RATE, from, to) - level(&plain, RATE, from, to);
        let steps = [less(0.01, 0.04), less(0.08, 0.12), less(0.8, 1.2)];
        assert!(steps[0] < -8.0 && steps[1] < -4.0, "key {key}: {steps:?}");
        assert!(steps[2].abs() < 1.0, "key {key}: {steps:?}");
        let cents = off(&soft[0], 2.0 * hz(key));
        assert!(cents.abs() < 8.0, "key {key}: {cents}");
    }
}

/// Every one of them has found its way into Helmholtz's motion a quarter of a second later.
#[test]
fn no_soft_stroke_stays_weak() {
    let mut weak = Vec::new();
    for (kind, keys) in [(1.0, 57..72), (3.0, 45..60)] {
        for key in keys {
            let held = |length: f32| {
                let set = [&SOLO[..], &[(BREATH, 1.0), (KIND, kind)]].concat();
                let mut rig = Rig::new(RATE, key as u64, &set);
                rig.phrase.before = (length > 0.0).then_some(Before {
                    rest: 0.0,
                    length,
                    harder: 0.0,
                });
                level(&rig.note(key as f32, 0.7, 0.4, 0.0), RATE, 0.25, 0.35)
            };
            let less = held(1.0) - held(0.0);
            if less < -6.0 {
                weak.push((key, less));
            }
        }
    }
    assert!(weak.len() < 2, "{weak:?}");
}

/// A note that another one follows is over at once, and without a click.
#[test]
fn a_note_that_is_passed_makes_room() {
    let end = |passed: bool| {
        let mut rig = Rig::new(
            RATE,
            3,
            &[&SOLO[..], &[(BREATH, 1.0), (KIND, 1.0)]].concat(),
        );
        rig.note(69.0, 0.7, 1.0, 0.0);
        rig.phrase.passed = passed.then_some(Before {
            rest: 0.0,
            length: 1.0,
            harder: 0.0,
        });
        // (The gate is down from the first frame on.)
        rig.note(69.0, 0.7, 0.0, 0.5)
    };
    let (own, passed) = (end(false), end(true));
    let at = |sides: &[Vec<f32>; 2], from: f32| level(sides, RATE, from, from + 0.01);
    let less = [0.0, 0.05].map(|from| at(&passed, from) - at(&own, from));
    assert!(less[0].abs() < 2.0 && less[1] < -10.0, "{less:?}");
    let step = |x: &[f32]| x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(step(&passed[0]) < 1.1 * step(&own[0]));
}
