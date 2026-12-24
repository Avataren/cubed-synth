//! The voice taps and the gain lanes allocate when they are enabled and never
//! again: once the engine is warm a block makes no allocation at all, with the
//! taps, the capture and the gain lanes on or off (CORE: the audio path never
//! allocates), and the taps' reads and the capture switch make none either.
//! The test asserts zero, not "the same as without taps": a future allocation
//! in the engine's own blocks would raise both counts together and a relative
//! assertion would let it through.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::AutomationFrame;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

/// Counts the allocations of the thread that switched counting on.
struct Counting;

fn count_one() {
    if COUNTING.with(Cell::get) {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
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
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn allocations_in<R>(f: impl FnOnce() -> R) -> (R, u64) {
    ALLOCATIONS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let result = f();
    COUNTING.with(|c| c.set(false));
    (result, ALLOCATIONS.with(Cell::get))
}

fn engine() -> AudioEngine {
    with_deterministic(1, || {
        let mut engine = AudioEngine::new_with_block_size(RATE, 1, BLOCK);
        engine
            .init_with_patch_voices(&basic_patch(1).to_string(), 9)
            .unwrap();
        engine
    })
}

/// Blocks rendered before counting starts, and counted.
const WARM_UP: usize = 50;
const MEASURED: usize = 200;

/// `blocks` blocks with 8 voices gated and every gain lane written; returns the
/// allocations the blocks made.
fn run(engine: &mut AudioEngine, frame: &mut AutomationFrame, lanes: bool, blocks: usize) -> u64 {
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let ((), count) = allocations_in(|| {
        for block in 0..blocks {
            for v in 0..8 {
                frame.set_voice_values(v, 1.0, 110.0 * (v + 1) as f32, 1.0, 0.5);
                if lanes {
                    frame
                        .gain_lane_mut(v)
                        .fill(0.1 + 0.01 * (block % 50) as f32);
                }
            }
            engine.process_with_frame(frame, 1.0, &mut l, &mut r);
        }
    });
    count
}

#[test]
fn taps_and_lanes_cost_no_allocation_per_block() {
    let mut frame = AutomationFrame::with_dimensions(9, 4, BLOCK);
    let mut base = engine();
    run(&mut base, &mut frame, false, WARM_UP);
    let baseline = run(&mut base, &mut frame, false, MEASURED);
    assert_eq!(baseline, 0, "a warm engine allocates nothing in a block");

    let mut tapped = engine();
    let mut lane_frame = AutomationFrame::with_dimensions(9, 4, BLOCK);
    let (_, at_enable) = allocations_in(|| {
        tapped.enable_voice_taps();
        tapped.set_voice_capture(true);
        lane_frame.enable_gain_lanes();
    });
    assert!(at_enable > 0, "enabling is where the allocation is");

    run(&mut tapped, &mut lane_frame, true, WARM_UP);
    let with_taps = run(&mut tapped, &mut lane_frame, true, MEASURED);
    assert_eq!(
        with_taps, 0,
        "taps, capture and gain lanes make a warm block allocate nothing"
    );

    let (_, reads) = allocations_in(|| {
        let mut sum = 0.0;
        for _ in 0..1000 {
            sum += tapped.voice_peaks().iter().sum::<f32>();
            sum += tapped.voice_capture(3).iter().sum::<f32>();
            tapped.set_voice_capture(true);
            tapped.set_voice_capture(false);
            tapped.set_voice_capture(true);
        }
        sum
    });
    assert_eq!(
        reads, 0,
        "reading the taps and switching capture allocate nothing"
    );
}

#[test]
fn oversampled_voices_allocate_nothing_either() {
    let mut patch = basic_patch(1);
    for (factor, block) in [(2, BLOCK), (4, BLOCK), (2, 32)] {
        patch["synthState"]["oversampling"] = factor.into();
        let mut engine = AudioEngine::new_empty(RATE, 1, block);
        engine
            .init_with_patch_voices(&patch.to_string(), 9)
            .unwrap();
        engine.enable_voice_taps();
        engine.set_voice_capture(true);
        assert_eq!(engine.oversampling(), factor);
        let mut frame = AutomationFrame::with_dimensions(9, 4, block);
        frame.enable_gain_lanes();
        let (mut l, mut r) = (vec![0.0; block], vec![0.0; block]);
        // From the first block on: notes, their ends, and silence.
        let ((), count) = allocations_in(|| {
            for at in 0..600 {
                for v in 0..8 {
                    let gate = (at < 200 + 10 * v) as u32 as f32;
                    frame.set_voice_values(v, gate, 110.0 * (v + 1) as f32, 1.0, 0.5);
                }
                engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
            }
        });
        assert_eq!(count, 0, "{factor}x in blocks of {block}");
    }
}
