use super::laws::{self, CHIP_RATE};
use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use std::f64::consts::TAU;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn hz(note: f32) -> f32 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

fn db(x: f64) -> f64 {
    20.0 * x.abs().max(1e-12).log10()
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// A node by its settings' names, and what is played on it.
struct Player {
    node: Fm4,
    rate: f32,
    hz: f32,
    velocity: f32,
    gate: f32,
    block: usize,
}

impl Player {
    fn at(rate: f32) -> Player {
        let mut node = Fm4::new(&Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed: 1,
        });
        for (i, p) in Fm4::SPEC.params.iter().enumerate().skip(1) {
            node.set_param(i, p.default as f32);
        }
        let mut player = Player {
            node,
            rate,
            hz: 220.0,
            velocity: 1.0,
            gate: 0.0,
            block: BLOCK,
        };
        player.set("gain", 1.0);
        // Every operator silent, with an envelope that is on or off.
        for n in 1..=OPS {
            player.op(n, "level", 0.0);
            player.op(n, "key_rate", 0.0);
            player.envelope(n, [31, 0, 15, 0, 15]);
        }
        player
    }

    fn new(algorithm: usize) -> Player {
        let mut player = Player::at(RATE);
        player.set("algorithm", algorithm as f32);
        player
    }

    /// One carrier alone.
    fn sine() -> Player {
        let mut p = Player::new(1);
        p.op(1, "level", 99.0);
        p
    }

    fn set(&mut self, key: &str, value: f32) {
        let index = Fm4::SPEC.param_index(key).expect(key);
        assert_eq!(Fm4::SPEC.params[index].sanitize(value), value, "{key}");
        self.node.set_param(index, value);
    }

    fn op(&mut self, n: usize, field: &str, value: f32) {
        self.set(&format!("op{n}_{field}"), value);
    }

    /// Attack, first decay and its level, second decay, release.
    fn envelope(&mut self, n: usize, values: [u8; 5]) {
        let fields = ["attack", "decay", "decay_level", "sustain", "release"];
        for (field, value) in fields.into_iter().zip(values) {
            self.op(n, field, value as f32);
        }
    }

    fn on(&mut self, hz: f32, velocity: f32) -> &mut Player {
        (self.gate, self.hz, self.velocity) = (1.0, hz, velocity);
        self
    }

    fn off(&mut self) -> &mut Player {
        self.gate = 0.0;
        self
    }

    fn sides(&mut self, seconds: f32) -> (Vec<f32>, Vec<f32>) {
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let mut rest = (seconds * self.rate).round() as usize;
        while rest > 0 {
            let n = rest.min(self.block);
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
            left.extend(l);
            right.extend(r);
        }
        (left, right)
    }

    fn play(&mut self, seconds: f32) -> Vec<f32> {
        self.sides(seconds).0
    }
}

/// The amplitude of the sine at `hz` in `x`, through a Blackman-Harris window.
fn partial(x: &[f32], hz: f64, rate: f32) -> f64 {
    let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let t = TAU * i as f64 / x.len() as f64;
        let w =
            0.358_75 - 0.488_29 * t.cos() + 0.141_28 * (2.0 * t).cos() - 0.011_68 * (3.0 * t).cos();
        let at = TAU * hz * i as f64 / rate as f64;
        re += w * *v as f64 * at.cos();
        im += w * *v as f64 * at.sin();
        sum += w;
    }
    2.0 * re.hypot(im) / sum
}

fn bessel(order: i32, x: f64) -> f64 {
    let n = 2_000;
    let part = |i: usize| {
        let t = std::f64::consts::PI * (i as f64 + 0.5) / n as f64;
        (order as f64 * t - x * t.sin()).cos()
    };
    (0..n).map(part).sum::<f64>() / n as f64
}

/// The level of every 5 ms, in dB.
fn levels(x: &[f32]) -> Vec<f64> {
    x.chunks_exact(240)
        .map(|c| db(rms(c) * 2.0f64.sqrt()))
        .collect()
}

