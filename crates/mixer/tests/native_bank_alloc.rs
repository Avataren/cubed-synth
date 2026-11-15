//! The voice bank's audio path allocates nothing and frees nothing once it is
//! built: commands, notes, steals, ramps, macros, edits, the transport, previews,
//! mute masks, sleeping engines waking up, and the blocks themselves. (A counting
//! global allocator, its own test binary, counts every allocation, reallocation
//! and free of the thread under test.) That the audio path takes no lock is by
//! construction, not something this test can see: the bank is plain data owned by
//! the audio thread (no `Mutex`, channel or wait anywhere in `native_bank.rs` or
//! `native_lane.rs`).

#![cfg(feature = "songs")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;

use cubed_dsp::live::ParamEdit;
use cubed_mixer::songs::{slots_to_build, BankSink, BankSlot, NativeBuild, VoiceBank};
use cubed_tracker::native::{
    read_cmod, InterpKind, MacroGlide, NativeCommand, NativeCtx, NativePlayer, NativeProgram,
    PitchEnd, VolumeEnd,
};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static FREES: Cell<u64> = const { Cell::new(0) };
}

/// Counts the allocations (and reallocations) and the frees of the thread that
/// switched counting on.
struct Counting;

fn count_one() {
    if COUNTING.with(Cell::get) {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
    }
}

fn count_free() {
    if COUNTING.with(Cell::get) {
        FREES.with(|n| n.set(n.get() + 1));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_one();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_one();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_free();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// What the allocator was asked for while a closure ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Calls {
    allocations: u64,
    frees: u64,
}

const NONE: Calls = Calls {
    allocations: 0,
    frees: 0,
};

fn calls_in<R>(f: impl FnOnce() -> R) -> (R, Calls) {
    ALLOCATIONS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let result = f();
    COUNTING.with(|c| c.set(false));
    (
        result,
        Calls {
            allocations: ALLOCATIONS.with(Cell::get),
            frees: FREES.with(Cell::get),
        },
    )
}

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

/// SawBass1 (mono), E. Piano 1 (8 voices) from a fixture song, and two wavetable
/// patches (Flutey, Organ1: the engine allocates on a wavetable voice's first note).
fn slots() -> Vec<BankSlot> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let song = read_cmod(
        &std::fs::read(
            dir.join("tracker")
                .join("tests")
                .join("fixtures")
                .join("native")
                .join("n32_polyphony.cmod"),
        )
        .unwrap(),
    )
    .unwrap();
    let mut patches: Vec<Arc<str>> = song.patches.iter().map(|(_, p)| p.clone()).collect();
    let bank: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            dir.join("dsp")
                .join("tests")
                .join("fixtures")
                .join("daw_patches.json"),
        )
        .unwrap(),
    )
    .unwrap();
    for p in bank["patches"].as_array().unwrap() {
        let name = p["metadata"]["name"].as_str().unwrap();
        if name == "Flutey" || name == "Organ1" || name == "Pad 1" {
            patches.push(Arc::from(p.to_string()));
        }
    }
    patches
        .into_iter()
        .enumerate()
        .map(|(i, patch)| BankSlot {
            slot: i as u8 + 1,
            patch,
            volume: 1.0,
        })
        .collect()
}

fn ctx(slot: u8, track: usize, t: f64) -> NativeCtx {
    NativeCtx {
        time: t,
        order: 0,
        pattern: 0,
        row: 0,
        track,
        instrument: slot,
        tick_seconds: 0.02,
    }
}

