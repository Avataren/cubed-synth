//! The proof: the same registers on the whole chip, which equals ymfm to the bit, and on a voice.

use super::*;
use crate::Chip;

/// A small random stream.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u32) -> u32 {
        self.0 = (self.0.wrapping_mul(6_364_136_223_846_793_005))
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as u32) % n
    }

    fn byte(&mut self) -> u8 {
        self.below(256) as u8
    }

    /// An operator as somebody might set it: anything goes, but most of them are heard.
    fn operator(&mut self) -> [u8; 5] {
        let level = [0, 0, 8, self.below(64)][self.below(4) as usize] as u8;
        let attack = [15, 14, 12, self.below(16)][self.below(4) as usize] as u8;
        let (keys, decay) = (self.byte() & 0xc0, self.below(16) as u8);
        [
            self.byte(),
            (keys * (self.below(3) == 0) as u8) | level,
            attack << 4 | decay,
            self.byte(),
            self.below(8) as u8,
        ]
    }

    fn pitch(&mut self) -> u16 {
        ((1 + self.below(6)) << 10 | (200 + self.below(824))) as u16
    }
}

/// A chip on which a voice is played: the same registers, on the channels it has there.
struct Rig {
    chip: Chip,
    /// The channel of operators 1 and 2, and of 3 and 4, and the register offsets of all four.
    channels: [u16; 2],
    ops: [u16; 4],
}

impl Rig {
    fn new(shape: Shape) -> Rig {
        let mut chip = Chip::new();
        chip.write(0x105, 1);
        let (channels, ops) = match shape {
            Shape::Two => ([4, 5], [0x09, 0x0c, 0x0a, 0x0d]),
            Shape::Twice => ([0x101, 0x102], [0x101, 0x104, 0x102, 0x105]),
            Shape::Four => ([1, 4], [0x01, 0x04, 0x09, 0x0c]),
            Shape::Drum(Drum::Bass) => ([6, 6], [0x10, 0x13, 0, 0]),
            // (Their second operator: the hi-hat's 0x11, or the cymbal's 0x15.)
            Shape::Drum(Drum::Snare) => ([7, 7], [0x14, 0x11, 0, 0]),
            Shape::Drum(Drum::Tom) => ([8, 7], [0x12, 0x11, 0, 0]),
            Shape::Drum(Drum::Cymbal) => ([8, 7], [0x15, 0x11, 0, 0]),
            Shape::Drum(Drum::HiHat) => ([7, 8], [0x11, 0x15, 0, 0]),
        };
        if shape == Shape::Four {
            chip.write(0x104, 0b10);
        }
        Rig {
            chip,
            channels,
            ops,
        }
    }

    fn write(&mut self, r: &Registers, on: bool) {
        for op in (0..4).filter(|op| r.uses(*op)) {
            for (register, byte) in [0x20, 0x40, 0x60, 0x80, 0xe0].iter().zip(r.ops[op]) {
                self.chip.write(register + self.ops[op], byte);
            }
        }
        let key = |yes: bool| if yes && on { 0x20 } else { 0 };
        self.chip.write(0x08, (r.note_select as u8) << 6);
        let struck = match r.shape {
            Shape::Drum(drum) => {
                0x20 | match drum {
                    _ if !on => 0,
                    Drum::Bass => 0x10,
                    Drum::Snare => 8,
                    Drum::Tom => 4,
                    Drum::Cymbal => 2,
                    Drum::HiHat => 1,
                }
            }
            _ => 0,
        };
        let melodic = struck == 0;
        let channels = if r.used() == 0b11 && melodic { 1 } else { 2 };
        // (The first channel last: a drum may have both on one.)
        for k in (0..channels).rev() {
            let channel = self.channels[k];
            let sides = if k == 0 { 0x10 } else { 0x20 };
            let byte = r.channels[k] & 0x0f | if melodic { sides } else { 0x30 };
            self.chip.write(0xc0 + channel, byte);
            self.chip.write(0xa0 + channel, r.pitch[k] as u8);
            self.chip.write(
                0xb0 + channel,
                (r.pitch[k] >> 8) as u8 | key(melodic && (k == 0 || r.shape == Shape::Twice)),
            );
        }
        self.chip.write(0xbd, r.depth & 0xc0 | struck);
    }
}