/// The table of the manual (page 50): what the partials 1 to 12 of each wave have, in
/// percent of the first. (Its second wave has 9 at partial 4 too, beside a text that says "odd
/// partials": taken for a misprint.)
#[test]
fn the_waves_are_the_manuals() {
    let table: [&[i32]; 8] = [
        &[100, 0, 0, 0],
        &[100, 0, 19, 0, 3, 0, 1],
        &[100, 39, 0, 8, 0, 4, 0, 2, 0, 1, 0, 1],
        &[100, 55, 18, 0, 3, 0, 1],
        &[100, 109, 56, 0, 15, 0, 6, 0, 4, 0, 2, 0],
        &[100, 116, 66, 0, 34, 25, 6, 0, 3, 4, 1, 0],
        &[100, 0, 56, 50, 15, 0, 6, 9, 4, 0, 2, 4],
        &[100, 0, 66, 74, 34, 0, 6, 0, 3, 0, 1, 0],
    ];
    for (w, partials) in table.into_iter().enumerate() {
        let mut p = Player::sine();
        p.op(1, "wave", w as f32);
        let x = p.on(200.0, 1.0).play(0.5);
        let x = &x[4_800..];
        let first = partial(x, 200.0, RATE);
        for (i, percent) in partials.iter().enumerate() {
            let has = 100.0 * partial(x, 200.0 * (i + 1) as f64, RATE) / first;
            // Its even partials are a little weaker than any of these shapes can have them.
            let off = (has - *percent as f64).abs();
            assert!(
                off < 2.5 + 0.08 * *percent as f64,
                "wave {}: partial {} has {has:.1} %",
                w + 1,
                i + 1
            );
        }
    }
}

/// A sine that swings a sine has sidebands as Bessel's functions say: four cycles at level 99,
/// half of it for every 8 steps less.
#[test]
fn a_modulator_swings_its_target_by_four_cycles() {
    for level in [50.0, 74.0, 83.0, 99.0f32] {
        let mut p = Player::new(1);
        p.op(1, "level", 99.0);
        p.op(2, "level", level);
        p.op(1, "ratio", 8.0);
        let x = p.on(200.0, 1.0).play(0.5);
        let index = 4.0 * TAU * 10f64.powf(-0.75 * (99.0 - level as f64) / 20.0);
        for order in 0..=6 {
            let at = 1_600.0 + 200.0 * order as f64;
            let is = partial(&x[4_800..], at, RATE) / 0.45;
            // What goes below 0 Hz comes back up.
            let back = order + 16;
            let sign = -1.0f64;
            let should = bessel(order, index) + sign * bessel(-back, index);
            assert!(
                (is - should.abs()).abs() < 0.01,
                "level {level}, sideband {order}: {is:.4}, not {should:.4}"
            );
        }
    }
}