/// A small deterministic generator for what the song does.
struct Dice(u64);
impl Dice {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

#[test]
fn the_counter_counts() {
    let (v, calls) = calls_in(|| vec![1u8; 100]);
    assert_eq!(v.len(), 100);
    assert!(calls.allocations >= 1 && calls.frees == 0, "{calls:?}");
    // A free of memory that was allocated before counting began is counted too.
    let (_, calls) = calls_in(|| drop(v));
    assert_eq!(
        calls,
        Calls {
            allocations: 0,
            frees: 1
        }
    );
    let (_, calls) = calls_in(|| 1 + 1);
    assert_eq!(calls, NONE);
}

#[test]
fn the_audio_path_allocates_nothing_after_the_build() {
    let slots = slots();
    let instruments = slots.len() as u64;
    let mut bank = VoiceBank::build(&slots, RATE, &NativeBuild::default()).unwrap();
    bank.set_capture(true);
    let lead = bank.lead_frames();
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let mut head = 0u64;
    let mut notes = 0;
    // The loudest sample each of the 8 tracks' scopes held over the run.
    let mut scope_peaks = [0.0f32; 8];
    let (_, calls) = calls_in(|| {
        for block in 0..1500u64 {
            // A few commands a block, all of the kinds there are, a little ahead.
            for _ in 0..dice.next(4) {
                let slot = 1 + dice.next(instruments) as u8;
                let track = dice.next(8) as usize;
                let t = (head + lead + dice.next(BLOCK as u64)) as f64 / RATE as f64;
                let c = ctx(slot, track, t);
                let until = t + 0.05 + dice.next(40) as f64 / 100.0;
                let command = match dice.next(11) {
                    0..=2 => NativeCommand::NoteOn {
                        midi: 60.0,
                        velocity: 20 + dice.next(107) as u8,
                        frequency: 55.0 * (1.0 + dice.next(40) as f64 / 3.0),
                        pan: None,
                        offset: None,
                    },
                    3 => NativeCommand::NoteOff { midi: None },
                    4 => NativeCommand::Retrigger {
                        midi: 60.0,
                        velocity: dice.next(255) as u8,
                        frequency: 200.0 + dice.next(300) as f64,
                    },
                    5 => NativeCommand::Pitch {
                        frequency: 100.0 + dice.next(900) as f64,
                        source: None,
                        end: if dice.next(2) == 0 {
                            PitchEnd::Step
                        } else {
                            PitchEnd::Exponential { until }
                        },
                    },
                    6 => NativeCommand::Volume {
                        volume: dice.next(100) as f64 / 100.0,
                        end: match dice.next(3) {
                            0 => VolumeEnd::Step,
                            1 => VolumeEnd::FromPrevious,
                            _ => VolumeEnd::Linear { until },
                        },
                    },
                    7 => NativeCommand::Pan {
                        pan: dice.next(200) as f64 / 100.0 - 1.0,
                    },
                    8 => NativeCommand::Macro {
                        index: dice.next(4) as u8,
                        value: dice.next(100) as f64 / 100.0,
                        ramp: (dice.next(2) == 0).then_some(MacroGlide {
                            target: dice.next(100) as f64 / 100.0,
                            until,
                            kind: if dice.next(2) == 0 {
                                InterpKind::Linear
                            } else {
                                InterpKind::Exponential
                            },
                        }),
                    },
                    9 => NativeCommand::EnvelopePosition { tick: 3 },
                    _ => NativeCommand::NoteOn {
                        midi: 48.0,
                        velocity: 100,
                        frequency: 130.8,
                        pan: None,
                        offset: None,
                    },
                };
                bank.command(head, &c, &command);
                notes += 1;
            }
            match block % 97 {
                10 => bank.global_volume(head, (head + lead) as f64 / RATE as f64, 0.5),
                20 => bank.all_notes_off(head, (head + lead) as f64 / RATE as f64),
                30 => {
                    bank.preview_on(head, 1 + dice.next(instruments) as u8, 60, 0.7, 0);
                }
                35 => bank.preview_off(head),
                40 => bank.set_audible(dice.next(256) as u32),
                50 => {
                    let _ =
                        bank.edit_param(head, 2, ParamEdit::gain(dice.next(200) as f32 / 100.0));
                    let _ = bank.edit_param(head, 2, ParamEdit::macro_value(1, 0.25));
                    let _ = bank.edit_param(head, 2, ParamEdit::new(77, 3, 1.0));
                }
                60 => bank.restart(head),
                70 => bank.stop(head),
                _ => {}
            }
            bank.render_block(head, &mut l, &mut r);
            bank.for_each_capture(|_, s| {
                assert!(s.len() == BLOCK);
            });
            for (t, loudest) in scope_peaks.iter_mut().enumerate() {
                let scope = bank.track_scope(t);
                assert_eq!(scope.len(), BLOCK);
                *loudest = scope.iter().fold(*loudest, |m, x| m.max(x.abs()));
            }
            assert!(bank.track_peaks().iter().all(|p| p.is_finite()));
            let _ = (bank.preview_active(), bank.lane_overflows());
            head += BLOCK as u64;
            assert!(
                l.iter().chain(r.iter()).all(|s| s.is_finite()),
                "block {block}"
            );
        }
    });
    assert!(notes > 1000);
    assert!(
        scope_peaks.iter().all(|&p| p > 0.01 && p.is_finite()),
        "every track's scope carried sound: {scope_peaks:?}"
    );
    assert_eq!(calls, NONE, "{calls:?} in 1500 blocks of {notes} commands");
}

#[test]
fn a_sleeping_engine_wakes_without_allocating() {
    let slots = slots();
    let mut bank = VoiceBank::build(&slots, RATE, &NativeBuild::default()).unwrap();
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    // Long enough that the pad's tail is out and every engine sleeps.
    let mut head = 0u64;
    for _ in 0..(12 * RATE as usize / BLOCK) {
        bank.render_block(head, &mut l, &mut r);
        head += BLOCK as u64;
    }
    assert!(slots.iter().all(|s| !bank.is_awake(s.slot)));
    let (_, calls) = calls_in(|| {
        for (i, s) in slots.iter().enumerate() {
            bank.command(
                head,
                &ctx(s.slot, i, (head + 1_000) as f64 / RATE as f64),
                &NativeCommand::NoteOn {
                    midi: 60.0,
                    velocity: 100,
                    frequency: 261.6,
                    pan: None,
                    offset: None,
                },
            );
        }
        for _ in 0..100 {
            bank.render_block(head, &mut l, &mut r);
            head += BLOCK as u64;
        }
    });
    assert_eq!(calls, NONE);
    assert!(slots.iter().all(|s| bank.is_awake(s.slot)));
    assert!(l.iter().any(|&x| x != 0.0) || r.iter().any(|&x| x != 0.0));
}

/// The user's songs (`CUBED_DAW_CMODS=<directory>`): the sequencer and the bank
/// play eight seconds of each, driven the way the song player drives them, and
/// neither allocates a byte after the build (wavetable patches included).
#[test]
fn real_songs_play_without_allocating() {
    let Some(dir) = std::env::var_os("CUBED_DAW_CMODS") else {
        eprintln!("(CUBED_DAW_CMODS is not set: the real songs are skipped)");
        return;
    };
    let mut stack = vec![std::path::PathBuf::from(dir)];
    let mut files = Vec::new();
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|x| x.to_str()) == Some("cmod") {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut checked = 0;
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Ok(song) = read_cmod(&std::fs::read(&path).unwrap()) else {
            continue;
        };
        let build = NativeBuild::default();
        let program = NativeProgram::build(&song).unwrap();
        let slots = slots_to_build(&song, &program, &build);
        let mut bank = VoiceBank::build(&slots, RATE, &build).unwrap();
        let mut player = NativePlayer::new(program, RATE, build.player_options(true));
        player.play(0);
        let lead = bank.lead_frames();
        let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let blocks = 8 * RATE as u64 / BLOCK as u64;
        let (_, calls) = calls_in(|| {
            for b in 0..blocks {
                let head = b * BLOCK as u64;
                {
                    let mut sink = BankSink::new(&mut bank, head);
                    player.advance_to(head + BLOCK as u64 + lead, &mut sink);
                }
                bank.render_block(head, &mut l, &mut r);
            }
        });
        println!(
            "{name}: {} engines, {} allocations and {} frees in 8 s",
            slots.len(),
            calls.allocations,
            calls.frees
        );
        assert_eq!(calls, NONE, "{name}");
        checked += 1;
    }
    println!("{checked} songs");
}
