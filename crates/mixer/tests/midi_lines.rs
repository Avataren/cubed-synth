//! Winds whose notes go on from one another: which notes share a voice, in a song and live, what
//! they sound like there, and that none is left behind.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod midi_bank;
#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::sync::Arc;

use cubed_midi::{Message, MidiFile, Sequence, Track};
use cubed_mixer::midi::{MidiBank, MidiSongPlayer, MidiSynth, Recordings, SynthOptions, BLOCK};
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;
use midi_bank::{bank, cents, frequency, play, synth, LEVEL, RATE};
use midi_songs::{cc, off, on};
use serde_json::json;

/// Two a second: a tick is a millisecond.
const QUARTER: u16 = 500;
/// Frames of a millisecond.
const MS: usize = 48;

/// A sine that is blown, with its own release after the key: what is left of a note is a voice.
fn blown() -> MidiBank {
    bank(
        json!([{"program": 0, "patch": "tone", "line": 12, "polyphony": 6,
            "set": [["Env", "release", 0.3]]}]),
        json!([]),
    )
}

type Notes<'a> = &'a [(u64, u64, u8, u8)];

/// A song of notes: when they begin and end, in ms, key and velocity.
fn song(
    bank: &MidiBank,
    notes: Notes,
    more: &[(u64, Message)],
    options: &SynthOptions,
) -> MidiSongPlayer {
    let mut track = Track::new();
    for (controller, value) in [(7, 127), (11, 127), (10, 0)] {
        track.add(0, cc(0, controller, value));
    }
    for &(at, to, key, velocity) in notes {
        track.note(at, to - at, 0, key, velocity);
        track.end = track.end.max(to);
    }
    for (at, message) in more {
        track.add(*at, *message);
    }
    let sequence = Arc::new(Sequence::new(&MidiFile::single(QUARTER, track)));
    let mut player = MidiSongPlayer::new(sequence, bank, RATE, options).unwrap();
    player.set_looped(false);
    player.control(SongControl::Play);
    player
}

/// Renders a song, and gives its left side and the voices that sounded after every block.
fn render(player: &mut MidiSongPlayer, ms: usize) -> (Vec<f32>, Vec<usize>) {
    let (mut sound, mut voices) = (Vec::new(), Vec::new());
    while sound.len() < ms * MS {
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        player.render(&mut left, &mut right);
        sound.extend(left.iter().map(|x| x / LEVEL));
        voices.push(player.synth().voices());
    }
    (sound, voices)
}

fn pitch(sound: &[f32], from: usize, to: usize, key: u8) -> f64 {
    cents(frequency(&sound[from * MS..to * MS], RATE), key as f64)
}

const LINE: Notes = &[
    (100, 420, 60, 90),
    (400, 700, 64, 100),
    (710, 1000, 62, 80),
    (1000, 1300, 62, 80),
    (1300, 1700, 67, 90),
];

#[test]
fn a_line_has_one_voice_and_every_note_its_pitch() {
    let options = SynthOptions::default();
    let mut player = song(&blown(), LINE, &[], &options);
    let (sound, voices) = render(&mut player, 2400);
    assert_eq!(*voices.iter().max().unwrap(), 1);
    assert_eq!(*voices.last().unwrap(), 0, "the last note hangs");
    for &(at, to, key, _) in LINE {
        let (at, to) = (at as usize, to as usize);
        // From two periods in, until the next one comes.
        let off = pitch(&sound, at + 8, to.min(at + 280), key);
        assert!(off.abs() < 3.0, "{key} at {at}: {off} cents");
    }
    // No holes: the gap of ten milliseconds is not one.
    let quiet = |ms: usize| sound[ms * MS..(ms + 6) * MS].iter().all(|x| x.abs() < 0.05);
    assert!((110..1690).all(|ms| !quiet(ms)));
}

