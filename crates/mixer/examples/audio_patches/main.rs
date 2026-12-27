//! Writes the sounds of the group "Audio", for microphones, guitars and basses on audio tracks, as a
//! bank the Studio reads, and plays signals made by program through them to say how they do.
//!
//! cargo run --release -p cubed-mixer --features songs --example audio_patches --
//!     [bank.json] [--measure] [--sweep] [--wav DIR] [--only TEXT] [--from bank.json] [--macro N VALUE]
//!
//! The patches are in `patches.rs`. `--measure` prints levels, delay, hiss and cost of each,
//! `--sweep` the loudness along each macro, `--wav` writes what was played and what came out. `--from`
//! judges the patches of a file instead, to try a change without building; `--macro` turns macro N (1 to 4) first.

mod measure;
#[path = "../gm_bank/patch.rs"]
mod patch;
mod patches;
mod signals;

use std::path::{Path, PathBuf};
use std::time::Instant;

use measure::{at_hz, db, rms, Rig, Stereo, BLOCK};
use patches::{AudioPatch, For, PATCHES};
use serde_json::{json, Value};

/// A patch that is judged, and what it is for.
struct Judged {
    id: String,
    name: String,
    group: For,
    macros: Vec<String>,
    json: Value,
}

fn judged(json: Value) -> Judged {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let meta = &json["metadata"];
    let group = match meta["category"].as_str().unwrap_or_default() {
        "Audio/Voice" => For::Voice,
        "Audio/Guitar" => For::Guitar,
        "Audio/Bass" => For::Bass,
        _ => For::Anything,
    };
    let names = json["editor"]["macroNames"].as_array();
    Judged {
        id: text(&meta["id"]),
        name: text(&meta["name"]),
        group,
        macros: names.into_iter().flatten().map(text).collect(),
        json,
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut bank, mut wav, mut only) = (None, None, String::new());
    let (mut from, mut turned) = (None, Vec::new());
    let (mut measured, mut swept) = (false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--measure" => measured = true,
            "--sweep" => swept = true,
            "--wav" => wav = Some(PathBuf::from(args.next().expect("a directory"))),
            "--from" => from = Some(PathBuf::from(args.next().expect("a bank"))),
            "--macro" => {
                let mut number = || args.next()?.parse::<f64>().ok();
                turned.push((number().expect("1 to 4"), number().expect("0 to 1")));
            }
            "--only" => only = args.next().expect("a part of a name").to_lowercase(),
            path => bank = Some(PathBuf::from(path)),
        }
    }
    let mut patches: Vec<Value> = PATCHES.iter().map(AudioPatch::json).collect();
    if let Some(path) = bank {
        let text = json!({"metadata": {"name": "Audio", "version": 1}, "patches": patches});
        std::fs::write(&path, format!("{text:#}\n")).expect("the bank is written");
        println!("{} patches in {}", PATCHES.len(), path.display());
    }
    if let Some(path) = from {
        let text = std::fs::read_to_string(&path).expect("a bank that can be read");
        let read: Value = serde_json::from_str(&text).expect("a bank");
        patches = read["patches"].as_array().expect("patches").clone();
    }
    for patch in &mut patches {
        for (index, value) in &turned {
            patch["synthState"]["macros"]["values"][*index as usize - 1] = json!(value);
        }
    }
    let mut chosen: Vec<Judged> = patches.into_iter().map(judged).collect();
    chosen.retain(|p| p.name.to_lowercase().contains(&only));
    if measured {
        measure_all(&chosen);
    }
    if swept {
        chosen.iter().for_each(sweep);
    }
    if let Some(dir) = wav {
        for (name, sound) in [
            ("voice", signals::voice(0.0)),
            ("guitar", signals::guitar()),
            ("bass", signals::bass()),
        ] {
            write_wav(&dir.join(format!("in-{name}.wav")), &sound, &sound);
        }
        for patch in &chosen {
            let mut sounds = signals_for(patch.group);
            // What a gate does between the notes and under a chord that dies away.
            if patch.group == For::Guitar {
                sounds.push(("noisy", with_hiss(&sounds[0].1, -60.0)));
            }
            for (kind, sound) in sounds {
                let out = Rig::new(&patch.json).play(&with_silence(&sound, 3.0), None);
                let name = format!("{}-{kind}.wav", patch.id);
                write_wav(&dir.join(name), &out.left, &out.right);
            }
        }
    }
}

