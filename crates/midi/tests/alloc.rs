//! What runs on the audio thread allocates nothing: playing, seeking, looping
//! and everything the channels do, live input included. The test asserts zero
//! in a thread's count, and checks first that the count works.
//!
//! The same allocator holds the parser to its promise that a hostile file
//! costs memory in proportion to its size.

mod common;
use common::*;
use cubed_midi::{
    Event, KeyEvent, LoopRegion, Message, MidiFile, Parsed, Receiver, Sequence, Sequencer,
    StreamParser,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    /// Bytes held now, and the most there have been.
    static HELD: Cell<isize> = const { Cell::new(0) };
    static PEAK: Cell<isize> = const { Cell::new(0) };
}

/// Counts what the thread that switched counting on allocates.
struct Counting;

fn count(bytes: isize) {
    if COUNTING.with(Cell::get) {
        if bytes > 0 {
            ALLOCATIONS.with(|n| n.set(n.get() + 1));
        }
        HELD.with(|held| {
            held.set(held.get() + bytes);
            PEAK.with(|peak| peak.set(peak.get().max(held.get())));
        });
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // Both are held while the bytes are copied.
        count(new_size as isize);
        count(-(layout.size() as isize));
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The allocations `f` makes, and the most bytes it holds at once.
fn allocations_in<R>(f: impl FnOnce() -> R) -> (R, u64, usize) {
    ALLOCATIONS.with(|n| n.set(0));
    HELD.with(|n| n.set(0));
    PEAK.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let result = f();
    COUNTING.with(|c| c.set(false));
    (
        result,
        ALLOCATIONS.with(Cell::get),
        PEAK.with(Cell::get) as usize,
    )
}

#[test]
fn playing_seeking_and_looping_allocate_nothing() {
    let sequence = Arc::new(Sequence::new(&random_song(1, 6, 600)));
    let end = sequence.end();
    let (mut sequencer, made, _) = allocations_in(|| Sequencer::new(sequence.clone(), 48_000.0));
    assert_eq!(made, 0, "a sequencer needs nothing of its own");
    assert!(allocations_in(|| vec![1u8]).1 > 0, "the count works");

    let mut receiver = Receiver::new();
    let mut random = Random(4);
    let (mut events, mut jumps, mut key_events) = (0, 0, 0);
    let ((), count, _) = allocations_in(|| {
        sequencer.play();
        for block in 0..20_000 {
            match block % 500 {
                50 => sequencer.seek_tick(random.below(end as usize) as u64),
                100 => sequencer.seek_seconds(random.below(20) as f64),
                150 => sequencer.set_looped(true),
                200 => {
                    let start = random.below(end as usize) as u64;
                    let end = start + 2000;
                    sequencer.set_loop(Some(LoopRegion { start, end }));
                    sequencer.seek_tick(start);
                }
                250 => sequencer.set_tempo_scale(0.5 + random.below(30) as f64 / 10.0),
                300 => sequencer.set_mute(3, true),
                350 => sequencer.set_solo(4, true),
                400 => sequencer.set_masks(0, 0),
                450 => sequencer.stop(),
                460 => sequencer.play(),
                _ => {}
            }
            sequencer.advance(128, |_, event| {
                events += 1;
                jumps += matches!(event, Event::Jump { cut: false, .. }) as usize;
                receiver.event(event, |_| key_events += 1);
            });
            let position = sequencer.position();
            assert!(position.tick <= end);
            for channel in 0..16 {
                let sum = receiver.channels.gain(channel) + receiver.channels.pitch(channel);
                assert!(sum.is_finite());
            }
        }
    });
    assert!(events > 5000 && key_events > 5000 && jumps > 5);
    assert_eq!(count, 0, "{count} allocations on the audio path");
}

#[test]
fn live_input_allocates_nothing() {
    let mut parser = StreamParser::new();
    let mut receiver = Receiver::new();
    let mut random = Random(8);
    let mut messages = 0;
    let ((), count, _) = allocations_in(|| {
        for _ in 0..300_000 {
            // Mostly data, as on a cable; the statuses of notes and controllers
            // more often than others.
            let byte = match random.below(8) {
                0 => 0x80 + random.below(128) as u8,
                1 => 0x90 + random.below(3) as u8,
                2 => 0xB0 + random.below(3) as u8,
                _ => random.below(128) as u8,
            };
            match parser.push(byte) {
                Some(Parsed::Message(message)) => {
                    messages += 1;
                    receiver.message(message, |_| {});
                    let _ = Message::decode(&message.encode());
                }
                Some(Parsed::SysEx(data)) => receiver.sysex(data, |event: KeyEvent| {
                    std::hint::black_box(event);
                }),
                None => {}
            }
        }
    });
    assert!(messages > 50_000);
    assert_eq!(count, 0);
}

#[test]
fn a_hostile_file_costs_memory_in_proportion_to_its_size() {
    let size = 200_000;
    let track = |events: &[u8]| {
        let events: Vec<u8> = events.iter().copied().cycle().take(size).collect();
        smf(1, 96, &[&events])
    };
    let mut claims = header(1, 0xFFFF, 96);
    for _ in 0..size / 12 {
        // Tracks that claim four gigabytes, with an event that claims 256 MB.
        claims.extend(chunk_claiming(b"MTrk", u32::MAX, &[0, 0xFF, 1, 0xFF]));
    }
    let mut empty_tracks = header(1, 0xFFFF, 96);
    for _ in 0..size / 8 {
        empty_tracks.extend(chunk(b"MTrk", &[]));
    }
    let files = [
        ("claims", claims),
        ("empty tracks", empty_tracks),
        // Two bytes an event: a program change on the running status.
        ("smallest events", track(&[0, 0xC0, 1, 0, 1, 0, 1, 0, 1])),
        ("notes", track(&[0, 0x90, 1, 1, 0, 1, 1])),
        ("empty texts", track(&[0, 0xFF, 1, 0])),
        ("empty exclusives", track(&[0, 0xF0, 0])),
        ("exclusives of one", track(&[0, 0xF0, 1, 1])),
        ("tempos", track(&[1, 0xFF, 0x51, 3, 1, 2, 3])),
        ("meters", track(&[1, 0xFF, 0x58, 2, 1, 0])),
        ("far apart", track(&[0xFF, 0xFF, 0xFF, 0x7F, 0xC0, 1])),
    ];
    for (name, bytes) in files {
        let (file, _, peak) = allocations_in(|| MidiFile::parse(&bytes));
        let file = file.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(
            peak <= 70 * bytes.len(),
            "{name}: {peak} bytes to parse {}",
            bytes.len()
        );
        let (sequence, _, peak) = allocations_in(|| Sequence::new(&file));
        assert!(
            peak <= 100 * bytes.len() + 100_000,
            "{name}: {peak} bytes to merge {}",
            bytes.len()
        );
        assert!(sequence.events().len() <= bytes.len());
    }
}
