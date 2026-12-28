//! A native song with clips that is edited while the worklet plays it, by its exports as the
//! page uses them: notes and lanes as commands, and a new pattern with a new track and a new
//! instrument as another version of the song, a step at a time. The render callback allocates
//! and frees nothing. A binary of its own, since the exports share one mixer.

use std::collections::HashSet;
use std::sync::Arc;

use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{
    ClipPlay, LanePlay, LaneTarget, LanesPlay, LiveControl, PatchShelf, SongData,
};
use cubed_mixer::{
    wire, BusId, Command, PlaySource, SongControl, SongStatus, SourceEvent, SourceId, VoiceId,
};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_tracker::native::clip::{Note, NoteClip, Point};
use cubed_tracker::native::tab::Play;
use cubed_tracker::native::{write_cmod_snapshot, NativePattern, NativeSong};
use cubed_worklet as w;
use serde_json::json;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const VOICE: VoiceId = VoiceId(9);
const SOURCE: u32 = 3;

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

fn control(control: SongControl) {
    send(Command::SourceEvent {
        voice: VOICE,
        event: SourceEvent::Song(control),
    });
}

/// Renders, and reports as the page asks for it; the loudest sample.
fn run(blocks: usize) -> f32 {
    let mut loudest = 0.0f32;
    let mut allocated = 0;
    for i in 0..blocks {
        allocated += allocations_during(|| {
            w::cw_process(128);
            if i % 6 == 0 {
                w::cw_songs_prepare();
            }
        });
        // SAFETY: it holds the block that was just rendered.
        let left = unsafe { std::slice::from_raw_parts(w::cw_left(), 128) };
        loudest = left.iter().fold(loudest, |a, x| a.max(x.abs()));
    }
    assert_eq!(allocated, 0);
    loudest
}

fn status() -> (SongStatus, usize) {
    w::cw_process(128);
    assert_eq!(w::cw_songs_prepare(), 1, "it moved");
    let words = w::cw_song_status_words() as usize;
    // SAFETY: one song's words were just written there.
    let words = unsafe { std::slice::from_raw_parts(w::cw_song_status(), words) };
    let (status, channels, alive, _) = SongStatus::from_words(words).unwrap();
    assert!(alive);
    (status, channels)
}

fn error() -> String {
    // SAFETY: the export says how long it is.
    let bytes = unsafe { std::slice::from_raw_parts(w::cw_error(), w::cw_error_len() as usize) };
    String::from_utf8_lossy(bytes).into_owned()
}

fn notes(shift: u16) -> Vec<Note> {
    let note = |i: u16| Note {
        tick: i * 240 + shift,
        len: 200,
        pitch: 50 + (i % 24) as u8,
        vel: 100,
        mute: false,
        id: i as u32 + 1,
        play: cubed_tracker::native::tab::Play::default(),
    };
    (0..16).map(note).collect()
}

fn clip(slot: u8) -> Option<Arc<NoteClip>> {
    let mut clip = NoteClip::new(slot);
    clip.notes = notes(0);
    Some(Arc::new(clip))
}

fn update(song: &NativeSong, sent: &mut HashSet<u64>) -> Vec<u8> {
    let mut out = song.clone();
    PatchShelf::take_out(&mut out, sent);
    let bytes = write_cmod_snapshot(&out).unwrap();
    put(&bytes, w::cw_file_buffer(bytes.len() as u32));
    bytes
}

