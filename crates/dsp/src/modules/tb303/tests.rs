//! The whole voice.

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};

const BLOCK: usize = 128;

/// A key that goes down: when (seconds), until when, its frequency and velocity. One that begins
/// while another is held takes over its voice, as a synth with one voice does it.
type Key = (f32, f32, f32, f32);

struct Rig {
    node: Acid,
    rate: f32,
    clock: usize,
}

impl Rig {
    fn new(rate: f32, settings: &[(&str, f32)]) -> Rig {
        let ctx = Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed: 3,
        };
        let mut rig = Rig {
            node: Acid::new(&ctx),
            rate,
            clock: 0,
        };
        rig.set("gain", 1.0);
        settings
            .iter()
            .for_each(|(key, value)| rig.set(key, *value));
        rig
    }

    fn set(&mut self, key: &str, value: f32) {
        let index = Acid::SPEC.params.iter().position(|p| p.key == key);
        self.node.set_param(index.expect(key), value);
    }

    /// The sound, the gate and the accents over some seconds.
    fn play(&mut self, seconds: f32, keys: &[Key]) -> [Vec<f32>; 3] {
        let mut out = [Vec::new(), Vec::new(), Vec::new()];
        for _ in 0..(seconds * self.rate / BLOCK as f32).ceil() as usize {
            let at = |i: usize| (self.clock + i) as f32 / self.rate;
            let of = |i: usize| {
                let begun = keys.iter().rev().find(|k| k.0 <= at(i));
                begun.copied().unwrap_or((0.0, 0.0, 65.4, 0.5))
            };
            let hz: Vec<f32> = (0..BLOCK).map(|i| of(i).2).collect();
            let velocity: Vec<f32> = (0..BLOCK).map(|i| of(i).3).collect();
            let down = |i: usize| keys.iter().any(|k| k.0 <= at(i) && at(i) < k.1);
            let gate: Vec<f32> = (0..BLOCK).map(|i| f32::from(down(i))).collect();
            let source = |buffer| {
                [ModulationSource {
                    buffer,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }]
            };
            let (hz, velocity, gate) = (source(&hz), source(&velocity), source(&gate));
            let mut inputs = Inputs::new();
            inputs.insert(PortId::GlobalFrequency, &hz);
            inputs.insert(PortId::GlobalVelocity, &velocity);
            inputs.insert(PortId::CombinedGate, &gate);
            let mut blocks = [[0.0f32; BLOCK]; 4];
            {
                let mut outputs = Outputs::new();
                for (block, port) in blocks.iter_mut().zip(Acid::SPEC.outputs) {
                    outputs.insert(port.port, block);
                }
                self.node.render(&inputs, &mut outputs, BLOCK);
            }
            for (out, block) in out.iter_mut().zip(&blocks[1..]) {
                out.extend_from_slice(block);
            }
            self.clock += BLOCK;
        }
        out
    }
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

/// The size of a partial.
fn partial(x: &[f32], rate: f32, hz: f32) -> f32 {
    let (mut re, mut im, mut sum) = (0.0f64, 0.0f64, 0.0f64);
    let n = x.len() as f64;
    for (i, x) in x.iter().enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
        let (s, c) = (std::f64::consts::TAU * f64::from(hz / rate) * i as f64).sin_cos();
        re += w * c * f64::from(*x);
        im += w * s * f64::from(*x);
        sum += w;
    }
    (2.0 * re.hypot(im) / sum) as f32
}

const LONG: [(&str, f32); 3] = [("volume_decay", 30.0), ("env_mod", 0.0), ("accent", 0.0)];

#[test]
fn the_pitch_is_the_keys() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for wave in [0.0, 1.0] {
            let mut rig = Rig::new(rate, &LONG);
            rig.set("wave", wave);
            let x = &rig.play(1.2, &[(0.0, 9.0, 110.0, 0.5)])[0];
            let x = &x[x.len() - rate as usize..];
            let right = partial(x, rate, 110.0);
            assert!(right > 0.05, "{rate} {wave}: {right}");
            for off in [108.0, 112.0] {
                assert!(partial(x, rate, off) < 0.02 * right, "{rate} {wave}");
            }
        }
    }
}