#[test]
fn the_algorithms_are_the_instruments() {
    // Who reaches the ear through how many others, by its own pitch: every operator has a
    // ratio of its own, and an operator that modulates makes sidebands at its distance.
    let carriers = [1, 1, 1, 1, 2, 3, 3, 4];
    for (algorithm, count) in (1..=8).zip(carriers) {
        let mut heard = 0;
        for n in 1..=4 {
            let mut p = Player::new(algorithm);
            p.op(n, "level", 99.0);
            let x = p.on(220.0, 1.0).play(0.1);
            heard += (rms(&x) > 0.01) as usize;
        }
        assert_eq!(heard, count, "algorithm {algorithm}");
    }
    // Which modulator moves which carrier.
    let moves = |algorithm: usize, modulator: usize, carrier: usize| {
        let mut p = Player::new(algorithm);
        p.op(carrier, "level", 99.0);
        let plain = p.on(220.0, 1.0).play(0.1);
        let mut p = Player::new(algorithm);
        p.op(carrier, "level", 99.0);
        p.op(modulator, "level", 80.0);
        p.op(modulator, "ratio", 3.0);
        let moved = p.on(220.0, 1.0).play(0.1);
        let change: Vec<f32> = plain.iter().zip(&moved).map(|(a, b)| a - b).collect();
        rms(&change) > 0.01
    };
    let direct: [&[(usize, usize)]; 6] = [
        &[(2, 1)],
        &[(2, 1)],
        &[(2, 1), (4, 1)],
        &[(2, 1), (3, 1)],
        &[(2, 1), (4, 3)],
        &[(4, 1), (4, 2), (4, 3)],
    ];
    for (algorithm, pairs) in (1..).zip(direct) {
        for carrier in 1..=4usize {
            for modulator in carrier + 1..=4 {
                let sounds = match algorithm {
                    5 => carrier == 1 || carrier == 3,
                    6 => carrier <= 3,
                    _ => carrier == 1,
                };
                // A carrier of its own is heard whatever it modulates.
                let alone = !matches!((algorithm, modulator), (5, 3) | (6, 2 | 3));
                if sounds && alone {
                    assert_eq!(
                        moves(algorithm, modulator, carrier),
                        pairs.contains(&(modulator, carrier)),
                        "algorithm {algorithm}: {modulator} on {carrier}"
                    );
                }
            }
        }
    }
}

/// Several carriers are held down by 6, 9.75 and 12 dB.
#[test]
fn many_carriers_are_not_much_louder_than_one() {
    let level = |algorithm: usize| {
        let mut p = Player::new(algorithm);
        p.op(1, "level", 99.0);
        db(rms(&p.on(220.0, 1.0).play(0.2)[4_800..]))
    };
    let one = level(1);
    for (algorithm, less) in [(4, 0.0), (5, 6.02), (6, 9.78), (7, 9.78), (8, 12.04)] {
        let is = one - level(algorithm);
        assert!((is - less).abs() < 0.02, "algorithm {algorithm}: {is:.2}");
    }
}

#[test]
fn it_is_in_tune_at_every_rate_of_the_host() {
    for rate in [44_100.0, 48_000.0, 96_000.0f32] {
        for note in [33.0, 60.0, 93.0] {
            let mut p = Player::at(rate);
            p.op(1, "level", 99.0);
            let f = hz(note);
            let x = p.on(f, 1.0).play(1.2);
            // The phase it gains over a second against a sine that is right.
            let turn = |from: usize| {
                let (mut re, mut im) = (0.0, 0.0);
                for i in from..from + (0.1 * rate) as usize {
                    let at = (TAU * f as f64 * i as f64 / rate as f64) % TAU;
                    re += x[i] as f64 * at.cos();
                    im += x[i] as f64 * at.sin();
                }
                im.atan2(re) / TAU
            };
            let gained = turn(rate as usize) - turn((0.05 * rate) as usize);
            let gained = gained - gained.round();
            let cents = 1_200.0 * (1.0 + gained / (0.95 * f as f64)).log2();
            assert!(
                cents.abs() < 0.05,
                "note {note} at {rate}: {cents:.4} cents"
            );
        }
    }
    // A fixed pitch does not care about the key.
    let mut p = Player::sine();
    p.op(1, "fixed", 1.0);
    p.op(1, "hz", 1_000.0);
    let x = p.on(100.0, 1.0).play(0.3);
    assert!(partial(&x[4_800..], 1_000.0, RATE) > 0.44);
}

/// The chip's envelope as it counts, in steps of a 256th of an octave. Every third sample is a
/// tick; at low rates few ticks move the level, at high ones each does, and by more.
struct Counted {
    level: i32,
    clock: u32,
}

