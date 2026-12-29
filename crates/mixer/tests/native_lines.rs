//! Winds in a native song: which notes of a clip, and which keys by hand, go on from one another on
//! one voice, and that none is left behind. (The rule itself: `midi_lines.rs`.)

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use clip_song::*;
use common::{cents, frequency, Patch};
use cubed_mixer::midi::{preset_json, presets, MidiBank, PresetSource};
use cubed_mixer::songs::{ClipPlay, LiveControl, NativeBuild, SongData, SongPlayer};
use cubed_mixer::{SongControl, SongLoop};
use cubed_tracker::native::NativeSong;
use serde_json::{json, Value};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

fn count() {
    let _ = COUNTING.try_with(|on| {
        if on.get() {
            CALLS.with(|n| n.set(n.get() + 1));
        }
    });
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Ticks of a millisecond at 125 beats a minute and speed 6, and frames.
const T: u16 = 2;
const MS: usize = 48;

/// A sine that is blown, with its own release after the key: what is left of a note is a voice.
fn sine(line: f32) -> String {
    let mut patch = Patch::new("sine");
    let env = patch.env.clone();
    patch.set(&env, json!({"release": 0.3}));
    let mut patch = patch.json();
    patch["playing"] = json!({"polyphony": 6, "line": line, "vibrato": {"wheel": 0}});
    patch.to_string()
}

/// Notes by the millisecond: from, to, key, velocity.
type Notes<'a> = &'a [(u16, u16, u8, u8)];

fn blown(notes: Notes) -> cubed_tracker::native::NoteClip {
    let ticks: Vec<_> = notes
        .iter()
        .map(|&(at, to, key, vel)| (at * T, (to - at) * T, key, vel))
        .collect();
    clip(1, &ticks)
}

fn of(line: f32, notes: Notes) -> NativeSong {
    let mut song = song(&[sine(line)], &[24], 1);
    put(&mut song, 0, 0, blown(notes));
    song
}

/// Plays on for so long; the most notes that sounded at once, those that die away too.
fn play_on(rig: &mut Rig, ms: usize) -> usize {
    let until = rig.left.len() + ms * MS;
    let mut most = 0;
    while rig.left.len() < until {
        rig.run(BLOCK);
        most = most.max(rig.player.deck_load().1);
    }
    most
}

fn start(song: &NativeSong) -> Rig {
    let mut rig = Rig::with(song, false, &NativeBuild::default());
    rig.player.control(SongControl::Play);
    rig
}

fn pitch(sound: &[f32], from: usize, to: usize, key: u8) -> f64 {
    cents(frequency(&sound[from * MS..to * MS], RATE), key as f64)
}

/// The flute of the General MIDI bank: it hears how far the breath is down, which a sine does not.
fn flute() -> String {
    let all = presets(Some(PresetSource::GeneralMidi));
    let flute = all.iter().find(|p| p.name == "Flute").expect("a flute");
    preset_json(&flute.id).unwrap()
}

/// When the sound is weakest between two times, and how far down it is there from what it is at
/// `than`, in dB.
fn weakest(sound: &[f32], from: usize, to: usize, than: usize) -> (usize, f32) {
    let all = (from..to).map(|ms| (ms, down(sound, ms, than)));
    all.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap()
}

/// The level around a time, in dB under that of `than`.
fn down(sound: &[f32], at: usize, than: usize) -> f32 {
    let around = |ms: usize| rms(&sound[(ms - 4) * MS..(ms + 4) * MS]);
    db(around(at), around(than))
}

const LINE: Notes = &[
    (100, 420, 60, 100),
    (400, 700, 64, 100),
    (710, 1000, 62, 100),
    (1000, 1300, 62, 100),
    (1300, 1700, 67, 100),
];

#[test]
fn a_line_of_a_clip_has_one_voice() {
    let mut rig = start(&of(12.0, LINE));
    assert_eq!(play_on(&mut rig, 1690), 1);
    let sound = rig.left.clone();
    for &(at, to, key, _) in LINE {
        let (at, to) = (at as usize, to as usize);
        let off = pitch(&sound, at + 8, to.min(at + 280), key);
        assert!(off.abs() < 3.0, "{key} at {at}: {off} cents");
    }
    assert_eq!(play_on(&mut rig, 400), 1);
    assert_eq!(rig.player.deck_load().1, 0, "the last note hangs");
    // Without the setting each has its own.
    assert!(play_on(&mut start(&of(0.0, LINE)), 1690) >= 2);
}

#[test]
fn the_breath_gives_way_as_the_next_note_comes() {
    let high =
        |notes: Notes| -> Vec<_> { notes.iter().map(|n| (n.0, n.1, n.2 + 12, n.3)).collect() };
    let line = |patch: String| {
        let mut song = of(12.0, &high(LINE));
        song.patches[0].1 = Arc::from(patch);
        let mut rig = start(&song);
        play_on(&mut rig, 1690);
        rig.left
    };
    let sound = line(flute());
    for at in [400, 710, 1300] {
        let (when, there) = weakest(&sound, at - 60, at + 60, at + 150);
        assert!(
            when.abs_diff(at) <= 12 && there < -4.0,
            "{at}: {there} dB at {when}"
        );
    }
}

#[test]
fn chords_second_voices_and_detached_notes_sound_as_without_it() {
    let notes: Notes = &[
        (0, 400, 60, 90),
        (0, 400, 64, 90),
        (400, 800, 62, 90),
        (403, 800, 65, 90),
        (1000, 2000, 48, 90),
        (1200, 1400, 60, 90),
        (1400, 1600, 62, 90),
        (2100, 2180, 60, 90),
        (2220, 2300, 62, 90),
    ];
    let sound = |line| {
        let mut rig = start(&of(line, notes));
        play_on(&mut rig, 2800);
        rig.left
    };
    assert!(sound(12.0) == sound(0.0));
}

/// Two patterns of four rows (480 ms).
fn two_patterns(patch: String) -> NativeSong {
    let mut song = song(&[patch], &[4, 4], 1);
    put(
        &mut song,
        0,
        0,
        blown(&[(0, 240, 60, 100), (240, 480, 62, 100)]),
    );
    put(
        &mut song,
        1,
        0,
        blown(&[(0, 240, 64, 100), (240, 470, 65, 100)]),
    );
    song
}

#[test]
fn a_line_goes_on_over_the_border_of_a_pattern() {
    let mut rig = start(&two_patterns(sine(12.0)));
    assert_eq!(play_on(&mut rig, 940), 1);
    assert!(pitch(&rig.left, 490, 700, 64).abs() < 3.0);
    let mut rig = start(&two_patterns(flute()));
    play_on(&mut rig, 940);
    let (when, there) = weakest(&rig.left, 420, 540, 620);
    assert!(
        when.abs_diff(480) <= 12 && there < -4.0,
        "{there} dB at {when}"
    );
    // Round and round in the first, nothing goes on from its end.
    let mut rig = start(&two_patterns(sine(12.0)));
    rig.player
        .control(SongControl::Loop(SongLoop::Pattern { order: 0 }));
    assert!(play_on(&mut rig, 5 * 480) <= 2);
    for round in 1..4 {
        assert!(pitch(&rig.left, 480 * round + 260, 480 * round + 470, 62).abs() < 3.0);
    }
    rig.player.control(SongControl::Stop);
    play_on(&mut rig, 500);
    assert_eq!(rig.player.deck_load().1, 0);
}

/// Rows of unlike length: the breath still gives way as the next note comes.
#[test]
fn the_breath_waits_for_the_song() {
    let mut song = song(&[flute()], &[16], 1);
    // From row 2 on at half the tempo.
    cells(&mut song, 0, 0, &[(2, "", 0, "", "F40")]);
    put(
        &mut song,
        0,
        0,
        clip(1, &[(0, 720, 60, 100), (720, 720, 64, 100)]),
    );
    let mut rig = start(&song);
    assert_eq!(play_on(&mut rig, 700), 1);
    // Two rows of 120 ms and one of 234.
    let (when, there) = weakest(&rig.left, 380, 580, 650);
    assert!(
        when.abs_diff(474) <= 12 && there < -4.0,
        "{there} dB at {when}"
    );
}

#[test]
fn a_song_that_starts_in_a_note_goes_on_from_it() {
    let mut rig = Rig::with(&of(12.0, LINE), false, &NativeBuild::default());
    rig.player.control(SongControl::Seek { order: 0, row: 2 });
    rig.player.control(SongControl::Play);
    // (Row 2 is 240 ms in: 160 are left of the first note.)
    assert_eq!(play_on(&mut rig, 1400), 1);
    assert!(pitch(&rig.left, 172, 440, 64).abs() < 3.0);
}

/// The next note is taken away, or moved, while the one before it sounds.
#[test]
fn an_edit_changes_what_comes_next() {
    let edited = |patch: String, after: Notes| {
        let mut song = of(12.0, &[(0, 480, 60, 100), (480, 900, 64, 100)]);
        song.patches[0].1 = Arc::from(patch);
        let mut rig = start(&song);
        play_on(&mut rig, 240);
        rig.deliver(SongData::Clip {
            pattern: 0,
            track: 0,
            clip: Some(Arc::new(ClipPlay::new(&blown(after)))),
        });
        let most = play_on(&mut rig, 1500);
        assert_eq!(rig.player.deck_load().1, 0);
        (most, rig.left)
    };
    let sine = || sine(12.0);
    let (_, alone) = edited(sine(), &[(0, 480, 60, 100)]);
    assert!(down(&alone, 640, 300) < -2.0, "it hangs");
    let (most, other) = edited(sine(), &[(0, 480, 60, 100), (480, 900, 67, 100)]);
    assert_eq!(most, 1);
    assert!(pitch(&other, 500, 880, 67).abs() < 3.0);
    let (most, _) = edited(sine(), &[(0, 360, 60, 100), (360, 900, 64, 100)]);
    assert_eq!(most, 1);
    // The breath gives way where the next note is now, and for nobody if there is none.
    let (_, sooner) = edited(flute(), &[(0, 360, 60, 100), (360, 900, 64, 100)]);
    let (when, there) = weakest(&sooner, 300, 560, 700);
    assert!(
        when.abs_diff(360) <= 12 && there < -4.0,
        "{there} dB at {when}"
    );
    let (_, alone) = edited(flute(), &[(0, 480, 60, 100)]);
    assert!(down(&alone, 474, 400) > -2.0, "it dips for nobody");
}

// ----- by hand ---------------------------------------------------------------

fn armed() -> Rig {
    let build = NativeBuild {
        armed: vec![(0, 1)],
        ..NativeBuild::default()
    };
    Rig::with(&song(&[sine(12.0)], &[8], 1), true, &build)
}

fn key(pitch: u8) -> LiveControl {
    LiveControl::KeyOn {
        track: 0,
        slot: 1,
        pitch,
        velocity: 100,
        touch: 1.0,
    }
}

fn up(pitch: u8) -> LiveControl {
    LiveControl::KeyOff { track: 0, pitch }
}

/// Plays keys, times in ms from now.
fn hands(rig: &mut Rig, keys: &[(usize, LiveControl)], ms: usize) {
    let from = rig.left.len();
    for (at, control) in keys {
        rig.run_to(from + at * MS);
        rig.player.live(*control);
    }
    rig.run_to(from + ms * MS);
}

/// Four notes of a line, each over the next by 20 ms; the last is held.
fn warming_up() -> Vec<(usize, LiveControl)> {
    let keys = [60, 62, 64, 65];
    let mut out = Vec::new();
    for (i, pitch) in keys.into_iter().enumerate() {
        out.push((200 * i, key(pitch)));
        if i > 0 {
            out.push((200 * i + 20, up(keys[i - 1])));
        }
    }
    out
}

fn notes_of(rig: &Rig) -> usize {
    rig.player.deck_load().1
}

#[test]
fn a_line_by_hand_goes_on_on_one_voice() {
    let mut rig = armed();
    let mut keys = warming_up();
    keys.extend([(800, key(67)), (820, up(65))]);
    hands(&mut rig, &keys, 1300);
    assert_eq!(notes_of(&rig), 1);
    assert!(pitch(&rig.left, 825, 1290, 67).abs() < 3.0);
    hands(&mut rig, &[(0, up(67))], 800);
    assert_eq!(notes_of(&rig), 0);
}

#[test]
fn a_chord_by_hand_has_all_its_notes() {
    let mut rig = armed();
    hands(&mut rig, &[(0, key(60)), (4, key(64)), (50, key(67))], 300);
    assert_eq!(notes_of(&rig), 3);
    // Out of a line, broken: the note that had been joined is given back.
    let mut rig = armed();
    let mut keys = warming_up();
    keys.extend([(700, key(69)), (760, key(72))]);
    hands(&mut rig, &keys, 1500);
    assert_eq!(notes_of(&rig), 3);
    hands(&mut rig, &[65, 69, 72].map(|pitch| (0, up(pitch))), 800);
    assert_eq!(notes_of(&rig), 0);
    // And one that stays down is a second voice.
    let mut rig = armed();
    let mut keys = warming_up();
    keys.push((800, key(69)));
    hands(&mut rig, &keys, 1300);
    assert_eq!(notes_of(&rig), 2);
    hands(&mut rig, &[(0, up(255))], 800);
    assert_eq!(notes_of(&rig), 0);
}

#[test]
fn a_trill_by_hand_goes_back_to_the_key_that_is_down() {
    let mut rig = armed();
    let mut keys = warming_up();
    keys.extend([(800, key(67)), (860, up(67))]);
    hands(&mut rig, &keys, 1300);
    assert_eq!(notes_of(&rig), 1);
    assert!(pitch(&rig.left, 900, 1290, 65).abs() < 3.0);
    hands(&mut rig, &[(0, up(65))], 800);
    assert_eq!(notes_of(&rig), 0);
}

/// Any notes in the clip, keys, pedals, seeks and edits at any time: once all is over nothing
/// sounds, and nothing on the way was allocated or freed.
#[test]
fn no_note_is_left_behind_whatever_happens() {
    let mut dice = 7u64;
    let mut roll = |n: u64| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        dice % n
    };
    for round in 0..16 {
        let mut song = song(&[sine(12.0)], &[8, 5, 8, 16], 1);
        for (pattern, rows) in [8u16, 5, 8, 16].into_iter().enumerate() {
            let (mut at, mut notes) = (0, Vec::new());
            while at < 120 * rows {
                let step = [2, 30, 60, 120, 240][roll(5) as usize];
                let long = (step + roll(60) as u16)
                    .saturating_sub(roll(50) as u16)
                    .max(1);
                notes.push((at, at + long, 60 + roll(9) as u8, 40 + roll(80) as u8));
                at += step;
            }
            put(&mut song, pattern, 0, blown(&notes));
        }
        let build = NativeBuild {
            armed: vec![(0, 1)],
            ..NativeBuild::default()
        };
        let mut rig = Rig::with(&song, round % 2 == 0, &build);
        rig.left.reserve(1 << 20);
        rig.right.reserve(1 << 20);
        rig.player.control(SongControl::Play);
        CALLS.with(|n| n.set(0));
        COUNTING.with(|on| on.set(true));
        for _ in 0..120 {
            rig.run([1, 700, 3_000, 6_000][roll(4) as usize]);
            match roll(12) {
                0..=4 => rig.player.live(key(60 + roll(9) as u8)),
                5..=8 => rig.player.live(up(60 + roll(9) as u8)),
                9 => rig.player.live(LiveControl::Pedal {
                    track: 0,
                    down: roll(3) == 0,
                }),
                10 => rig.player.control(SongControl::Seek {
                    order: roll(4) as u16,
                    row: roll(5) as u16,
                }),
                _ => rig.player.live(up(255)),
            }
        }
        rig.player.live(LiveControl::Pedal {
            track: 0,
            down: false,
        });
        rig.player.live(up(255));
        rig.player.control(SongControl::Stop);
        rig.run(MS * 800);
        COUNTING.with(|on| on.set(false));
        assert_eq!(notes_of(&rig), 0, "round {round}");
        assert_eq!(CALLS.with(Cell::get), 0, "round {round}");
        assert!(rig.left.iter().all(|x| x.is_finite() && x.abs() < 8.0));
    }
}

/// A sound of the General MIDI bank brings the setting along into a song.
#[test]
fn a_flute_of_the_bank_plays_its_lines_in_a_song() {
    let (bank, flute) = (MidiBank::general_midi(), flute());
    let patch: Value = serde_json::from_str(&flute).unwrap();
    let line = bank
        .programs()
        .iter()
        .find(|p| p.program == 73)
        .unwrap()
        .line;
    assert!(line > 0.0);
    assert_eq!(patch["playing"]["line"].as_f64(), Some(line as f64));
    let mut song = song(&[flute], &[16], 1);
    let notes: Notes = &[(0, 480, 72, 90), (480, 960, 76, 90), (960, 1440, 74, 90)];
    put(&mut song, 0, 0, blown(notes));
    assert_eq!(play_on(&mut start(&song), 1430), 1);
}
