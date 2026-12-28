//! Notes that say how they are played on a string: which voice they are on, where their pitch
//! goes and when, and what is struck and what is not. Heard through sines, so that all of it can
//! be measured; what the strings of the guitars make of it is in `tab_guitars.rs`.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;
#[path = "common/tab.rs"]
mod tab;

use std::sync::Arc;

use clip_song::{db, rms, song, Rig, RATE, ROW};
use common::{largest_step, Patch};
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{ClipPlay, SongData, SongPlayer};
use cubed_mixer::SongControl;
use cubed_tracker::native::{read_cmod, write_cmod, NativeSong, Number};
use serde_json::{json, Value};
use tab::{clip, put, Fret};

/// Frames of a tick at 125 beats a minute.
const TICK: usize = ROW / 240;

fn playing(patch: Patch, playing: Value) -> String {
    let mut patch = patch.json();
    patch["playing"] = playing;
    patch.to_string()
}

/// A sine as loud as its note, that takes 50 ms to die away.
fn sine() -> String {
    let mut patch = Patch::new("sine");
    let env = patch.env.clone();
    patch.set(&env, json!({"release": 0.05}));
    playing(patch, json!({"dynamics": 1.0}))
}

/// A sine that is loud when it is struck, and a quarter of that when it is held.
fn struck(more: Value) -> String {
    let mut patch = Patch::new("struck");
    let env = patch.env.clone();
    let set = json!({"attack": 0.001, "decay": 0.04, "sustain": 0.25, "release": 0.05});
    patch.set(&env, set);
    let mut how = json!({"dynamics": 1.0});
    for (key, value) in more.as_object().unwrap() {
        how[key] = value.clone();
    }
    playing(patch, how)
}

fn play_from(song: &NativeSong, order: u16, row: u16, rows: usize) -> Vec<f32> {
    let mut rig = Rig::new(song);
    rig.player.control(SongControl::Seek { order, row });
    rig.player.control(SongControl::Play);
    rig.run(rows * ROW);
    rig.left
}

/// These notes in one pattern of 32 rows, as far as `rows`.
fn hear(patch: &str, list: &[Fret], rows: usize) -> Vec<f32> {
    let mut song = song(&[patch.to_string()], &[32], 1);
    put(&mut song, 0, 0, clip(1, list));
    play_from(&song, 0, 0, rows)
}

/// The pitch of a sine at a time, as a MIDI note, from the crossings around it (its period is
/// some 100 frames).
fn pitch(sound: &[f32], at: usize) -> f32 {
    let from = at.saturating_sub(400);
    let sound = &sound[from..(from + 800).min(sound.len())];
    let crossings: Vec<f64> = (1..sound.len())
        .filter(|&i| sound[i - 1] < 0.0 && sound[i] >= 0.0)
        .map(|i| i as f64 - 1.0 + (-sound[i - 1] / (sound[i] - sound[i - 1])) as f64)
        .collect();
    let (first, last) = (crossings[0], crossings[crossings.len() - 1]);
    let hz = (crossings.len() - 1) as f64 * RATE as f64 / (last - first);
    (69.0 + 12.0 * (hz / 440.0).log2()) as f32
}

fn near(sound: &[f32], tick: usize, expected: f32, off: f32) {
    let is = pitch(sound, tick * TICK);
    assert!(
        (is - expected).abs() < off,
        "at {tick}: {is}, not {expected}"
    );
}

/// The level at a tick, over 10 ms.
fn loud(sound: &[f32], tick: usize) -> f32 {
    rms(&sound[tick * TICK..tick * TICK + 480])
}

