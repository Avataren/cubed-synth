//! What the node plays, as a host hears it.

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use std::f64::consts::TAU;

const BLOCK: usize = 128;
const RATE: f32 = 48_000.0;
/// The A below middle C as the instrument has it, tuned to 442 Hz.
const A3: f32 = 220.93;

/// A node by its settings' names, and what is played on it.
struct Player {
    node: PhaseDistortion,
    hz: f32,
    velocity: f32,
    gate: f32,
}

impl Player {
    fn new() -> Player {
        let mut node = PhaseDistortion::new(&Context {
            sample_rate: RATE,
            block_size: BLOCK,
            seed: 1,
        });
        for (i, p) in PhaseDistortion::SPEC.params.iter().enumerate().skip(1) {
            node.set_param(i, p.default as f32);
        }
        let mut player = Player {
            node,
            hz: A3,
            velocity: 1.0,
            gate: 0.0,
        };
        player.set("gain", 1.0);
        player
    }

    /// Line 1 alone, all the way open for as long as the key is down.
    fn plain(first: &str) -> Player {
        let mut player = Player::new();
        player.set("lines", 0.0);
        let at = waves::WAVES.iter().position(|w| *w == first);
        player.set("l1_first", at.expect("a wave") as f32);
        for line in [1, 2] {
            for envelope in ["level", "wave"] {
                player.envelope(line, envelope, &[(99, 99), (99, 0)], 1);
            }
            player.set(&format!("l{line}_wave_key"), 0.0);
        }
        player
    }

    fn set(&mut self, key: &str, value: f32) {
        let index = PhaseDistortion::SPEC.param_index(key).expect(key);
        let param = &PhaseDistortion::SPEC.params[index];
        assert_eq!(param.sanitize(value), value, "{key}");
        self.node.set_param(index, value);
    }

    fn envelope(&mut self, line: usize, which: &str, steps: &[(u8, u8)], sustain: u8) {
        for (i, (rate, level)) in steps.iter().enumerate() {
            self.set(&format!("l{line}_{which}_r{}", i + 1), *rate as f32);
            self.set(&format!("l{line}_{which}_l{}", i + 1), *level as f32);
        }
        self.set(&format!("l{line}_{which}_sustain"), sustain as f32);
        self.set(&format!("l{line}_{which}_end"), steps.len() as f32);
    }

    fn sides(&mut self, seconds: f32) -> [Vec<f32>; 2] {
        let mut sides = [Vec::new(), Vec::new()];
        let mut rest = (seconds * RATE).round() as usize;
        while rest > 0 {
            let n = rest.min(BLOCK);
            rest -= n;
            let ports = [
                (PortId::GlobalFrequency, self.hz),
                (PortId::CombinedGate, self.gate),
                (PortId::GlobalVelocity, self.velocity),
            ];
            let buffers = ports.map(|(port, value)| (port, vec![value; n]));
            let sources = buffers.each_ref().map(|(port, buffer)| {
                let source = ModulationSource {
                    buffer: buffer.as_slice(),
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                };
                (*port, [source])
            });
            let mut inputs = Inputs::new();
            for (port, source) in &sources {
                inputs.insert(*port, source);
            }
            let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut l);
            outputs.insert(PortId::AudioOutput1, &mut r);
            self.node.render(&inputs, &mut outputs, n);
            sides[0].extend(l);
            sides[1].extend(r);
        }
        sides
    }

    fn play(&mut self, gate: f32, seconds: f32) -> Vec<f32> {
        self.gate = gate;
        let [left, right] = self.sides(seconds);
        assert!(left == right, "it is the same on both sides");
        left
    }
}

/// The four-term Blackman-Harris window: its side lobes are 92 dB down.
fn window(i: usize, n: usize) -> f64 {
    let t = TAU * i as f64 / n as f64;
    0.358_75 - 0.488_29 * t.cos() + 0.141_28 * (2.0 * t).cos() - 0.011_68 * (3.0 * t).cos()
}

