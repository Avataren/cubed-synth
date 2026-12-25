//! The game sounds of `cubed_dsp::game_sounds`: writes their patches and plays
//! them.
//!
//! cargo run --release -p cubed-dsp --example game_sounds -- patches [folder]
//! cargo run --release -p cubed-dsp --example game_sounds -- listen <folder> [name ...]
//! cargo run --release -p cubed-dsp --example game_sounds -- probe <folder> [name ...]
//! cargo run --release -p cubed-dsp --example game_sounds -- cost
//!
//! `patches` writes the JSON the crate ships (into crates/dsp/game_sounds unless
//! told otherwise), `listen` a WAV of each as a game would play it, `probe` bare
//! hits and macro ends to measure. `cost` says how much of a core one voice takes.

mod patch;
mod patches;
mod player;
mod takes;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use player::{Player, BLOCK, RATE};
use takes::Take;

fn wav(samples: &[[f32; 2]]) -> Vec<u8> {
    let data = samples.len() as u32 * 4;
    let rate = RATE as u32;
    let mut w = Vec::with_capacity(data as usize + 44);
    w.extend(b"RIFF");
    w.extend((36 + data).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    for x in [1u16, 2] {
        w.extend(x.to_le_bytes());
    }
    w.extend(rate.to_le_bytes());
    w.extend((rate * 4).to_le_bytes());
    for x in [4u16, 16] {
        w.extend(x.to_le_bytes());
    }
    w.extend(b"data");
    w.extend(data.to_le_bytes());
    for s in samples.iter().flatten() {
        w.extend(((s.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes());
    }
    w
}

/// Plays a take into a file and says how loud and how dear it was. To be measured it
/// is written as it is, bare 32-bit floats.
fn play(name: &str, patch: &str, take: &Take, file: &Path) -> String {
    let mut player = Player::new(patch, 1).unwrap_or_else(|e| panic!("{name}: {e}"));
    let start = std::time::Instant::now();
    let mut out = player.play(take.seconds, &take.hits, &take.courses);
    let load = start.elapsed().as_secs_f32() / take.seconds * 100.0;
    let peak = out.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
    if file.extension().is_some_and(|e| e == "f32") {
        let bytes: Vec<u8> = out.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(file, bytes).expect("a file");
    } else {
        if peak >= 0.95 {
            let gain = 0.94 / peak;
            out.iter_mut().flatten().for_each(|x| *x *= gain);
        }
        std::fs::write(file, wav(&out)).expect("a file");
    }
    let left = if player.is_sounding() {
        ", rings on"
    } else {
        ""
    };
    format!("{name}: peak {peak:.2}, {load:.2} % of a core{left}")
}

/// The share of a core one voice takes while it sounds, macros at 0.7: in percent,
/// the median over the blocks.
fn cost(name: &str, patch: &str) -> f32 {
    let (hits, seconds) = takes::one(name);
    let mut player = Player::new(patch, 1).expect(name);
    for index in 0..4 {
        player.set_macro(index, 0.7);
    }
    let mut out = Vec::with_capacity(4 * RATE as usize);
    let mut times = Vec::new();
    while (out.len() as f32) < seconds * RATE {
        let start = std::time::Instant::now();
        player.block(&hits, &mut out);
        times.push(start.elapsed().as_secs_f32());
    }
    times.sort_by(f32::total_cmp);
    times[times.len() / 2] * RATE / BLOCK as f32 * 100.0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.first().map_or("", String::as_str);
    let home = concat!(env!("CARGO_MANIFEST_DIR"), "/game_sounds");
    let folder = Path::new(args.get(1).map_or(home, String::as_str));
    let names = args.get(2..).unwrap_or_default();
    if what != "cost" {
        std::fs::create_dir_all(folder).expect("a folder");
    }
    let mut sounds = patches::all();
    sounds.retain(|(name, _)| names.is_empty() || names.iter().any(|n| n == name));
    if what == "patches" {
        for (name, json) in &sounds {
            std::fs::write(folder.join(format!("{name}.json")), json).expect("a file");
        }
        println!("{} patches in {}", sounds.len(), folder.display());
        return;
    }
    if what == "hold" {
        // hold <folder> [name ...]: 24 seconds of each, its knobs where the patch has them.
        for (name, json) in &sounds {
            let note = cubed_dsp::game_sounds::find(name).expect("a sound").note;
            let mut take = Take {
                seconds: 25.0,
                hits: vec![],
                courses: vec![],
            };
            let gap = if *name == "thunder" { 12.5 } else { 30.0 };
            for i in 0..2 {
                take.hits.push(player::Hit {
                    at: 0.01 + i as f32 * gap,
                    held: 24.0,
                    velocity: 1.0,
                    note,
                });
            }
            println!(
                "{}",
                play(name, json, &take, &folder.join(format!("{name}.f32")))
            );
        }
        return;
    }
    if what == "cost" {
        for (name, json) in &sounds {
            let voices = Player::new(json, 1).expect(name).voices();
            println!(
                "{name}: {:.2} % of a core a voice, {voices} voices",
                cost(name, json)
            );
        }
        return;
    }
    assert!(
        ["listen", "probe"].contains(&what),
        "patches, listen, probe or cost"
    );
    assert!(args.len() > 1, "a folder to write to");
    let (next, lines) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some((name, json)) = sounds.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (take, kind) = match what {
                        "listen" => (takes::take(name), "wav"),
                        _ => (takes::probe(name), "f32"),
                    };
                    let line = play(name, json, &take, &folder.join(format!("{name}.{kind}")));
                    lines.lock().expect("the lines").push(line);
                }
            });
        }
    });
    let mut lines = lines.into_inner().expect("the lines");
    lines.sort();
    println!("{} (blocks of {BLOCK})", lines.join("\n"));
}