/// Plain notes are all alike, whatever the velocity; one at the threshold is an accent.
#[test]
fn velocity_is_an_accent_or_nothing() {
    let level = |velocity: f32| {
        let mut rig = Rig::new(48_000.0, &[("accent", 1.0), ("resonance", 0.5)]);
        let [x, _, accent] = rig.play(0.1, &[(0.0, 9.0, 65.4, velocity)]);
        (db(rms(&x[480..2_400])), accent[600])
    };
    let (soft, plain, hard) = (level(0.2), level(109.0 / 127.0), level(110.0 / 127.0));
    assert_eq!(soft, plain);
    assert_eq!((plain.1, hard.1), (0.0, 1.0));
    // (The amplifier alone gives 11 dB, and the filter is open further.)
    let more = hard.0 - plain.0;
    println!("an accent is {more} dB louder");
    assert!((9.0..16.0).contains(&more), "{more} dB");
}

/// Notes that begin under a held one: the envelopes go on, and the pitch needs the same time for a
/// small interval and a large one.
#[test]
fn a_slide_takes_the_same_time_whatever_the_interval() {
    for semitones in [-12.0f32, 3.0, 24.0] {
        let to = 65.4 * (semitones / 12.0).exp2();
        let mut rig = Rig::new(48_000.0, &[("slide", 0.06)]);
        let keys = [(0.0, 0.32, 65.4, 0.5), (0.2, 0.9, to, 0.5)];
        rig.play(0.199, &keys);
        let before = rig.node.core.octaves();
        assert_eq!(before, 0.0);
        while rig.clock < 48 * 260 {
            rig.play(0.0001, &keys);
        }
        let left = rig.node.core.octaves() * 12.0 / semitones;
        // 60 ms are 2.7 times the circuit's 22 ms: 6.6 % of the way is left.
        assert!((left.abs() - 0.066).abs() < 0.01, "{semitones}: {left}");
        let fell = rig.node.core.envelope();
        assert!(fell < 0.3, "the envelope started again: {fell}");
    }
    // Of two notes that do not touch each has its own start and its own pitch at once.
    let mut rig = Rig::new(48_000.0, &[]);
    let keys = [(0.0, 0.1, 65.4, 0.5), (0.2, 0.9, 130.8, 0.5)];
    rig.play(0.21, &keys);
    assert_eq!(rig.node.core.octaves(), 0.0);
    assert!(rig.node.core.envelope() > 0.8);
}

/// Where the filter stands with the cutoff's knob and a hand on it.
fn stands(cutoff: f32, hand: f32) -> f32 {
    let mut rig = Rig::new(48_000.0, &LONG);
    rig.set("cutoff", cutoff);
    rig.set("cutoff_hand", hand);
    rig.play(0.02, &[(0.0, 9.0, 65.4, 0.5)]);
    rig.node.core.filter_hz()
}

/// A hand on the cutoff reaches the ends of the instrument's knob from wherever it is set, and leaves
/// it there in the middle.
#[test]
fn a_hand_turns_the_cutoff_from_end_to_end() {
    for cutoff in [292.0, 464.0, 1_000.0, 2_580.0] {
        let near = |hand: f32, end: f32| {
            let (is, wanted) = (stands(cutoff, hand), stands(end, 0.5));
            assert!((is / wanted - 1.0).abs() < 0.01, "{cutoff} {hand}: {is}");
        };
        near(0.0, 292.0);
        near(0.5, cutoff);
        near(1.0, 2_580.0);
        near(0.75, (cutoff * 2_580.0).sqrt());
    }
    // Beyond the instrument it goes no further that way.
    assert_eq!(stands(4_000.0, 1.0), stands(4_000.0, 0.5));
    assert_eq!(stands(100.0, 0.0), stands(100.0, 0.5));
}

/// The same with the resonance: up to the instrument's most and not into singing, unless it is set
/// there.
#[test]
fn a_hand_turns_the_resonance_no_further_than_the_instrument() {
    let sound = |resonance: f32, hand: f32| {
        let mut rig = Rig::new(48_000.0, &LONG);
        rig.set("resonance", resonance);
        rig.set("resonance_hand", hand);
        let x = &rig.play(0.4, &[(0.0, 9.0, 65.4, 0.5)])[0];
        x[9_600..].to_vec()
    };
    let same = |a: Vec<f32>, b: Vec<f32>| {
        let off: Vec<f32> = a.iter().zip(&b).map(|(a, b)| a - b).collect();
        assert!(rms(&off) < 1e-3 * rms(&b), "{} {}", rms(&off), rms(&b));
    };
    for resonance in [0.3, 0.95] {
        same(sound(resonance, 1.0), sound(1.0, 0.5));
        same(sound(resonance, 0.0), sound(0.0, 0.5));
    }
    same(sound(1.7, 1.0), sound(1.7, 0.5));
}

