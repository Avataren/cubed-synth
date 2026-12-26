//! A song with recordings in rough hands: whatever is sent to it, in any order and at any time,
//! it neither stops the audio thread nor blows up, and its memory stays what it was.

#![cfg(feature = "songs")]

#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::sync::Arc;

use cubed_midi::{MidiFile, Sequence, Track};
use cubed_mixer::midi::{MidiBank, MidiSongPlayer, Recordings, SynthOptions, BLOCK};
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::{SongControl, SongLoop, SourceEvent};
use midi_songs::{cc, program, QUARTER};

/// Numbers that look random and are the same each time (xorshift).
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Four bars on fifteen channels, all of it notes that come again: long and short ones, under a
/// pedal and not, two channels with the same program, and drums that cut each other.
fn busy() -> MidiFile {
    const PROGRAMS: [u8; 15] = [0, 48, 57, 57, 16, 24, 61, 73, 40, 9, 4, 11, 52, 33, 30];
    let beat = QUARTER as u64;
    let mut track = Track::new();
    for (c, sound) in PROGRAMS.into_iter().enumerate() {
        let channel = c as u8 + (c >= 9) as u8;
        track.add(0, program(channel, sound));
        for step in 0..16u64 {
            let length = [beat, beat * 3, beat / 8, beat / 2][(step as usize + c) % 4];
            let key = 40 + c as u8 * 2 + (step % 5) as u8 * 3;
            track.note(
                step * beat,
                length,
                channel,
                key,
                60 + (step * 17 % 60) as u8,
            );
        }
        if c % 4 == 0 {
            track.add(beat * 5, cc(channel, 64, 127));
            track.add(beat * 9, cc(channel, 64, 0));
        }
    }
    for step in 0..32 {
        let key = [36, 42, 38, 46, 49, 44, 36, 57][step as usize % 8];
        track.note(step * beat / 2, beat / 4, 9, key, 90);
    }
    track.end = 16 * beat;
    MidiFile::single(QUARTER, track)
}

fn control(dice: &mut Dice) -> SongControl {
    match dice.below(9) {
        0 if dice.below(4) == 0 => SongControl::Stop,
        0..=3 => SongControl::Play,
        4 => SongControl::Seek {
            order: dice.below(4) as u16,
            row: dice.below(16) as u16,
        },
        5 => SongControl::Timing {
            speed: 0,
            tempo: [0, 30, 90, 200, 255][dice.below(5) as usize],
        },
        6 => SongControl::Loop(SongLoop::Range {
            order: dice.below(3) as u16,
            row0: dice.below(8) as u16,
            row1: dice.below(16) as u16,
        }),
        7 => SongControl::Loop(SongLoop::None),
        _ => SongControl::Looped(dice.below(4) > 0),
    }
}

fn message(dice: &mut Dice) -> [u8; 3] {
    let channel = dice.below(16) as u8;
    let (a, b) = (dice.below(128) as u8, dice.below(128) as u8);
    let controller = [1, 7, 10, 11, 64, 71, 74, 120, 121, 123][dice.below(10) as usize];
    match dice.below(7) {
        0 => [0x90 | channel, a, b],
        1 => [0x80 | channel, a, b],
        2 => [0xA0 | channel, a, b],
        3 => [0xC0 | channel, a, 0],
        4 => [0xD0 | channel, b, 0],
        5 => [0xE0 | channel, a, b],
        _ => [0xB0 | channel, controller, b],
    }
}

#[test]
fn whatever_is_sent_to_it_a_song_with_recordings_goes_on() {
    let sequence = Arc::new(Sequence::new(&busy()));
    // No room at all, room for a few notes, many voices and so few that they are taken from each
    // other all the time.
    for (seed, megabytes, voices) in [(1, 0, 64), (2, 1, 64), (3, 1, 6), (4, 2, 24), (5, 24, 48)] {
        let options = SynthOptions {
            max_voices: voices,
            recordings: Recordings::On { megabytes },
            ..SynthOptions::default()
        };
        let bank = MidiBank::general_midi();
        let mut player = MidiSongPlayer::new(sequence.clone(), bank, 48_000.0, &options).unwrap();
        player.control(SongControl::Play);
        let taken = player.synth().recordings().unwrap().taken;
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15u64.wrapping_mul(seed));
        for _ in 0..12_000 {
            if dice.below(200) == 0 {
                player.control(control(&mut dice));
            }
            // (By hand in every other one: most of what is moved makes a song's notes live.)
            if seed % 2 == 0 && dice.below(60) == 0 {
                player.event(SourceEvent::Midi(message(&mut dice)));
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            player.render(&mut left, &mut right);
            assert!(left.iter().chain(&right).all(|x| x.abs() <= 1.0));
            let now = player.synth().recordings().unwrap();
            assert!(now.taken == taken && now.used <= taken, "{now:?}");
        }
        let now = player.synth().recordings().unwrap();
        assert!(megabytes == 0 || now.played > 0, "{now:?}");
    }
}
