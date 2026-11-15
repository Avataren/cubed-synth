//! What a native (`.cmod`) song costs to play: builds each song of a directory (or a synthetic worst
//! case), renders it block by block the way an audio callback does and reports the build time,
//! the share of real time, the worst block against the block budget, the memory the build and the
//! render add, and the master's level (peak, RMS, clipped samples).
//!
//! ```text
//! cargo run --release -p cubed-mixer --features songs --example native_bench -- [options] [dir|file.cmod ...]
//!   --seconds N        seconds of each song rendered (default 20)
//!   --synthetic        the synthetic worst cases: 32 tracks of 1-voice instruments, 8-voice pads with
//!                      reverb (one engine, and six), the worklet's 16-track demo
//!   --scopes           switch the channel scopes on (what they cost)
//!   --levels FILE...   per patch of a bank (a `{"patches": [..]}` file, or an asset library's root
//!                      folder: its `patch` assets): one note's peak and RMS on the Synth tab's path
//!                      (`SynthSource`) against the song's voice bank
//! ```
//!
//! With no directory the `CUBED_DAW_CMODS` environment variable names one (walked recursively).
//! Each song runs in a child process of this program, so the memory it adds is its own (a
//! process's resident size after another song would show what that one freed). Run it `nice`d:
//! it plays a few minutes of audio as fast as the machine does. Memory (resident set) is read
//! from `/proc/self/status`, so it is reported on Linux only.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use cubed_mixer::songs::{
    slots_to_build, BankSlot, NativeBuild, NativeSongPlayer, SongOptions, SongPlayer, VoiceBank,
};
use cubed_mixer::{Source, SourceEvent, SynthSource};
use cubed_tracker::native::{read_cmod, NativeCommand, NativeCtx, NativeProgram};
use serde_json::Value;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
/// One block of audio in milliseconds: what a callback has.
const BUDGET_MS: f64 = BLOCK as f64 / RATE as f64 * 1000.0;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--child") {
        child(&args[1..]);
        return;
    }
    let mut seconds = 20.0f64;
    let (mut synthetic, mut scopes, mut levels) = (false, false, false);
    let mut paths = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seconds" => {
                i += 1;
                seconds = args[i].parse().expect("--seconds takes a number");
            }
            "--synthetic" => synthetic = true,
            "--scopes" => scopes = true,
            "--levels" => levels = true,
            other => paths.push(PathBuf::from(other)),
        }
        i += 1;
    }
    if levels {
        for path in &paths {
            patch_levels(path);
        }
        return;
    }
    let mut specs: Vec<String> = Vec::new();
    if paths.is_empty() && !synthetic {
        if let Some(dir) = std::env::var_os("CUBED_DAW_CMODS") {
            paths.push(PathBuf::from(dir));
        }
    }
    for path in &paths {
        for file in cmods_under(path) {
            specs.push(file.to_string_lossy().to_string());
        }
    }
    if synthetic {
        for name in SYNTHETIC {
            specs.push(format!("synthetic:{name}"));
        }
    }
    if specs.is_empty() {
        eprintln!("no songs: give a directory, a .cmod file, --synthetic or set CUBED_DAW_CMODS");
        std::process::exit(2);
    }
    let exe = std::env::current_exe().expect("the program's own path");
    println!(
        "| song | tracks | engines | build ms | RSS build MB | RSS render MB | % of real time | worst block ms | worst % of budget | blocks over budget | peak | RMS | clipped | audio hash |"
    );
    println!("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|");
    let mut shares = Vec::new();
    let mut worst = 0.0f64;
    for spec in &specs {
        let mut command = Command::new(&exe);
        command
            .args(["--child", spec, "--seconds"])
            .arg(seconds.to_string());
        if scopes {
            command.arg("--scopes");
        }
        let output = command.output().expect("the child process runs");
        let text = String::from_utf8_lossy(&output.stdout);
        let Some(line) = text.lines().find(|l| l.starts_with("| ")) else {
            let name = short_name(spec);
            let why = String::from_utf8_lossy(&output.stderr);
            println!(
                "| {name} | refused: {} |",
                why.lines().next().unwrap_or("?")
            );
            continue;
        };
        println!("{line}");
        if let Some(share) = field(line, 7) {
            shares.push(share);
        }
        if let Some(w) = field(line, 9) {
            worst = worst.max(w);
        }
    }
    if !shares.is_empty() {
        println!(
            "\n{} songs, {seconds} s each: {:.1} % of real time on average, {:.1} % at most; the worst block of all used {:.0} % of its {BUDGET_MS:.3} ms budget",
            shares.len(),
            shares.iter().sum::<f64>() / shares.len() as f64,
            shares.iter().cloned().fold(0.0, f64::max),
            worst,
        );
    }
}

/// Column `n` (1-based, the name is column 1) of a table row as a number.
fn field(row: &str, n: usize) -> Option<f64> {
    row.split('|')
        .nth(n)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn short_name(spec: &str) -> String {
    Path::new(spec)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| spec.to_string())
}

