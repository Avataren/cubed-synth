//! Winds that join their notes allocate nothing and free nothing while they play: a song whose
//! lines were looked through as it was opened, and hands on the keys. A binary of its own, since
//! the allocator counts and the idea is switched on for all of it.

#![cfg(feature = "songs")]

#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use cubed_midi::{MidiFile, Sequence, Track};
use cubed_mixer::midi::{
    ideas_by_name, use_ideas, LiveSounds, MidiBank, MidiSongPlayer, MidiSynth, SynthOptions, BLOCK,
};
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;
use midi_songs::{off, on, program};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

/// Counts what the thread that switched counting on asks of the allocator.
struct Counting;

fn count() {
    if COUNTING.with(Cell::get) {
        CALLS.with(|n| n.set(n.get() + 1));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Allocations and frees while a closure ran.
fn calls_in(f: impl FnOnce()) -> u64 {
    CALLS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    f();
    COUNTING.with(|c| c.set(false));
    CALLS.with(Cell::get)
}

const RATE: f32 = 48_000.0;
/// A flute, a recorder, a clarinet, a saxophone, a trumpet, a trombone.
const WINDS: [u8; 6] = [73, 74, 71, 65, 56, 57];

fn bank() -> &'static MidiBank {
    use_ideas(ideas_by_name("lines").unwrap());
    MidiBank::general_midi()
}

#[test]
fn a_song_with_lines_allocates_nothing() {
    let mut track = Track::new();
    for (channel, wind) in WINDS.into_iter().enumerate() {
        let channel = channel as u8;
        track.add(0, program(channel, wind));
        for i in 0..32u64 {
            // Slurred, repeated, detached.
            let long = [130, 120, 60, 118][i as usize % 4];
            let key = 60 + (i * 5 % 7) as u8 - (i % 8 == 7) as u8;
            track.note(120 * i, long, channel, key, 60 + (i * 3) as u8 % 60);
        }
    }
    let sequence = Arc::new(Sequence::new(&MidiFile::single(480, track)));
    let options = SynthOptions::default();
    let mut player = MidiSongPlayer::new(sequence, bank(), RATE, &options).unwrap();
    player.control(SongControl::Play);
    let calls = calls_in(|| {
        for block in 0..3000 {
            if block % 700 == 650 {
                player.control(SongControl::Seek { order: 0, row: 5 });
                player.control(SongControl::Timing {
                    speed: 0,
                    tempo: 60 + (block / 20) as u8,
                });
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            player.render(&mut left, &mut right);
        }
    });
    assert_eq!(calls, 0);
}

#[test]
fn hands_that_play_a_line_allocate_nothing() {
    let sounds = LiveSounds::new().program(0, (0, 0), 73);
    let mut synth = MidiSynth::new(bank(), sounds.uses(), RATE, &SynthOptions::default()).unwrap();
    synth.message(0, program(0, 73));
    let mut most = 0;
    let calls = calls_in(|| {
        let mut before = 60;
        for note in 0..60u8 {
            let key = 60 + note * 5 % 9;
            synth.message(5, on(0, key, 80));
            for block in 0..40 {
                if block == 6 && before != key {
                    synth.message(9, off(0, before));
                }
                let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
                synth.render(&mut left, &mut right);
                if note > 8 && block > 30 {
                    most = most.max(synth.voices());
                }
            }
            before = key;
        }
    });
    assert_eq!(calls, 0);
    assert_eq!(most, 1);
}
