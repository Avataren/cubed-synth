//! A native song with recorded sound in the worklet, by its exports as the page uses them: a
//! snapshot that names its sounds by their keys, the sounds in parts, clips that are moved by
//! commands while they play, and the input on the track. The render callback allocates and frees
//! nothing. A binary of its own, since the exports share one mixer.

use std::collections::HashSet;
use std::sync::Arc;

use cubed_mixer::songs::{AudioPlay, LiveControl, MonitorMode, PatchShelf, SongData};
use cubed_mixer::{
    wire, BusId, BusSettings, Command, PlaySource, SongControl, SourceEvent, SourceId, VoiceId,
};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_tracker::native::{
    write_cmod_snapshot, AudioClip, AudioTrack, NativePattern, NativeSong, Recording, SongAudio,
    SongTimes, Take,
};
use cubed_worklet as w;
use cubed_worklet::recordings as r;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const VOICE: VoiceId = VoiceId(9);
const SOURCE: u32 = 3;
const PATCH: &str = include_str!("../../worklet/test/fixtures/clean_input.json");
/// Frames of a row: an eighth of a second.
const ROW: usize = 6_000;

fn put(bytes: &[u8], at: *mut u8) {
    // SAFETY: the export just made room for the bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len()) }
}

fn send(command: Command) {
    let mut bytes = Vec::new();
    assert!(wire::encode(&command, &mut bytes));
    put(&bytes, w::cw_inbox(bytes.len() as u32));
    assert_eq!(w::cw_apply(bytes.len() as u32), 1);
}

fn error() -> String {
    // SAFETY: the export says how long it is.
    let bytes = unsafe { std::slice::from_raw_parts(w::cw_error(), w::cw_error_len() as usize) };
    String::from_utf8_lossy(bytes).into_owned()
}

/// Renders `rows` rows, with an input if there is one: the left side.
fn run(rows: usize, input: Option<f32>) -> Vec<f32> {
    let mut heard = Vec::with_capacity(rows * ROW + 128);
    let mut allocated = 0;
    while heard.len() < rows * ROW {
        allocated += allocations_during(|| {
            if let Some(level) = input.filter(|_| w::cw_listens() == 1) {
                // SAFETY: there is room for a quantum.
                unsafe { std::slice::from_raw_parts_mut(w::cw_input_left(), 128) }.fill(level);
                w::cw_hear(128, 1);
            }
            w::cw_process(128);
        });
        // SAFETY: it holds the block that was just rendered.
        heard.extend_from_slice(unsafe { std::slice::from_raw_parts(w::cw_left(), 128) });
    }
    assert_eq!(allocated, 0);
    heard
}

fn loudest(heard: &[f32]) -> f32 {
    heard.iter().fold(0.0, |a, x| a.max(x.abs()))
}

/// Gives the worklet parts `from..to` of three of a sound; whether it is whole.
fn give(sound: &Recording, from: usize, to: usize) -> bool {
    let third = sound.samples.len().div_ceil(3);
    let mut whole = false;
    for (i, part) in
        (sound.samples.chunks(third).enumerate()).filter(|(i, _)| (from..to).contains(i))
    {
        let (low, high) = (sound.key() as u32, (sound.key() >> 32) as u32);
        let (frames, at) = (sound.frames as u32, (i * third) as u32);
        let room = r::cw_recording_room(low, high, 1, frames, at, part.len() as u32);
        assert!(!room.is_null(), "{}", error());
        // SAFETY: there is room for the part, and all of it is written.
        whole = unsafe {
            std::ptr::copy_nonoverlapping(part.as_ptr(), room, part.len());
            r::cw_recording_take() == 1
        };
    }
    whole
}

fn sound(id: &str, level: i16) -> Arc<Recording> {
    let mut sound = Recording::new(id, vec![level; 96_000], 1, RATE as f64, 1.0).unwrap();
    sound.id = id.to_owned();
    Arc::new(sound)
}

