//! Another synth takes over in the middle of a MIDI song: the beat goes on, what is held is held
//! on the new sounds, what was struck long ago is not struck again, and the synth before dies away
//! and comes back to be freed.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod midi_bank;
#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::sync::Arc;

use cubed_midi::{MidiFile, Sequence, Track};
use cubed_mixer::midi::{MidiBank, MidiSongPlayer, SynthOptions};
use cubed_mixer::songs::{SongData, SongPlayer, PLAYER_CHUNK};
use cubed_mixer::SongControl;
use midi_bank::{bank, FULL, LEVEL, RATE};
use midi_songs::{cc, off, on, program, QUARTER};
use serde_json::json;

const Q: u64 = QUARTER as u64;
/// Frames of a quarter at the 120 beats a minute of a file that says nothing.
const BEAT: usize = 24_000;
/// After this the synth before is silent, and can be fetched.
const LEFT: usize = 22_000;

/// Gates one hears, as loud as `gain`: an organ (16), a piano (0) and one voice (80).
fn gates(gain: f64) -> MidiBank {
    bank(
        json!([
            {"program": 0, "patch": "steady", "gain": gain},
            {"program": 16, "patch": "steady", "gain": gain},
            {"program": 80, "patch": "steady", "gain": gain, "mono": true},
        ]),
        json!([{"key": 36, "patch": "steady", "gain": gain}]),
    )
}

/// A track at full volume, panned to the left, of these programs.
fn track(programs: &[u8]) -> Track {
    let mut track = Track::new();
    for (channel, number) in programs.iter().enumerate() {
        let channel = channel as u8;
        for (controller, value) in [(7, 127), (11, 127), (10, 0)] {
            track.add(0, cc(channel, controller, value));
        }
        track.add(0, program(channel, *number));
    }
    track
}

fn player(track: Track) -> MidiSongPlayer {
    player_on(&gates(1.0), track)
}

fn player_on(bank: &MidiBank, track: Track) -> MidiSongPlayer {
    let sequence = Arc::new(Sequence::new(&MidiFile::single(QUARTER, track)));
    let options = SynthOptions::default();
    let mut player = MidiSongPlayer::new(sequence, bank, RATE, &options).unwrap();
    player.set_looped(false);
    player.control(SongControl::Play);
    player
}

/// Renders `frames`: the left side over the bank's level.
fn render(player: &mut MidiSongPlayer, frames: usize) -> Vec<f32> {
    let mut out = Vec::new();
    while out.len() < frames {
        let n = PLAYER_CHUNK.min(frames - out.len());
        let (mut left, mut right) = (vec![0.0; n], vec![0.0; n]);
        player.render(&mut left, &mut right);
        out.extend(left.iter().map(|x| x / LEVEL));
    }
    out
}

/// Another synth for the song; what came back is no synth.
fn change(player: &mut MidiSongPlayer, bank: &MidiBank) {
    let mut data = SongData::Synth(Box::new(player.sounds().build(bank).unwrap()));
    player.deliver(&mut data);
    assert!(matches!(data, SongData::Nothing), "{}", data.name());
}

/// Fetches a synth that is done with; whether there was one.
fn fetch(player: &mut MidiSongPlayer) -> bool {
    let mut data = SongData::Nothing;
    player.deliver(&mut data);
    matches!(data, SongData::Synth(_))
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01 * FULL
}

#[test]
fn a_held_note_goes_on_and_ends_where_it_is_written() {
    let mut track = track(&[16]);
    track.add(0, on(0, 60, 127));
    track.add(4 * Q, off(0, 60));
    track.add(8 * Q, off(0, 60));
    let mut player = player(track);
    let before = render(&mut player, BEAT);
    assert!(close(before[BEAT - 1], FULL), "{}", before[BEAT - 1]);
    change(&mut player, &gates(0.5));
    let after = render(&mut player, 5 * BEAT);
    // It swaps within a block, and nothing falls into a hole.
    let least = after[..BEAT].iter().fold(f32::MAX, |a, b| a.min(*b));
    assert!(least > 0.45 * FULL, "{least}");
    assert!(close(after[LEFT], 0.5 * FULL), "{}", after[LEFT]);
    // Written: four beats.
    let end = after.iter().rposition(|x| *x > 0.1 * FULL).unwrap() + BEAT;
    assert!(end.abs_diff(4 * BEAT) < 600, "{end}");
}

#[test]
fn the_beat_goes_on() {
    // An eighth on every beat, which begin after the change too.
    let song = || {
        let mut track = track(&[16]);
        for beat in 0..8 {
            track.add(beat * Q, on(0, 60, 127));
            track.add(beat * Q + Q / 2, off(0, 60));
        }
        player(track)
    };
    let begins = |sound: &[f32]| -> Vec<usize> {
        let loud = |i: usize| sound[i] > 0.2 * FULL;
        (1..sound.len())
            .filter(|i| loud(*i) && !loud(i - 1))
            .collect()
    };
    let (mut one, mut two) = (song(), song());
    let plain = render(&mut one, 8 * BEAT);
    let mut changed = render(&mut two, 2 * BEAT + 5000);
    change(&mut two, &gates(1.0));
    while changed.len() < 8 * BEAT {
        let frames = 1000.min(8 * BEAT - changed.len());
        changed.extend(render(&mut two, frames));
        assert_eq!(changed.len() as u64, two.status().frames);
    }
    assert_eq!(begins(&plain), begins(&changed));
    let place = |player: &MidiSongPlayer| {
        let status = player.status();
        (status.order, status.row, status.playing)
    };
    assert_eq!(place(&one), place(&two));
}

