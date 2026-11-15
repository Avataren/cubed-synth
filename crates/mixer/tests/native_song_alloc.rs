//! A native song's audio path allocates nothing and frees nothing once the song is built: the
//! blocks (the sequencer running ahead of the audio, the bank's lanes and engines, the position log,
//! the levels), the transport, live edits, previews, patch parameters, mute and solo, the end of a
//! song and its tails, and the reads of the status and levels, all driven the way the mixer's audio
//! thread drives them (`Source::render`, `Source::event` with commands decoded from the wire). A
//! counting global allocator in a test binary of its own counts every allocation, reallocation and
//! free of the thread under test. That the path takes no lock is by construction (the player is plain
//! data owned by the audio thread: no `Mutex`, channel or wait in `native.rs`, `native_bank.rs` or
//! `native_lane.rs`), which no test can see.

#![cfg(feature = "songs")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;

use cubed_dsp::live::ParamEdit;
use cubed_mixer::songs::{open_native, SongOptions};
use cubed_mixer::{wire, Command, SongCell, SongControl, SongLoop, Source, SourceEvent, VoiceId};
use cubed_tracker::native::{
    pack, read_cmod, LiveCell, NativeEntry, NativePattern, NativeSong, Number,
};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static FREES: Cell<u64> = const { Cell::new(0) };
}

/// Counts the allocations (and reallocations) and the frees of the thread that switched counting on.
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

/// What the allocator was asked for while a closure ran: allocations, then frees.
fn calls_in<R>(f: impl FnOnce() -> R) -> (R, (u64, u64)) {
    ALLOCATIONS.with(|n| n.set(0));
    FREES.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let result = f();
    COUNTING.with(|c| c.set(false));
    (result, (ALLOCATIONS.with(Cell::get), FREES.with(Cell::get)))
}

const RATE: f32 = 48_000.0;
const VOICE: VoiceId = VoiceId(3);

/// The patches of the song: SawBass1 (mono) and E. Piano 1 (8 voices) from a fixture song, and
/// three of the DAW's wavetable patches (a wavetable voice allocates on its first note when the
/// engine is cold: the bank's warm-up must have done it).
fn patches() -> Vec<Arc<str>> {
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
}

/// A busy song: 8 tracks, 64 rows, 255 bpm at speed 3 (a row every 19.6 ms), two patterns, every
/// instrument on some track, a note on every other row with an effect (vibrato, arpeggio, slides,
/// tone portamento, a macro, a volume slide) on the rows between.
fn busy_song() -> NativeSong {
    let mut song = NativeSong::empty();
    let patches = patches();
    let instruments = patches.len();
    for (i, patch) in patches.into_iter().enumerate() {
        let id = format!("p{i}");
        song.patches.push((id.clone(), patch));
        song.slots[i].patch_id = Some(id);
    }
    song.bpm = Number::from(255);
    song.initial_speed = 3;
    let notes = ["C-3", "E-3", "G-3", "A#3", "D-3", "F#3", "B-2", "C-4"];
    let effects = ["4A8", "7A8", "047", "1F0", "2F0", "A0F", "3F0", "M80"];
    let mut patterns = Vec::new();
    for (n, rows) in [64u32, 32].into_iter().enumerate() {
        let mut pattern = NativePattern::new(format!("pattern-{}", n + 1), "P", rows, 8);
        for (t, track) in pattern.tracks.iter_mut().enumerate() {
            for row in 0..rows {
                let mut entry = NativeEntry::new(row);
                if row % 2 == (t as u32) % 2 {
                    entry.note = Some(notes[(row as usize / 2 + t) % notes.len()].to_string());
                    entry.instrument = Some(format!("{:02}", 1 + t % instruments));
                    entry.volume = Some("A0".to_string());
                } else {
                    entry.macro_ = Some(effects[(t + row as usize) % effects.len()].to_string());
                }
                track.entries.push(entry);
            }
        }
        patterns.push(pattern);
    }
    song.sequence = patterns.iter().map(|p| p.id.clone()).collect();
    song.current_pattern_id = song.sequence.first().cloned();
    song.patterns = patterns.into_iter().map(Arc::new).collect();
    song
}

fn encoded(control: SongControl) -> Vec<u8> {
    let mut bytes = Vec::new();
    assert!(wire::encode(
        &Command::SourceEvent {
            voice: VOICE,
            event: SourceEvent::Song(control),
        },
        &mut bytes,
    ));
    bytes
}

fn cell(note: u8, instrument: u8, effect: u8, param: u8) -> SongControl {
    let packed = pack(&LiveCell {
        note,
        instrument,
        volume: Some(0x90),
        effect,
        param,
        effect2: b'4',
        param2: 0x37,
    });
    SongControl::SetCell(SongCell {
        pattern: 0,
        row: 40,
        channel: 5,
        note: packed.note,
        period: packed.period,
        instrument: packed.instrument,
        volume: packed.volume,
        effect: packed.effect,
        param: packed.param,
    })
}