/// Plays both, with keys and registers that change at random, and compares every sample.
fn same_as_the_chip(shape: Shape, connection: u8, seed: u64) -> (usize, i16) {
    let mut dice = Dice(seed);
    let mut registers = Registers {
        shape,
        ..Registers::default()
    };
    let (mut rig, mut voice) = (Rig::new(shape), Voice::new());
    let (mut on, mut loudest, mut played) = (false, 0, 0);
    let (mut a, mut b) = ([0; 700], [0; 700]);
    // (The chip sees what operators belong together when it runs.)
    rig.chip.clock_sample();
    voice.set(&registers);
    voice.render(&mut a[..1], None);
    for turn in 0..60 {
        let r = &mut registers;
        match if turn == 0 { 0 } else { dice.below(5) } {
            // Another instrument, and a note on it: it may well strike one that sounds.
            0 | 1 => {
                r.ops = std::array::from_fn(|_| dice.operator());
                let mut channel = |bit: u8| (dice.byte() & 0x0e) | (connection >> bit) & 1;
                r.channels = [channel(0), channel(1)];
                r.pitch = [dice.pitch(), dice.pitch()];
                r.depth = dice.byte() & 0xc0;
                r.note_select = dice.below(2) == 0;
                if on {
                    rig.write(r, false);
                    // (The chip looks at its keys once a sample.)
                    voice.set(r);
                    voice.key_off();
                    let (l, _) = rig.chip.clock_sample();
                    voice.render(&mut a[..1], Some(&mut b[..1]));
                    assert_eq!(l, a[0], "{shape:?} between two notes");
                }
                on = true;
            }
            2 => on = !on,
            // The pitch bends, somebody turns a knob.
            3 => r.pitch[0] = dice.pitch(),
            _ => r.ops[dice.below(4) as usize] = dice.operator(),
        }
        rig.write(r, on);
        voice.set(r);
        match (on, voice.is_on()) {
            (true, false) => voice.key_on(),
            (false, true) => voice.key_off(),
            _ => {}
        }
        let frames = 1 + dice.below(700) as usize;
        let times = 1 + dice.below(8) as usize;
        for _ in 0..times {
            voice.render(&mut a[..frames], Some(&mut b[..frames]));
            let was_silent = voice.is_silent();
            for i in 0..frames {
                let (l, right) = rig.chip.clock_sample();
                assert_eq!(
                    l, a[i],
                    "{shape:?} {connection} {seed}: turn {turn}, sample {i}"
                );
                if shape == Shape::Twice {
                    assert_eq!(right, b[i], "{seed}: turn {turn}, sample {i} beside");
                }
                loudest = loudest.max(l.saturating_abs());
            }
            played += frames;
            if was_silent && !on {
                assert_eq!(a[frames - 1], 0, "{shape:?} {seed}: silent, it says");
            }
        }
    }
    (played, loudest)
}

#[test]
fn two_operators_are_the_chips_to_the_bit() {
    for seed in 0..60 {
        let (played, loudest) = same_as_the_chip(Shape::Two, seed as u8, seed);
        assert!(played > 10_000 && loudest > 2_000, "{seed}: {loudest}");
        same_as_the_chip(Shape::Twice, seed as u8, seed + 1000);
    }
}

#[test]
fn four_operators_are_the_chips_in_all_four_ways() {
    for seed in 0..100 {
        let (_, loudest) = same_as_the_chip(Shape::Four, seed as u8, seed);
        assert!(loudest > 2_000, "{seed}: {loudest}");
    }
}

#[test]
fn every_drum_is_the_chips_to_the_bit() {
    for drum in [
        Drum::Bass,
        Drum::Snare,
        Drum::Tom,
        Drum::Cymbal,
        Drum::HiHat,
    ] {
        for seed in 0..30 {
            let (_, loudest) = same_as_the_chip(Shape::Drum(drum), seed as u8, seed);
            assert!(loudest > 2_000, "{drum:?} {seed}: {loudest}");
        }
    }
}

