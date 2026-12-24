//! MIDI files as songs of the mixer, and the synth played live: the transport,
//! the times of the notes, loops, mutes, the end.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod midi_bank;
#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::sync::Arc;
use std::time::{Duration, Instant};

use cubed_midi::{Meta, MidiFile, Sequence, TextKind, Track};
use cubed_mixer::midi::{
    LiveSounds, MidiBank, MidiSongPlayer, MidiSynthSource, SynthOptions, BLOCK,
};
use cubed_mixer::songs::{open_midi, open_song, SongFormat, SongOptions, SongPlayer, PLAYER_CHUNK};
use cubed_mixer::{SongControl, SongLoop, SongStatus, Source, SourceEvent};
use midi_bank::{bank, largest_step, FULL, LEVEL, RATE};
use midi_songs::{cc, off, on, program, QUARTER};
use serde_json::json;

const Q: u64 = QUARTER as u64;

/// Program 0 and, at half the level, 1; a drum that is a gate as well.
fn test_bank() -> MidiBank {
    bank(
        json!([
            {"program": 0, "patch": "steady"},
            {"program": 1, "patch": "steady", "gain": 0.5},
        ]),
        json!([{"key": 36, "patch": "steady", "set": [["Env", "decay", 0.05], ["Env", "sustain", 0]]}]),
    )
}

/// A track that starts at full volume, panned to the left.
fn track(channels: &[u8]) -> Track {
    let mut track = Track::new();
    for channel in channels {
        for (controller, value) in [(7, 127), (11, 127), (10, 0)] {
            track.add(0, cc(*channel, controller, value));
        }
    }
    track
}

fn player(track: Track) -> MidiSongPlayer {
    let sequence = Arc::new(Sequence::new(&MidiFile::single(QUARTER, track)));
    MidiSongPlayer::new(sequence, &test_bank(), RATE, &SynthOptions::default()).unwrap()
}

/// Renders `frames` in chunks of `chunk`: the left side over the bank's level.
fn render(player: &mut MidiSongPlayer, frames: usize, chunk: usize) -> Vec<f32> {
    let mut out = Vec::new();
    while out.len() < frames {
        let n = chunk.min(frames - out.len());
        let (mut left, mut right) = (vec![0.0; n], vec![0.0; n]);
        player.render(&mut left, &mut right);
        out.extend(left.iter().map(|x| x / LEVEL));
    }
    out
}

/// Where the sound goes above and below a quarter of a full note.
fn edges(sound: &[f32]) -> Vec<(usize, bool)> {
    let mut on = false;
    let mut found = Vec::new();
    for (i, x) in sound.iter().enumerate() {
        if (*x > FULL / 4.0) != on {
            on = !on;
            found.push((i, on));
        }
    }
    found
}

#[test]
fn every_note_plays_at_the_time_that_is_written() {
    let mut track = track(&[0]);
    track.add(0, Meta::bpm(97.0));
    let mut notes = Vec::new();
    for i in 0..40u64 {
        // Odd places and lengths, through three tempos.
        let (at, length) = (i * 313, 101 + i % 7 * 10);
        track.note(at, length, 0, 60, 127);
        notes.push((at, at + length));
    }
    track.add(4000, Meta::bpm(180.5));
    track.add(9000, Meta::bpm(61.0));
    for chunk in [128, 100, PLAYER_CHUNK - 1] {
        let mut player = player(track.clone());
        player.set_looped(false);
        let tempo = player.sequence().tempo().clone();
        player.control(SongControl::Play);
        let sound = render(&mut player, 816_000, chunk);
        let heard = edges(&sound);
        assert_eq!(heard.len(), 80);
        // How late the patch itself is.
        let frame = |tick: u64| (tempo.seconds_at(tick) * RATE as f64).round() as i64;
        let late = |edge: usize, tick: u64| heard[edge].0 as i64 - frame(tick);
        let (start, end) = (late(0, notes[0].0), late(1, notes[0].1));
        assert!(start.abs() < 40 && end.abs() < 10, "{start} {end}");
        for (i, (on, off)) in notes.iter().enumerate() {
            assert!((late(2 * i, *on) - start).abs() <= 1, "start of note {i}");
            assert!((late(2 * i + 1, *off) - end).abs() <= 1, "end of note {i}");
        }
    }
}