/// A cycle of controls, as an editor sends them: encoded here (allocating), decoded and applied in
/// the counted window (the wire decodes without allocating).
fn controls() -> Vec<Vec<u8>> {
    [
        SongControl::Scopes(true),
        SongControl::Seek { order: 1, row: 8 },
        SongControl::Play,
        cell(64, 2, b'M', 0x20),
        cell(255, 0, 0, 0),
        SongControl::PreviewOn {
            instrument: 3,
            note: 60,
            velocity: 0.8,
            duration: 9_600,
        },
        SongControl::SetPatchParam {
            instrument: 2,
            edit: ParamEdit::gain(0.6),
        },
        SongControl::SetPatchParam {
            instrument: 1,
            edit: ParamEdit::macro_value(1, 0.4),
        },
        SongControl::SetPatchParam {
            instrument: 5,
            edit: ParamEdit::new(77, 3, 0.5),
        },
        SongControl::Timing {
            tempo: 200,
            speed: 4,
        },
        SongControl::Loop(SongLoop::Range {
            order: 0,
            row0: 8,
            row1: 24,
        }),
        SongControl::MuteMask(0b0110),
        SongControl::SoloMask(0b0100),
        SongControl::Seek { order: 0, row: 12 },
        SongControl::Loop(SongLoop::None),
        SongControl::SoloMask(0),
        SongControl::MuteMask(0),
        SongControl::PreviewOn {
            instrument: 4,
            note: 72,
            velocity: 1.0,
            duration: 0,
        },
        SongControl::PreviewOff,
        SongControl::Mute {
            channel: 3,
            on: true,
        },
        SongControl::Looped(false),
        SongControl::Looped(true),
        SongControl::Stop,
        SongControl::Seek { order: 0, row: 0 },
        SongControl::Play,
    ]
    .into_iter()
    .map(encoded)
    .collect()
}

fn apply(source: &mut dyn Source, bytes: &[u8]) {
    for command in wire::decode(bytes) {
        if let Command::SourceEvent { event, .. } = command.unwrap() {
            source.event(event);
        }
    }
}

#[test]
fn a_playing_song_is_driven_without_a_single_allocation_or_free() {
    let song = busy_song();
    let mut source = open_native(song, RATE, SongOptions::default(), true).unwrap();
    let reader = source.song_reader().unwrap();
    let controls = controls();
    let play = encoded(SongControl::Play);
    let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
    let mut levels = [0.0f32; 40];
    // The loudest each of the 8 channels' scopes showed (read every block, `Scopes(true)` is the
    // first control of the cycle).
    let mut scope_peaks = [0.0f32; 8];
    // From the very first block: the engines' lazy paths were taken when the song was built.
    let ((blocks, peak), calls) = calls_in(|| {
        apply(source.as_mut(), &play);
        let mut peak = 0.0f32;
        let blocks = 3_000;
        for block in 0..blocks {
            if block % 40 == 0 {
                apply(source.as_mut(), &controls[(block / 40) % controls.len()]);
            }
            assert!(source.render(&mut left, &mut right));
            let status = reader.status();
            reader.levels(&mut levels);
            let mut scope = [0.0f32; 64];
            for (channel, loudest) in scope_peaks.iter_mut().enumerate() {
                let got = reader.scope(channel, &mut scope);
                *loudest = scope[..got].iter().fold(*loudest, |m, s| m.max(s.abs()));
            }
            assert!(status.frames > 0);
            peak = left.iter().chain(&right).fold(peak, |m, s| m.max(s.abs()));
        }
        (blocks, peak)
    });
    assert_eq!(blocks, 3_000);
    assert!(peak > 0.05, "the song sounded: {peak}");
    // The scopes were on the whole time, and every track (all 8 play notes) showed its sound.
    assert!(
        scope_peaks.iter().all(|&p| p > 0.01 && p.is_finite()),
        "channel scopes: {scope_peaks:?}"
    );
    assert_eq!(calls, (0, 0), "allocations and frees over {blocks} blocks");
}

#[test]
fn chunks_of_any_size_and_a_song_that_ends_allocate_nothing_either() {
    // A short song that is not looped, opened to play at once: it ends after its tails ring out
    // (`render` says so by returning false), and every chunk size from 1 to 256 frames works.
    let mut song = busy_song();
    song.patterns.truncate(2);
    let mut short = NativePattern::new("pattern-s", "S", 8, 8);
    for t in 0..8 {
        let mut entry = NativeEntry::new(0);
        entry.note = Some("C-4".to_string());
        entry.instrument = Some(format!("{:02}", 1 + t % 5));
        short.tracks[t].entries.push(entry);
    }
    song.patterns = vec![Arc::new(short)];
    song.sequence = vec!["pattern-s".to_string()];
    song.current_pattern_id = Some("pattern-s".to_string());
    let options = SongOptions {
        looped: false,
        ..SongOptions::default()
    };
    let mut source = open_native(song, RATE, options, false).unwrap();
    let mut buffer = ([0.0f32; 256], [0.0f32; 256]);
    let ((frames, ended), calls) = calls_in(|| {
        let mut frames = 0usize;
        let mut size = 1;
        loop {
            let (l, r) = (&mut buffer.0[..size], &mut buffer.1[..size]);
            let more = source.render(l, r);
            frames += size;
            size = size % 256 + 1;
            if !more || frames > 20 * RATE as usize {
                return (frames, !more);
            }
        }
    });
    assert!(ended, "the song ended after {frames} frames");
    assert!(
        frames > (0.2 * RATE) as usize && frames < 12 * RATE as usize,
        "{frames}"
    );
    assert_eq!(calls, (0, 0));
}
