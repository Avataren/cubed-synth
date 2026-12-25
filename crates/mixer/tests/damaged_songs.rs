//! AHX, HVL, AdLib and SID files with bytes that are wrong, cut short or too many: a file is refused, or it
//! opens and can be played and sent to other places. Nothing panics (in a browser that ends the page).
//! (MOD, S3M and XM: `cubed-tracker`'s `damaged.rs`; native songs: `native_hostile.rs`; MIDI: `cubed-midi`'s
//! `fuzz.rs`.)
//!
//! `SONG_FUZZ=60` goes on for so many seconds.

#![cfg(feature = "songs")]

use std::time::{Duration, Instant};

use cubed_mixer::songs::{open_controlled_song, SongFormat, SongOptions};
use cubed_mixer::{SongControl, SourceEvent};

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
        kind => {
            let end = if kind < 4 { 200 } else { file.len() };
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

/// Whether the file opened.
fn goes_through(format: SongFormat, bytes: &[u8], dice: &mut Dice) -> bool {
    let options = SongOptions {
        looped: dice.below(2) == 0,
        subsong: if dice.below(4) == 0 { 1 } else { 0 },
        ..SongOptions::default()
    };
    let Ok(mut song) = open_controlled_song(format, bytes, 48_000.0, options, true) else {
        return false;
    };
    let (mut l, mut r) = ([0.0f32; 128], [0.0f32; 128]);
    for start in 0..3u16 {
        if start > 0 {
            let (order, row) = (dice.below(20) as u16, dice.below(70) as u16);
            song.event(SourceEvent::Song(SongControl::Seek { order, row }));
        }
        song.event(SourceEvent::Song(SongControl::Play));
        for _ in 0..80 {
            song.render(&mut l, &mut r);
            assert!(l.iter().chain(&r).all(|x| x.is_finite()));
        }
    }
    true
}

#[test]
fn a_damaged_song_is_refused_or_plays() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let read = |name: &str| std::fs::read(format!("{root}/{name}")).unwrap();
    let files = [
        (
            SongFormat::Ahx,
            read("ahx/tests/fixtures/songs/airwolf.ahx"),
        ),
        (
            SongFormat::Ahx,
            read("ahx/tests/fixtures/songs/drop_table.hvl"),
        ),
        (
            SongFormat::A2m,
            read("opl/tests/fixtures/a2m/Nula/zandax.a2m"),
        ),
        (
            SongFormat::Sid,
            read("sid/tests/fixtures/sid/s3-chain.asid"),
        ),
    ];
    let long: Option<u64> = std::env::var("SONG_FUZZ").ok().and_then(|s| s.parse().ok());
    let (begun, mut opened, mut seed) = (Instant::now(), [0usize; 4], 0u64);
    while match long {
        Some(seconds) => begun.elapsed() < Duration::from_secs(seconds),
        None => seed < 320,
    } {
        seed += 1;
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let which = seed as usize % files.len();
        let bytes = damaged(&files[which].1, &mut dice);
        let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            goes_through(files[which].0, &bytes, &mut dice)
        }));
        opened[which] += went.unwrap_or_else(|_| panic!("seed {seed}, file {which}")) as usize;
    }
    println!("{seed} files, opened {opened:?}");
    // (An A2M must unpack to the exact size: hardly any damaged one opens.)
    let least = [20, 20, 0, 2];
    assert!(
        opened.iter().zip(least).all(|(n, least)| *n >= least),
        "{opened:?}"
    );
}