#[test]
fn without_the_setting_every_note_has_its_voice() {
    let plain = bank(
        json!([{"program": 0, "patch": "tone", "polyphony": 6, "set": [["Env", "release", 0.3]]}]),
        json!([]),
    );
    let (_, voices) = render(&mut song(&plain, LINE, &[], &SynthOptions::default()), 1700);
    assert!(*voices.iter().max().unwrap() >= 2);
}

#[test]
fn chords_and_second_voices_sound_as_without_it() {
    let plain = bank(
        json!([{"program": 0, "patch": "tone", "polyphony": 6, "set": [["Env", "release", 0.3]]}]),
        json!([]),
    );
    let notes: Notes = &[
        (0, 400, 60, 90),
        (0, 400, 64, 90),
        (400, 800, 62, 90),
        (403, 800, 65, 90),
        // Over a held note, and detached.
        (1000, 2000, 48, 90),
        (1200, 1400, 60, 90),
        (1400, 1600, 62, 90),
        (2100, 2180, 60, 90),
        (2220, 2300, 62, 90),
    ];
    let options = SynthOptions::default();
    let (with, _) = render(&mut song(&blown(), notes, &[], &options), 2800);
    let (without, _) = render(&mut song(&plain, notes, &[], &options), 2800);
    assert_eq!(with, without);
}

#[test]
fn the_wheel_bends_a_note_that_was_joined() {
    let up = Message::PitchBend {
        channel: 0,
        value: 4096,
    };
    let mut player = song(&blown(), LINE, &[(350, up)], &SynthOptions::default());
    let (sound, _) = render(&mut player, 1700);
    // A semitone up, before and after the join.
    assert!((pitch(&sound, 370, 398, 60) - 100.0).abs() < 4.0);
    assert!((pitch(&sound, 420, 690, 64) - 100.0).abs() < 3.0);
}

#[test]
fn a_pedal_lets_the_notes_ring_together() {
    let down = cc(0, 64, 127);
    let up = cc(0, 64, 0);
    let mut player = song(
        &blown(),
        LINE,
        &[(0, down), (1800, up)],
        &SynthOptions::default(),
    );
    let (_, voices) = render(&mut player, 2600);
    assert_eq!(*voices.iter().max().unwrap(), 4);
    assert_eq!(*voices.last().unwrap(), 0);
}

#[test]
fn a_channel_in_mono_mode_slurs_on_one_voice() {
    let mono = [(0, cc(0, 126, 1))];
    let notes: Notes = &[(10, 900, 60, 90), (400, 700, 64, 90), (1000, 1200, 62, 90)];
    let mut player = song(&blown(), notes, &mono, &SynthOptions::default());
    let (sound, voices) = render(&mut player, 1900);
    assert!(pitch(&sound, 410, 690, 64).abs() < 3.0);
    // The first key is still down: back to it.
    assert!(pitch(&sound, 715, 890, 60).abs() < 3.0);
    assert_eq!(*voices.last().unwrap(), 0);
}

/// Somewhere in the song, slower, faster, round and round: no note is left behind.
#[test]
fn seeks_and_loops_leave_no_note_behind() {
    let options = SynthOptions::default();
    let mut player = song(&blown(), LINE, &[], &options);
    for (i, row) in [0u16, 2, 5, 1, 7, 3].into_iter().enumerate() {
        player.set_tempo_scale([1.0, 0.5, 2.0][i % 3]);
        player.control(SongControl::Seek { order: 0, row });
        let (_, voices) = render(&mut player, 130 + 90 * i);
        assert!(*voices.iter().max().unwrap() <= 2, "row {row}: {voices:?}");
    }
    player.control(SongControl::Stop);
    let (_, voices) = render(&mut player, 1000);
    assert_eq!(*voices.last().unwrap(), 0);

    // The end of the loop comes into the middle of a slur.
    let notes: Notes = &[(0, 300, 60, 90), (290, 500, 62, 90)];
    let mut player = song(&blown(), notes, &[], &options);
    player.set_looped(true);
    let (sound, voices) = render(&mut player, 5000);
    assert!(*voices.iter().max().unwrap() <= 2);
    let round = |i: usize| pitch(&sound, i * 500 + 310, i * 500 + 480, 62);
    assert!((0..9).all(|i| round(i).abs() < 3.0));
    player.control(SongControl::Stop);
    let (_, voices) = render(&mut player, 1000);
    assert_eq!(*voices.last().unwrap(), 0);
}