impl Counted {
    fn tick(&mut self, rate: usize, rising: bool) {
        self.clock += 1;
        let (double, part) = (rate as u32 / 4, rate as u32 % 4);
        let steps: &[i32] = if double < 10 {
            let zeros = self.clock.trailing_zeros() + double;
            let moves = zeros == 9 || zeros == 10 && part & 2 > 0 || zeros == 11 && part & 1 > 0;
            &[1][..moves as usize]
        } else {
            let more = [0b0000, 0b0001, 0b0101, 0b0111][part as usize] >> (self.clock % 4) & 1;
            [
                &[1][..],
                &[1, 1],
                &[2, 1, 1],
                &[4, 2, 2],
                &[8, 4, 4],
                &[16, 8, 8],
            ][(double as usize - 10 + more).min(5)]
        };
        for step in steps {
            self.level += if rising {
                (!self.level * step) >> 6
            } else {
                *step
            };
        }
    }
}

/// How long the counted envelope takes from `from` to `to` octaves below full, in seconds.
fn counted(rate: usize, from: f64, to: f64) -> f64 {
    let mut chip = Counted {
        level: (from * 256.0) as i32,
        clock: 0,
    };
    let rising = to < from;
    let to = (to * 256.0) as i32;
    loop {
        chip.tick(rate, rising);
        if rising && chip.level <= to || !rising && chip.level >= to {
            return chip.clock as f64 * 3.0 / CHIP_RATE;
        }
    }
}

#[test]
fn the_envelope_falls_at_the_chips_speeds() {
    // The rate scaling adds nothing at the bottom of the keyboard.
    let low = hz(14.0);
    for (setting, seconds) in [(8.0f32, 4.0), (13.0, 1.2), (18.0, 0.3), (24.0, 0.05)] {
        let mut p = Player::sine();
        p.op(1, "fixed", 1.0);
        p.op(1, "hz", 2_000.0);
        p.envelope(1, [31, setting as u8, 0, 0, 15]);
        let x = p.on(low, 1.0).play(seconds);
        let levels = levels(&x);
        let crosses = |level: f64| {
            let at = levels.iter().position(|l| *l < levels[0] - level);
            at.map(|i| i as f64 * 0.005).expect("it falls that far")
        };
        let is = crosses(24.08) - crosses(6.02);
        let should = counted(2 * setting as usize, 1.0, 4.0);
        assert!(
            (is / should - 1.0).abs() < 0.03 || (is - should).abs() < 0.006,
            "decay {setting}: {is:.3} s, not {should:.3}"
        );
    }
}

#[test]
fn the_envelope_rises_at_the_chips_speeds() {
    let low = hz(14.0);
    for setting in [8usize, 12, 16, 20] {
        let mut p = Player::sine();
        p.op(1, "fixed", 1.0);
        p.op(1, "hz", 2_000.0);
        p.envelope(1, [setting as u8, 0, 15, 0, 15]);
        let should = counted(2 * setting, 10.0, 0.0);
        let x = p.on(low, 1.0).play(1.3 * should as f32 + 0.1);
        let levels = levels(&x);
        let top = db(0.45);
        // The way up to 6 dB below full, and to full.
        for (level, octaves) in [(6.02, 1.0), (0.3, 0.05)] {
            let at = levels.iter().position(|l| *l > top - level);
            let is = at.expect("it rises") as f64 * 0.005;
            let should = counted(2 * setting, 10.0, octaves);
            assert!(
                (is / should - 1.0).abs() < 0.05 || (is - should).abs() < 0.008,
                "attack {setting} to -{level}: {is:.3} s, not {should:.3}"
            );
        }
    }
}

#[test]
fn an_envelope_goes_through_its_stages() {
    let mut p = Player::sine();
    p.envelope(1, [31, 20, 11, 0, 9]);
    let held = levels(&p.on(400.0, 1.0).play(1.0));
    // Down 12 dB and no further.
    let down = held[190] - db(0.45);
    assert!((down + 12.0).abs() < 0.3, "{down:.2}");
    assert!((held[190] - held[60]).abs() < 0.05);
    let after = levels(&p.off().play(2.0));
    assert!(after[5] < held[190] - 1.0 && after[399] < -120.0);
    assert!(p.node.voice.is_silent());
}