fn cmods_under(path: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if path.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                found.extend(cmods_under(&entry.path()));
            }
        }
    } else if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmod"))
    {
        found.push(path.to_path_buf());
    }
    found.sort();
    found
}

/// The resident set in kilobytes (Linux: `VmRSS`; `peak`: the high-water mark `VmHWM`).
fn rss_kb(peak: bool) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let key = if peak { "VmHWM:" } else { "VmRSS:" };
    status
        .lines()
        .find(|l| l.starts_with(key))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

fn mb(kb: Option<u64>) -> String {
    kb.map_or("n/a".to_string(), |k| format!("{:.1}", k as f64 / 1024.0))
}

// ---- one song, in its own process --------------------------------------------

fn child(args: &[String]) {
    let spec = args[0].clone();
    let mut seconds = 20.0f64;
    let mut scopes = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--seconds" => {
                i += 1;
                seconds = args[i].parse().unwrap();
            }
            "--scopes" => scopes = true,
            _ => {}
        }
        i += 1;
    }
    let song = if let Some(name) = spec.strip_prefix("synthetic:") {
        synthetic(name).unwrap_or_else(|e| fail(&e))
    } else {
        let bytes = std::fs::read(&spec).unwrap_or_else(|e| fail(&format!("{spec}: {e}")));
        read_cmod(&bytes).unwrap_or_else(|e| fail(&e))
    };
    let tracks = song
        .patterns
        .iter()
        .map(|p| p.tracks.len())
        .max()
        .unwrap_or(0);
    let engines = NativeProgram::build(&song)
        .map(|p| slots_to_build(&song, &p, &NativeBuild::default()).len())
        .unwrap_or(0);

    let rss0 = rss_kb(false);
    let started = Instant::now();
    let mut player = NativeSongPlayer::new(
        song,
        RATE,
        SongOptions::default(),
        true,
        &NativeBuild::default(),
    )
    .unwrap_or_else(|e| fail(&e));
    let build_ms = started.elapsed().as_secs_f64() * 1e3;
    let rss1 = rss_kb(false);
    if scopes {
        player.set_scopes(true);
    }
    player.control(cubed_mixer::SongControl::Play);

    let blocks = (seconds * RATE as f64) as usize / BLOCK;
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let mut times = Vec::with_capacity(blocks);
    let (mut peak, mut energy, mut clipped) = (0.0f32, 0.0f64, 0u64);
    // FNV-1a over the bits of every sample: two runs of a song that differ in no bit share it.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for _ in 0..blocks {
        let t = Instant::now();
        player.render(&mut l, &mut r);
        times.push(t.elapsed().as_secs_f64() * 1e3);
        for &x in l.iter().chain(&r) {
            peak = peak.max(x.abs());
            energy += (x as f64) * (x as f64);
            clipped += (x.abs() > 1.0) as u64;
            hash = (hash ^ x.to_bits() as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
    let total_ms: f64 = times.iter().sum();
    let share = total_ms / (blocks as f64 * BUDGET_MS) * 100.0;
    let worst = times.iter().cloned().fold(0.0, f64::max);
    let over = times.iter().filter(|&&t| t > BUDGET_MS).count();
    let rms = (energy / (blocks * BLOCK * 2) as f64).sqrt();
    println!(
        "| {} | {tracks} | {engines} | {build_ms:.0} | {} | {} | {share:.1} | {worst:.2} | {:.0} | {over} | {peak:.2} | {rms:.3} | {clipped} | {hash:016x} |",
        short_name(&spec),
        mb(rss1.zip(rss0).map(|(a, b)| a.saturating_sub(b))),
        mb(rss_kb(true).zip(rss0).map(|(a, b)| a.saturating_sub(b))),
        worst / BUDGET_MS * 100.0,
    );
}

fn fail(why: &str) -> ! {
    eprintln!("{why}");
    std::process::exit(1);
}

// ---- the synthetic worst cases (shared with tests/native_budget.rs) ------------------

#[path = "../tests/common/native_songs.rs"]
mod native_songs;
use native_songs::{synthetic, SYNTHETIC};

// ---- levels: a patch on the Synth tab against the same patch in the bank ---------

/// The `patch` assets of an asset library (`library.json` and `assets/<id>/<file>`).
fn library_patches(root: &Path) -> Vec<Value> {
    let index: Value = serde_json::from_slice(
        &std::fs::read(root.join("library.json"))
            .unwrap_or_else(|e| fail(&format!("library.json: {e}"))),
    )
    .unwrap();
    let records: Vec<&Value> = match &index["assets"] {
        Value::Object(map) => map.values().collect(),
        Value::Array(list) => list.iter().collect(),
        _ => Vec::new(),
    };
    let mut patches = Vec::new();
    for record in records.into_iter().filter(|r| r["kind"] == "patch") {
        let (Some(id), Some(file)) = (record["id"].as_str(), record["file"].as_str()) else {
            continue;
        };
        let path = root.join("assets").join(id).join(file);
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(patch) = serde_json::from_str(&text) {
                patches.push(patch);
            }
        }
    }
    patches
}