/// The amplitude of the sine at `hz` in `x`, in dB.
fn partial(x: &[f32], hz: f64) -> f64 {
    let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let w = window(i, x.len());
        let at = TAU * hz * i as f64 / RATE as f64;
        re += w * *v as f64 * at.cos();
        im += w * *v as f64 * at.sin();
        sum += w;
    }
    20.0 * (2.0 * re.hypot(im) / sum).max(1e-9).log10()
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// The partials of the A at 220.93 Hz in recordings of a CZ-1 with its depth at 99, in dB under
/// the first of them; measured in what Michael Rickard put on kasploosh.com ("CZ-1 Spelunking").
/// What the cosine leaves out is not looked at.
#[rustfmt::skip]
const RECORDED: [(&str, [f64; 14]); 6] = [
    ("Saw", [0.0, -8.0, -11.9, -14.5, -16.5, -18.1, -19.6, -20.8, -21.9, -22.9, -23.9, -24.8, -25.7, -26.4]),
    ("Square", [0.0, -99.0, -9.5, -99.0, -14.0, -99.0, -17.0, -99.0, -19.3, -99.0, -21.3, -99.0, -23.1, -99.0]),
    ("Pulse", [0.0, 0.0, 0.0, -0.1, -0.2, -0.3, -0.4, -0.6, -0.8, -1.0, -1.3, -1.6, -1.9, -2.3]),
    ("Double sine", [0.0, -23.8, -25.8, -26.3, -26.4, -26.6, -26.7, -26.7, -26.9, -27.0, -27.1, -27.2, -27.3, -27.4]),
    ("Saw pulse", [0.0, -5.9, -11.9, -13.8, -16.3, -17.7, -19.3, -20.4, -21.7, -22.6, -23.6, -24.5, -25.4, -26.1]),
    ("Resonance", [0.0, 0.2, 0.6, 1.1, 1.8, 2.5, 3.5, 4.5, 5.8, 7.3, 9.1, 11.4, 14.5, 19.5]),
];

#[test]
fn the_waves_have_the_partials_of_the_instrument() {
    for (wave, recorded) in RECORDED {
        for grain in [0.0, 1.0] {
            let mut player = Player::plain(wave);
            player.set("grain", grain);
            player.play(1.0, 0.2);
            let sound = player.play(1.0, 0.5);
            let first = partial(&sound, A3 as f64);
            for (i, is) in recorded.iter().enumerate() {
                let partial = partial(&sound, A3 as f64 * (i + 1) as f64) - first;
                if *is < -90.0 {
                    assert!(partial < -60.0, "{wave} {}: {partial:.1}", i + 1);
                } else {
                    let off = partial - is;
                    assert!(off.abs() < 0.4, "{wave} {}: {off:.2} dB off", i + 1);
                }
            }
        }
    }
}

/// How loud what lies between the partials is, under the whole, in dB.
fn out_of_tune(wave: &str, hz: f32, grain: f32) -> f64 {
    let mut player = Player::plain(wave);
    player.set("grain", grain);
    player.hz = hz;
    player.play(1.0, 0.2);
    let sound = player.play(1.0, 0.25);
    let mut between = 0.0;
    // Half way between two partials, and at the quarters.
    let parts = (16_000.0 / hz as f64) as usize * 4;
    let (n, whole) = (sound.len(), rms(&sound));
    for part in (1..parts).filter(|p| p % 4 != 0) {
        // Each place stands for what is between it and the next.
        let width = hz as f64 / 4.0 / (2.0 * RATE as f64 / n as f64);
        between += 10f64.powf(partial(&sound, hz as f64 * part as f64 / 4.0) / 10.0) / 2.0 * width;
    }
    10.0 * (between / (whole * whole)).log10()
}

#[test]
fn a_high_note_is_cleaner_than_the_chips() {
    for (wave, hz) in [("Saw", 1046.5), ("Double sine", 1046.5), ("Pulse", 523.25)] {
        let (clean, chip) = (
            out_of_tune(wave, hz * 1.0003, 0.0),
            out_of_tune(wave, hz * 1.0003, 1.0),
        );
        assert!(
            clean < -60.0 && clean < chip - 8.0,
            "{wave} {hz}: {clean:.0} {chip:.0}"
        );
    }
}

/// How fast the level falls in recordings of a CZ-1, in dB a second: at the panel's rate 50, which
/// a tone has that is initialized, and at 32 (the chip's 60 and 38). `amplitude` says more.
const FALLS: [(u8, f64); 2] = [(50, 118.0), (32, 17.19)];

#[test]
fn a_level_falls_as_fast_as_the_instruments() {
    for (rate, recorded) in FALLS {
        let mut player = Player::plain("Saw");
        player.envelope(1, "level", &[(99, 99), (rate, 0)], 1);
        // The wave stays open, or it would fall too.
        player.envelope(1, "wave", &[(99, 99), (0, 0)], 1);
        player.play(1.0, 0.1);
        let sound = player.play(0.0, (45.0 / recorded) as f32 + 0.1);
        let level = |at: f64| {
            let from = (at * RATE as f64) as usize;
            20.0 * rms(&sound[from..][..2400]).log10()
        };
        // From 5 to 35 dB down.
        let (from, to) = (5.0 / recorded, 35.0 / recorded);
        let falls = (level(from) - level(to)) / (to - from);
        assert!(
            (falls / recorded - 1.0).abs() < 0.01,
            "{rate}: {falls:.2}, recorded {recorded} dB a second"
        );
    }
}