#[test]
fn a_stroke_of_long_ago_is_not_struck_again() {
    for (at, again) in [(BEAT, false), (5000, true)] {
        let mut track = track(&[0]);
        track.add(0, on(0, 60, 127));
        track.add(8 * Q, off(0, 60));
        let mut player = player(track);
        render(&mut player, at);
        change(&mut player, &gates(1.0));
        let after = render(&mut player, LEFT + 100);
        assert_eq!(after[LEFT] > 0.5 * FULL, again, "{at}: {}", after[LEFT]);
        assert_eq!(player.synth().voices(), again as usize);
    }
}

#[test]
fn a_pedal_holds_on_the_new_sounds_too() {
    let mut track = track(&[16]);
    track.add(0, cc(0, 64, 127));
    track.add(0, on(0, 60, 127));
    track.add(Q / 2, off(0, 60));
    track.add(4 * Q, cc(0, 64, 0));
    track.add(8 * Q, off(0, 60));
    let mut player = player(track);
    render(&mut player, 2 * BEAT);
    change(&mut player, &gates(1.0));
    let after = render(&mut player, 4 * BEAT);
    assert!(close(after[BEAT], FULL), "{}", after[BEAT]);
    assert!(close(after[3 * BEAT], 0.0), "{}", after[3 * BEAT]);
}

#[test]
fn volume_and_mute_stay_as_they_are() {
    let mut track = track(&[16, 16]);
    track.add(0, on(0, 60, 127));
    track.add(0, on(1, 64, 127));
    track.add(Q / 2, cc(0, 7, 64));
    track.add(16 * Q, off(0, 60));
    let mut player = player(track);
    player.control(SongControl::Mute {
        channel: 1,
        on: true,
    });
    let quiet = render(&mut player, BEAT)[BEAT - 1];
    assert!(quiet < 0.5 * FULL, "{quiet}");
    change(&mut player, &gates(1.0));
    let after = render(&mut player, BEAT)[BEAT - 1];
    assert!(close(after, quiet), "{after}, not {quiet}");
    player.control(SongControl::Mute {
        channel: 1,
        on: false,
    });
    let both = render(&mut player, BEAT)[BEAT - 1];
    assert!(both > quiet + 0.9 * FULL, "{both}");
}

#[test]
fn one_voice_goes_back_to_the_key_that_waits() {
    let mut track = track(&[80]);
    track.add(0, on(0, 60, 127));
    track.add(Q / 2, on(0, 67, 127));
    track.add(2 * Q, off(0, 67));
    track.add(4 * Q, off(0, 60));
    track.add(8 * Q, off(0, 60));
    let mut player = player(track);
    render(&mut player, BEAT);
    change(&mut player, &gates(1.0));
    let after = render(&mut player, 4 * BEAT);
    // The upper key is let go of at two beats, the lower one at four.
    assert!(close(after[2 * BEAT], FULL), "{}", after[2 * BEAT]);
    assert!(close(after[3 * BEAT + 2000], 0.0));
}

#[test]
fn the_one_before_comes_back() {
    let mut track = track(&[16]);
    track.add(0, on(0, 60, 127));
    track.add(32 * Q, off(0, 60));
    let mut player = player(track);
    assert!(!player.is_changing() && !fetch(&mut player));
    render(&mut player, 1000);
    change(&mut player, &gates(0.5));
    assert!(player.is_changing());
    render(&mut player, 256);
    assert!(!fetch(&mut player), "it is still heard");
    render(&mut player, LEFT);
    assert!(fetch(&mut player) && !player.is_changing());
}

#[test]
fn of_several_in_a_hurry_the_last_one_plays() {
    let mut track = track(&[16]);
    track.add(0, on(0, 60, 127));
    track.add(32 * Q, off(0, 60));
    let mut player = player(track);
    render(&mut player, 1000);
    change(&mut player, &gates(0.5));
    render(&mut player, 256);
    // The first one is still dying away, so this one waits, and a third takes its place.
    change(&mut player, &gates(0.7));
    let mut third = SongData::Synth(Box::new(player.sounds().build(&gates(0.25)).unwrap()));
    player.deliver(&mut third);
    assert!(matches!(third, SongData::Synth(_)), "the one nobody heard");
    let sound = render(&mut player, 3 * LEFT);
    assert!(close(sound[3 * LEFT - 1], 0.25 * FULL));
    assert!(fetch(&mut player));
    render(&mut player, 1000);
    assert!(fetch(&mut player) || !player.is_changing());
    render(&mut player, LEFT);
    fetch(&mut player);
    assert!(!player.is_changing());
}

