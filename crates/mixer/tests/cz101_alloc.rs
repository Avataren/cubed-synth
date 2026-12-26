//! The CZ-101's voices ask for no memory while they play: notes, knobs, and lines that are taken
//! from one note for the next.
#![cfg(feature = "songs")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use cubed_midi::Message;
use cubed_mixer::midi::{classic_bank, LiveSounds, MidiSynth, SynthOptions, BLOCK};

thread_local! {
    static ASKED: Cell<u64> = const { Cell::new(0) };
}

/// Counts what each thread asks of the system's allocator.
struct Counting;

fn count() {
    let _ = ASKED.try_with(|n| n.set(n.get() + 1));
}

// SAFETY: every call goes on to the system's allocator as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        System.realloc(at, layout, size)
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        count();
        System.dealloc(at, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn a_voice_that_plays_asks_for_no_memory() {
    let bank = classic_bank("cz101").expect("a classic synth").unwrap();
    let programs: Vec<u8> = (0..bank.programs().len().min(128) as u8).collect();
    for programs in programs.chunks(8) {
        let mut sounds = LiveSounds::new();
        for (channel, program) in programs.iter().enumerate() {
            sounds = sounds.program(channel as u8, (0, 0), *program);
        }
        let options = SynthOptions::default();
        let mut synth = MidiSynth::new(&bank, sounds.uses(), 48_000.0, &options).unwrap();
        let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let mut loudest = 0.0f32;
        let before = ASKED.with(Cell::get);
        for block in 0..1200u32 {
            let channel = (block % 8) as u8;
            let key = 30 + (block * 11 % 60) as u8;
            let velocity = 40 + (block % 80) as u8;
            let note = match block % 32 {
                0..=15 => Message::NoteOn {
                    channel,
                    key,
                    velocity,
                },
                _ => Message::NoteOff {
                    channel,
                    key,
                    velocity: 0,
                },
            };
            synth.message(0, note);
            let knob = Message::ControlChange {
                channel,
                controller: [1, 71, 74][block as usize % 3],
                value: (block * 5 % 128) as u8,
            };
            synth.message(0, knob);
            left.fill(0.0);
            right.fill(0.0);
            synth.render(&mut left, &mut right);
            loudest = left.iter().fold(loudest, |most, x| most.max(x.abs()));
        }
        assert_eq!(ASKED.with(Cell::get), before, "programs {programs:?}");
        assert!(loudest > 0.01, "programs {programs:?}: {loudest}");
    }
}