#[test]
fn a_bend_goes_where_its_points_say_and_only_for_its_note() {
    let bend = json!({"bend": [[0, 0], [0.25, 2], [0.5, 2], [0.75, -1], [1, 0]]});
    let x = hear(
        &sine(),
        &[
            (0, 1920, 1, 72, 100, bend),
            (2160, 960, 1, 72, 100, json!({})),
        ],
        16,
    );
    // (A window of 800 frames is a sixth of a row: over a straight line its middle is its mean.)
    for (tick, off) in [
        (240, 1.0),
        (480, 2.0),
        (700, 2.0),
        (960, 2.0),
        (1200, 0.5),
        (1680, -0.5),
    ] {
        near(
            &x,
            tick,
            72.0 + off,
            if off == 2.0 || tick == 700 {
                0.12
            } else {
                0.05
            },
        );
    }
    near(&x, 1880, 72.0, 0.12);
    near(&x, 2400, 72.0, 0.01);
    // Nothing in it is a step: no steeper than the highest sine there is.
    let still = hear(&sine(), &[(0, 1920, 1, 74, 100, json!({}))], 8);
    assert!(largest_step(&x[..8 * ROW]) < 1.02 * largest_step(&still[..8 * ROW]));
}

#[test]
fn a_string_bent_before_it_is_struck_starts_there() {
    let bend = json!({"bend": [[0, 2], [0.5, 2], [1, 0]]});
    let x = hear(&sine(), &[(0, 960, 1, 72, 100, bend)], 4);
    let first = x.iter().position(|x| x.abs() > 1e-4).unwrap();
    near(&x[first..], 17, 74.0, 0.02);
    near(&x, 930, 72.1, 0.1);
}

/// Two notes by hammer, and the same struck.
#[test]
fn a_hammer_on_has_no_stroke_and_starts_on_its_tick() {
    let two = |how: Value| {
        hear(
            &struck(json!({})),
            &[(0, 480, 2, 72, 100, json!({})), (480, 480, 2, 76, 100, how)],
            6,
        )
    };
    let (hammered, picked) = (two(json!({"reach": "hammer"})), two(json!({})));
    let held = loud(&hammered, 440);
    assert!(db(loud(&hammered, 481), held).abs() < 0.2);
    assert!(db(loud(&picked, 481), held) > 6.0);
    near(&hammered, 400, 72.0, 0.02);
    near(&hammered, 520, 76.0, 0.02);
    // It jumps on the frame of its tick: before it the sine is as it was, and after it steeper.
    let same = hear(&struck(json!({})), &[(0, 960, 2, 72, 100, json!({}))], 6);
    let apart = (0..x_len(&same)).find(|&i| (same[i] - hammered[i]).abs() > 1e-5);
    let start = picked.iter().position(|x| x.abs() > 1e-6).unwrap();
    assert!(
        apart.unwrap().abs_diff(480 * TICK) <= start + 8,
        "{apart:?}"
    );
    assert!(
        largest_step(&hammered[2 * ROW..4 * ROW])
            < 1.02 * largest_step(&hammered[2 * ROW + 900..4 * ROW])
    );
}

fn x_len(x: &[f32]) -> usize {
    x.len()
}

/// A gap that a hand makes between two notes is no reason to let go.
#[test]
fn a_hammer_on_bridges_a_short_gap_and_not_a_long_one() {
    let with = |len: u16| {
        hear(
            &struck(json!({})),
            &[
                (0, len, 2, 72, 100, json!({})),
                (480, 480, 2, 76, 100, json!({"reach": "hammer"})),
            ],
            6,
        )
    };
    let short = with(430);
    assert!(db(loud(&short, 481), loud(&short, 400)).abs() < 0.2);
    let long = with(200);
    // Struck, and more softly than a note is.
    let left = db(loud(&long, 455), loud(&long, 100));
    assert!(left < -30.0, "{left}");
    let soft = db(loud(&long, 481), loud(&long, 0));
    assert!((-9.0..-2.0).contains(&soft), "{soft}");
    near(&long, 520, 76.0, 0.02);
}

