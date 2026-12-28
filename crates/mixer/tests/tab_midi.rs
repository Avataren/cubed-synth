//! What a MIDI file says of a tab: how long its strings ring, what its hands strike again, and
//! where the wheel goes for a finger that bends or slides.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/tab.rs"]
mod tab;

use clip_song::song;
use cubed_midi::{EventKind, Message, MidiFile};
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{export_midi, ExportOptions, Exported};
use cubed_tracker::native::NativeSong;
use serde_json::json;
use tab::{clip, put, Fret};

/// A guitar's song of patterns with 16 rows.
fn guitar(patterns: &[&[Fret]]) -> NativeSong {
    let bank = MidiBank::general_midi();
    let patch = bank.song_patch(bank.program(0, 0, 27).unwrap());
    let mut song = song(std::slice::from_ref(&patch), &vec![16; patterns.len()], 1);
    for (i, notes) in patterns.iter().enumerate() {
        put(&mut song, i, 0, clip(1, notes));
    }
    song
}

/// `(on, off, channel, key, velocity)` of a file, by tick and key.
type Struck = (u64, u64, u8, u8, u8);

struct Read {
    notes: Vec<Struck>,
    /// `(tick, channel, semitones)`.
    wheel: Vec<(u64, u8, f32)>,
}

fn read(out: &Exported) -> Read {
    let file = MidiFile::parse(&out.bytes).unwrap();
    let (mut notes, mut wheel) = (Vec::<Struck>::new(), Vec::new());
    for track in &file.tracks {
        let mut range = 2.0;
        for event in &track.events {
            let EventKind::Message(message) = event.kind else {
                continue;
            };
            match message {
                Message::NoteOn {
                    channel,
                    key,
                    velocity,
                } if velocity > 0 => notes.push((event.tick, u64::MAX, channel, key, velocity)),
                Message::NoteOff { channel, key, .. } | Message::NoteOn { channel, key, .. } => {
                    let open = |n: &&mut Struck| n.1 == u64::MAX && (n.2, n.3) == (channel, key);
                    notes.iter_mut().find(open).unwrap().1 = event.tick;
                }
                Message::ControlChange {
                    controller: 6,
                    value,
                    ..
                } => range = value as f32,
                Message::PitchBend { channel, value } => {
                    wheel.push((event.tick, channel, value as f32 / 8192.0 * range));
                }
                _ => {}
            }
        }
    }
    notes.sort_unstable_by_key(|n| (n.0, n.3));
    Read { notes, wheel }
}

fn written(song: &NativeSong, strings: bool) -> (Read, Exported) {
    let options = ExportOptions {
        strings,
        ..ExportOptions::default()
    };
    let out = export_midi(song, &options).unwrap();
    (read(&out), out)
}

fn wheel_at(read: &Read, tick: u64, channel: u8) -> f32 {
    let before = read.wheel.iter().filter(|w| w.1 == channel && w.0 <= tick);
    before.max_by_key(|w| w.0).map_or(0.0, |w| w.2)
}

fn lost(out: &Exported, what: &str) -> usize {
    let lost = out.report.lost.iter().find(|l| l.what.contains(what));
    lost.map_or(0, |l| l.count)
}

#[test]
fn strings_ring_and_hands_strike_as_the_tab_says() {
    let song = guitar(&[&[
        (0, 240, 3, 57, 100, json!({"ring": true})),
        (240, 240, 2, 62, 100, json!({"staccato": true})),
        (960, 240, 3, 59, 100, json!({})),
        (1200, 240, 3, 60, 100, json!({"reach": "hammer"})),
        (1920, 480, 1, 64, 100, json!({"tremolo": 120})),
        (2400, 480, 1, 64, 100, json!({"trill": [2, 120]})),
        (2880, 480, 4, 50, 100, json!({"damp": "dead"})),
        (3360, 240, 4, 50, 100, json!({"late": 30, "stroke": "up"})),
    ]]);
    let (read, out) = written(&song, false);
    let of = |from: u64, to: u64| -> Vec<(u64, u64, u8)> {
        let there = read.notes.iter().filter(|n| (from..to).contains(&n.0));
        there.map(|n| (n.0, n.1, n.3)).collect()
    };
    assert_eq!(
        of(0, 1920),
        [
            (0, 960, 57),
            (240, 360, 62),
            (960, 1200, 59),
            (1200, 1440, 60)
        ]
    );
    let four = |at: u64, keys: [u8; 4]| {
        let each = keys.into_iter().zip(0..);
        each.map(|(key, i)| (at + i * 120, at + (i + 1) * 120, key))
            .collect::<Vec<_>>()
    };
    assert_eq!(of(1920, 2400), four(1920, [64; 4]));
    assert_eq!(of(2400, 2880), four(2400, [64, 66, 64, 66]));
    // (0.05 s are 100 ticks at 125 beats a minute; a stroke that comes late ends late.)
    assert_eq!(of(2880, 3840), [(2880, 2980, 50), (3390, 3630, 50)]);
    let vel = |tick: u64| read.notes.iter().find(|n| n.0 == tick).unwrap().4;
    assert_eq!(
        (vel(960), vel(1200), vel(2880), vel(3390)),
        (100, 80, 70, 92)
    );
    assert!(read.wheel.is_empty(), "nothing is bent");
    assert!(out.report.lost.is_empty(), "{:?}", out.report.lost);
}