#[test]
fn a_song_that_stands_still_changes_too() {
    let mut track = track(&[16]);
    track.add(2 * Q, on(0, 60, 127));
    track.add(8 * Q, off(0, 60));
    let mut player = player(track);
    render(&mut player, BEAT);
    player.control(SongControl::Stop);
    render(&mut player, BEAT);
    change(&mut player, &gates(0.5));
    let still = render(&mut player, LEFT);
    assert!(still.iter().all(|x| x.abs() < 0.01), "it plays by itself");
    assert!(fetch(&mut player));
    player.control(SongControl::Play);
    let sound = render(&mut player, 2 * BEAT);
    assert!(sound[BEAT / 2].abs() < 0.01);
    assert!(close(sound[2 * BEAT - 1], 0.5 * FULL));
}

/// A second and more after the change a song is as loud as one that was on those sounds all along.
#[test]
fn a_dense_song_is_soon_as_if_it_had_been_so_all_along() {
    let sequence = Arc::new(Sequence::new(&midi_songs::dense(8)));
    let options = SynthOptions::default();
    let bank = cubed_mixer::midi::classic_bank("opl").unwrap().unwrap();
    let new = |bank: &MidiBank| {
        let mut player = MidiSongPlayer::new(sequence.clone(), bank, RATE, &options).unwrap();
        player.control(SongControl::Play);
        player
    };
    let (mut all_along, mut changed) = (new(&bank), new(MidiBank::general_midi()));
    let second = RATE as usize;
    render(&mut all_along, 3 * second);
    render(&mut changed, 3 * second);
    change(&mut changed, &bank);
    render(&mut all_along, 2 * second);
    render(&mut changed, 2 * second);
    assert!(fetch(&mut changed));
    for i in 0..4 {
        let loud = |sound: Vec<f32>| {
            let power: f32 = sound.iter().map(|x| x * x).sum::<f32>() / sound.len() as f32;
            10.0 * power.log10()
        };
        let (a, b) = (
            loud(render(&mut all_along, second)),
            loud(render(&mut changed, second)),
        );
        assert!((a - b).abs() < 1.0, "second {i}: {b} dB, not {a}");
    }
}

/// A tone that goes to the reverb and the chorus.
fn tones() -> MidiBank {
    bank(
        json!([{"program": 16, "patch": "tone", "reverb": 1, "chorus": 1}]),
        json!([]),
    )
}

/// Short notes, two beats apart, that ask for all of the reverb and the chorus, or for none.
fn short_notes(send: u8) -> MidiSongPlayer {
    let mut track = track(&[16]);
    for controller in [91, 93] {
        track.add(0, cc(0, controller, send));
    }
    for n in 0..8 {
        track.add(2 * n * Q, on(0, 60, 100));
        track.add(2 * n * Q + Q / 8, off(0, 60));
    }
    player_on(&tones(), track)
}

/// Without its effects a song is what it would be if it had asked for none, whether it began so or
/// not; and another synth plays it as the one before did.
#[test]
fn a_song_is_played_without_the_effects_it_asks_for() {
    let dry = render(&mut short_notes(0), 16 * BEAT);
    let wet = render(&mut short_notes(127), 16 * BEAT);
    let rest = |sound: &[f32], n: usize| {
        let at = 2 * n * BEAT + BEAT;
        sound[at..at + BEAT / 2]
            .iter()
            .fold(0f32, |a, x| a.max(x.abs()))
    };
    assert!(rest(&wet, 1) > 1e-3, "{}", rest(&wet, 1));
    assert!(rest(&dry, 1) < 1e-5, "{}", rest(&dry, 1));

    let mut off = short_notes(127);
    off.control(SongControl::SendEffects(false));
    assert!(render(&mut off, 16 * BEAT) == dry, "off from the start");

    // Off in the middle of a note: what rings rings out, and nothing clicks.
    let mut song = short_notes(127);
    let mut heard = render(&mut song, 4 * BEAT + 1000);
    song.control(SongControl::SendEffects(false));
    heard.extend(render(&mut song, 6 * BEAT - 1000));
    let step = |sound: &[f32]| {
        sound
            .windows(2)
            .fold(0f32, |a, x| a.max((x[1] - x[0]).abs()))
    };
    assert!(step(&heard) <= step(&wet).max(step(&dry)) * 1.02);
    assert!(rest(&heard, 4) < 0.05 * rest(&wet, 4));
    change(&mut song, &tones());
    heard.extend(render(&mut song, 2 * BEAT));
    assert!(
        rest(&heard, 5) < 0.05 * rest(&wet, 5),
        "on another synth too"
    );
    song.control(SongControl::SendEffects(true));
    heard.extend(render(&mut song, 4 * BEAT));
    assert!(rest(&heard, 7) > 0.5 * rest(&wet, 7), "and on again");
}
