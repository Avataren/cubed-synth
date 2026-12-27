//! The computer's input on the audio thread: the reader of an `input_line` with all that can
//! befall it, the writer's side (a sound card's callback, too), the mixer that hands it on, a
//! synth that monitors it, and the worklet's exports. None of it allocates or frees. The worklet's
//! exports share one mixer, so they have one test here and none beside it.

use cubed_mixer::input::input_line;
use cubed_mixer::{
    wire, BusId, BusSettings, Command, Mixer, MixerConfig, PlaySource, SourceEvent, SourceId,
    SynthBuild, SynthSource, VoiceId,
};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_worklet as w;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const PATCH: &str = include_str!("../../worklet/test/fixtures/clean_input.json");

fn trace() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
}

/// Both ends of the line, on clocks that differ, from the first frame on: with blocks that grow,
/// an input that stands still, one that comes late and one that is more than there is room for.
#[test]
fn the_input_line() {
    trace();
    for (rate, channels) in [(48_000.0, 1), (44_100.0, 2)] {
        let (mut writer, mut reader) = input_line(rate, channels, RATE as f64);
        let sound = vec![0.25f32; 48_000 * 2];
        let (mut left, mut right) = ([0.0f32; 1024], [0.0f32; 1024]);
        let (mut written, mut allocated, mut heard) = (0.0, 0, false);
        let mut now = 0.0;
        for k in 0..6_000 {
            let size = [256, 128, 1024][k / 2_000];
            now += size as f64 / 47_999.0;
            // From second 4 on it is still for a while; what came meanwhile is there at once, and
            // lost where there is no room for it.
            if !(4.0..5.5).contains(&now) {
                let frames = (now * rate) as usize - written as usize;
                written += frames as f64;
                let sound = sound.iter().copied().take(frames * channels);
                allocated += allocations_during(|| _ = writer.push_at(frames, sound, now));
            }
            allocated += allocations_during(|| {
                reader.begin_at(size, now + 0.001);
                for at in (0..size).step_by(128) {
                    let end = (at + 128).min(size);
                    heard = reader.read(&mut left[at..end], &mut right[at..end]);
                }
            });
        }
        assert!(heard && reader.gaps() > 0, "it played, and ran dry");
        reader.close();
        allocated += allocations_during(|| {
            reader.begin_at(1024, now + 0.02);
            reader.read(&mut left, &mut right);
        });
        assert!(reader.is_over());
        assert_eq!(allocated, 0);
    }
}

#[test]
fn a_synth_in_the_mixer_that_monitors() {
    trace();
    let build = SynthBuild::default();
    let synth = SynthSource::from_patch_with(PATCH, RATE, &build).unwrap();
    let mut mixer = Mixer::new(MixerConfig::default());
    mixer.apply(Command::SetBus(BusId(1), BusSettings::default()));
    mixer.apply(Command::PrepareSource(SourceId(0), Box::new(synth)));
    let play = PlaySource::new(VoiceId(1), SourceId(0), BusId(1));
    mixer.apply(Command::PlaySource(play));
    let event = |event: SourceEvent| {
        let voice = VoiceId(1);
        Command::SourceEvent { voice, event }
    };
    let note = |note: u8| SourceEvent::NoteOn {
        note,
        velocity: 1.0,
        duration: 0,
    };
    let steps = [
        SourceEvent::Monitor(true),
        note(60),
        SourceEvent::NoteOff { note: 60 },
        SourceEvent::Monitor(false),
        SourceEvent::Monitor(true),
        SourceEvent::AllNotesOff,
    ];
    let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
    let mut allocated = 0;
    for (i, step) in steps.into_iter().enumerate() {
        // (From the first block on, and in blocks that are none of the engine's.)
        let size = [128, 100, 37][i % 3];
        allocated += allocations_during(|| {
            mixer.apply(event(step));
            for _ in 0..100 {
                if mixer.listens() {
                    mixer.set_input(&[0.5; 128][..size], &[0.25; 128][..size]);
                }
                mixer.process(&mut left[..size], &mut right[..size]);
            }
        });
    }
    assert_eq!(allocated, 0);
    assert!(left[0] > 0.1, "it is heard");
}

#[test]
fn the_worklets_exports() {
    trace();
    w::cw_init(RATE, 0, 0, 0, 1, 2);
    let put = |bytes: &[u8], at: *mut u8| {
        // SAFETY: the export just made room for the bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len()) }
    };
    let send = |command: Command| {
        let mut bytes = Vec::new();
        assert!(wire::encode(&command, &mut bytes));
        put(&bytes, w::cw_inbox(bytes.len() as u32));
        assert_eq!(w::cw_apply(bytes.len() as u32), 1);
    };
    send(Command::SetBus(BusId(1), BusSettings::default()));
    put(PATCH.as_bytes(), w::cw_file_buffer(PATCH.len() as u32));
    w::cw_prepare_monitor(1);
    assert_eq!(w::cw_prepare_synth(0, 0), 1);
    assert_eq!(w::cw_listens(), 0, "it does not play yet");
    let play = PlaySource::new(VoiceId(1), SourceId(0), BusId(1));
    send(Command::PlaySource(play));
    let mut loudest = 0.0f32;
    for channels in [1, 2] {
        let allocated = allocations_during(|| {
            for _ in 0..50 {
                assert_eq!(w::cw_listens(), 1);
                // SAFETY: there is room for a quantum on each side.
                unsafe {
                    std::slice::from_raw_parts_mut(w::cw_input_left(), 128).fill(0.5);
                    std::slice::from_raw_parts_mut(w::cw_input_right(), 128).fill(0.25);
                }
                w::cw_hear(128, channels);
                w::cw_process(128);
            }
        });
        assert_eq!(allocated, 0);
        // SAFETY: it holds the block that was just rendered.
        let right = unsafe { std::slice::from_raw_parts(w::cw_right(), 128) };
        loudest = loudest.max(right[0]);
    }
    assert!((loudest - 0.5 * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
}