/// The reverb rate takes over when the first operator has come down 18 dB, and in all of them.
#[test]
fn the_reverb_rate_holds_the_end_up() {
    let fall = |reverb: f32| {
        let mut p = Player::sine();
        p.envelope(1, [31, 0, 15, 0, 9]);
        p.set("reverb", reverb);
        p.on(hz(14.0), 1.0).play(0.1);
        p.op(1, "fixed", 1.0);
        levels(&p.off().play(1.5))
    };
    let (dry, wet) = (fall(0.0), fall(3.0));
    let crosses = |x: &[f64], level: f64| x.iter().position(|l| *l < db(0.45) - level);
    assert_eq!(crosses(&dry, 15.0), crosses(&wet, 15.0));
    let (a, b) = (crosses(&dry, 50.0), crosses(&wet, 50.0));
    let (a, b) = (a.expect("it ends"), b.unwrap_or(300));
    assert!(b > 3 * a, "{a} {b}");
}

/// A shifted envelope moves over 48, 24 or 12 dB, so its operator is never silent.
#[test]
fn a_shifted_envelope_keeps_a_modulator_going() {
    for (shift, down) in [(1.0, 48.2), (2.0, 24.1), (3.0, 12.0)] {
        let mut p = Player::sine();
        // The modulator is at a small index: its sidebands are as loud as it is.
        p.op(2, "level", 50.0);
        p.op(2, "ratio", 5.0);
        p.envelope(2, [31, 25, 0, 31, 15]);
        let mut q = Player::sine();
        q.op(2, "level", 50.0);
        q.op(2, "ratio", 5.0);
        p.op(2, "shift", shift);
        let is = partial(&p.on(300.0, 1.0).play(1.0)[24_000..], 1_800.0, RATE);
        let full = partial(&q.on(300.0, 1.0).play(1.0)[24_000..], 1_800.0, RATE);
        let less = db(full / is);
        assert!((less - down).abs() < 0.5, "shift {shift}: {less:.1} dB");
    }
    // A carrier does not drone on when the key is up.
    let mut p = Player::sine();
    p.op(1, "shift", 3.0);
    p.envelope(1, [31, 25, 0, 31, 10]);
    let held = levels(&p.on(300.0, 1.0).play(1.0));
    assert!(
        (held[190] - db(0.45) + 12.0).abs() < 0.3,
        "{:.2}",
        held[190]
    );
    p.off().play(1.0);
    assert!(p.node.voice.is_silent());
}

#[test]
fn keys_and_velocities_move_the_levels() {
    // From the instrument's program, in its steps of 0.375 dB: 2 for each velocity.
    let level = |sense: f32, velocity: f32| {
        let mut p = Player::sine();
        p.op(1, "vel", sense);
        db(rms(&p.on(440.0, velocity / 127.0).play(0.2)[4_800..]))
    };
    let full = level(0.0, 127.0);
    assert!((full - level(0.0, 10.0)).abs() < 1e-6);
    for (sense, velocity, steps) in [
        (1.0, 127.0, 13.0),
        (7.0, 127.0, 1.0),
        (7.0, 100.0, 1.0 + 16.0 * 7.0 / 8.0),
        (7.0, 64.0, 1.0 + 48.0 * 7.0 / 8.0),
        (4.0, 32.0, 7.0 + 88.0 / 2.0),
    ] {
        let is = full - level(sense, velocity);
        assert!(
            (is - 0.376 * steps).abs() < 0.9,
            "velocity {velocity} at {sense}: {is:.2} dB"
        );
    }
    // The level scaling: nothing at the bottom, and at 99 28.5 dB... at C6.
    assert_eq!(laws::up_the_keys(99.0, 26.0), 0.0);
    let c6 = 6.02 * laws::up_the_keys(99.0, 84.0);
    assert!((c6 - 0.376 * 67.0).abs() < 0.5, "{c6:.2} dB");
    // Rates go up with the key by as much as the scaling says.
    assert_eq!(laws::rate(10.0, 0.0, laws::place(108.0)), 23);
    assert_eq!(laws::rate(10.0, 3.0, laws::place(108.0)), 51);
    assert_eq!(laws::rate(0.0, 3.0, laws::place(108.0)), laws::NEVER);
}

