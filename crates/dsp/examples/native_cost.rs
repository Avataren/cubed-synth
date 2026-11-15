//! What it costs to play synth patches as a tracker song's instruments: one
//! `AudioEngine` per instrument, built the way the native song's voice bank
//! builds it (`new_with_block_size(48000, 1, 128)`, `init_with_patch_voices(json,
//! voices)`, the seven warm-up blocks) and rendered 128 frames at a time.
//!
//! Measures, for every patch of the Synth Studio's starter bank (`--starter`,
//! default: the engine tree's `games/synth-studio/content/patches/starter.bank.json`
//! beside this repo), the engine's asset library's factory bank (`--library`,
//! default: `$WGPU_CUBE_LIBRARY`, else the platform's `wgpu-cube/library`) and
//! the DAW songs it finds (`--songs`, default: `$CUBED_DAW_CMODS`, else
//! `~/Downloads`; walked recursively): the build's wall time (the median of
//! `--runs` builds: `new`, `init`, warm-up), the memory an engine holds (the
//! bytes the allocator hands out, which are exact), and a block's render time with
//! eight voices gated and with none (idle). Then whole groups built together, each
//! in a process of its own so that its RSS (Linux) is its own: the starter bank,
//! the library, both, and for every song the slots its cells use and all the
//! slots that hold a patch. Last, what `AudioEngine::new_with_block_size` spends
//! on the default effect stack that `init_with_patch_voices` throws away, and
//! what `new_empty` saves. Builds are measured both ways: `new_with_block_size`
//! as the task specified it, and `new_empty`, which the bank uses.
//!
//! cargo run --release -p cubed-dsp --example native_cost
//!     [-- --starter FILE --library DIR --songs DIR --runs N --voices N --skip-songs]
//!
//! Prints markdown tables. Nothing is written to disk.

use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::AutomationFrame;
use cubed_tracker::native::{read_cmod, PatchInfo};
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
const MACROS: usize = 4;
/// The bank's voices per instrument at most (`NativeBuild::voice_limit`).
const VOICE_LIMIT: usize = 8;
const SEED: u64 = 0x5EED_0000;

// ------------------------------------------------------------ heap accounting