#[test]
fn a_slide_arrives_on_the_tick_of_its_note() {
    for (reach, stroke) in [("slide", false), ("shift", true)] {
        let how = json!({ "reach": reach });
        let list = [(0, 480, 3, 69, 100, json!({})), (480, 720, 3, 74, 100, how)];
        let x = hear(&struck(json!({})), &list, 6);
        // Five semitones: 86 ms, 172 ticks before the note.
        near(&x, 280, 69.0, 0.03);
        near(&x, 480 - 86, 71.5, 0.3);
        near(&x, 480 + 20, 74.0, 0.03);
        // Never off the way between the two.
        for tick in (300..470).step_by(10) {
            let is = pitch(&x, tick * TICK);
            assert!((68.95..74.05).contains(&is), "{reach} {tick}: {is}");
        }
        let more = db(loud(&x, 481), loud(&x, 280));
        assert!(
            if stroke { more > 6.0 } else { more.abs() < 0.3 },
            "{reach}: {more}"
        );
    }
}

/// It takes at most half of the note it leaves.
#[test]
fn a_slide_out_of_a_short_note_is_quick() {
    let slide = json!({"reach": "slide"});
    let x = hear(
        &sine(),
        &[
            (0, 120, 3, 69, 100, json!({})),
            (120, 720, 3, 81, 100, slide),
        ],
        6,
    );
    near(&x, 20, 69.0, 0.05);
    near(&x, 140, 81.0, 0.05);
}

#[test]
fn slides_from_nowhere_come_and_go_to_nowhere_fade() {
    let list = [(
        0,
        960,
        1,
        72,
        100,
        json!({"slideIn": "below", "slideOut": "down"}),
    )];
    let x = hear(&sine(), &list, 8);
    assert!(pitch(&x, 500) < 70.0, "{}", pitch(&x, 500));
    near(&x, 260, 72.0, 0.03);
    near(&x, 600, 72.0, 0.01);
    assert!(pitch(&x, 930 * TICK) < 70.0);
    assert!(db(loud(&x, 900), loud(&x, 500)) < -3.0);
    assert!(loud(&x, 960) < 0.02 * loud(&x, 500));
    let above = hear(
        &sine(),
        &[(
            0,
            960,
            1,
            72,
            100,
            json!({"slideIn": "above", "slideOut": "up"}),
        )],
        8,
    );
    assert!(pitch(&above, 500) > 74.0 && pitch(&above, 930 * TICK) > 74.0);
}

/// The range of the pitch between two ticks, and how often it turns down.
fn sways(x: &[f32], from: usize, to: usize) -> (f32, f32, usize) {
    let track: Vec<f32> = (from..to).step_by(8).map(|t| pitch(x, t * TICK)).collect();
    let least = track.iter().fold(f32::MAX, |a, b| a.min(*b));
    let most = track.iter().fold(f32::MIN, |a, b| a.max(*b));
    let tops = track
        .windows(3)
        .filter(|w| w[1] > w[0] && w[1] >= w[2] && w[1] > 0.5 * (least + most));
    (least, most, tops.count())
}

#[test]
fn a_vibrato_goes_up_from_the_note_and_comes_in_late() {
    for (how, least, most) in [("slight", 0.17, 0.32), ("wide", 0.55, 0.85)] {
        let how = json!({ "vibrato": how });
        let x = hear(&sine(), &[(0, 3840, 1, 72, 100, how)], 16);
        let (early, wide) = (sways(&x, 20, 260), sways(&x, 1200, 3600));
        assert!(early.1 - early.0 < 0.03, "{early:?}");
        // (The window evens a turn out a little.)
        assert!(
            wide.0 > 71.95 && (least..most).contains(&(wide.1 - 72.0)),
            "{wide:?}"
        );
        // 1.2 s of 5.5 a second.
        assert!((6..=8).contains(&wide.2), "{wide:?}");
    }
    // Around a note that is bent already.
    let how = json!({"vibrato": "wide", "bend": [[0, 0], [0.1, 2]]});
    let x = hear(&sine(), &[(0, 3840, 1, 72, 100, how)], 16);
    let (low, high, _) = sways(&x, 1200, 3600);
    assert!(low < 73.8 && high > 74.2, "{low} {high}");
}