#[test]
fn a_song_is_edited_while_the_worklet_plays_it() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let bank = MidiBank::general_midi();
    let mut song = NativeSong::empty();
    for (i, program) in [81, 48].into_iter().enumerate() {
        let patch = bank.song_patch(bank.program(0, 0, program).unwrap());
        song.patches
            .push((format!("s{i}"), Arc::from(patch.to_string())));
        song.slots[i].patch_id = Some(format!("s{i}"));
    }
    let mut pattern = NativePattern::new("p0", "P", 16, 2);
    pattern.tracks[0].clip = clip(1);
    song.patterns = vec![Arc::new(pattern)];
    song.sequence = vec!["p0".into()];
    song.current_pattern_id = Some("p0".into());

    w::cw_init(RATE, 0, 0, 0, 1, 2);
    let mut sent = HashSet::new();
    let first = update(&song, &mut sent);
    w::cw_song_limits(48, 24);
    assert_eq!(
        w::cw_prepare_module(SOURCE, 6, 0, 1, -1.0, 1),
        1,
        "{}",
        error()
    );
    send(Command::PlaySource(PlaySource::new(
        VOICE,
        SourceId(SOURCE),
        BusId::MASTER,
    )));
    control(SongControl::Scopes(true));
    control(SongControl::Play);
    assert!(run(200) > 1e-3, "it plays");

    // Notes dragged, and a lane drawn, a block a picture.
    for frame in 0..120u16 {
        let place = (0, 0);
        send(Command::SongData {
            voice: VOICE,
            data: Box::new(SongData::Clip {
                pattern: place.0,
                track: place.1,
                clip: Some(Arc::new(ClipPlay::of_notes(1, notes(frame % 40)))),
            }),
        });
        let points = [Point {
            tick: 0,
            hold: true,
            curve: 0.0,
            value: 0.5 + frame as f32 / 300.0,
            id: 1,
        }];
        let lane = LanePlay::new(LaneTarget::Pan, &points).unwrap();
        send(Command::SongData {
            voice: VOICE,
            data: Box::new(SongData::Lanes {
                pattern: place.0,
                track: place.1,
                lanes: Some(Arc::new(LanesPlay::of(vec![lane]))),
            }),
        });
        run(6);
    }
    // Every note taken away: silence, so the song hears what it is sent.
    send(Command::SongData {
        voice: VOICE,
        data: Box::new(SongData::Clip {
            pattern: 0,
            track: 0,
            clip: None,
        }),
    });
    run(800);
    assert!(run(100) < 1e-4, "nothing is left to play");

    // Another pattern that plays the second instrument on a third track.
    let mut second = NativePattern::new("p1", "P", 16, 3);
    second.tracks[2].clip = clip(2);
    let first_pattern = Arc::make_mut(&mut song.patterns[0]);
    let third = NativePattern::new("x", "x", 1, 1).tracks.remove(0);
    first_pattern.tracks.push(third);
    first_pattern.tracks[0].clip = None;
    song.patterns.push(Arc::new(second));
    song.sequence = vec!["p1".into()];
    let bytes = update(&song, &mut sent);
    let patches: usize = song.patches.iter().map(|(_, p)| p.len()).sum();
    assert!(
        bytes.len() + patches / 2 < first.len(),
        "the patches are not sent again"
    );
    assert_eq!(w::cw_song_update(SOURCE, VOICE.0 as f64), 1, "{}", error());
    let mut steps = 0;
    while w::cw_song_step(SOURCE) > 0 {
        assert_eq!(error(), "");
        run(20);
        steps += 1;
        assert!(steps < 40);
    }
    control(SongControl::Seek { order: 0, row: 0 });
    assert!(run(200) > 1e-3, "the new track is heard");
    let (now, channels) = status();
    assert_eq!((now.pattern, now.playing, channels), (1, true, 3));

    // A key by hand while the song is stopped, on an engine that is asked for first.
    control(SongControl::Stop);
    run(1_500);
    assert!(run(100) < 1e-4);
    update(&song, &mut sent);
    w::cw_prepare_armed(1, 2);
    assert_eq!(w::cw_song_update(SOURCE, VOICE.0 as f64), 1);
    while w::cw_song_step(SOURCE) > 0 {
        run(20);
    }
    send(Command::SongLive {
        voice: VOICE,
        control: LiveControl::KeyOn {
            track: 1,
            slot: 2,
            pitch: 60,
            velocity: 100,
            touch: 1.0,
        },
    });
    assert!(run(200) > 1e-3, "the key is heard");

    // A riff as a tab has it, and a key that is played as one.
    let ways = [
        json!({"string": 2}),
        json!({"string": 2, "reach": "hammer", "vibrato": "wide"}),
        json!({"string": 2, "reach": "slide", "bend": [[0, 0], [0.5, 2], [1, 0]]}),
        json!({"string": 3, "damp": "palm", "ring": true, "late": 30}),
    ];
    let mut riff = notes(0);
    for (note, way) in riff.iter_mut().zip(ways.iter().cycle()) {
        note.play = Play::from_json(way).unwrap();
    }
    let len = 480;
    let play = Play::from_json(&ways[2]).unwrap();
    send(Command::SongLive {
        voice: VOICE,
        control: LiveControl::Pluck {
            track: 1,
            slot: 2,
            pitch: 64,
            velocity: 100,
            touch: 1.0,
            len,
            play,
        },
    });
    assert!(run(200) > 1e-3);
    run(1_500);
    send(Command::SongData {
        voice: VOICE,
        data: Box::new(SongData::Clip {
            pattern: 1,
            track: 2,
            clip: Some(Arc::new(ClipPlay::of_notes(2, riff))),
        }),
    });
    control(SongControl::Play);
    assert!(run(400) > 1e-3, "the tab is heard");

    // What cannot be: a slot without a song, a file that is none, a patch that was never sent.
    assert_eq!(w::cw_song_update(5, 1.0), 0);
    assert!(error().contains("no native song"), "{}", error());
    put(b"nonsense", w::cw_file_buffer(8));
    assert_eq!(w::cw_song_update(SOURCE, 9.0), 0);
    assert!(!error().is_empty());
    song.patches[0].1 = song.patches[0].1.replacen('{', "{ ", 1).into();
    let mut lies = sent.clone();
    update(&song, &mut lies);
    update(&song, &mut lies);
    assert_eq!(w::cw_song_update(SOURCE, 9.0), 0);
    assert!(error().contains("was not sent"), "{}", error());
    assert_eq!(w::cw_song_step(SOURCE), 0);
    assert!(run(200) > 1e-3, "and it plays on");
    assert_eq!(w::cw_bad_batches(), 0);
}