#[test]
fn a_song_from_memory_joins_the_same_notes() {
    let options = SynthOptions {
        recordings: Recordings::On { megabytes: 8 },
        ..SynthOptions::default()
    };
    let (made, _) = render(
        &mut song(&blown(), LINE, &[], &SynthOptions::default()),
        2400,
    );
    let (kept, voices) = render(&mut song(&blown(), LINE, &[], &options), 2400);
    assert_eq!(made, kept);
    assert_eq!(*voices.iter().max().unwrap(), 1);
}

/// With no voice to spare a line gives way as anything does, and begins anew.
#[test]
fn a_line_whose_voice_was_taken_begins_anew() {
    let options = SynthOptions {
        max_voices: 1,
        ..SynthOptions::default()
    };
    let mut track = Track::new();
    for channel in 0..2 {
        for i in 0..20u64 {
            let at = 100 * i + 37 * channel as u64;
            track.note(at, 105, channel, 60 + (i % 5) as u8, 90);
        }
    }
    track.end = 2200;
    let sequence = Arc::new(Sequence::new(&MidiFile::single(QUARTER, track)));
    let mut player = MidiSongPlayer::new(sequence, &blown(), RATE, &options).unwrap();
    player.set_looped(false);
    player.control(SongControl::Play);
    let (_, voices) = render(&mut player, 3000);
    // (One more is on its way out.)
    assert!(*voices.iter().max().unwrap() <= 2);
    assert_eq!(*voices.last().unwrap(), 0);
}

// ----- live ------------------------------------------------------------------

fn live() -> MidiSynth {
    synth(&blown(), 1, &SynthOptions::default())
}

/// Plays keys live, times in ms, and gives the sound and the notes that sound at `at`.
fn hands(synth: &mut MidiSynth, keys: &[(usize, Message)], ms: usize) -> Vec<f32> {
    let messages: Vec<_> = keys.iter().map(|(at, m)| (at * MS, *m)).collect();
    play(synth, ms * MS, &messages)
}

/// Four notes of a line, each over the next by 20 ms; the last is held.
fn warming_up() -> Vec<(usize, Message)> {
    let keys = [60, 62, 64, 65];
    let mut out = Vec::new();
    for (i, key) in keys.into_iter().enumerate() {
        out.push((200 * i, on(0, key, 90)));
        if i > 0 {
            out.push((200 * i + 20, off(0, keys[i - 1])));
        }
    }
    out
}

#[test]
fn a_line_that_is_played_live_goes_on_on_one_voice() {
    let mut synth = live();
    let mut keys = warming_up();
    keys.push((800, on(0, 67, 90)));
    keys.push((820, off(0, 65)));
    let sound = hands(&mut synth, &keys, 1300);
    assert_eq!(synth.voices(), 1);
    // The pitch waits for the breath, for six milliseconds.
    assert!(pitch(&sound, 815, 1290, 67).abs() < 3.0);
    hands(&mut synth, &[(0, off(0, 67))], 800);
    assert_eq!(synth.voices(), 0);
}

#[test]
fn a_chord_that_is_played_live_has_all_its_notes() {
    let mut synth = live();
    let chord = [(0, on(0, 60, 90)), (4, on(0, 64, 90)), (50, on(0, 67, 90))];
    hands(&mut synth, &chord, 300);
    assert_eq!(synth.voices(), 3);
    // Out of a line, broken: the note that had been joined is given back.
    let mut synth = live();
    let mut keys = warming_up();
    keys.extend([(700, on(0, 69, 90)), (760, on(0, 72, 90))]);
    hands(&mut synth, &keys, 1500);
    assert_eq!(synth.voices(), 3);
    hands(&mut synth, &[65, 69, 72].map(|key| (0, off(0, key))), 800);
    assert_eq!(synth.voices(), 0);
}

