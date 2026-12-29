//! What a note costs the chip, for `perf stat -e instructions:u`: seconds of sound of one to three
//! oscillators, cycle by cycle (`Chip::render`) or from event to event (`Chip::run`).
//!
//! cargo run --release -p cubed-sid --example note_cost -- run|render WAVE OSCILLATORS [6581|8580] [filter]

use cubed_sid::revision::R3;
use cubed_sid::{note_to_freq_reg, Chip, SidModel};

const SECONDS: usize = 20;
const RATE: usize = 48_000;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |word: &str| args.iter().any(|a| a == word);
    let wave: u8 = args
        .get(1)
        .and_then(|w| w.parse().ok())
        .expect("a control byte, such as 65");
    let count: u8 = args
        .get(2)
        .and_then(|n| n.parse().ok())
        .expect("1 to 3 oscillators");
    let model = if has("8580") {
        SidModel::Sid8580
    } else {
        SidModel::Sid6581
    };
    let mut chip = Chip::at_any_rate(model, &R3, RATE as f64);
    chip.set_voice_mask((1 << count) - 1);
    chip.write(0x18, 0x1F);
    chip.write(0x16, 0x20);
    chip.write(0x17, if has("filter") { 0xA7 } else { 0x00 });
    let mut block = [0.0f32; 128];
    let mut sum = 0.0;
    for second in 0..SECONDS {
        for voice in 0..count {
            let freq = note_to_freq_reg(48 + 5 * (second as i32 % 5)) + u16::from(voice) * 7;
            let [low, high] = freq.to_le_bytes();
            for (reg, val) in [low, high, 0x00, 0x08, wave & 0xFE, 0x09, 0xA5, wave]
                .into_iter()
                .zip([0, 1, 2, 3, 4, 5, 6, 4])
                .map(|(val, reg)| (reg, val))
            {
                chip.write(7 * voice + reg, val);
            }
        }
        for _ in 0..RATE / block.len() {
            if has("render") {
                chip.render(&mut block);
            } else {
                chip.run(&mut block, None);
            }
            sum += block[0];
        }
    }
    println!("{sum}");
}