/// What a patch is meant for, and for a clean one all of it.
fn signals_for(group: For) -> Vec<(&'static str, Vec<f32>)> {
    let voice = || vec![("low", signals::voice(0.0)), ("high", signals::voice(11.0))];
    match group {
        For::Voice => voice(),
        For::Guitar => vec![("guitar", signals::guitar())],
        For::Bass => vec![("bass", signals::bass())],
        For::Anything => {
            let mut all = voice();
            all.push(("guitar", signals::guitar()));
            all.push(("bass", signals::bass()));
            all
        }
    }
}

/// The sound with a pickup's noise under it (RMS, dB).
fn with_hiss(sound: &[f32], level: f32) -> Vec<f32> {
    let hiss = signals::hiss(sound.len() / signals::RATE + 1, level);
    sound.iter().zip(hiss).map(|(x, h)| x + h).collect()
}

fn with_silence(sound: &[f32], seconds: f32) -> Vec<f32> {
    let mut sound = sound.to_vec();
    sound.resize(sound.len() + (seconds * signals::RATE as f32) as usize, 0.0);
    sound
}

fn measure_all(patches: &[Judged]) {
    println!(
        "{:<24}{:<8}{:>7}{:>7}{:>7}{:>7}{:>7}{:>8}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}",
        "",
        "",
        "peak",
        "clean",
        "LUFS",
        "clean",
        "DC",
        "L-R",
        "-70",
        "-60",
        "full",
        "late",
        "tail",
        "us"
    );
    let clean = PATCHES[0].json();
    for patch in patches {
        let json = &patch.json;
        for (kind, sound) in signals_for(patch.group) {
            let seconds = sound.len() as f32 / signals::RATE as f32;
            let long = with_silence(&sound, 8.0);
            let straight = Rig::new(&clean).play(&sound, None);
            let mut rig = Rig::new(json);
            let start = Instant::now();
            let out = rig.play(&long, None);
            let cost = start.elapsed().as_secs_f32() * 1e6 / (long.len() / BLOCK) as f32;
            assert!(out.is_finite(), "{}", patch.name);
            let sung = out.part(0.0, seconds);
            println!(
                "{:<24}{:<8}{:>7.1}{:>7.1}{:>7.1}{:>7.1}{:>7.0}{:>8.2}{:>7.1}{:>7.1}{:>7.1}{:>7}{:>7.2}{:>7.1}",
                patch.name,
                kind,
                db(sung.peak()),
                db(straight.peak()),
                sung.loudness(),
                straight.loudness(),
                sung.offset(),
                db(rms(&sung.left)) - db(rms(&sung.right)),
                hiss(json, -70.0),
                hiss(json, -60.0),
                full(json, &sound),
                late(json),
                tail(&out, seconds) - tail(&as_it_is(&long), seconds),
                cost,
            );
        }
    }
}

/// What hiss of this level comes out at, alone (RMS, dB): -70 is a good input, -60 a pickup near a screen.
fn hiss(patch: &Value, level: f32) -> f32 {
    let mut rig = Rig::new(patch);
    db(rig
        .play(&signals::hiss(4, level), None)
        .part(1.0, 4.0)
        .rms())
}

/// The peak that comes out when the loudest sample there can be goes in.
fn full(patch: &Value, sound: &[f32]) -> f32 {
    let loud: Vec<f32> = sound.iter().map(|x| x * 2.0).collect();
    db(Rig::new(patch).play(&loud, None).peak())
}

/// How many samples a click is late. (Where most of it comes out: a filter moves that too.)
fn late(patch: &Value) -> usize {
    // (Loud enough to open a gate, which a first click does.)
    let mut sound = vec![0f32; 4_096];
    sound[64] = 0.25;
    sound[2_048] = 0.25;
    let out = Rig::new(patch).play(&sound, None);
    let after = &out.left[2_048..2_048 + 1_200];
    let peak = after.iter().fold(0f32, |a, x| a.max(x.abs()));
    after.iter().position(|x| x.abs() > 0.3 * peak).unwrap_or(0)
}