#[test]
fn a_tone_lasts_as_long_as_its_steps() {
    // 508 of the level at the chip's 12 << 7 of 65 536 a sample take 0.54 s, and the recordings
    // of a CZ-1 end then too.
    let mut player = Player::plain("Saw");
    player.envelope(1, "level", &[(99, 99), (50, 0)], 1);
    player.envelope(1, "wave", &[(99, 99), (0, 0)], 1);
    player.play(1.0, 0.1);
    let sound = player.play(0.0, 0.7);
    let most = |t: f32| {
        let part = &sound[(t * RATE) as usize..][..480];
        20.0 * part.iter().fold(1e-9f32, |m, x| m.max(x.abs())).log10()
    };
    assert!((-68.0..-52.0).contains(&most(0.5)), "{}", most(0.5));
    assert!(most(0.56) < -75.0, "{}", most(0.56));
}

#[test]
fn a_note_ends_in_silence_and_the_next_is_the_same() {
    let mut player = Player::new();
    let first = player.play(1.0, 0.3);
    player.play(0.0, 3.0);
    assert!(player.play(0.0, 0.1).iter().all(|x| *x == 0.0));
    assert!(first == player.play(1.0, 0.3));
}

#[test]
fn a_second_note_waits_until_the_first_is_damped() {
    let mut player = Player::plain("Square");
    player.play(1.0, 0.2);
    // The key comes up and goes down again at once.
    player.play(0.0, 0.001);
    player.hz = 4.0 * A3;
    let sound = player.play(1.0, 0.3);
    let step = |x: &[f32]| x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
    let steady = step(&sound[4800..]);
    assert!(step(&sound[..4800]) < 1.3 * steady);
    // In 9 ms it is down, and then it is the new note.
    let after = &sound[(0.02 * RATE) as usize..];
    assert!(partial(after, 4.0 * A3 as f64) > partial(after, A3 as f64) + 30.0);
}

#[test]
fn ring_modulation_leaves_sums_and_differences() {
    let mut player = Player::plain("Saw");
    player.set("lines", 2.0);
    for line in [1, 2] {
        // Two cosines.
        player.envelope(line, "wave", &[(99, 0), (99, 0)], 1);
    }
    player.set("l2_cents", 0.0);
    player.set("l2_semi", 19.0);
    player.set("ring", 1.0);
    player.set("l1_silent", 1.0);
    player.play(1.0, 0.2);
    let sound = player.play(1.0, 0.5);
    let (low, high) = (A3 as f64, A3 as f64 * 2f64.powf(19.0 / 12.0));
    for hz in [high - low, high + low] {
        assert!(partial(&sound, hz) > -15.0, "{hz}");
    }
    for hz in [low, high] {
        assert!(partial(&sound, hz) < -50.0, "{hz}");
    }
}

#[test]
fn the_vibrato_and_the_pitch_steps_are_in_semitones() {
    let mut player = Player::plain("Saw");
    player.envelope(1, "wave", &[(99, 0), (99, 0)], 1);
    // 66 is twelve semitones, 32 two.
    for (level, up) in [(66, 12.0), (32, 2.0)] {
        player.envelope(1, "pitch", &[(99, level), (99, 0)], 1);
        player.play(0.0, 1.0);
        player.play(1.0, 0.3);
        let sound = player.play(1.0, 0.3);
        assert!(partial(&sound, A3 as f64 * 2f64.powf(up / 12.0)) > -7.0);
    }
}

#[test]
fn the_width_puts_the_lines_apart_and_keeps_the_power() {
    let mut player = Player::new();
    player.set("l2_semi", 7.0);
    player.set("width", 1.0);
    player.gate = 1.0;
    let [left, right] = player.sides(0.5);
    let fifth = |x: &[f32]| partial(&x[4800..], A3 as f64 * 2f64.powf(7.07 / 12.0));
    assert!(fifth(&right) > fifth(&left) + 8.0);
    let mut mono = Player::new();
    mono.set("l2_semi", 7.0);
    let mono = rms(&mono.play(1.0, 0.5));
    let wide = (0.5 * (rms(&left).powi(2) + rms(&right).powi(2))).sqrt();
    assert!((wide / mono - 1.0).abs() < 0.1, "{wide} {mono}");
}