/// The YM3014 by its data sheet: ten bits and an exponent from 1 to 7.
fn through_the_converter(x: i32) -> i32 {
    let exponent = (1..=7).find(|e| (-512..512).contains(&(x >> (e - 1))));
    let steps = exponent.expect("fits in 16 bits") - 1;
    (x >> steps) << steps
}

#[test]
fn the_converter_keeps_ten_bits() {
    for x in i16::MIN..=i16::MAX {
        assert_eq!(converted(x) as i32, through_the_converter(x as i32), "{x}");
    }
}

/// Two operators of an OPL2 sample by sample, with nothing left out: what it is without the
/// converter, and with it.
fn plain_opl2(r: &Registers, on: usize, samples: usize) -> [Vec<i32>; 2] {
    let waveforms = build_waveforms();
    let mut ops = [Operator::default(), Operator::default()];
    for (i, op) in ops.iter_mut().enumerate() {
        op.cache_registers(&r.operator(i));
        op.clock_keystate(1);
    }
    let (feedback, both) = ((r.channels[0] >> 1) & 7, r.channels[0] & 1 != 0);
    let (mut past, mut made) = ([0; 2], 0);
    let mut out = [Vec::new(), Vec::new()];
    for t in 0..samples as u32 {
        if t as usize == on {
            ops.iter_mut().for_each(|op| op.clock_keystate(0));
        }
        let am = lfo::tremolo(t % lfo::TREMOLO, r.depth & 0x80 != 0);
        let pm = lfo::vibrato(t, r.depth & 0x40 != 0);
        ops.iter_mut().for_each(|op| op.clock(t + 1, pm));
        past = [past[1], made];
        let volume = |op: &Operator, bent: i32| {
            let phase = op.phase_index().wrapping_add(bent as u32);
            op.compute_volume(phase, am, &waveforms)
        };
        let own = match feedback {
            0 => 0,
            amount => (past[0] + past[1]) >> (10 - amount),
        };
        made = volume(&ops[0], own);
        let sum = if both {
            (past[1] >> 1) + (volume(&ops[1], 0) >> 1)
        } else {
            volume(&ops[1], past[1] >> 1) >> 1
        };
        out[0].push(sum * 2);
        out[1].push(through_the_converter(sum) * 2);
    }
    out
}

#[test]
fn an_opl2_hears_its_first_operator_late_and_has_a_converter() {
    let mut dice = Dice(5);
    for turn in 0..60 {
        let registers = Registers {
            model: Model::Opl2,
            ops: std::array::from_fn(|_| dice.operator()),
            channels: [dice.byte() & 0x0f, 0],
            pitch: [dice.pitch(), 0],
            depth: dice.byte() & 0xc0,
            // (It has no voices of four: it plays the first two of them.)
            shape: [Shape::Two, Shape::Four][turn % 2],
            ..Registers::default()
        };
        let [exact, converted] = plain_opl2(&registers, 9_000, 14_000);
        let mut voice = Voice::new();
        voice.set(&registers);
        voice.key_on();
        let mut played = vec![0; 14_000];
        let (held, let_go) = played.split_at_mut(9_000);
        voice.render(held, None);
        voice.key_off();
        voice.render(let_go, None);
        let played: Vec<i32> = played.into_iter().map(i32::from).collect();
        assert!(played == converted, "{turn}");
        // What the converter leaves out, against a loud sound: nobody hears it.
        let power = |x: &mut dyn Iterator<Item = i32>| x.map(|x| (x as f64).powi(2)).sum::<f64>();
        let loud = power(&mut exact.iter().copied());
        let off = power(&mut exact.iter().zip(&converted).map(|(a, b)| a - b));
        if loud > 14_000.0 * 1e6 {
            let db = 10.0 * (off / loud).log10();
            println!("{turn}: {db:.1} dB");
            assert!((-70.0..-50.0).contains(&db), "{turn}: {db} dB");
        }
    }
}