/// The sound itself, as if it had been played.
fn as_it_is(sound: &[f32]) -> Stereo {
    Stereo {
        left: sound.to_vec(),
        right: sound.to_vec(),
    }
}

/// Seconds, counted from the end of the sound that went in, until it is 60 dB under the loudest there was.
fn tail(out: &Stereo, seconds: f32) -> f32 {
    let top = out.loudest(0.0, seconds);
    let ends = out.left.len() as f32 / signals::RATE as f32;
    let mut at = 0.0;
    let mut last = at;
    while at < ends - 0.05 {
        if out.loudest(at, at + 0.05) > top - 60.0 {
            last = at + 0.05;
        }
        at += 0.05;
    }
    last - seconds
}

/// The loudness (and the peak) with each macro in turn at nine places, the others where they are set.
fn sweep(patch: &Judged) {
    let json = &patch.json;
    let set: Vec<f32> = json["synthState"]["macros"]["values"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|v| v.as_f64().unwrap_or(0.0) as f32)
                .collect()
        })
        .unwrap_or_default();
    let (_, sound) = signals_for(patch.group).swap_remove(0);
    for (index, name) in patch.macros.iter().enumerate() {
        print!("{:<24}{:<10}{:>5.2} ", patch.name, name, set[index]);
        for step in 0..=8 {
            let mut macros = [set[0], set[1], set[2], set[3]];
            macros[index] = step as f32 / 8.0;
            let out = Rig::with_macros(json, macros).play(&sound, None);
            print!("{:>7.1}/{:>5.1}", out.loudness(), db(out.peak()));
        }
        println!();
    }
    if patch.group == For::Guitar || patch.group == For::Bass {
        folded(patch, json);
    }
}

/// What of a tone's harmonics folds back: the strongest thing between the harmonics, in dB of the
/// tone, at a tone that is no simple part of the rate.
fn folded(patch: &Judged, json: &Value) {
    let mut line = String::new();
    for hz in [997.0f32, 2_093.0, 3_729.0] {
        let tone = signals::tone(1.5, hz, 0.4);
        let out = Rig::new(json).play(&tone, None).part(0.8, 1.3).left;
        let own = (1..=4)
            .map(|n| at_hz(&out, hz * n as f32))
            .fold(0.0, f32::max);
        // Where the harmonics from above half the rate land.
        let rate = signals::RATE as f32;
        let folds = (2..60).filter_map(|n| {
            let at = (hz * n as f32) % rate;
            let at = at.min(rate - at);
            let apart = (at / hz - (at / hz).round()).abs() * hz;
            (n as f32 * hz > rate / 2.0 && apart > 40.0 && at > 60.0).then(|| at_hz(&out, at))
        });
        line += &format!(
            "  {hz:.0} Hz {:.0} dB",
            db(folds.fold(0.0, f32::max)) - db(own)
        );
    }
    println!("{:<24}folded back{line}", patch.name);
}

fn write_wav(path: &Path, left: &[f32], right: &[f32]) {
    let bytes = left.len() * 8;
    let mut file = Vec::with_capacity(44 + bytes);
    file.extend(b"RIFF");
    file.extend((36 + bytes as u32).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    // (Three: samples as 32-bit floats.)
    for x in [3u16, 2] {
        file.extend(x.to_le_bytes());
    }
    file.extend((signals::RATE as u32).to_le_bytes());
    file.extend((signals::RATE as u32 * 8).to_le_bytes());
    for x in [8u16, 32] {
        file.extend(x.to_le_bytes());
    }
    file.extend(b"data");
    file.extend((bytes as u32).to_le_bytes());
    for (l, r) in left.iter().zip(right) {
        file.extend(l.to_le_bytes());
        file.extend(r.to_le_bytes());
    }
    std::fs::write(path, file).expect("a sound is written");
}