/// A note that starts just where a long held one ends: the first is nearly gone, the second does not
/// jump to its full loudness.
#[test]
fn a_note_struck_on_a_held_one_does_not_jump() {
    let mut rig = Rig::new(48_000.0, &[("cutoff", 120.0), ("resonance", 0.0)]);
    rig.set("env_mod", 0.0);
    let gap = 1.0 / 48_000.0;
    let x = &rig.play(2.0, &[(0.0, 1.5, 65.4, 0.5), (1.5 + gap, 9.0, 65.4, 0.5)])[0];
    let most = x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    // What bends sharply from sample to sample is far above a saw through 120 Hz.
    let bend = |x: &[f32]| {
        let bends = x.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs());
        db(bends.fold(0.0, f32::max) / most)
    };
    let (first, second) = (bend(&x[..960]), bend(&x[71_900..72_960]));
    println!("the first start bends by {first} dB, the second by {second}");
    assert!(second < first + 3.0, "{first} {second}");
}

/// The drive makes the ladder see steep edges: they may not come back as tones between the partials.
#[test]
fn a_driven_high_note_has_nothing_between_its_partials() {
    let mut rig = Rig::new(48_000.0, &LONG);
    for (key, value) in [("drive", 1.0), ("cutoff", 8_000.0), ("resonance", 1.0)] {
        rig.set(key, value);
    }
    let x = &rig.play(1.2, &[(0.0, 9.0, 1_050.0, 0.5)])[0];
    let x = &x[x.len() - 48_000..];
    let loud = partial(x, 48_000.0, 1_050.0);
    // 96 kHz less 80 to 95 times 1050 Hz, folded down: 12 kHz to nothing.
    let aliases = (80..92).map(|n| partial(x, 48_000.0, 96_000.0 - 1_050.0 * n as f32));
    let worst = db(aliases.fold(0.0f32, f32::max) / loud);
    println!("the loudest alias is {worst} dB under the note");
    assert!(worst < -60.0, "{worst}");
}

/// How far the filter opens on each of eight sixteenths, `accents` of them first with an accent.
fn sweeps(accents: usize, resonance: f32) -> Vec<f32> {
    let settings = [("accent", 0.9), ("resonance", resonance), ("env_mod", 0.0)];
    let mut rig = Rig::new(48_000.0, &settings);
    let key = |i: usize| {
        let velocity = if i < accents { 1.0 } else { 0.5 };
        (0.12 * i as f32, 0.12 * i as f32 + 0.07, 65.4, velocity)
    };
    let keys: Vec<Key> = (0..8).map(key).collect();
    let top = |_| {
        let blocks = (0.12 * 48_000.0 / BLOCK as f32) as usize;
        let one = |_| {
            rig.play(0.001, &keys);
            rig.node.core.filter_hz()
        };
        (0..blocks).map(one).fold(0.0f32, f32::max)
    };
    (0..8).map(top).collect()
}

#[test]
fn accents_pile_up_and_the_note_after_them_is_brighter() {
    for resonance in [0.2, 1.0] {
        let (plain, some) = (sweeps(0, resonance), sweeps(4, resonance));
        println!("resonance {resonance}: {plain:.0?} {some:.0?}");
        assert!(some[1] > 1.1 * some[0], "{some:?}");
        assert!(some[3] > some[1], "{some:?}");
        assert!(some[3] < 1.6 * some[1], "it goes on for ever: {some:?}");
        assert!(some[4] > 1.3 * plain[4], "{some:?} {plain:?}");
        assert!(some[7] < 1.2 * plain[7], "{some:?} {plain:?}");
    }
}

/// At its most the resonance of the instrument rings long and stops. Above that it sings, at the
/// cutoff.
#[test]
fn the_resonance_rings_and_above_the_instruments_most_it_sings() {
    let ring = |resonance: f32, hz: f32| {
        let mut ladder = ladder::Ladder::new(96_000.0);
        let g = ladder.tuned(hz);
        ladder.next(0.5, g, resonance);
        let mut x =
            |n: usize| -> Vec<f32> { (0..n).map(|_| ladder.next(0.0, g, resonance)).collect() };
        let first = rms(&x(9_600));
        x(86_400);
        let last = x(9_600);
        (rms(&last) / first, last)
    };
    for hz in [200.0, 500.0, 1_000.0, 2_000.0, 4_000.0] {
        let level = ring(1.0, hz).0;
        assert!(level < 0.3, "{hz}: {level}");
    }
    // (Low down the capacitors on the way back push it up.)
    for hz in [500.0, 1_000.0, 4_000.0] {
        let (level, x) = ring(2.0, hz);
        assert!(level > 1.0, "{hz}: {level}");
        let near = |f: f32| partial(&x, 96_000.0, hz * f);
        let best = (0..80).map(|i| 0.9 + 0.005 * i as f32);
        let best = best.max_by(|a, b| near(*a).total_cmp(&near(*b))).unwrap();
        println!("at a cutoff of {hz} it sings at {best} of it");
        assert!((best - 1.0).abs() < 0.2, "{hz}: sings at {best} of it");
    }
}