/// Four bars that change their volume, program and bend as they go.
fn changing() -> Track {
    let mut track = track(&[0]);
    for bar in 0..4u64 {
        let at = bar * 4 * Q;
        track.add(at + Q, cc(0, 7, 127 - 20 * bar as u8));
        if bar == 1 {
            track.add(at + 2 * Q, program(0, 1));
        }
        for beat in 0..4 {
            track.note(at + beat * Q, Q / 2, 0, 60, 127);
        }
    }
    track
}

#[test]
fn a_seek_is_the_same_as_playing_up_to_there() {
    let mut whole = player(changing());
    whole.control(SongControl::Play);
    let whole = render(&mut whole, 4 * 96_000, 128);
    for (bar, row) in [(1, 0), (2, 0), (3, 4), (0, 8)] {
        for playing in [false, true] {
            let mut jumped = player(changing());
            if playing {
                jumped.control(SongControl::Play);
                // A place where nothing sounds: a note would first fade out.
                render(&mut jumped, 128 * 150, 128);
            }
            jumped.control(SongControl::Seek { order: bar, row });
            jumped.control(SongControl::Play);
            let sound = render(&mut jumped, 90_000, 128);
            let from = bar as usize * 96_000 + row as usize * 6_000;
            // The level of a beat is told in its middle.
            for beat in 0..3 {
                for into in [100, 6_000, 11_900, 12_100, 20_000] {
                    let at = beat * 24_000 + into;
                    let (a, b) = (sound[at], whole.get(from + at).copied().unwrap_or(0.0));
                    assert!(
                        (a - b).abs() < 1e-3,
                        "bar {bar} row {row} at {at}: {a} for {b}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_seek_out_of_a_held_note_does_not_click() {
    let mut long = track(&[0]);
    long.note(0, 16 * Q, 0, 60, 127);
    long.note(20 * Q, Q, 0, 62, 127);
    let mut player = player(long);
    player.set_looped(false);
    player.control(SongControl::Play);
    render(&mut player, 10_000, 128);
    player.control(SongControl::Seek { order: 6, row: 0 });
    let sound = render(&mut player, 4_000, 128);
    assert!(
        largest_step(&sound) < 1.05 * FULL / 96.0,
        "{}",
        largest_step(&sound)
    );
    assert_eq!(sound[3_999], 0.0);
}

#[test]
fn a_loop_goes_round_by_the_points_of_the_file() {
    let mut track = track(&[0]);
    track.note(0, Q / 2, 0, 60, 127);
    track.add(2 * Q, Meta::Text(TextKind::Marker, b"loopStart".to_vec()));
    track.note(2 * Q, Q, 0, 60, 127);
    track.add(4 * Q, Meta::Text(TextKind::Marker, b"loopEnd".to_vec()));
    track.note(6 * Q, Q, 0, 60, 127);
    let mut song = player(track.clone());
    song.control(SongControl::Play);
    let sound = render(&mut song, 24_000 * 9, 128);
    let starts: Vec<usize> = edges(&sound)
        .iter()
        .filter(|e| e.1)
        .map(|e| e.0 / 24_000)
        .collect();
    assert_eq!(starts, [0, 2, 4, 6, 8], "beats 2 and 3 over and over");
    assert!(!song.ended());

    // Not looped, it goes on past them to its end.
    let mut song = player(track.clone());
    song.set_looped(false);
    song.control(SongControl::Play);
    let sound = render(&mut song, 24_000 * 9, 128);
    let starts: Vec<usize> = edges(&sound)
        .iter()
        .filter(|e| e.1)
        .map(|e| e.0 / 24_000)
        .collect();
    assert_eq!(starts, [0, 2, 6]);
    assert!(song.ended());

    // A range by hand, in sixteenths, and then the song again.
    let mut song = player(track);
    song.control(SongControl::Loop(SongLoop::Range {
        order: 0,
        row0: 0,
        row1: 3,
    }));
    song.control(SongControl::Play);
    let sound = render(&mut song, 24_000 * 4, 128);
    assert_eq!(edges(&sound).iter().filter(|e| e.1).count(), 4);
}

#[test]
fn channels_are_muted_and_soloed() {
    let mut three = track(&[0, 1, 2]);
    for (channel, velocity) in [(0u8, 127u8), (1, 90), (2, 64)] {
        three.note(0, 40 * Q, channel, 60, velocity);
    }
    let level = |velocity: f32| FULL * (velocity / 127.0).powi(2);
    let (a, b, c) = (level(127.0), level(90.0), level(64.0));
    let mut song = player(three);
    song.control(SongControl::Play);
    let now = |song: &mut MidiSongPlayer| render(song, 2048, 128)[2047];
    assert!((now(&mut song) - (a + b + c)).abs() < 1e-3);
    song.control(SongControl::Mute {
        channel: 0,
        on: true,
    });
    assert!((now(&mut song) - (b + c)).abs() < 1e-3);
    let mut levels = [0.0; 16];
    song.levels(&mut levels);
    assert!(levels[1] > 0.0 && levels[3] == 0.0, "{levels:?}");
    song.control(SongControl::Solo {
        channel: 2,
        on: true,
    });
    assert!((now(&mut song) - c).abs() < 1e-3);
    song.control(SongControl::Solo {
        channel: 2,
        on: false,
    });
    song.control(SongControl::MuteMask(0));
    assert!((now(&mut song) - (a + b + c)).abs() < 1e-3);
    // Out of range is nothing.
    song.control(SongControl::Mute {
        channel: 200,
        on: true,
    });
    assert!((now(&mut song) - (a + b + c)).abs() < 1e-3);
}

#[test]
fn the_transport_says_where_it_is() {
    let mut song = player(changing());
    assert!(!song.status().playing);
    render(&mut song, 48_000, 128);
    assert_eq!(song.status().order, 0, "stopped, it waits");
    song.control(SongControl::Play);
    let expect = |status: SongStatus, order: u16, row: u16| {
        assert_eq!(
            (status.playing, status.order, status.row),
            (true, order, row)
        );
    };
    // A bar is two seconds at 120 bpm.
    render(&mut song, 96_000 + 6_000 * 5 + 600, 128);
    expect(song.status(), 1, 5);
    assert_eq!((song.status().tempo, song.status().rows), (120, 21));
    song.control(SongControl::Timing {
        speed: 0,
        tempo: 240,
    });
    assert_eq!(song.status().tempo, 240);
    render(&mut song, 48_000, 128);
    expect(song.status(), 2, 5);
    song.control(SongControl::Timing { speed: 0, tempo: 0 });
    assert_eq!(song.status().tempo, 120);
    song.control(SongControl::Stop);
    let sound = render(&mut song, 48_000, 128);
    assert!(sound[1000..].iter().all(|x| *x == 0.0));
    assert_eq!((song.status().playing, song.status().order), (false, 2));
    song.control(SongControl::Play);
    render(&mut song, 128, 128);
    expect(song.status(), 2, 5);
}

#[test]
fn a_preview_is_heard_on_a_stopped_song_and_through_a_mute() {
    let mut song = player(changing());
    assert_eq!(song.instruments().len(), 2);
    song.control(SongControl::MuteMask(!0));
    song.control(SongControl::PreviewOn {
        instrument: 1,
        note: 64,
        velocity: 1.0,
        duration: 9_600,
    });
    let sound = render(&mut song, 24_000, 128);
    assert!(
        sound[8_000] > 0.1 && sound[12_000] == 0.0,
        "{} {}",
        sound[8_000],
        sound[12_000]
    );
    for instrument in [0, 3, 255] {
        song.control(SongControl::PreviewOn {
            instrument,
            note: 64,
            velocity: 1.0,
            duration: 0,
        });
        assert!(render(&mut song, 1024, 128).iter().all(|x| *x == 0.0));
    }
}

fn options(looped: bool) -> SongOptions {
    SongOptions {
        looped,
        ..SongOptions::default()
    }
}

/// Runs a voice for `seconds`, or until it ends; how long it ran and its peak in
/// the last 512 frames.
fn run(source: &mut dyn Source, seconds: f64) -> (f64, f32) {
    let mut frames = 0;
    let mut last = 0.0f32;
    while (frames as f64) < seconds * RATE as f64 {
        let (mut left, mut right) = ([0.0; 512], [0.0; 512]);
        let more = source.render(&mut left, &mut right);
        frames += 512;
        last = left.iter().fold(0.0, |a, x| a.max(x.abs()));
        if !more {
            break;
        }
    }
    (frames as f64 / RATE as f64, last)
}

#[test]
fn a_song_ends_when_its_last_note_has_rung_out() {
    let mut track = track(&[0]);
    track.note(0, Q, 0, 60, 127);
    let bytes = MidiFile::single(QUARTER, track).write();
    let ringing = |release: f64| {
        let set = json!([["Env", "release", release]]);
        bank(
            json!([{"program": 0, "patch": "steady", "set": set}]),
            json!([]),
        )
    };
    let synth = SynthOptions::default();
    let open = |bank: &MidiBank, looped: bool, stopped: bool| {
        open_midi(&bytes, bank, RATE, options(looped), stopped, &synth).unwrap()
    };
    let (short, _) = run(open(&ringing(0.0), false, false).as_mut(), 20.0);
    assert!((0.6..1.2).contains(&short), "{short}");
    let (long, last) = run(open(&ringing(2.0), false, false).as_mut(), 20.0);
    assert!((1.5..4.0).contains(&long), "{long}");
    assert!(last < 1e-3, "not cut: {last}");
    let (looped, _) = run(open(&ringing(0.0), true, false).as_mut(), 5.0);
    assert!(looped >= 5.0);

    // Under control the voice stays, and stops at the top.
    let mut controlled = open(&ringing(0.0), false, true);
    let reader = controlled.song_reader().unwrap();
    controlled.event(SourceEvent::Song(SongControl::Play));
    assert!(run(controlled.as_mut(), 5.0).0 >= 5.0);
    let status = reader.status();
    assert_eq!((status.playing, status.order, status.row), (false, 0, 0));
    controlled.event(SourceEvent::Song(SongControl::Play));
    assert!(run(controlled.as_mut(), 0.2).1 > 0.01, "and plays again");
}

#[test]
fn files_open_by_their_kind() {
    for extension in ["mid", "midi", "kar", "rmi", "MID"] {
        assert_eq!(
            SongFormat::from_extension(extension),
            Some(SongFormat::Midi)
        );
    }
    let bytes = midi_songs::dense(2).write();
    let mut song = open_song(SongFormat::Midi, &bytes, RATE, options(false)).unwrap();
    assert!(run(song.as_mut(), 1.0).1 > 0.0);
    let garbage: [&[u8]; 3] = [b"", b"MThd", &[0x4D; 400]];
    for bytes in garbage {
        assert!(open_song(SongFormat::Midi, bytes, RATE, options(false)).is_err());
    }
    // A file cut off in the middle plays as far as it goes, or says why not.
    for cut in (0..bytes.len()).step_by(997) {
        let _ = MidiFile::parse(&bytes[..cut]);
    }
}

// ----- live -----------------------------------------------------------------

fn live(sounds: &LiveSounds) -> MidiSynthSource {
    let mut source =
        MidiSynthSource::build(&test_bank(), sounds, RATE, &SynthOptions::default()).unwrap();
    for channel in 0..2 {
        for (controller, value) in [(7, 127), (10, 0)] {
            source.event(SourceEvent::Midi([0xB0 | channel, controller, value]));
        }
    }
    source
}

fn listen(source: &mut MidiSynthSource, frames: usize) -> Vec<f32> {
    let mut out = Vec::new();
    while out.len() < frames {
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        assert!(
            source.render(&mut left, &mut right),
            "a live synth does not end"
        );
        out.extend(left.iter().map(|x| x / LEVEL));
    }
    out
}

#[test]
fn a_live_synth_plays_the_messages_it_is_sent() {
    let sounds = LiveSounds::new()
        .program(0, (0, 0), 1)
        .program(1, (0, 0), 0);
    let mut synth = live(&sounds);
    // It starts on the first program of each channel.
    synth.event(SourceEvent::Midi([0x90, 60, 127]));
    assert!((listen(&mut synth, 1024)[1000] - 0.5 * FULL).abs() < 1e-3);
    synth.event(SourceEvent::Midi([0x91, 60, 127]));
    assert!((listen(&mut synth, 1024)[1000] - 1.5 * FULL).abs() < 1e-3);
    synth.event(SourceEvent::Midi([0x80, 60, 0]));
    assert!((listen(&mut synth, 1024)[1000] - FULL).abs() < 1e-3);
    synth.event(SourceEvent::AllNotesOff);
    assert_eq!(listen(&mut synth, 1024)[1000], 0.0);
    // Not a message.
    synth.event(SourceEvent::Midi([12, 60, 127]));
    assert_eq!(listen(&mut synth, 1024)[1000], 0.0);
    assert!(synth.player().missing().list().is_empty());
}

#[test]
fn any_channel_can_have_a_drum_kit() {
    let sounds = LiveSounds::new().kit(1, 0, 1 << 36).kit(9, 0, 1 << 36);
    let mut synth = live(&sounds);
    for channel in [1, 9] {
        synth.event(SourceEvent::Midi([0x90 | channel, 36, 127]));
        let struck = listen(&mut synth, 1024);
        let top = struck.iter().fold(0.0f32, |a, x| a.max(*x));
        assert!(top > 0.1, "channel {channel}: {top}");
        listen(&mut synth, 24_000);
    }
}

#[test]
fn a_live_synth_plays_the_notes_other_synths_play() {
    let mut synth = live(&LiveSounds::new().program(0, (0, 0), 0));
    for (note, duration) in [(60, 3_000), (62, 5_050), (64, 0)] {
        synth.event(SourceEvent::NoteOn {
            note,
            velocity: 1.0,
            duration,
        });
    }
    let sound = listen(&mut synth, 9_000);
    for (at, notes) in [
        (2_900, 3.0),
        (3_040, 2.0),
        (5_000, 2.0),
        (5_090, 1.0),
        (8_000, 1.0),
    ] {
        assert!(
            (sound[at] - notes * FULL).abs() < 2e-3,
            "at {at}: {}",
            sound[at]
        );
    }
    synth.event(SourceEvent::NoteOff { note: 64 });
    assert_eq!(listen(&mut synth, 1024)[1000], 0.0);
}

#[test]
fn a_timed_note_does_not_end_a_later_one_of_its_key() {
    let mut source = live(&LiveSounds::new().program(0, (0, 0), 0));
    source.event(SourceEvent::NoteOn {
        note: 60,
        velocity: 1.0,
        duration: 9_600,
    });
    listen(&mut source, 1_024);
    // The same key by a cable: up, and down for good, before that time is over.
    source.event(SourceEvent::Midi([0x80, 60, 64]));
    listen(&mut source, 1_024);
    source.event(SourceEvent::Midi([0x90, 60, 127]));
    let sound = listen(&mut source, 24_000);
    assert!(sound[1_000] > 0.0 && sound[23_000] == sound[1_000]);
}

#[test]
fn the_sounds_of_a_live_synth_are_read_from_json() {
    let sounds = LiveSounds::parse(
        r#"{"programs": [{"channel": 0, "program": 4, "bank": 8}, {"channel": 3, "program": 2, "bank": [1, 2]}],
            "kits": [{"channel": 9, "keys": [36, 38]}]}"#,
    )
    .unwrap();
    let expected = LiveSounds::new()
        .program(0, (8, 0), 4)
        .program(3, (1, 2), 2)
        .kit(9, 0, 1 << 36 | 1 << 38);
    assert_eq!(sounds, expected);
    for (wrong, says) in [
        ("[", "JSON"),
        (r#"{"programs": 1}"#, "programs"),
        (r#"{"programs": [{"program": 1}]}"#, "channel"),
        (r#"{"programs": [{"channel": 0}]}"#, "program"),
        (
            r#"{"programs": [{"channel": 16, "program": 1}]}"#,
            "0 to 15",
        ),
        (r#"{"programs": [{"channel": 9, "program": 1}]}"#, "drums"),
        (r#"{"kits": [{"channel": 9, "keys": [128]}]}"#, "keys"),
    ] {
        let why = LiveSounds::parse(wrong).unwrap_err();
        assert!(why.contains(says), "{wrong}: {why}");
    }
}

// ----- what it costs --------------------------------------------------------

/// Sixteen kilobytes that ask for all programs on all channels, some 2000 engines.
#[test]
fn a_file_that_asks_for_everything_gets_a_synth_of_a_bounded_size() {
    let programs: Vec<_> = (0..128)
        .map(|p| json!({"program": p, "patch": "steady", "polyphony": 1}))
        .collect();
    let bank = bank(json!(programs), json!([{"key": 36, "patch": "steady"}]));
    let mut tracks = Vec::new();
    for channel in 0..16 {
        let mut track = Track::new();
        for number in 0..128 {
            let at = number as u64 * 9;
            track.add(at, program(channel, number));
            track.note(at, 9, channel, 36, 127);
        }
        tracks.push(track);
    }
    let sequence = Arc::new(Sequence::new(&MidiFile::parallel(Q as u16, tracks)));
    let options = SynthOptions::default();
    let mut song = MidiSongPlayer::new(sequence, &bank, RATE, &options).unwrap();
    assert!(song.synth().engines() <= 200, "{}", song.synth().engines());
    // What was left out is played by something near it.
    song.control(SongControl::Play);
    render(&mut song, 24_000, 128);
    assert!(song.synth().levels().iter().all(|level| *level > 0.0));
    assert!(!song.missing().list().is_empty());
}

/// The fastest of a few runs of each block, so that other programs on the
/// machine do not count.
#[test]
fn a_dense_song_plays_faster_than_real_time() {
    let bank = bank(
        json!([{"program": 0, "patch": "tone", "polyphony": 16,
            "set": [["Env", "release", 0.4]], "reverb": 1.0}]),
        json!([{"key": 36, "patch": "tone"}, {"key": 38, "patch": "tone"}, {"key": 42, "patch": "tone"}]),
    );
    let mut file = midi_songs::dense(4);
    for track in &mut file.tracks {
        for event in &mut track.events {
            // One instrument for all: this is about the synth, not a bank.
            if let cubed_midi::EventKind::Message(cubed_midi::Message::ProgramChange {
                program,
                ..
            }) = &mut event.kind
            {
                *program = 0;
            }
        }
    }
    let sequence = Arc::new(Sequence::new(&file));
    let mut best: Vec<Duration> = Vec::new();
    let mut most = 0;
    for _ in 0..4 {
        let options = SynthOptions::default();
        let mut song = MidiSongPlayer::new(sequence.clone(), &bank, RATE, &options).unwrap();
        song.control(SongControl::Play);
        for block in 0..2_000 {
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let started = Instant::now();
            song.render(&mut left, &mut right);
            let took = started.elapsed();
            match best.get_mut(block) {
                Some(best) => *best = took.min(*best),
                None => best.push(took),
            }
            most = most.max(song.synth().voices());
        }
    }
    assert!(most > 50 && most <= 64, "{most} voices");
    let budget = BLOCK as f64 / RATE as f64;
    let mean = best.iter().sum::<Duration>().as_secs_f64() / best.len() as f64;
    let worst = best.iter().max().unwrap().as_secs_f64();
    println!(
        "mean {:.1} %, worst {:.1} %",
        100.0 * mean / budget,
        100.0 * worst / budget
    );
    assert!(
        mean < budget && worst < 2.0 * budget,
        "mean {mean}, worst {worst}"
    );
}

/// Real files, where `CUBED_MIDI_FILES` names a folder of them: each plays on the
/// crate's bank from start to end.
#[test]
fn real_files_play_to_their_end() {
    let Ok(folder) = std::env::var("CUBED_MIDI_FILES") else {
        return;
    };
    let mut played = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if SongFormat::from_extension(extension) != Some(SongFormat::Midi) {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let name = path.display();
        let bank = MidiBank::general_midi();
        let synth = SynthOptions::default();
        let mut song = MidiSongPlayer::open(&bytes, bank, RATE, 0, &synth).unwrap();
        song.set_looped(false);
        song.control(SongControl::Play);
        let duration = song.sequence().duration();
        let (mut frames, mut top) = (0usize, 0.0f32);
        while !song.ended() {
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            song.render(&mut left, &mut right);
            top = left.iter().chain(&right).fold(top, |a, x| a.max(x.abs()));
            frames += BLOCK;
            let seconds = frames as f64 / RATE as f64;
            assert!(seconds < duration + 13.0, "{name} does not end");
        }
        assert!(top > 0.05 && top < 1.0, "{name}: peak {top}");
        assert!(frames as f64 / RATE as f64 > duration, "{name} is cut off");
        played += 1;
    }
    assert!(played > 0, "no MIDI files there");
}

#[test]
fn drums_and_notes_of_a_file_reach_their_parts() {
    let mut both = track(&[0, 9]);
    both.add(0, on(9, 36, 127));
    both.add(Q, off(9, 36));
    both.note(2 * Q, Q, 0, 60, 127);
    let mut song = player(both);
    assert_eq!(song.synth().engines(), 2);
    let names: Vec<(u8, bool)> = song.instruments().map(|i| (i.channel, i.drums)).collect();
    assert_eq!(names, [(0, false), (9, true)]);
    song.control(SongControl::Play);
    let sound = render(&mut song, 72_000, 128);
    let starts: Vec<usize> = edges(&sound)
        .iter()
        .filter(|e| e.1)
        .map(|e| e.0 / 1000)
        .collect();
    assert_eq!(starts, [0, 48]);
}
