//! What a song costs in the worklet's own code, compiled for this machine: the native twin of
//! `test/native_cost.mjs`. It calls the same exports with the same messages in the same blocks of
//! 128 frames, so the two differ by the compiler and the machine only, and by the most voices a
//! MIDI song may sound at once: 64 here and 48 in the browser. A song that asks for more than 48
//! costs more here for that reason.
//!
//!   cargo run --release -p cubed-worklet --example native_cost -- song.mid ...
//!
//! SECONDS=<n> (default 15) is how much of each song is rendered. RUNS=<n> (default 1) renders it
//! as often, each time from a fresh mixer, and keeps the least of each block, which leaves out what
//! the rest of the machine did. PACED=<n> waits for the clock before every n blocks, as a sound
//! card's callback does, where the default renders as fast as it can: the same block then costs
//! about half as much again or more, for the caches are cold and the clock is slower. Compare a
//! browser's own meter with a paced figure only.
//!
//! BLOCKS=<file> writes the times (microseconds, one f32 a block), SOUND=<file> what was rendered
//! (f32, left and right in turn).

use std::time::{Duration, Instant};

use cubed_worklet::*;

const RATE: f32 = 48_000.0;
const QUANTUM_US: f64 = BLOCK as f64 / RATE as f64 * 1e6;

fn number(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The commands `native_cost.mjs` sends: bus 1, voice 5 of source 0 on it, Play.
fn commands() -> Vec<u8> {
    let mut v = vec![1u8, 1, 0, 0, 0];
    v.extend(0f32.to_le_bytes());
    v.extend(0f32.to_le_bytes());
    v.push(0);
    v.extend(0xffffu16.to_le_bytes());
    v.push(0);
    v.push(21);
    v.extend(5u64.to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(1f32.to_le_bytes());
    v.extend(0f32.to_le_bytes());
    v.extend([128, 0]);
    v.extend(0u64.to_le_bytes());
    v.push(0);
    let play = v.len();
    v.push(30);
    v.extend(5u64.to_le_bytes());
    v.push(0);
    v.resize(play + 24, 0);
    v
}

fn put(at: *mut u8, bytes: &[u8]) {
    // SAFETY: the export just made room for this many bytes there.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len()) }
}

fn main() {
    let blocks = number("SECONDS", 15) * RATE as usize / BLOCK;
    let runs = number("RUNS", 1);
    let paced = number("PACED", 0);
    for path in std::env::args().skip(1) {
        let song = std::fs::read(&path).expect("the song");
        let format = if song.starts_with(b"MThd") { 7 } else { 6 };
        let mut least = vec![f64::INFINITY; blocks];
        let mut sound = Vec::new();
        let mut build = f64::INFINITY;
        let mut means = Vec::new();
        for _ in 0..runs {
            sound.clear();
            cw_init(RATE, 0, 0, 0, 1, 0);
            put(cw_file_buffer(song.len() as u32), &song);
            let started = Instant::now();
            assert_eq!(cw_prepare_module(0, format, 0, 1, -1.0, 1), 1, "{path}");
            build = build.min(started.elapsed().as_secs_f64() * 1e3);
            let bytes = commands();
            put(cw_inbox(bytes.len() as u32), &bytes);
            cw_apply(bytes.len() as u32);
            let begun = Instant::now();
            let mut sum = 0.0;
            for (i, spent) in least.iter_mut().enumerate() {
                if paced > 0 && i % paced == 0 {
                    let due = Duration::from_secs_f64(i as f64 * BLOCK as f64 / RATE as f64);
                    std::thread::sleep(due.saturating_sub(begun.elapsed()));
                }
                let started = Instant::now();
                cw_process(BLOCK as u32);
                let took = started.elapsed().as_secs_f64() * 1e6;
                *spent = spent.min(took);
                if i >= RATE as usize / BLOCK {
                    sum += took;
                }
                // SAFETY: both hold a block, and nothing renders meanwhile.
                let (left, right) = unsafe {
                    (
                        std::slice::from_raw_parts(cw_left(), BLOCK),
                        std::slice::from_raw_parts(cw_right(), BLOCK),
                    )
                };
                sound.extend(left.iter().zip(right).flat_map(|(l, r)| [*l, *r]));
                cw_clear_events();
            }
            means.push(sum / (blocks - RATE as usize / BLOCK) as f64);
        }
        let rest = &least[RATE as usize / BLOCK..];
        let mean = rest.iter().sum::<f64>() / rest.len() as f64;
        let mut sorted = rest.to_vec();
        sorted.sort_by(f64::total_cmp);
        let peak = sound.iter().fold(0f32, |a, b| a.max(b.abs()));
        println!(
            "{}: build {build:.1} ms; after the first second mean {mean:.1} us ({:.2}%), 99th percentile {:.0} us, worst {:.0} us; peak {peak:.2}; each run's mean {means:.1?}",
            path.rsplit('/').next().unwrap_or(&path),
            100.0 * mean / QUANTUM_US,
            sorted[sorted.len() * 99 / 100],
            sorted[sorted.len() - 1],
        );
        if let Ok(file) = std::env::var("BLOCKS") {
            let bytes: Vec<u8> = least
                .iter()
                .flat_map(|t| (*t as f32).to_le_bytes())
                .collect();
            std::fs::write(file, bytes).expect("the blocks' file");
        }
        if let Ok(file) = std::env::var("SOUND") {
            let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
            std::fs::write(file, bytes).expect("the sound's file");
        }
    }
}