/// How many notes sound at a time, each of them at a level of its own that is known.
#[test]
fn a_string_has_one_note_and_leaves_the_others_alone() {
    // (A mono patch too: a guitar's lead sound plays chords from a tab.)
    for patch in [
        struck(json!({})),
        struck(json!({"mono": true, "legato": true})),
    ] {
        let one = hear(&patch, &[(0, 960, 1, 72, 100, json!({}))], 6);
        let other = hear(&patch, &[(0, 960, 2, 76, 100, json!({}))], 6);
        let both = [
            (0, 960, 1, 72, 100, json!({})),
            (0, 960, 2, 76, 100, json!({})),
        ];
        let both = hear(&patch, &both, 6);
        for i in 200..4 * ROW {
            assert!((one[i] + other[i] - both[i]).abs() < 1e-3, "{i}");
        }
        // The same pitch on two strings.
        let same = [
            (0, 960, 1, 72, 100, json!({})),
            (480, 480, 2, 72, 100, json!({})),
        ];
        let same = hear(&patch, &same, 6);
        assert!((same[3 * ROW] - one[3 * ROW]).abs() > 1e-4);
        let ends = [
            (0, 960, 1, 72, 100, json!({})),
            (480, 960, 1, 76, 100, json!({})),
        ];
        let ends = hear(&patch, &ends, 6);
        let later = hear(&patch, &[(480, 960, 1, 76, 100, json!({}))], 6);
        // 3 ms after the second stroke nothing of the first is left.
        for i in 2 * ROW + 300..6 * ROW {
            assert!((ends[i] - later[i]).abs() < 1e-3, "{i}");
        }
        let bend = |x: &[f32]| {
            let bend = x.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs());
            bend.fold(0.0, f32::max)
        };
        let around = |x: &[f32]| bend(&x[2 * ROW - 100..2 * ROW + 400]);
        assert!(
            around(&ends) < 1.5 * around(&later),
            "{} {}",
            around(&ends),
            around(&later)
        );
    }
}

/// Where a sound begins after it was silent, and how long it lasts, in ticks.
fn spans(x: &[f32]) -> Vec<(usize, usize)> {
    let loud: Vec<bool> = x
        .chunks(TICK)
        .map(|c| c.iter().any(|x| x.abs() > 0.004))
        .collect();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut quiet = 100;
    for (tick, loud) in loud.into_iter().enumerate() {
        if loud {
            if quiet > 8 {
                spans.push((tick, 0));
            }
            quiet = 0;
            let last = spans.last_mut().unwrap();
            last.1 = tick + 1 - last.0;
        } else {
            quiet += 1;
        }
    }
    spans
}

#[test]
fn strings_ring_until_they_are_played_again_for_two_bars_at_most() {
    let ring = json!({"ring": true});
    let list = [
        (0, 240, 1, 72, 100, ring.clone()),
        (960, 240, 1, 74, 100, json!({"staccato": true})),
    ];
    let x = hear(&sine(), &list, 10);
    assert!(loud(&x, 900) > 0.9 * loud(&x, 100));
    near(&x, 900, 72.0, 0.02);
    near(&x, 1040, 74.0, 0.02);
    // (With 50 ms to die away: 100 ticks.)
    let last = spans(&x);
    assert_eq!(last.len(), 1);
    assert!(
        (960 + 120..960 + 120 + 110).contains(&last[0].1),
        "{last:?}"
    );
    // Another string does not end it, and two bars do.
    let mut song = song(&[sine()], &[64], 1);
    let list = [
        (0, 240, 1, 72, 100, ring),
        (480, 240, 2, 60, 100, json!({})),
    ];
    put(&mut song, 0, 0, clip(1, &list));
    let x = play_from(&song, 0, 0, 40);
    let last = spans(&x);
    assert!(
        last.len() == 1 && (7680..7790).contains(&last[0].1),
        "{last:?}"
    );
}