/// The bytes the program holds on the heap right now, and the most it held
/// since `reset_peak`.
struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn add(bytes: usize) {
    let now = LIVE.fetch_add(bytes, Relaxed) + bytes;
    PEAK.fetch_max(now, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc(layout);
        if !ptr.is_null() {
            add(layout.size());
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc_zeroed(layout);
        if !ptr.is_null() {
            add(layout.size());
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = System.realloc(ptr, layout, new_size);
        if !new.is_null() {
            if new_size >= layout.size() {
                add(new_size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Relaxed);
            }
        }
        new
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn live() -> usize {
    LIVE.load(Relaxed)
}

fn reset_peak() {
    PEAK.store(live(), Relaxed);
}

fn peak() -> usize {
    PEAK.load(Relaxed)
}

/// `(VmRSS, VmHWM)` in bytes (Linux); `None` elsewhere.
fn rss() -> Option<(u64, u64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| -> Option<u64> {
        let line = status.lines().find(|l| l.starts_with(name))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    };
    Some((field("VmRSS:")?, field("VmHWM:")?))
}

/// Starts the peak RSS (`VmHWM`) from the current RSS (Linux 4.0+; best effort).
fn reset_hwm() {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
}

fn mb(bytes: f64) -> f64 {
    bytes / (1024.0 * 1024.0)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    match v.len() {
        0 => 0.0,
        n if n % 2 == 1 => v[n / 2],
        n => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    }
}

// --------------------------------------------------------------------- inputs

/// One patch to measure.
#[derive(Clone)]
struct Source {
    name: String,
    json: String,
}

/// One song of the DAW: its patches, and the slots that matter.
struct SongSources {
    file: String,
    /// Every `songPatches` entry, by patch id.
    patches: Vec<Source>,
    /// One entry per slot that holds a patch: `(slot number, used by a cell, patch)`.
    slots: Vec<(u32, bool, Source)>,
}

struct Options {
    starter: Option<PathBuf>,
    library: Option<PathBuf>,
    songs: Option<PathBuf>,
    runs: usize,
    /// 0: each patch's own voices + 1 (what the bank builds); else this many.
    voices: usize,
    skip_songs: bool,
    /// Build with `AudioEngine::new_empty` instead of `new_with_block_size`.
    empty: bool,
    /// A child process: build this group and print one `RESULT` line.
    only: Option<String>,
    args: Vec<String>,
}

fn parse_args() -> Options {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut options = Options {
        starter: None,
        library: None,
        songs: None,
        runs: 5,
        voices: 9,
        skip_songs: false,
        empty: false,
        only: None,
        args: args.clone(),
    };
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().unwrap_or_else(|| panic!("{name} needs a value"));
        match arg.as_str() {
            "--starter" => options.starter = Some(value("--starter").into()),
            "--library" => options.library = Some(value("--library").into()),
            "--songs" => options.songs = Some(value("--songs").into()),
            "--runs" => options.runs = value("--runs").parse().expect("--runs N"),
            "--voices" => options.voices = value("--voices").parse().expect("--voices N"),
            "--skip-songs" => options.skip_songs = true,
            "--empty" => options.empty = true,
            "--only" => options.only = Some(value("--only")),
            other => panic!("unknown argument {other}"),
        }
    }
    options
}

fn read_json(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// The starter bank: `{"metadata":.., "patches":[..]}`.
fn load_starter(options: &Options) -> Vec<Source> {
    let path = options.starter.clone().unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("..")
            .join("webgpu-testing")
            .join("games")
            .join("synth-studio")
            .join("content")
            .join("patches")
            .join("starter.bank.json")
    });
    let Some(bank) = read_json(&path) else {
        eprintln!("(no starter bank at {}: skipped)", path.display());
        return Vec::new();
    };
    bank["patches"]
        .as_array()
        .map(|patches| {
            patches
                .iter()
                .map(|patch| Source {
                    name: patch["metadata"]["name"]
                        .as_str()
                        .unwrap_or("?")
                        .to_string(),
                    json: patch.to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn library_root(options: &Options) -> Option<PathBuf> {
    if let Some(root) = &options.library {
        return Some(root.clone());
    }
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(root) = env("WGPU_CUBE_LIBRARY") {
        return Some(root.into());
    }
    let data = if cfg!(windows) {
        env("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    } else {
        env("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    };
    data.map(|dir| dir.join("wgpu-cube").join("library"))
}

/// The library's `patch` assets (`library.json` lists them, `assets/<id>/<file>`
/// holds them).
fn load_library(options: &Options) -> Vec<Source> {
    let Some(root) = library_root(options) else {
        return Vec::new();
    };
    let Some(index) = read_json(&root.join("library.json")) else {
        eprintln!("(no library at {}: skipped)", root.display());
        return Vec::new();
    };
    let records: Vec<&Value> = match &index["assets"] {
        Value::Object(map) => map.values().collect(),
        Value::Array(list) => list.iter().collect(),
        _ => Vec::new(),
    };
    let mut sources = Vec::new();
    for record in records.into_iter().filter(|r| r["kind"] == "patch") {
        let (Some(id), Some(file)) = (record["id"].as_str(), record["file"].as_str()) else {
            continue;
        };
        let path = root.join("assets").join(id).join(file);
        if let Ok(json) = std::fs::read_to_string(&path) {
            sources.push(Source {
                name: record["name"].as_str().unwrap_or(id).to_string(),
                json,
            });
        }
    }
    sources.sort_by(|a, b| a.name.cmp(&b.name));
    sources
}

fn find_cmods(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            find_cmods(&path, out);
        } else if path.extension().is_some_and(|e| e == "cmod") {
            out.push(path);
        }
    }
}

fn load_songs(options: &Options) -> Vec<SongSources> {
    if options.skip_songs {
        return Vec::new();
    }
    let dir = options
        .songs
        .clone()
        .or_else(|| std::env::var_os("CUBED_DAW_CMODS").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|h| PathBuf::from(h).join("Downloads"))
        });
    let Some(dir) = dir else { return Vec::new() };
    let mut files = Vec::new();
    find_cmods(&dir, &mut files);
    let mut songs = Vec::new();
    for path in files {
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let song = match read_cmod(&bytes) {
            Ok(song) => song,
            Err(e) => {
                eprintln!("(skipped {file}: {})", e.lines().next().unwrap_or(""));
                continue;
            }
        };
        // The slots the cells name.
        let mut named = std::collections::BTreeSet::new();
        for pattern in &song.patterns {
            for track in &pattern.tracks {
                for entry in &track.entries {
                    if let Some(n) = entry.cell().instrument.filter(|&n| n > 0) {
                        named.insert(n as u32);
                    }
                }
            }
        }
        let source_of = |json: &str| Source {
            name: format!(
                "{file}: {}",
                PatchInfo::parse(json).map(|i| i.name).unwrap_or_default()
            ),
            json: json.to_string(),
        };
        let patches = song
            .patches
            .iter()
            .map(|(_, json)| source_of(json))
            .collect();
        let slots = song
            .slots
            .iter()
            .filter_map(|slot| {
                let json = song.slot_patch(slot.slot)?;
                Some((slot.slot, named.contains(&slot.slot), source_of(json)))
            })
            .collect();
        songs.push(SongSources {
            file,
            patches,
            slots,
        });
    }
    songs
}

// ------------------------------------------------------------------ the build

/// An engine as the bank builds one, and the frame that drives it.
struct Built {
    engine: AudioEngine,
    frame: AutomationFrame,
    voices: usize,
}

#[derive(Default, Clone, Copy)]
struct Phases {
    new: f64,
    init: f64,
    warm: f64,
}

impl Phases {
    fn total(&self) -> f64 {
        self.new + self.init + self.warm
    }
}

/// The voices the bank would build for this patch: its own count (at most
/// eight) and one for previews; or `fixed` when asked.
fn voices_for(json: &str, fixed: usize) -> usize {
    if fixed > 0 {
        return fixed;
    }
    PatchInfo::parse(json).map_or(VOICE_LIMIT, |i| i.daw_voices.min(VOICE_LIMIT)) + 1
}

fn build(json: &str, voices: usize, empty: bool) -> Result<(Built, Phases), String> {
    let (mut engine, new, init) = with_deterministic(SEED, || {
        let t = Instant::now();
        let mut engine = if empty {
            AudioEngine::new_empty(RATE, 1, BLOCK)
        } else {
            AudioEngine::new_with_block_size(RATE, 1, BLOCK)
        };
        let new = ms(t.elapsed());
        let t = Instant::now();
        engine.init_with_patch_voices(json, voices)?;
        Ok::<_, String>((engine, new, ms(t.elapsed())))
    })?;

    // The rest of the bank's build: taps, the frame with its gain lanes and the
    // macros' starting values, and the warm-up (4 blocks gated at 440 Hz with
    // the gain lanes at 0, 3 blocks gated off).
    let t = Instant::now();
    engine.enable_voice_taps();
    let mut frame = AutomationFrame::with_dimensions(voices, MACROS, BLOCK);
    frame.enable_gain_lanes();
    let values = engine.macro_values();
    for voice in 0..voices {
        for (m, value) in values.iter().enumerate() {
            frame.set_macro_value(voice, m, *value);
        }
        frame.gain_lane_mut(voice).fill(0.0);
    }
    frame.frequencies_mut().fill(440.0);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    frame.gates_mut().fill(1.0);
    for _ in 0..4 {
        engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
    }
    frame.gates_mut().fill(0.0);
    for _ in 0..3 {
        engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
    }
    let warm = ms(t.elapsed());
    Ok((
        Built {
            engine,
            frame,
            voices,
        },
        Phases { new, init, warm },
    ))
}

/// Microseconds per block with `gated` voices playing (0: idle).
fn block_cost(built: &mut Built, gated: usize, blocks: usize) -> f64 {
    let gated = gated.min(built.voices);
    let frame = &mut built.frame;
    frame.gates_mut().fill(0.0);
    for voice in 0..built.voices {
        let on = if voice < gated { 1.0 } else { 0.0 };
        let start = voice * BLOCK;
        frame.gates_mut()[start..start + BLOCK].fill(on);
        // Each voice its own pitch: fifths folded into two octaves above A2.
        let semitones = (voice * 7) % 24;
        let hz = 110.0 * 2f32.powf(semitones as f32 / 12.0);
        frame.frequencies_mut()[start..start + BLOCK].fill(hz);
        frame.gain_lane_mut(voice).fill(0.5);
    }
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    // Settle: the attack and the first blocks' one-off work are not the cost.
    let settle = if gated > 0 { 150 } else { 600 };
    for _ in 0..settle {
        built
            .engine
            .process_with_frame(&built.frame, 1.0, &mut l, &mut r);
    }
    let t = Instant::now();
    for _ in 0..blocks {
        built
            .engine
            .process_with_frame(&built.frame, 1.0, &mut l, &mut r);
    }
    t.elapsed().as_secs_f64() * 1e6 / blocks as f64
}

// ------------------------------------------------------------ per-patch table

struct Row {
    name: String,
    json_kb: f64,
    voices: usize,
    /// `new_with_block_size`, as the task specified.
    phases: Phases,
    /// `new_empty`.
    empty: Phases,
    /// What an engine holds when built (exact: the allocator's bytes).
    heap_mb: f64,
    /// The most the heap grew by while one engine was built, both ways.
    peak_mb: f64,
    peak_empty_mb: f64,
    gated_us: f64,
    idle_us: f64,
}

/// Builds `runs` engines of `source` with the constructor asked for and holds
/// them: their phases, the bytes each holds, and the peak of one build.
fn build_runs(
    source: &Source,
    voices: usize,
    empty: bool,
    runs: usize,
) -> Result<(Vec<Built>, Vec<Phases>, f64, f64), String> {
    // The peak of the first build, from a clean slate.
    let before = live();
    reset_peak();
    let (first, p) = build(&source.json, voices, empty)?;
    let peak_mb = mb(peak().saturating_sub(before) as f64);
    let mut held = vec![first];
    let mut phases = vec![p];
    // Hold every engine of the runs: what they add to the heap, per engine, is
    // what one holds (a freed engine's memory would hide in the allocator).
    for _ in 1..runs {
        let (built, p) = build(&source.json, voices, empty)?;
        held.push(built);
        phases.push(p);
    }
    let heap_mb = mb(live().saturating_sub(before) as f64 / runs as f64);
    Ok((held, phases, heap_mb, peak_mb))
}

fn measure_patch(source: &Source, options: &Options) -> Result<Row, String> {
    let voices = voices_for(&source.json, options.voices);
    let med = |phases: &[Phases], f: fn(&Phases) -> f64| median(phases.iter().map(f).collect());
    let summary = |phases: &[Phases]| Phases {
        new: med(phases, |p| p.new),
        init: med(phases, |p| p.init),
        warm: med(phases, |p| p.warm),
    };

    let (mut held, phases, heap_mb, peak_mb) = build_runs(source, voices, false, options.runs)?;
    let gated = block_cost(&mut held[0], VOICE_LIMIT, 200);
    let idle = block_cost(&mut held[0], 0, 200);
    drop(held);
    let (held, empty_phases, _, peak_empty_mb) = build_runs(source, voices, true, options.runs)?;
    drop(held);

    Ok(Row {
        name: source.name.clone(),
        json_kb: source.json.len() as f64 / 1024.0,
        voices,
        phases: summary(&phases),
        empty: summary(&empty_phases),
        heap_mb,
        peak_mb,
        peak_empty_mb,
        gated_us: gated,
        idle_us: idle,
    })
}

fn print_rows(title: &str, sources: &[Source], options: &Options) -> Vec<Row> {
    println!("\n### {title}\n");
    println!(
        "| patch | json KB | voices | new ms | init ms | warm ms | build ms | build ms, new_empty | heap MB | build peak MB | peak MB, new_empty | 8 gated us/block | idle us/block |"
    );
    println!("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let mut rows = Vec::new();
    for source in sources {
        match measure_patch(source, options) {
            Ok(row) => {
                println!(
                    "| {} | {:.0} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.2} | {:.2} | {:.2} | {:.0} | {:.0} |",
                    row.name,
                    row.json_kb,
                    row.voices,
                    row.phases.new,
                    row.phases.init,
                    row.phases.warm,
                    row.phases.total(),
                    row.empty.total(),
                    row.heap_mb,
                    row.peak_mb,
                    row.peak_empty_mb,
                    row.gated_us,
                    row.idle_us,
                );
                rows.push(row);
            }
            Err(e) => println!("| {} | | | | | | FAILED: {} | | | | | | |", source.name, e),
        }
    }
    if !rows.is_empty() {
        let sum = |f: fn(&Row) -> f64| rows.iter().map(f).sum::<f64>();
        println!(
            "| **sum of {}** | {:.0} | | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | | | {:.0} | {:.0} |",
            rows.len(),
            sum(|r| r.json_kb),
            sum(|r| r.phases.new),
            sum(|r| r.phases.init),
            sum(|r| r.phases.warm),
            sum(|r| r.phases.total()),
            sum(|r| r.empty.total()),
            sum(|r| r.heap_mb),
            sum(|r| r.gated_us),
            sum(|r| r.idle_us),
        );
        let budget_us = BLOCK as f64 / RATE as f64 * 1e6;
        println!(
            "\n(a block is {budget_us:.0} us of audio; `8 gated` is one engine with eight voices sounding, `idle` one with none; the sums are the cost if every one of these sounded or idled at once. RSS of a patch is not shown: the allocator reuses what an earlier patch freed, so only a process that builds nothing else, as in the groups below, has an honest RSS. `heap MB` of a patch that shares a wavetable or sample with an earlier row is understated: the engine's wavetable cache already holds it, and only the first of them pays; the groups below count it once)"
        );
    }
    rows
}

// ---------------------------------------------------------- group (own process)

/// The patches of one group, with the voices to build for each.
fn group_sources(
    spec: &str,
    starter: &[Source],
    library: &[Source],
    songs: &[SongSources],
) -> Option<Vec<Source>> {
    Some(match spec {
        "starter" => starter.to_vec(),
        "library" => library.to_vec(),
        "starter+library" => starter.iter().chain(library).cloned().collect(),
        _ => {
            let rest = spec.strip_prefix("song:")?;
            let (index, which) = rest.split_once(':')?;
            let song = songs.get(index.parse::<usize>().ok()?)?;
            song.slots
                .iter()
                .filter(|(_, used, _)| which == "all" || *used)
                .map(|(_, _, source)| source.clone())
                .collect()
        }
    })
}

/// Builds the whole group in this process and prints one `RESULT` line.
fn run_group(sources: &[Source], options: &Options) {
    // A throwaway build first: the process's one-off costs (the FFT planner,
    // the first big allocations) belong to no group.
    if let Some(first) = sources.first() {
        let voices = voices_for(&first.json, options.voices);
        let _ = build(&first.json, voices, options.empty);
    }
    let rss_before = rss();
    let heap_before = live();
    reset_peak();
    reset_hwm();
    let mut times = Vec::new();
    let mut failed = 0;
    let mut held = Vec::new();
    for round in 0..3 {
        let t = Instant::now();
        let mut built = Vec::new();
        let mut errors = 0;
        for source in sources {
            let voices = voices_for(&source.json, options.voices);
            match build(&source.json, voices, options.empty) {
                Ok((b, _)) => built.push(b),
                Err(_) => errors += 1,
            }
        }
        times.push(ms(t.elapsed()));
        if round == 0 {
            // Only the first round's engines stay alive for the memory numbers.
            failed = errors;
            held = built;
            if let (Some((r0, _)), Some((r1, hwm))) = (rss_before, rss()) {
                println!(
                    "RESULT {}",
                    json!({
                        "rss_mb": mb(r1.saturating_sub(r0) as f64),
                        "peak_rss_mb": mb(hwm.saturating_sub(r0) as f64),
                    })
                );
            }
            println!(
                "RESULT {}",
                json!({
                    "heap_mb": mb(live().saturating_sub(heap_before) as f64),
                    "peak_heap_mb": mb(peak().saturating_sub(heap_before) as f64),
                })
            );
        }
    }
    println!(
        "RESULT {}",
        json!({"engines": held.len(), "failed": failed, "times_ms": times})
    );
}

/// Runs a group in a child process and returns the merged `RESULT` fields.
fn spawn_group(spec: &str, voices: &str, empty: bool, options: &Options) -> Option<Value> {
    let exe = std::env::current_exe().ok()?;
    // The child takes the same inputs; it builds one group.
    let mut args: Vec<String> = Vec::new();
    let mut it = options.args.iter();
    while let Some(arg) = it.next() {
        if matches!(arg.as_str(), "--voices" | "--only") {
            it.next();
        } else if arg == "--empty" {
        } else {
            args.push(arg.clone());
        }
    }
    args.extend([
        "--voices".into(),
        voices.into(),
        "--only".into(),
        spec.into(),
    ]);
    if empty {
        args.push("--empty".into());
    }
    let output = std::process::Command::new(exe).args(&args).output().ok()?;
    if !output.status.success() {
        eprintln!(
            "(group {spec} failed: {})",
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap_or("")
        );
        return None;
    }
    let mut merged = serde_json::Map::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(rest) = line.strip_prefix("RESULT ") {
            if let Ok(Value::Object(map)) = serde_json::from_str(rest) {
                merged.extend(map);
            }
        }
    }
    Some(Value::Object(merged))
}

fn print_group(label: &str, patches: usize, result: Option<Value>) {
    let Some(r) = result else {
        println!("| {label} | {patches} | failed |");
        return;
    };
    let num = |key: &str| r[key].as_f64();
    let times: Vec<f64> = r["times_ms"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    println!(
        "| {label} | {} | {:.0} | {} | {} | {:.1} | {:.1} |",
        r["engines"].as_u64().unwrap_or(0),
        median(times),
        num("rss_mb").map_or("n/a".into(), |v| format!("{v:.1}")),
        num("peak_rss_mb").map_or("n/a".into(), |v| format!("{v:.1}")),
        num("heap_mb").unwrap_or(0.0),
        num("peak_heap_mb").unwrap_or(0.0),
    );
}

fn group_header(title: &str) {
    println!("\n### {title}\n");
    println!("| group | engines | build ms (median of 3) | RSS MB | peak RSS MB | heap MB | peak heap MB |");
    println!("|---|---:|---:|---:|---:|---:|---:|");
}

// ----------------------------------------------------------- the default stack

/// What `new_with_block_size` builds that `init_with_patch_voices` replaces: the
/// default effect stack, as the difference to `new_empty`.
fn default_stack_cost() {
    println!("\n### The default effect stack that `new_with_block_size` builds and `init_with_patch_voices` discards\n");
    let measure = |empty: bool| {
        let (mut times, mut bytes) = (Vec::new(), Vec::new());
        for _ in 0..40 {
            let before = live();
            let t = Instant::now();
            let engine = with_deterministic(SEED, || {
                if empty {
                    AudioEngine::new_empty(RATE, 1, BLOCK)
                } else {
                    AudioEngine::new_with_block_size(RATE, 1, BLOCK)
                }
            });
            times.push(ms(t.elapsed()));
            bytes.push(live().saturating_sub(before) as f64);
            drop(engine);
        }
        (median(times), mb(median(bytes)))
    };
    let (full_ms, full_mb) = measure(false);
    let (empty_ms, empty_mb) = measure(true);
    println!("| constructor | median ms | MB held |");
    println!("|---|---:|---:|");
    println!("| `new_with_block_size(48000, 1, 128)` | {full_ms:.2} | {full_mb:.2} |");
    println!("| `new_empty(48000, 1, 128)` | {empty_ms:.2} | {empty_mb:.2} |");
    println!(
        "\nThe default stack is {:.2} ms and {:.2} MB per engine, built and then dropped by `init_with_patch_voices` (which builds the patch's own chain). The rule for adding `new_empty`: more than 5 ms or 2 MB.",
        full_ms - empty_ms,
        full_mb - empty_mb
    );
}

// ------------------------------------------------------------------------ main

fn main() {
    let options = parse_args();
    let starter = load_starter(&options);
    let library = load_library(&options);
    let songs = load_songs(&options);

    if let Some(spec) = options.only.clone() {
        let Some(sources) = group_sources(&spec, &starter, &library, &songs) else {
            panic!("no group {spec}");
        };
        run_group(&sources, &options);
        return;
    }

    println!("# native_cost");
    println!(
        "\n{} patches in the starter bank, {} in the library's factory bank, {} songs. {} build runs per patch (medians), {} voices per engine ({}), {}.",
        starter.len(),
        library.len(),
        songs.len(),
        options.runs,
        if options.voices == 0 {
            "own + 1".to_string()
        } else {
            options.voices.to_string()
        },
        if options.voices == 0 {
            "as the bank builds them"
        } else {
            "fixed"
        },
        if cfg!(debug_assertions) {
            "DEBUG BUILD: use --release for real numbers"
        } else {
            "release build"
        },
    );

    // Per patch.
    print_rows("Starter bank, per patch", &starter, &options);
    print_rows("Library factory bank, per patch", &library, &options);
    if !songs.is_empty() {
        let mut seen = std::collections::HashSet::new();
        let mut unique = Vec::new();
        let mut total = 0;
        for song in &songs {
            for source in &song.patches {
                total += 1;
                let mut hasher = DefaultHasher::new();
                source.json.hash(&mut hasher);
                if seen.insert(hasher.finish()) {
                    unique.push(source.clone());
                }
            }
        }
        print_rows(
            &format!(
                "Patches of the DAW songs ({} `songPatches` entries, {} different)",
                total,
                unique.len()
            ),
            &unique,
            &options,
        );
    }

    // Whole groups, each in its own process.
    for (voices, empty, title) in [
        ("9", false, "Groups built together: 9 voices each, `new_with_block_size` (the task's figure)"),
        ("9", true, "Groups built together: 9 voices each, `new_empty`"),
        ("0", false, "Groups built together: each patch's own voices + 1, `new_with_block_size`"),
        ("0", true, "Groups built together: each patch's own voices + 1, `new_empty` (what the bank builds)"),
    ] {
        group_header(title);
        for spec in ["starter", "library", "starter+library"] {
            let n = group_sources(spec, &starter, &library, &songs).map_or(0, |s| s.len());
            print_group(spec, n, spawn_group(spec, voices, empty, &options));
        }
    }
    if !songs.is_empty() {
        group_header(
            "Songs: the slots the cells use, and every slot that holds a patch (own voices + 1, `new_empty`)",
        );
        for (index, song) in songs.iter().enumerate() {
            for which in ["used", "all"] {
                let spec = format!("song:{index}:{which}");
                let n = group_sources(&spec, &starter, &library, &songs).map_or(0, |s| s.len());
                if n == 0 {
                    continue;
                }
                print_group(
                    &format!("{} ({which})", song.file),
                    n,
                    spawn_group(&spec, "0", true, &options),
                );
            }
        }
    }

    default_stack_cost();
}