/// The detuning of the highest setting in the chip's units, up the keyboard. (The table is in
/// ymfm and in Yamaha's manual of the YM2151.)
#[test]
fn detuning_grows_half_as_fast_as_the_pitch() {
    let unit = CHIP_RATE / (1 << 20) as f64;
    let units =
        |setting: f32, place: f32| (laws::detune(setting, place) as f64 / unit).round() as i32;
    let most = [
        2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19,
        20, 22, 22, 22, 22,
    ];
    for (place, most) in most.into_iter().enumerate() {
        assert_eq!(units(3.0, place as f32), most, "place {place}");
        assert_eq!(units(-3.0, place as f32), -most);
    }
    assert_eq!([units(1.0, 28.0), units(2.0, 28.0)], [8, 16]);
    assert_eq!(units(0.0, 20.0), 0);
    // The manual has 2.6 cents at C3.
    let cents = 1_200.0 * (1.0 + laws::detune(3.0, laws::place(60.0)) / hz(60.0)).log2();
    assert!((2.0..3.0).contains(&cents), "{cents:.2}");
}

#[test]
fn the_lfo_has_the_instruments_speed_and_depth() {
    // The manual: up to 50 Hz.
    assert!((laws::lfo_speed(99.0, false) - 52.9).abs() < 1.0);
    assert!(laws::lfo_speed(0.0, false) < 0.01);
    for (sense, cents) in [(3.0, 20.0), (5.0, 100.0), (7.0, 700.0f64)] {
        let mut p = Player::sine();
        for (key, value) in [("lfo_wave", 1.0), ("lfo_pitch", 99.0), ("lfo_speed", 35.0)] {
            p.set(key, value);
        }
        p.set("lfo_pitch_sense", sense);
        p.set("lfo_sync", 1.0);
        let x = p.on(1_000.0, 1.0).play(0.05);
        // A square: the first half of its cycle is up.
        let up = 1_000.0 * (cents / 1_200.0).exp2();
        let at = partial(&x[480..], up, RATE);
        assert!(at > 0.4, "sensitivity {sense}: {at:.3} at {up:.0} Hz");
    }
    // An operator loses 24, 48 or 96 dB at most, and only if it feels it.
    for (sense, most) in [(1.0, 24.0), (2.0, 48.0)] {
        let mut p = Player::sine();
        for (key, value) in [("lfo_wave", 2.0), ("lfo_level", 99.0), ("lfo_speed", 35.0)] {
            p.set(key, value);
        }
        p.set("lfo_level_sense", sense);
        p.op(1, "tremolo", 1.0);
        let levels = levels(&p.on(1_000.0, 1.0).play(2.0));
        let low = levels[2..].iter().fold(f64::MAX, |m, l| m.min(*l));
        let high = levels[2..].iter().fold(f64::MIN, |m, l| m.max(*l));
        assert!(
            (high - low - most).abs() < 2.0,
            "{sense}: {:.1}",
            high - low
        );
        p.op(1, "tremolo", 0.0);
        let levels = self::levels(&p.play(1.0));
        let (first, last) = (levels[10], levels[199]);
        assert!((first - last).abs() < 0.05);
    }
}