#[test]
fn strokes_come_late_and_again_and_again() {
    // A strum over the end of a pattern.
    let mut two = song(&[sine()], &[4, 4], 1);
    let late = json!({"late": 60});
    put(&mut two, 0, 0, clip(1, &[(930, 30, 2, 72, 100, late)]));
    let x = play_from(&two, 0, 0, 8);
    assert!(spans(&x)[0].0.abs_diff(990) < 4, "{:?}", spans(&x));
    // A tremolo: eight strokes in a row of 480 ticks, the ones up a little lighter.
    let x = hear(
        &struck(json!({})),
        &[(240, 480, 1, 72, 100, json!({"tremolo": 60}))],
        6,
    );
    let stroke = |n: usize| db(loud(&x, 240 + 60 * n + 2), loud(&x, 242));
    for n in 0..8 {
        // (A velocity counts twice in the level.)
        let expected = if n % 2 == 1 { -1.45 } else { 0.0 };
        assert!((stroke(n) - expected).abs() < 0.6, "{n}: {}", stroke(n));
        assert!(db(loud(&x, 240 + 60 * n + 35), loud(&x, 242)) < -3.0, "{n}");
    }
    // A trill: struck once, and then the finger by itself.
    let x = hear(
        &struck(json!({})),
        &[(0, 960, 1, 72, 100, json!({"trill": [2, 60]}))],
        6,
    );
    for n in 2..16 {
        let to = if n % 2 == 1 { 74.0 } else { 72.0 };
        let is = pitch_in(&x, 60 * n + 5, 60 * n + 55);
        assert!((is - to).abs() < 0.1, "{n}: {is}");
        assert!(db(loud(&x, 60 * n + 5), loud(&x, 180)).abs() < 0.5, "{n}");
    }
}

fn pitch_in(x: &[f32], from: usize, to: usize) -> f32 {
    let x = &x[from * TICK..to * TICK];
    pitch(x, x.len() / 2)
}

#[test]
fn a_phrase_goes_on_over_the_end_of_its_pattern() {
    for reach in ["hammer", "slide"] {
        let how = json!({ "reach": reach });
        let mut parts = song(&[struck(json!({}))], &[4, 4], 1);
        put(
            &mut parts,
            0,
            0,
            clip(1, &[(480, 480, 1, 69, 100, json!({}))]),
        );
        put(
            &mut parts,
            1,
            0,
            clip(1, &[(0, 480, 1, 73, 100, how.clone())]),
        );
        let mut whole = song(&[struck(json!({}))], &[8], 1);
        let list = [
            (480, 480, 1, 69, 100, json!({})),
            (960, 480, 1, 73, 100, how),
        ];
        put(&mut whole, 0, 0, clip(1, &list));
        let (parts, whole) = (play_from(&parts, 0, 0, 7), play_from(&whole, 0, 0, 7));
        for i in 0..6 * ROW {
            assert!((parts[i] - whole[i]).abs() < 1e-3, "{reach} {i}");
        }
        assert!(db(loud(&whole, 965), loud(&whole, 760)).abs() < 0.2);
    }
}