/// The resonance costs little loudness: the knob feeds the amplifier too.
#[test]
fn full_resonance_keeps_the_loudness() {
    let level = |resonance: f32| {
        let mut rig = Rig::new(48_000.0, &LONG);
        rig.set("resonance", resonance);
        rig.set("cutoff", 700.0);
        let x = &rig.play(0.8, &[(0.0, 9.0, 65.4, 0.5)])[0];
        db(rms(&x[24_000..]))
    };
    let (none, full) = (level(0.0), level(1.0));
    println!("none {none} dB, full {full} dB");
    assert!((none - full).abs() < 6.0, "{none} {full}");
}

#[test]
fn a_note_ends_soon_after_its_key_and_a_held_one_by_itself() {
    let mut rig = Rig::new(48_000.0, &[]);
    let x = &rig.play(0.5, &[(0.0, 0.3, 65.4, 0.5)])[0];
    let at = |s: f32| (s * 48_000.0) as usize;
    assert!(rms(&x[at(0.29)..at(0.303)]) > 0.03);
    assert!(rms(&x[at(0.33)..at(0.34)]) < 0.005);
    assert!(!rig.node.keeps_sounding());
    let mut rig = Rig::new(48_000.0, &[]);
    let x = &rig.play(4.0, &[(0.0, 9.0, 65.4, 0.5)])[0];
    assert!(rms(&x[at(2.0)..at(2.1)]) > 0.005);
    assert!(rms(&x[at(3.7)..]) < 1e-3);
}

#[test]
fn a_held_key_plays_the_pattern_and_transposes_it() {
    let steps = [
        ("pattern", 1.0),
        ("tempo", 125.0),
        ("steps", 4.0),
        ("step2", 2.0),
        ("step3", 0.0),
        ("step4", 3.0),
        ("note2", 12.0),
    ];
    let mut rig = Rig::new(48_000.0, &steps);
    // A step is 0.12 s, eight are 0.96 s.
    let [x, gate, accent] = rig.play(1.0, &[(0.0, 0.96, 65.4, 1.0)]);
    let rises =
        |x: &[f32]| (1..x.len()).filter(|i| x[*i] > x[i - 1]).count() + usize::from(x[0] > 0.0);
    // (The fourth slides into the first: one gate for two notes.)
    assert_eq!((rises(&gate), rises(&accent)), (5, 2));
    let step = |i: usize| (i as f32 * 0.12 * 48_000.0) as usize;
    let low = |i: usize| partial(&x[step(i) + 480..step(i) + 3_300], 48_000.0, 65.4);
    let high = |i: usize| partial(&x[step(i) + 480..step(i) + 3_300], 48_000.0, 130.8);
    assert!(
        low(0) > high(1) * 0.1 && high(1) > 5.0 * low(1),
        "{} {}",
        low(1),
        high(1)
    );
    assert!(rms(&x[step(2) + 1_500..step(3)]) < 0.02);
    rig.play(0.1, &[]);
    assert!(!rig.node.keeps_sounding(), "it plays on without the key");
}

/// The charge of the accents is the instrument's, not a note's: a synth may take back its voice in
/// between.
#[test]
fn a_reset_keeps_the_accents_charge() {
    let bright = |reset: bool, wait: usize| {
        let mut rig = Rig::new(48_000.0, &[("accent", 1.0), ("resonance", 0.8)]);
        rig.play(0.1, &[(0.0, 0.07, 65.4, 1.0)]);
        if reset {
            rig.node.reset();
        }
        rig.node.rest(wait);
        rig.clock = 0;
        rig.play(0.01, &[(0.0, 9.0, 65.4, 0.5)]);
        rig.node.core.filter_hz()
    };
    let close = bright(true, 960);
    assert!((close / bright(false, 960) - 1.0).abs() < 0.05);
    assert!(close > 1.2 * bright(true, 96_000));
}
