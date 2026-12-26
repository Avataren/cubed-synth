//! The Juno-106's voices and its chorus make no allocation while they play.
#![cfg(feature = "songs")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use cubed_midi::Message;
use cubed_mixer::midi::{classic_bank, LiveSounds, MidiSynth, SynthOptions, BLOCK};

thread_local! {
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

fn count() {
    let _ = CALLS.try_with(|calls| calls.set(calls.get() + 1));
}

// SAFETY: every call is handed on to the system's allocator as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        System.realloc(ptr, layout, size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn notes_and_knobs_cost_no_allocation() {
    let bank = classic_bank("juno106").expect("a classic synth").unwrap();
    let count = bank.programs().len().min(128) as u8;
    for programs in (0..count).collect::<Vec<u8>>().chunks(8) {
        let sounds = programs
            .iter()
            .enumerate()
            .fold(LiveSounds::new(), |s, (i, p)| {
                s.program(i as u8, (0, 0), *p)
            });
        let options = SynthOptions::default();
        let mut synth = MidiSynth::new(&bank, sounds.uses(), 48_000.0, &options).unwrap();
        let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let mut loudest = 0.0f32;
        let before = CALLS.with(Cell::get);
        for block in 0..1500u32 {
            let channel = (block % 8) as u8;
            let key = 36 + (block * 7 % 48) as u8;
            synth.message(
                0,
                if block % 24 < 12 {
                    Message::NoteOn {
                        channel,
                        key,
                        velocity: 100,
                    }
                } else {
                    Message::NoteOff {
                        channel,
                        key,
                        velocity: 0,
                    }
                },
            );
            synth.message(
                0,
                Message::ControlChange {
                    channel,
                    controller: [1, 71, 74][block as usize % 3],
                    value: (block % 128) as u8,
                },
            );
            left.fill(0.0);
            right.fill(0.0);
            synth.render(&mut left, &mut right);
            loudest = left.iter().fold(loudest, |m, x| m.max(x.abs()));
        }
        assert_eq!(CALLS.with(Cell::get) - before, 0, "{programs:?}");
        assert!(loudest > 0.01);
    }
}