/// Fed back it goes from a sine to a saw to noise.
#[test]
fn feedback_adds_harmonics_and_then_noise() {
    let tone = |feedback: f32| {
        let mut p = Player::new(8);
        p.op(4, "level", 99.0);
        p.set("feedback", feedback);
        let x = p.on(200.0, 1.0).play(0.5);
        let x = &x[4_800..];
        let power: f64 = (1..100)
            .map(|k| partial(x, 200.0 * k as f64, RATE).powi(2) / 2.0)
            .sum();
        let second = partial(x, 400.0, RATE) / partial(x, 200.0, RATE);
        (second, power / rms(x).powi(2))
    };
    let (second, tonal) = tone(0.0);
    assert!(second < 0.001 && tonal > 0.99, "{second} {tonal}");
    let (second, tonal) = tone(5.0);
    assert!(
        (0.2..0.6).contains(&second) && tonal > 0.99,
        "{second} {tonal}"
    );
    let (_, tonal) = tone(7.0);
    assert!(tonal < 0.8, "{tonal}");
}

#[test]
fn it_is_the_same_in_blocks_of_any_size() {
    let play = |block: usize| {
        let mut p = Player::new(3);
        p.block = block;
        for n in 1..=4 {
            p.op(n, "level", 90.0 - 5.0 * n as f32);
        }
        p.set("feedback", 6.0);
        p.on(311.0, 0.8).play(0.2)
    };
    let (a, b) = (play(128), play(32));
    let most = a
        .iter()
        .zip(&b)
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(most < 1e-3, "{most}");
}

/// What folds back at the chip's rate is less at twice that.
#[test]
fn clean_is_cleaner() {
    let folded = |clean: f32| {
        let mut p = Player::new(1);
        p.op(1, "level", 99.0);
        p.op(2, "level", 80.0);
        p.op(2, "ratio", 7.0);
        p.set("clean", clean);
        let f = 2_093.0;
        let x = p.on(f, 1.0).play(0.5);
        let x = &x[4_800..];
        let tonal: f64 = (1..12)
            .map(|k| partial(x, f as f64 * k as f64, RATE).powi(2) / 2.0)
            .sum();
        10.0 * ((rms(x).powi(2) - tonal).max(1e-12) / rms(x).powi(2)).log10()
    };
    let (chip, clean) = (folded(0.0), folded(1.0));
    assert!(clean < chip - 10.0, "{chip:.1} dB, clean {clean:.1} dB");
}

#[test]
fn settings_move_without_clicks() {
    // The strongest jump between two samples, against that of the plain sound.
    let steepest = |x: &[f32]| {
        x.windows(3)
            .fold(0.0f32, |m, w| m.max((w[2] - 2.0 * w[1] + w[0]).abs()))
    };
    let mut p = Player::sine();
    p.on(200.0, 1.0).play(0.2);
    let plain = steepest(&p.play(0.2));
    for (key, value) in [
        ("op1_level", 70.0),
        ("op1_wave", 3.0),
        ("algorithm", 6.0),
        ("op1_ratio", 2.0),
        ("width", 1.0),
    ] {
        p.set(key, value);
        let jump = steepest(&p.play(0.05));
        assert!(jump < 12.0 * plain, "{key}: {jump} after {plain}");
    }
}

#[test]
fn a_note_ends_and_the_next_begins_afresh() {
    let mut p = Player::new(5);
    for n in 1..=4 {
        p.op(n, "level", 80.0);
        p.envelope(n, [31, 10, 10, 5, 12]);
    }
    let first = p.on(262.0, 1.0).play(0.3);
    p.off().play(3.0);
    assert!(p.node.quiet > p.node.settle);
    assert_eq!(rms(&p.play(0.1)), 0.0);
    let second = p.on(262.0, 1.0).play(0.3);
    for (a, b) in levels(&first).iter().zip(levels(&second)).skip(1) {
        assert!((a - b).abs() < 0.5, "{a:.1} dB, then {b:.1}");
    }
    p.node.reset();
    assert_eq!(rms(&p.off().play(0.1)), 0.0);
}