#[test]
fn a_key_that_stays_down_under_a_line_is_a_second_voice() {
    let mut synth = live();
    let mut keys = warming_up();
    keys.push((800, on(0, 69, 90)));
    hands(&mut synth, &keys, 1300);
    assert_eq!(synth.voices(), 2);
}

#[test]
fn a_trill_goes_back_to_the_key_that_is_down() {
    let mut synth = live();
    let mut keys = warming_up();
    keys.extend([(800, on(0, 67, 90)), (860, off(0, 67))]);
    let sound = hands(&mut synth, &keys, 1300);
    assert_eq!(synth.voices(), 1);
    assert!(pitch(&sound, 820, 858, 67).abs() < 12.0);
    assert!(pitch(&sound, 900, 1290, 65).abs() < 3.0);
    hands(&mut synth, &[(0, off(0, 65))], 800);
    assert_eq!(synth.voices(), 0);
}

#[test]
fn a_line_is_a_line_again_after_mono_mode() {
    let mut synth = live();
    let mono = [
        (0, cc(0, 126, 1)),
        (10, on(0, 60, 90)),
        (200, on(0, 62, 90)),
        (220, off(0, 60)),
        (400, off(0, 62)),
        (500, cc(0, 127, 0)),
    ];
    hands(&mut synth, &mono, 1000);
    assert_eq!(synth.voices(), 0);
    let mut keys = warming_up();
    keys.extend([(800, on(0, 67, 90)), (820, off(0, 65))]);
    hands(&mut synth, &keys, 1300);
    assert_eq!(synth.voices(), 1);
}

/// Any keys, pedals and modes at any time: once all are up nothing sounds.
#[test]
fn no_note_is_left_behind_whatever_the_hands_do() {
    let mut dice = 1u64;
    let mut roll = |n: u64| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        dice % n
    };
    for _ in 0..12 {
        let mut at = 0;
        let mut notes: Vec<(u64, u64, u8, u8)> = Vec::new();
        let mut keys = Vec::new();
        for _ in 0..80 {
            let step = [2, 20, 60, 110, 200][roll(5) as usize] + roll(9);
            at += step;
            let (long, key) = (
                1 + (step + roll(120)).saturating_sub(roll(90)),
                60 + roll(9) as u8,
            );
            notes.push((at, at + long, key, 40 + roll(80) as u8));
        }
        let mut more = Vec::new();
        for _ in 0..roll(6) {
            let (controller, value) =
                [(64, 127), (64, 0), (66, 127), (126, 1), (127, 0), (84, 62)][roll(6) as usize];
            more.push((roll(at), cc(0, controller, value)));
        }
        more.extend([(at + 300, cc(0, 64, 0)), (at + 300, cc(0, 66, 0))]);
        let mut player = song(&blown(), &notes, &more, &SynthOptions::default());
        let (sound, voices) = render(&mut player, at as usize + 1200);
        assert_eq!(*voices.last().unwrap(), 0);
        assert!(sound.iter().all(|x| x.is_finite()));

        for (from, to, key, velocity) in notes {
            keys.push((from as usize, 1, on(0, key, velocity)));
            keys.push((to as usize, 0, off(0, key)));
        }
        keys.extend(more.iter().map(|(at, message)| (*at as usize, 2, *message)));
        keys.sort_by_key(|(at, kind, _)| (*at, *kind));
        let keys: Vec<_> = keys
            .into_iter()
            .map(|(at, _, message)| (at, message))
            .collect();
        let mut synth = live();
        hands(&mut synth, &keys, at as usize + 1200);
        assert_eq!(synth.voices(), 0);
    }
}