/// A song that plays sound `take` from row `row` on, for two seconds.
fn song(sounds: &[Arc<Recording>], take: &str, row: u32) -> NativeSong {
    let mut song = NativeSong::empty();
    song.patches.push(("clean".to_owned(), Arc::from(PATCH)));
    song.slots[4].patch_id = Some("clean".to_owned());
    song.patterns = vec![Arc::new(NativePattern::new("p0", "P", 64, 1))];
    song.sequence = vec!["p0".into()];
    song.current_pattern_id = Some("p0".into());
    song.audio = Some(Arc::new(SongAudio {
        tracks: vec![AudioTrack { track: 0, slot: 5 }],
        recordings: sounds.to_vec(),
        clips: vec![AudioClip {
            id: 1,
            track: 0,
            order: 0,
            tick: row * 240,
            seconds: 2.0,
            takes: vec![Take {
                recording: take.to_owned(),
                from: 0.0,
            }],
            take: 0,
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            mute: false,
            name: None,
        }],
        rev: 1,
    }));
    song
}

/// The clips of a song as a command.
fn clips(song: &NativeSong) -> Command {
    let play = AudioPlay::new(song, &SongTimes::new(song), RATE).expect("it has clips");
    let data = Box::new(SongData::Audio(Some(Arc::new(play))));
    Command::SongData { voice: VOICE, data }
}

#[test]
fn recorded_sound_in_the_worklet() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let sounds = [sound("r1", 16_384), sound("r2", 8_192)];
    w::cw_init(RATE, 0, 0, 0, 1, 2);
    let mut first = song(&sounds, "r1", 2);
    PatchShelf::take_out(&mut first, &mut HashSet::new());
    let snapshot = write_cmod_snapshot(&first).unwrap();
    assert!(snapshot.len() < 100_000, "it has no sound in it");
    put(&snapshot, w::cw_file_buffer(snapshot.len() as u32));
    let ok = w::cw_prepare_module(SOURCE, 6, 0, 1, -1.0, 1);
    assert_eq!(ok, 1, "{}", error());
    send(Command::SetBus(BusId(1), BusSettings::default()));
    let play = PlaySource::new(VOICE, SourceId(SOURCE), BusId(1));
    send(Command::PlaySource(play));
    let control = |event: SongControl| Command::SourceEvent {
        voice: VOICE,
        event: SourceEvent::Song(event),
    };
    send(control(SongControl::Play));

    // Its sound comes while the clip is under way.
    assert!(!give(&sounds[0], 0, 2));
    assert_eq!(loudest(&run(4, None)), 0.0);
    assert!(give(&sounds[0], 2, 3));
    let level = run(4, None)[3 * ROW];
    assert!(level > 0.2, "{level}");

    // Another take of it, whose sound is there: at once. One whose sound is not: when it comes.
    let is = |heard: &[f32], what: f32| (heard[ROW] - what).abs() < 1e-3;
    assert!(give(&sounds[1], 0, 3));
    send(clips(&song(&sounds, "r2", 2)));
    assert!(is(&run(2, None), level / 2.0));
    let third = [sound("r3", 4_096)];
    send(clips(&song(&third, "r3", 2)));
    assert!(is(&run(2, None), 0.0));
    assert!(give(&third[0], 0, 3));
    assert!(is(&run(2, None), level / 4.0));

    // The page lets go of all; the song plays on what it has. The input beside it, and alone.
    r::cw_forget_recordings();
    assert_eq!(r::cw_recording_count(), 0);
    let monitor = |mode: MonitorMode| Command::SongLive {
        voice: VOICE,
        control: LiveControl::Monitor { track: 0, mode },
    };
    send(monitor(MonitorMode::With));
    assert!(is(&run(2, Some(0.5)), level + level / 4.0));
    send(monitor(MonitorMode::Only));
    assert!(is(&run(1, Some(0.5)), level) || is(&run(2, Some(0.5)), level));
    send(monitor(MonitorMode::Off));
    run(1, Some(0.5));
    assert_eq!(w::cw_listens(), 0);

    // No clips any more, and the song goes on.
    let data = Box::new(SongData::Audio(None));
    send(Command::SongData { voice: VOICE, data });
    run(1, None);
    assert_eq!(loudest(&run(4, None)), 0.0);
    assert_eq!((w::cw_voices(), w::cw_bad_batches()), (1, 0));
}
