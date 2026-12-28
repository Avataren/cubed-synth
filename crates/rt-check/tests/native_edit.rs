//! A minute of dragging notes about in a song of twelve tracks that plays, the way a host does
//! it: every block of notes built on the game's side and sent through the mixer, 60 a second,
//! with lanes, faders, keys and an engine put in now and then. The audio thread allocates and
//! frees nothing, everything that was replaced comes back, and there is neither a gap nor a
//! click in what is heard. It prints what the exchange of the biggest clip costs.

use std::sync::Arc;
use std::time::Instant;

use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{
    open_native, ClipPlay, EngineNeed, LanePlay, LaneTarget, LanesPlay, LiveControl, SongData,
    SongOptions,
};
use cubed_mixer::{
    BusId, Command, Mixer, MixerConfig, PlaySource, SongControl, SourceEvent, SourceId, VoiceId,
};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_tracker::native::clip::{Note, NoteClip, Point};
use cubed_tracker::native::{NativePattern, NativeSong, Strip};
use serde_json::json;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
const TRACKS: usize = 12;
const VOICE: VoiceId = VoiceId(7);
/// 64 rows.
const LENGTH: u16 = 15_360;

fn song(patches: &[String]) -> NativeSong {
    let mut song = NativeSong::empty();
    for (i, patch) in patches.iter().enumerate() {
        song.patches
            .push((format!("s{i}"), Arc::from(patch.as_str())));
        song.slots[i].patch_id = Some(format!("s{i}"));
    }
    let mut pattern = NativePattern::new("p", "P", 64, TRACKS);
    for (t, track) in pattern.tracks.iter_mut().enumerate() {
        let mut clip = NoteClip::new((t % patches.len()) as u8 + 1);
        clip.notes = notes(t, 0);
        track.clip = Some(Arc::new(clip));
    }
    song.patterns = vec![Arc::new(pattern)];
    song.sequence = vec!["p".into()];
    song.current_pattern_id = Some("p".into());
    song
}

/// The notes of a track in step `drag` of the drag: a third of them move in time and pitch.
fn notes(track: usize, drag: usize) -> Vec<Note> {
    let mut notes: Vec<_> = (0..48usize)
        .map(|i| {
            let moved = if i % 3 == 0 { drag } else { 0 };
            Note {
                tick: ((i * 320 + track * 40 + moved * 30) % LENGTH as usize) as u16,
                len: 500,
                pitch: 40 + ((i * 5 + track + moved) % 40) as u8,
                vel: 90,
                mute: false,
                id: i as u32 + 1,
                play: cubed_tracker::native::tab::Play::default(),
            }
        })
        .collect();
    notes.sort_by_key(|n| (n.tick, n.pitch));
    notes
}

struct Desk {
    mixer: Mixer,
    left: Vec<f32>,
    allocated: usize,
    came_back: usize,
}

impl Desk {
    fn new(song: NativeSong) -> Desk {
        let mut mixer = Mixer::new(MixerConfig {
            sample_rate: RATE,
            ..MixerConfig::default()
        });
        let source = open_native(song, RATE, SongOptions::default(), true).unwrap();
        mixer.apply(Command::PrepareSource(SourceId(0), source));
        mixer.apply(Command::PlaySource(PlaySource::new(
            VOICE,
            SourceId(0),
            BusId::MASTER,
        )));
        let mut desk = Desk {
            mixer,
            left: Vec::new(),
            allocated: 0,
            came_back: 0,
        };
        desk.send(Command::SourceEvent {
            voice: VOICE,
            event: SourceEvent::Song(SongControl::Play),
        });
        desk
    }

    /// As the audio thread takes it.
    fn send(&mut self, command: Command) {
        let mixer = &mut self.mixer;
        let count = allocations_during(|| mixer.apply(command));
        self.allocated += count;
    }

    fn data(&mut self, data: SongData) {
        self.send(Command::SongData {
            voice: VOICE,
            data: Box::new(data),
        });
    }

    fn live(&mut self, control: LiveControl) {
        self.send(Command::SongLive {
            voice: VOICE,
            control,
        });
    }

    fn run(&mut self, blocks: usize) {
        for _ in 0..blocks {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mixer = &mut self.mixer;
            let count = allocations_during(|| mixer.process(&mut l, &mut r));
            self.allocated += count;
            self.left.extend(l);
        }
        // (The host's thread frees it.)
        self.mixer.take_returned(|item| {
            self.came_back += 1;
            drop(item);
        });
    }
}

fn clip_of(track: usize, drag: usize) -> SongData {
    SongData::Clip {
        pattern: 0,
        track: track as u8,
        clip: Some(Arc::new(ClipPlay::of_notes(
            (track % 12) as u8 + 1,
            notes(track, drag),
        ))),
    }
}

/// Drags for `seconds`; how many blocks were sent.
fn drag(desk: &mut Desk, seconds: usize, patches: &[String]) -> usize {
    let mut sent = 0;
    for frame in 0..seconds * 60 {
        // A note is dragged on one track, and another track is written into by a recorder.
        for track in [frame / 60 % TRACKS, (frame / 90 + 5) % TRACKS] {
            desk.data(clip_of(track, frame % 97));
            sent += 1;
        }
        if frame % 4 == 0 {
            let track = frame / 240 % TRACKS;
            let at = |tick, value| Point {
                tick,
                hold: false,
                curve: 0.0,
                value,
                id: 0,
            };
            let points = [at(0, 0.8), at((frame % 200) as u16 * 70, 1.0)];
            let lane = LanePlay::new(LaneTarget::Volume, &points).unwrap();
            desk.data(SongData::Lanes {
                pattern: 0,
                track: track as u8,
                lanes: Some(Arc::new(LanesPlay::of(vec![lane]))),
            });
            sent += 1;
            let strip = Strip {
                volume: 0.9 + 0.1 * (frame as f32 / 9.0).sin(),
                ..Strip::default()
            };
            desk.live(LiveControl::Strip {
                track: track as u8,
                strip,
            });
        }
        if frame % 300 == 100 {
            // Another instrument for a track, as a clip or a key asks for it; its old engine is
            // fetched later.
            let need = EngineNeed {
                track: (frame / 300 % TRACKS) as u8,
                slot: 1,
                patch: patches[0].as_str().into(),
                volume: 1.0,
                pitches: 0,
                strings: 0,
            };
            desk.data(SongData::Engine(need.build(RATE, 1).unwrap()));
            sent += 1;
        }
        if frame % 300 == 110 {
            desk.data(SongData::Nothing);
            sent += 1;
        }
        // 800 frames to a picture.
        desk.run(if frame % 4 == 0 { 7 } else { 6 });
    }
    sent
}

