//! A song whose notes come from memory the second time: it sounds as it does without, goes
//! round, jumps, changes its tempo and stays within its memory.

#![cfg(feature = "songs")]

#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::sync::Arc;

use cubed_midi::{Meta, MidiFile, Sequence, Track};
use cubed_mixer::midi::{
    MidiBank, MidiSongPlayer, Recordings, RecordingsStatus, SynthOptions, BLOCK,
};
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::{SongControl, SongLoop, SourceEvent};
use midi_songs::{cc, dense, program, QUARTER};

const RATE: f32 = 48_000.0;
const Q: u64 = QUARTER as u64;

fn player(file: &MidiFile, recordings: Recordings) -> MidiSongPlayer {
    let options = SynthOptions {
        recordings,
        ..SynthOptions::default()
    };
    let sequence = Arc::new(Sequence::new(file));
    let bank = MidiBank::general_midi();
    let mut player = MidiSongPlayer::new(sequence, bank, RATE, &options).unwrap();
    player.control(SongControl::Play);
    player
}

fn render(player: &mut MidiSongPlayer, seconds: f64) -> Vec<f32> {
    let mut out = Vec::new();
    for _ in 0..(seconds * RATE as f64 / BLOCK as f64) as usize {
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        player.render(&mut left, &mut right);
        out.extend(left.iter().zip(&right).map(|(l, r)| 0.5 * (l + r)));
    }
    assert!(out.iter().all(|x| x.abs() <= 1.0));
    out
}

fn status(player: &MidiSongPlayer) -> RecordingsStatus {
    player.synth().recordings().unwrap()
}

/// Two bars at 120 bpm: a xylophone in quarters, an ocarina in notes of several lengths under a
/// pedal, a flute whose wheel moves, and drums.
fn tune() -> MidiFile {
    let mut track = Track::new();
    track.add(0, Meta::bpm(120.0));
    for (channel, sound) in [(0, 13), (1, 79), (2, 73)] {
        track.add(0, program(channel, sound));
        track.add(0, cc(channel, 91, 0));
    }
    track.add(0, cc(9, 91, 0));
    for beat in 0..8 {
        let at = beat * Q;
        track.note(at, Q / 2, 0, 60 + (beat % 4) as u8, 90);
        track.note(at, Q / (1 + beat % 3), 1, 72, 90);
        track.note(at, Q / 2, 9, 42, 100);
        track.add(at + 1, cc(1, 64, if beat % 4 < 2 { 127 } else { 0 }));
    }
    track.note(0, 4 * Q, 2, 76, 90);
    track.add(Q, cc(2, 1, 100));
    track.add(5 * Q, cc(2, 1, 0));
    track.note(6 * Q, Q, 2, 76, 90);
    track.end = 8 * Q;
    MidiFile::single(QUARTER, track)
}

/// The power of each twentieth of a second, in dB.
fn levels(sound: &[f32]) -> Vec<f32> {
    let power = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32;
    let window = RATE as usize / 20;
    sound
        .chunks(window)
        .map(|x| 10.0 * (power(x) + 1e-10).log10())
        .collect()
}

#[test]
fn without_recordings_there_is_nothing_of_them() {
    assert_eq!(SynthOptions::default().recordings, Recordings::Off);
    let mut player = player(&tune(), Recordings::Off);
    render(&mut player, 0.1);
    assert!(player.synth().recordings().is_none());
}

#[test]
fn the_rounds_sound_like_those_of_a_live_song() {
    let mut live = player(&tune(), Recordings::Off);
    let mut kept = player(&tune(), Recordings::On { megabytes: 32 });
    for round in 0..4 {
        let (a, b) = (
            levels(&render(&mut live, 4.0)),
            levels(&render(&mut kept, 4.0)),
        );
        let top = a.iter().fold(-100.0f32, |a, x| a.max(*x));
        for (i, (a, b)) in a.iter().zip(&b).enumerate() {
            // (What is left between two strokes is another thing each time.)
            if *a < top - 15.0 {
                continue;
            }
            assert!((a - b).abs() < 2.5, "round {round}, {i}/20 s: {a} {b}");
        }
        let mean = a.iter().zip(&b).map(|(a, b)| b - a).sum::<f32>() / a.len() as f32;
        assert!(mean.abs() < 0.4, "round {round}: {mean} dB");
    }
    let notes = status(&kept);
    let all = notes.played + notes.kept + notes.live;
    assert!(all > 100, "{notes:?}");
    assert!(notes.played * 10 > all * 6, "{notes:?}");
    // The flute's first note, whose wheel moves, is live each time.
    assert!(notes.live >= 4, "{notes:?}");
}

#[test]
fn the_same_song_and_seed_give_the_same_samples() {
    let file = tune();
    let on = Recordings::On { megabytes: 8 };
    let (mut a, mut b) = (player(&file, on), player(&file, on));
    assert!(render(&mut a, 9.0) == render(&mut b, 9.0));
}

#[test]
fn memory_is_what_was_asked_for_and_all_of_it_at_the_start() {
    let mut one = player(&dense(4), Recordings::On { megabytes: 1 });
    let start = status(&one);
    assert!(start.taken > 900_000 && start.taken <= 1_000_000);
    assert_eq!((start.used, start.takes), (0, 0));
    for _ in 0..12 {
        render(&mut one, 1.0);
        let now = status(&one);
        assert!(now.taken == start.taken && now.used <= now.taken);
    }
    assert!(status(&one).live > 0, "it is full");
    // None at all is a song without recordings that counts its notes.
    let mut none = player(&tune(), Recordings::On { megabytes: 0 });
    render(&mut none, 5.0);
    assert_eq!((status(&none).kept, status(&none).played), (0, 0));
}

#[test]
fn jumps_loops_tempos_and_messages_by_hand_leave_the_song_whole() {
    let mut player = player(&dense(4), Recordings::On { megabytes: 16 });
    let controls = [
        SongControl::Seek { order: 2, row: 3 },
        SongControl::Loop(SongLoop::Range {
            order: 1,
            row0: 2,
            row1: 9,
        }),
        SongControl::Timing {
            speed: 0,
            tempo: 200,
        },
        SongControl::Stop,
        SongControl::Seek { order: 0, row: 0 },
        SongControl::Play,
        SongControl::Timing { speed: 0, tempo: 0 },
        SongControl::Loop(SongLoop::None),
        SongControl::Looped(false),
        SongControl::Seek { order: 0, row: 5 },
        SongControl::Looped(true),
    ];
    let mut before = 0;
    for control in controls {
        player.control(control);
        for by_hand in [
            [0xE1, 0, 90],
            [0xB4, 1, 100],
            [0xB0, 74, 20],
            [0x90, 60, 100],
            [0xE1, 0, 64],
            [0xB4, 1, 0],
        ] {
            player.event(SourceEvent::Midi(by_hand));
            render(&mut player, 0.21);
        }
        let played = status(&player).played;
        assert!(played >= before);
        before = played;
    }
    assert!(before > 100, "{:?}", status(&player));
}

#[test]
fn a_song_that_does_not_go_round_still_ends() {
    let mut player = player(&tune(), Recordings::On { megabytes: 8 });
    player.set_looped(false);
    render(&mut player, 3.9);
    assert!(!player.ended());
    render(&mut player, 10.0);
    assert!(player.ended());
    let notes = status(&player);
    assert!(notes.played > 0, "{notes:?}");
}