/// The slot volume the bank gives a patch (RECONCILED R4): its `instrumentGain`, 0 to 2.
fn instrument_gain(patch: &Value) -> f32 {
    patch["synthState"]["instrumentGain"]
        .as_f64()
        .filter(|g| g.is_finite())
        .map_or(1.0, |g| g.clamp(0.0, 2.0) as f32)
}

fn peak_rms(l: &[f32], r: &[f32]) -> (f32, f32) {
    let peak = l.iter().chain(r).fold(0.0f32, |m, s| m.max(s.abs()));
    let energy: f32 = l.iter().chain(r).map(|s| s * s).sum();
    (peak, (energy / (l.len() + r.len()).max(1) as f32).sqrt())
}

fn db(ratio: f32) -> f32 {
    20.0 * ratio.max(1e-9).log10()
}

/// A patch's A-4 held for a second on the Synth tab's `SynthSource` at the given velocity: the
/// stereo output.
fn synth_tab(json: &str, velocity: f32, blocks: usize) -> Result<(Vec<f32>, Vec<f32>), String> {
    let mut synth = SynthSource::from_patch(json, RATE)?;
    synth.event(SourceEvent::NoteOn {
        note: 69,
        velocity,
        duration: 0,
    });
    let (mut sl, mut sr) = (Vec::new(), Vec::new());
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    for _ in 0..blocks {
        synth.render(&mut l, &mut r);
        sl.extend_from_slice(&l);
        sr.extend_from_slice(&r);
    }
    Ok((sl, sr))
}

/// One note (A-4) held for a second on the Synth tab's `SynthSource` (velocity 1, and velocity 0,
/// which is what the DAW's song path gives a patch: its note-on sets the voice's gain from the
/// velocity and leaves the patch's velocity input alone) and on a one-instrument voice bank at the
/// slot volume R4 gives the patch (its `instrumentGain`): the master's peak and RMS over the whole
/// second, and the bank's own voice (the loudest of its left and right) before the effects.
fn patch_levels(path: &Path) {
    let patches: Vec<Value> = if path.is_dir() {
        library_patches(path)
    } else {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
        let bank: Value = serde_json::from_str(&text).unwrap();
        bank["patches"]
            .as_array()
            .expect("a bank has `patches`")
            .to_vec()
    };
    println!("| patch | voices | instrumentGain | Synth tab peak | at velocity 0 | bank peak | bank vs tab dB | bank vs v0 dB | Synth tab RMS | bank RMS | RMS vs v0 dB | bank voice peak (before effects) |");
    println!("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let blocks = RATE as usize / BLOCK;
    for patch in &patches {
        let name = patch["metadata"]["name"].as_str().unwrap_or("?");
        let json = patch.to_string();
        let gain = instrument_gain(patch);
        let (tab, tab0) = match (synth_tab(&json, 1.0, blocks), synth_tab(&json, 0.0, blocks)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => {
                println!("| {name} | refused: {e} |");
                continue;
            }
        };
        let (tab_peak, tab_rms) = peak_rms(&tab.0, &tab.1);
        let (tab0_peak, tab0_rms) = peak_rms(&tab0.0, &tab0.1);
        // The bank: the same note on track 0, level 1 (velocity 127), slot volume = the gain.
        let slots = [BankSlot {
            slot: 1,
            patch: Arc::from(json.as_str()),
            volume: gain,
        }];
        let mut bank = VoiceBank::build(&slots, RATE, &NativeBuild::default()).unwrap();
        bank.command(
            0,
            &NativeCtx {
                time: 0.0,
                order: 0,
                pattern: 0,
                row: 0,
                track: 0,
                instrument: 1,
                tick_seconds: 0.02,
            },
            &NativeCommand::NoteOn {
                midi: 69.0,
                velocity: 127,
                frequency: 440.0,
                pan: None,
                offset: None,
            },
        );
        let (mut bl, mut br) = (Vec::new(), Vec::new());
        let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let mut voice_peak = 0.0f32;
        for block in 0..blocks {
            bank.render_block((block * BLOCK) as u64, &mut l, &mut r);
            bl.extend_from_slice(&l);
            br.extend_from_slice(&r);
            voice_peak = voice_peak.max(bank.track_peaks()[0]);
        }
        let (bank_peak, bank_rms) = peak_rms(&bl, &br);
        println!(
            "| {name} | {} | {gain:.2} | {tab_peak:.3} | {tab0_peak:.3} | {bank_peak:.3} | {:+.1} | {:+.1} | {tab_rms:.3} | {bank_rms:.3} | {:+.1} | {voice_peak:.3} |",
            bank.voice_count(1).unwrap_or(0),
            db(bank_peak / tab_peak.max(1e-9)),
            db(bank_peak / tab0_peak.max(1e-9)),
            db(bank_rms / tab0_rms.max(1e-9)),
        );
    }
}