#[test]
fn a_minute_of_dragging_notes_costs_the_audio_thread_no_memory() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let bank = MidiBank::general_midi();
    let programs = [0, 4, 24, 33, 48, 56, 65, 73, 81, 89, 11, 52];
    let patches: Vec<String> = programs
        .map(|p| bank.song_patch(bank.program(0, 0, p).unwrap()).to_string())
        .into();
    let mut desk = Desk::new(song(&patches));
    desk.run(400);
    desk.came_back = 0;
    let sent = drag(&mut desk, 60, &patches);
    let stats = desk.mixer.stats();
    println!(
        "60 s: {sent} blocks sent, {} came back, {} allocations, {} freed on the audio thread",
        desk.came_back, desk.allocated, stats.freed_on_audio_thread
    );
    assert_eq!(desk.allocated, 0);
    assert_eq!(stats.freed_on_audio_thread, 0);
    assert_eq!(
        desk.came_back, sent,
        "each block comes back, or what it replaced"
    );
    // No gap: some of the twelve tracks sound at all times.
    for (i, part) in desk.left[96_000..].chunks(4_800).enumerate() {
        let level = part.iter().fold(0.0f32, |a, x| a.max(x.abs()));
        assert!(level > 1e-3, "silence {:.1} s in", 2.0 + i as f32 * 0.1);
    }
}

/// A sine, softly started and let go.
fn sine() -> String {
    let mut doc = PatchDoc::new("Sine");
    let nodes = doc.nodes();
    let find = |kind: &str| {
        let node = nodes.iter().find(|n| n.type_name == kind);
        node.unwrap_or_else(|| panic!("no {kind}")).id.clone()
    };
    let (osc, env) = (find("oscillator"), find("envelope"));
    doc.set_param(&osc, "waveform", &json!(0)).unwrap();
    doc.set_param(&env, "attack", &json!(0.03)).unwrap();
    doc.set_param(&env, "release", &json!(0.05)).unwrap();
    doc.to_json()
}

#[test]
fn dragged_sines_make_no_step_that_is_not_theirs() {
    let patches = vec![sine()];
    let mut still = Desk::new(song(&patches));
    still.run(400 + 8 * 375);
    let mut moved = Desk::new(song(&patches));
    moved.run(400);
    for frame in 0..8 * 60 {
        for track in [frame / 60 % TRACKS, (frame / 90 + 5) % TRACKS] {
            let mut data = clip_of(track, frame % 97);
            if let SongData::Clip { clip, .. } = &mut data {
                *clip = Some(Arc::new(ClipPlay::of_notes(1, notes(track, frame % 97))));
            }
            moved.data(data);
        }
        moved.run(if frame % 4 == 0 { 7 } else { 6 });
    }
    let step = |sound: &[f32]| {
        let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        steps.fold(0.0f32, f32::max)
    };
    let (still, moved) = (step(&still.left), step(&moved.left));
    println!("largest step between samples: {still:.4} as written, {moved:.4} while dragged");
    // (As many notes at once, at pitches that differ a little.)
    assert!(moved < 1.5 * still, "{moved} against {still}");
}

#[test]
fn the_price_of_the_biggest_clip() {
    let patches = vec![sine()];
    let mut desk = Desk::new(song(&patches));
    let big = |shift: u16| {
        let note = |i: u16| Note {
            tick: i * 3 + shift,
            len: 700,
            pitch: 30 + (i % 64) as u8,
            vel: 90,
            mute: false,
            id: i as u32 + 1,
            play: cubed_tracker::native::tab::Play::default(),
        };
        SongData::Clip {
            pattern: 0,
            track: 0,
            clip: Some(Arc::new(ClipPlay::of_notes(
                1,
                (0..4_096).map(note).collect(),
            ))),
        }
    };
    desk.data(big(0));
    desk.run(800);
    // The exchange, and the block after it, in which the notes that sound are looked up.
    let mut blocks = (Vec::new(), Vec::new());
    for i in 0..400u16 {
        let data = Box::new(big(i / 4 % 3));
        let start = Instant::now();
        let edited = i % 4 == 0;
        if edited {
            desk.mixer.apply(Command::SongData { voice: VOICE, data });
        }
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        desk.mixer.process(&mut l, &mut r);
        let took = start.elapsed().as_secs_f64() * 1e6;
        if edited {
            blocks.0.push(took);
        } else {
            blocks.1.push(took);
        }
        desk.mixer.take_returned(drop);
    }
    let middle = |list: &mut Vec<f64>| {
        list.sort_by(f64::total_cmp);
        list[list.len() / 2]
    };
    let (with, without) = (middle(&mut blocks.0), middle(&mut blocks.1));
    println!(
        "a clip of 4,096 notes: {:.1} us to exchange it (budget 50); a block takes {without:.1} us",
        with - without
    );
}