/// As far as the pitch and the level go, a song is the same from wherever it is played.
#[test]
fn a_seek_into_a_phrase_sounds_as_the_song_played_up_to_it_does() {
    let list = [
        (
            0,
            1920,
            1,
            72,
            100,
            json!({"bend": [[0, 0], [0.5, 2], [1, 0]], "vibrato": "wide"}),
        ),
        (0, 240, 2, 64, 100, json!({"ring": true})),
        (960, 240, 3, 60, 100, json!({"late": 200, "ring": true})),
        (1920, 480, 1, 69, 100, json!({})),
        (
            2400,
            960,
            1,
            71,
            100,
            json!({"reach": "slide", "trill": [3, 60]}),
        ),
        (3360, 480, 2, 62, 100, json!({"reach": "shift"})),
    ];
    let mut whole = song(&[sine()], &[32], 1);
    put(&mut whole, 0, 0, clip(1, &list));
    let x = play_from(&whole, 0, 0, 24);
    // (Two notes that start at once are not in the phase they had: their power is compared.)
    for row in 1..18 {
        let y = play_from(&whole, 0, row as u16, 24 - row);
        for later in [1, 2, 4] {
            let power = |x: &[f32], at: usize| rms(&x[at * ROW + 300..(at + 1) * ROW]);
            let (a, b) = (power(&x, row + later), power(&y, later));
            assert!(db(a, b).abs() < 1.5, "row {row}, {later} later: {a} {b}");
        }
    }
    // The bent one alone, by its pitch.
    put(&mut whole, 0, 0, clip(1, &list[..1]));
    let x = play_from(&whole, 0, 0, 8);
    for row in 1..7 {
        let y = play_from(&whole, 0, row as u16, 8 - row);
        for tick in [60, 200] {
            let (a, b) = (pitch(&x, (row * 240 + tick) * TICK), pitch(&y, tick * TICK));
            assert!((a - b).abs() < 0.06, "row {row} + {tick}: {a} {b}");
        }
    }
}

/// A note that sounds goes on as the edited clip has it: bent another way, on another string.
#[test]
fn an_edit_changes_the_finger_and_not_the_stroke() {
    let bend = |to: f32| json!({ "bend": [[0, to], [1, to]] });
    let edited = |after: &[Fret]| {
        let mut song = song(&[struck(json!({}))], &[32], 1);
        put(
            &mut song,
            0,
            0,
            clip(1, &[(0, 1920, 1, 72, 100, bend(1.0))]),
        );
        let mut rig = Rig::new(&song);
        rig.player.control(SongControl::Play);
        rig.run_to(4 * ROW);
        rig.deliver(SongData::Clip {
            pattern: 0,
            track: 0,
            clip: Some(Arc::new(ClipPlay::of_notes(1, tab::notes(after)))),
        });
        rig.run_to(12 * ROW);
        rig.left
    };
    let held = |x: &[f32]| db(loud(x, 1100), loud(x, 900)).abs() < 0.2;
    let x = edited(&[(0, 1920, 1, 72, 100, bend(3.0))]);
    assert!(held(&x));
    near(&x, 1200, 75.0, 0.02);
    let x = edited(&[(0, 1920, 1, 72, 100, json!({}))]);
    assert!(held(&x));
    near(&x, 1200, 72.0, 0.02);
    // The next note on its new string ends it, and nothing hangs.
    let x = edited(&[
        (0, 1920, 4, 72, 100, bend(1.0)),
        (1440, 240, 4, 60, 100, json!({})),
    ]);
    near(&x, 1300, 73.0, 0.02);
    near(&x, 1560, 60.0, 0.02);
    assert!(loud(&x, 1900) < 1e-4);
    let x = edited(&[]);
    assert!(loud(&x, 1200) < 1e-4);
}

/// A patch that has no strings plays what can be heard of a palm and of a dead string.
#[test]
fn a_muted_note_is_shorter_and_softer_on_any_patch() {
    let with = |how: Value| hear(&sine(), &[(0, 960, 1, 60, 100, how)], 6);
    let (open, palm, dead) = (
        with(json!({})),
        with(json!({"damp": "palm"})),
        with(json!({"damp": "dead"})),
    );
    let start = |x: &[f32]| db(rms(&x[100..1500]), rms(&open[100..1500]));
    assert!((-8.0..-2.0).contains(&start(&palm)), "{}", start(&palm));
    assert!((-20.0..-6.0).contains(&start(&dead)), "{}", start(&dead));
    assert!(db(loud(&palm, 480), loud(&open, 480)) < -12.0);
    assert!(loud(&dead, 240) < 1e-3);
}

