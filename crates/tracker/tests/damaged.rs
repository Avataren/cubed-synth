//! Modules with bytes that are wrong, cut short or too many: a file is refused, or it opens and can
//! be played, edited, saved and opened again. Nothing panics (in a browser that ends the page).
//!
//! `MODULE_FUZZ=60` goes on for so many seconds.

use std::time::{Duration, Instant};

use cubed_tracker::edit::ModuleDoc;
use cubed_tracker::{Player, PlayerOptions};
use serde_json::{json, Value};

struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n.max(1)
    }
}

fn damaged(file: &[u8], dice: &mut Dice) -> Vec<u8> {
    let mut bytes = file.to_vec();
    match dice.below(6) {
        0 => bytes.truncate(dice.below(file.len())),
        1 => bytes.extend_from_slice(&file[..dice.below(file.len())]),
        // The header says how much of everything there is.
        kind => {
            let end = if kind < 5 { 1_100 } else { file.len() };
            for _ in 0..1 + dice.below(10) {
                let at = dice.below(end.min(bytes.len()));
                bytes[at] = match dice.below(3) {
                    0 => 0,
                    1 => 255,
                    _ => dice.below(256) as u8,
                };
            }
        }
    }
    bytes
}

fn random_op(dice: &mut Dice) -> Value {
    let (pattern, channel, row) = (dice.below(4), dice.below(6), dice.below(70));
    match dice.below(16) {
        0 => {
            json!({"op": "set_cell", "pattern": pattern, "channel": channel, "row": row, "note": 1 + dice.below(96), "instrument": dice.below(9)})
        }
        1 => {
            json!({"op": "set_cell", "pattern": pattern, "channel": channel, "row": row, "effect": dice.below(16), "param": dice.below(256)})
        }
        2 => {
            json!({"op": "transpose", "pattern": pattern, "row0": 0, "row1": row, "channel0": 0, "channel1": channel, "semitones": 1})
        }
        3 => json!({"op": "insert_row", "pattern": pattern, "row": row, "channel": channel}),
        4 => {
            json!({"op": "set_pattern_rows", "pattern": pattern, "rows": 1 + dice.below(100), "force": true})
        }
        5 => json!({"op": "new_pattern"}),
        6 => json!({"op": "delete_pattern", "pattern": pattern}),
        7 => json!({"op": "insert_order", "index": dice.below(4), "pattern": pattern}),
        8 => json!({"op": "delete_order", "index": dice.below(4)}),
        9 => json!({"op": "set_speed", "speed": 1 + dice.below(31)}),
        10 => json!({"op": "set_tempo", "tempo": 32 + dice.below(220)}),
        11 => json!({"op": "set_channels", "count": 2 * (1 + dice.below(8)), "force": true}),
        12 => json!({"op": "set_title", "title": "changed"}),
        13 => {
            json!({"op": "set_sample", "instrument": 1 + dice.below(8), "volume": dice.below(65)})
        }
        14 => json!({"op": "reverse_sample", "instrument": 1 + dice.below(8)}),
        _ => json!({"op": "remove_instrument", "instrument": 1 + dice.below(8), "force": true}),
    }
}

/// Whether the file opened.
fn goes_through(bytes: &[u8], dice: &mut Dice) -> bool {
    let Ok(mut doc) = ModuleDoc::from_bytes(bytes) else {
        return false;
    };
    for edited in [false, true] {
        if edited {
            for _ in 0..12 {
                let _ = doc.apply(&random_op(dice));
            }
            doc.order();
            doc.info();
        }
        for looped in [false, true] {
            let options = PlayerOptions {
                looped,
                ..Default::default()
            };
            let mut player = Player::new(doc.module().clone(), 48_000.0, options);
            let (mut l, mut r) = ([0.0f32; 128], [0.0f32; 128]);
            for start in 0..2 {
                player.seek(dice.below(8) * start, dice.below(70) * start);
                player.play();
                for _ in 0..60 {
                    player.render(&mut l, &mut r);
                    assert!(l.iter().chain(&r).all(|x| x.is_finite()));
                }
            }
        }
        // What cannot be written in this format says so; what is written opens.
        if let Ok(saved) = doc.to_bytes(doc.module().format) {
            ModuleDoc::from_bytes(&saved).expect("a saved song opens");
        }
    }
    while doc.undo().is_some() {}
    true
}

#[test]
fn a_damaged_module_is_refused_or_plays() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    let files = ["demo.mod", "demo.s3m", "demo.xm"]
        .map(|name| std::fs::read(format!("{folder}{name}")).unwrap());
    let long: Option<u64> = std::env::var("MODULE_FUZZ")
        .ok()
        .and_then(|s| s.parse().ok());
    let (begun, mut opened, mut seed) = (Instant::now(), [0usize; 3], 0u64);
    while match long {
        Some(seconds) => begun.elapsed() < Duration::from_secs(seconds),
        None => seed < 600,
    } {
        seed += 1;
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let which = seed as usize % 3;
        let bytes = damaged(&files[which], &mut dice);
        let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            goes_through(&bytes, &mut dice)
        }));
        opened[which] += went.unwrap_or_else(|_| panic!("seed {seed}, file {which}")) as usize;
    }
    println!("{seed} files, opened {opened:?}");
    assert!(opened.iter().all(|n| *n > 20), "{opened:?}");
}
