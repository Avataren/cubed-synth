//! The chip from event to event (`chip/events.rs`) against the chip cycle by cycle.

use super::chip::Chip;
use super::revision::{DieRevision, R3, R4AR};
use super::SidModel;

/// A small random stream.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u32 {
        self.0 = (self.0)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
}

/// Every register and counter of both is the same.
fn assert_same(a: &Chip, b: &Chip, what: &str) {
    assert_eq!(a.cycles(), b.cycles(), "{what}");
    for i in 0..3 {
        let (a, b) = (a.voice(i), b.voice(i));
        assert_eq!(a.accumulator(), b.accumulator(), "{what}: accumulator {i}");
        assert_eq!(a.noise_register(), b.noise_register(), "{what}: noise {i}");
        assert_eq!(a.waveform(), b.waveform(), "{what}: waveform {i}");
        assert_eq!(a.envelope(), b.envelope(), "{what}: envelope {i}");
        let apart = (a.envelope_amplitude() - b.envelope_amplitude()).abs();
        assert!(apart < 1e-12, "{what}: amplitude {i} by {apart}");
    }
}

struct Apart {
    samples: usize,
    unequal: usize,
    most: f64,
}

/// Both play `out`; how many samples are not the same `f32`, and by how much.
fn play(slow: &mut Chip, quick: &mut Chip, samples: usize, apart: &mut Apart) {
    let (mut a, mut b) = (vec![0.0f32; samples], vec![0.0f32; samples]);
    slow.render(&mut a);
    quick.run(&mut b, None);
    for (a, b) in a.iter().zip(&b) {
        apart.samples += 1;
        apart.unequal += usize::from(a.to_bits() != b.to_bits());
        apart.most = apart.most.max((f64::from(*a) - f64::from(*b)).abs());
    }
}

/// Registers at random, with their waveforms, sync, ring and TEST in all mixtures, at random times.
#[test]
fn it_is_the_same_chip_whatever_is_written() {
    for seed in 0..60u64 {
        let mut dice = Dice(seed * 77 + 5);
        let model = [SidModel::Sid6581, SidModel::Sid8580][seed as usize % 2];
        let revision = DieRevision::ALL[seed as usize / 2 % 5].profile();
        let rate = [44_100.0, 48_000.0, 96_000.0, 8_000.0, 192_000.0][seed as usize % 5];
        let mut slow = Chip::with_profile(model, rate, revision).unwrap();
        let mut quick = slow.clone();
        let mut apart = Apart {
            samples: 0,
            unequal: 0,
            most: 0.0,
        };
        for chip in [&mut slow, &mut quick] {
            chip.write(0x18, 0x1F);
        }
        for round in 0..300 {
            for _ in 0..dice.below(8) {
                let reg = dice.below(25) as u8;
                let val = match reg {
                    // One waveform mostly, and few that combine.
                    4 | 11 | 18 => {
                        let wave = match dice.below(4) {
                            0 => dice.byte() & 0xF0,
                            _ => 0x10 << dice.below(4),
                        };
                        wave | (dice.byte() & dice.byte() & 0x0E) | u8::from(dice.below(3) > 0)
                    }
                    5 | 6 | 12 | 13 | 19 | 20 => dice.byte() & dice.byte(),
                    _ => dice.byte(),
                };
                let later = u64::from(dice.below(300));
                let mask = dice.byte();
                let muted = dice.below(9) == 0;
                for chip in [&mut slow, &mut quick] {
                    if later < 100 {
                        chip.write(reg, val);
                    } else {
                        chip.write_after(later, reg, val);
                    }
                    if muted {
                        chip.set_voice_mask(mask);
                    }
                }
            }
            let samples = 1 + dice.below(400) as usize;
            play(&mut slow, &mut quick, samples, &mut apart);
            assert_same(&slow, &quick, &format!("seed {seed}, round {round}"));
        }
        assert!(apart.most < 2e-7, "seed {seed}: apart by {}", apart.most);
        println!(
            "seed {seed}: {} of {} samples are not the same f32, at most {:.1e} apart",
            apart.unequal, apart.samples, apart.most
        );
    }
}

/// One voice as a note has it, every wave, from the attack to the end.
#[test]
fn a_note_is_the_same() {
    for profile in [&R3, &R4AR] {
        for model in [SidModel::Sid6581, SidModel::Sid8580] {
            for wave in [0x11u8, 0x21, 0x41, 0x81, 0x31, 0x51, 0x61, 0x71, 0x15, 0x23] {
                for (ad, sr) in [(0x09, 0xA5), (0x58, 0x09), (0xB0, 0xF0)] {
                    let mut slow = Chip::with_profile(model, 48_000.0, profile).unwrap();
                    let notes = [
                        (0, 0x45),
                        (1, 0x1D),
                        (3, 0x04),
                        (5, ad),
                        (6, sr),
                        (14, 0x80),
                        (15, 0x0C),
                        (0x16, 0x20),
                        (0x17, 0xA1),
                        (0x18, 0x1F),
                        (4, wave),
                    ];
                    notes.iter().for_each(|(reg, val)| slow.write(*reg, *val));
                    slow.set_voice_mask(1);
                    let mut quick = slow.clone();
                    let mut apart = Apart {
                        samples: 0,
                        unequal: 0,
                        most: 0.0,
                    };
                    play(&mut slow, &mut quick, 9_600, &mut apart);
                    slow.write(4, wave & 0xFE);
                    quick.write(4, wave & 0xFE);
                    play(&mut slow, &mut quick, 24_000, &mut apart);
                    let what = format!("{model:?} {:?} {wave:#x} {ad:#x}", profile.revision);
                    assert_same(&slow, &quick, &what);
                    assert!(apart.most < 1e-8, "{what}: {}", apart.most);
                    println!("{what}: {} of {} unequal", apart.unequal, apart.samples);
                }
            }
        }
    }
}