/// A guitar of the General MIDI bank with a riff of all that hands do, saved and read again: the
/// same sound, to the bit. (With CUBED_CMOD_OUT=<dir> the file stays there, for the worklet's
/// tests in node.)
#[test]
fn a_tab_from_a_file_sounds_as_it_did_before_it_was_saved() {
    let bank = MidiBank::general_midi();
    let patch = bank.song_patch(bank.program(0, 0, 27).unwrap());
    let mut song = song(&[patch], &[32], 1);
    let riff = [
        (0, 240, 6, 40, 100, json!({"damp": "palm"})),
        (240, 240, 6, 40, 80, json!({"damp": "dead"})),
        (480, 480, 4, 57, 100, json!({})),
        (960, 480, 4, 59, 90, json!({"reach": "hammer"})),
        (1440, 480, 4, 57, 90, json!({"reach": "hammer"})),
        (
            1920,
            960,
            3,
            62,
            100,
            json!({"reach": "slide", "vibrato": "wide"}),
        ),
        (
            2880,
            960,
            2,
            69,
            100,
            json!({"bend": [[0, 0], [0.4, 2], [1, 0]]}),
        ),
        (
            3840,
            960,
            1,
            76,
            90,
            json!({"harmonic": "natural", "partial": 2, "ring": true}),
        ),
        (4800, 960, 2, 66, 100, json!({"trill": [2, 60]})),
        (
            5760,
            480,
            5,
            47,
            100,
            json!({"strike": "slap", "slideOut": "down"}),
        ),
        (
            6240,
            960,
            1,
            71,
            100,
            json!({"tremolo": 120, "stroke": "up", "late": 20}),
        ),
    ];
    put(&mut song, 0, 0, clip(1, &riff));
    let file = write_cmod(&song).unwrap();
    if let Ok(dir) = std::env::var("CUBED_CMOD_OUT") {
        std::fs::write(format!("{dir}/tab.cmod"), &file).unwrap();
    }
    let again = read_cmod(&file).unwrap();
    let (sound, read) = (play_from(&song, 0, 0, 34), play_from(&again, 0, 0, 34));
    assert!(sound == read && rms(&sound) > 0.01);
    if let Some(clip) = &mut Arc::make_mut(&mut song.patterns[0]).tracks[0].clip {
        let plain = Arc::make_mut(clip).notes.iter_mut();
        plain.for_each(|n| n.play = Default::default());
    }
    assert!(play_from(&song, 0, 0, 34) != sound, "the hands are heard");
}

/// Everything at once, at every tempo: nothing hangs, and a stop leaves nothing.
#[test]
fn a_tab_of_everything_ends_with_the_song() {
    let ways = [
        json!({"reach": "hammer", "vibrato": "slight"}),
        json!({"reach": "slide", "ring": true}),
        json!({"reach": "shift", "slideOut": "up"}),
        json!({"tremolo": 30, "ring": true, "late": 17}),
        json!({"trill": [-2, 20], "bend": [[0, 0], [1, 1]]}),
        json!({"damp": "palm", "tremolo": 45}),
        json!({"late": 240, "reach": "hammer", "staccato": true}),
        json!({"slideIn": "above", "slideOut": "down", "stroke": "up"}),
    ];
    for bpm in [40, 125, 255] {
        let mut song = song(&[struck(json!({}))], &[16, 16], 1);
        song.bpm = Number::from(bpm);
        for p in 0..2 {
            let list: Vec<Fret> = (0..64u16)
                .map(|i| {
                    let how = ways[(i as usize * 5 + p) % 8].clone();
                    let string = (i * 7 % 6) as u8;
                    (
                        i * 60,
                        30 + i % 5 * 60,
                        string,
                        50 + (i * 11 % 30) as u8,
                        90,
                        how,
                    )
                })
                .collect();
            put(&mut song, p, 0, clip(1, &list));
        }
        let mut rig = Rig::with(&song, false, &Default::default());
        rig.player.control(SongControl::Play);
        rig.run(1_500_000);
        let end = rig.left.len();
        assert!(rig.left.iter().all(|x| x.abs() < 4.0));
        assert!(rms(&rig.left[..200_000]) > 0.01);
        assert_eq!(rms(&rig.left[end - 1000..]), 0.0, "{bpm}");
    }
}