#[test]
fn the_wheel_goes_where_the_finger_does() {
    let bend = json!({"bend": [[0, 0], [0.5, 2], [1, 2]]});
    let song = guitar(&[
        &[
            (0, 960, 2, 62, 100, bend),
            (960, 960, 2, 62, 100, json!({})),
            (1920, 960, 2, 62, 100, json!({})),
            (2880, 960, 2, 67, 100, json!({"reach": "slide"})),
        ],
        // (The finger goes on over the end of the pattern.)
        &[(0, 960, 2, 60, 100, json!({"reach": "slide"}))],
    ]);
    let (read, out) = written(&song, false);
    let wheel = |tick| wheel_at(&read, tick, 0);
    assert!(wheel(0).abs() < 0.01);
    assert!((wheel(240) - 1.0).abs() < 0.1, "{}", wheel(240));
    assert!((wheel(900) - 2.0).abs() < 0.02, "{}", wheel(900));
    assert_eq!(wheel(960), 0.0, "the next note is not bent");
    // It is on its way a little before the note it slides to, and there when that is struck.
    assert!(wheel(2400).abs() < 0.01, "{}", wheel(2400));
    assert!((4.5..5.1).contains(&wheel(2879)), "{}", wheel(2879));
    assert!(wheel(2880).abs() < 0.01, "{}", wheel(2880));
    assert!((-7.1..-6.0).contains(&wheel(3839)), "{}", wheel(3839));
    assert!(wheel(3840).abs() < 0.01, "{}", wheel(3840));
    assert!(out.report.lost.is_empty(), "{:?}", out.report.lost);
}

/// One wheel cannot bend one string of a chord. It can slide all of them, and with a channel for
/// each string it can do what it likes.
#[test]
fn a_chord_has_one_wheel_and_strings_have_one_each() {
    let bend = json!({"bend": [[0, 0], [0.5, 2], [1, 2]]});
    let slides = json!({"slideOut": "down"});
    let song = guitar(&[&[
        (0, 960, 1, 69, 100, json!({})),
        (0, 960, 2, 62, 100, bend),
        (1920, 960, 5, 48, 100, slides.clone()),
        (1920, 960, 6, 41, 100, slides),
    ]]);
    let (read, out) = written(&song, false);
    assert_eq!(wheel_at(&read, 900, 0), 0.0);
    assert!(wheel_at(&read, 2870, 0) < -4.0);
    assert_eq!(lost(&out, "bends and slides"), 1);

    let (read, out) = written(&song, true);
    assert_eq!(out.report.tracks, 4);
    assert_eq!(lost(&out, "bends and slides"), 0);
    let channel = |key: u8| read.notes.iter().find(|n| n.3 == key).unwrap().2;
    assert!((wheel_at(&read, 900, channel(62)) - 2.0).abs() < 0.02);
    assert_eq!(wheel_at(&read, 900, channel(69)), 0.0);
    let all: std::collections::BTreeSet<u8> = read.notes.iter().map(|n| n.2).collect();
    assert_eq!(all.len(), 4, "a channel each");
}

/// A song that says nothing of hands is the same file with and without the option.
#[test]
fn a_song_without_a_tab_does_not_know_of_strings() {
    let song = guitar(&[&[
        (0, 960, 0, 60, 100, json!({})),
        (480, 960, 0, 64, 90, json!({})),
    ]]);
    assert_eq!(written(&song, false).1.bytes, written(&song, true).1.bytes);
}
