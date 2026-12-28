//! What the guitars and basses of the General MIDI bank make of the hands of a tab: how loud a
//! note is that a finger comes down for, how long one lasts under the palm, which pitch an
//! overtone has, and that a string is taken over without a click. Every note is heard beside the
//! same one picked, for that is what a player would compare it with.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;
#[path = "common/tab.rs"]
mod tab;

use clip_song::{db, rms, song, Rig, RATE, ROW};
use common::largest_step;
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;
use serde_json::{json, Value};
use tab::{clip, put, Fret};

const NYLON: u8 = 24;
const STEEL: u8 = 25;
const CLEAN: u8 = 27;
const CRUNCH: u8 = 29;
const LEAD: u8 = 30;
const FINGER_BASS: u8 = 33;
const PICK_BASS: u8 = 34;
const GUITARS: [u8; 5] = [NYLON, STEEL, CLEAN, CRUNCH, LEAD];
const BASSES: [u8; 2] = [FINGER_BASS, PICK_BASS];

/// Two quarters of a phrase: half a second each.
const HALF: usize = 4 * ROW;

fn hear(program: u8, list: &[Fret], rows: usize) -> Vec<f32> {
    let bank = MidiBank::general_midi();
    let patch = bank.song_patch(bank.program(0, 0, program).unwrap());
    let mut song = song(&[patch.to_string()], &[64], 1);
    put(&mut song, 0, 0, clip(1, list));
    let mut rig = Rig::new(&song);
    rig.player.control(SongControl::Play);
    rig.run(rows * ROW);
    rig.left
}

/// Two notes on one string, half a second each, the second one like this.
fn pair(program: u8, string: u8, from: u8, to: u8, vel: u8, how: Value) -> Vec<f32> {
    let list = [
        (0, 960, string, from, 100, json!({})),
        (960, 960, string, to, vel, how),
    ];
    hear(program, &list, 10)
}

/// The level as ears weigh it, roughly: the lows count less.
fn weighed(x: &[f32]) -> f32 {
    let mut low = [0.0f32; 2];
    let cut = 1.0 - (-std::f32::consts::TAU * 250.0 / RATE).exp();
    let high = |x: &f32| {
        low[0] += cut * (x - low[0]);
        let y = x - low[0];
        low[1] += cut * (y - low[1]);
        y - low[1]
    };
    rms(&x.iter().map(high).collect::<Vec<_>>())
}

/// How loud the second note of a pair is in its first 150 ms, in dB, against the same in `than`.
fn beside(x: &[f32], than: &[f32]) -> f32 {
    let first = HALF..HALF + 7_200;
    db(weighed(&x[first.clone()]), weighed(&than[first]))
}

/// The seconds until a note that begins at frame `from` has fallen by 20 dB.
fn lasts(x: &[f32], from: usize) -> f32 {
    // (Longer than a swing of the lowest string.)
    let level: Vec<f32> = x[from..].windows(1_440).step_by(480).map(rms).collect();
    let (top, most) = level[..12]
        .iter()
        .enumerate()
        .fold((0, 0.0f32), |m, (i, l)| if *l > m.1 { (i, *l) } else { m });
    let below = level[top..].iter().position(|l| *l < 0.1 * most);
    below.unwrap_or(level.len()) as f32 * 0.01
}

/// How much of the sound is at a key and the octaves and twelfths over it, against another key.
fn at_key(x: &[f32], key: f32) -> f32 {
    let hz = 440.0 * ((key - 69.0) / 12.0).exp2();
    let (mut re, mut im) = (0.0f64, 0.0f64);
    let n = x.len() as f64;
    for (i, x) in x.iter().enumerate() {
        let window = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
        let phase = std::f64::consts::TAU * hz as f64 * i as f64 / RATE as f64;
        re += *x as f64 * window * phase.cos();
        im += *x as f64 * window * phase.sin();
    }
    ((re * re + im * im).sqrt() * 4.0 / n) as f32
}

/// The key, to a twentieth of a semitone, near `about`, where most of the sound is.
fn key_of(x: &[f32], about: f32) -> f32 {
    (-20..=20)
        .map(|i| about + i as f32 * 0.05)
        .map(|key| (key, at_key(x, key)))
        .fold((0.0, 0.0f32), |m, k| if k.1 > m.1 { k } else { m })
        .0
}

/// The strings and frets that are tried: `(string, open string)` of a guitar and of a bass.
fn strings(program: u8) -> &'static [(u8, u8)] {
    if BASSES.contains(&program) {
        &[(1, 43), (2, 38), (4, 28)]
    } else {
        &[(1, 64), (3, 55), (4, 50), (6, 40)]
    }
}

fn median(mut x: Vec<f32>) -> f32 {
    x.sort_by(f32::total_cmp);
    x[x.len() / 2]
}

/// A finger that comes down on a string sets it off nearly as well as a pick, one that leaves it
/// as well; and one that does it softly is softer, whatever the stroke before was.
#[test]
fn a_hammered_note_is_a_little_softer_than_a_picked_one() {
    for program in GUITARS.into_iter().chain(BASSES) {
        let (mut up, mut down, mut soft) = (Vec::new(), Vec::new(), Vec::new());
        for &(string, open) in strings(program) {
            for fret in [2, 7] {
                let (low, high) = (open + fret, open + fret + 2);
                let hammer = json!({"reach": "hammer"});
                let play =
                    |from, to, vel, how: &Value| pair(program, string, from, to, vel, how.clone());
                let picked = play(low, high, 100, &json!({}));
                up.push(beside(&play(low, high, 100, &hammer), &picked));
                soft.push(beside(&play(low, high, 50, &hammer), &picked));
                let picked = play(high, low, 100, &json!({}));
                down.push(beside(&play(high, low, 100, &hammer), &picked));
            }
        }
        println!("{program}: up {up:.1?}, down {down:.1?}, soft {soft:.1?}");
        let (up, down, soft) = (median(up), median(down), median(soft));
        // (An amplifier that distorts makes all of them alike.)
        let hot = [CRUNCH, LEAD].contains(&program);
        let most = if hot { 4.0 } else { 0.5 };
        assert!((-8.0..most).contains(&up), "{program}: up {up}");
        assert!((-6.0..most + 2.0).contains(&down), "{program}: down {down}");
        // (Under a soft finger the string goes on from the stroke before, and an amplifier that
        // squeezes what it gets, as that of the bass with a pick, makes little of the rest.)
        let most = up
            + if hot || program == PICK_BASS {
                1.0
            } else {
                -2.0
            };
        assert!(soft < most, "{program}: soft {soft}, up {up}");
    }
}

/// Some tenths of a second: the note is there, and then it is not.
#[test]
fn a_palm_lets_the_note_be_heard_and_no_longer() {
    for program in GUITARS.into_iter().chain(BASSES) {
        for &(string, open) in strings(program) {
            let play = |how: Value| pair(program, string, open + 3, open + 3, 100, how);
            let (picked, palm) = (play(json!({})), play(json!({"damp": "palm"})));
            let (level, lasts) = (beside(&palm, &picked), lasts(&palm, HALF));
            println!("{program}/{string}: {level:.1} dB, {lasts:.2} s");
            assert!((-14.0..0.0).contains(&level), "{program}/{string}: {level}");
            let most = if program == LEAD { 0.6 } else { 0.5 };
            assert!((0.08..most).contains(&lasts), "{program}/{string}: {lasts}");
            let key = key_of(&palm[HALF + 960..HALF + 7_200], open as f32 + 3.0);
            assert!((key - open as f32 - 3.0).abs() < 0.35, "{program}/{string}");
        }
    }
}

/// A click with a thud in it: hardly a pitch, but not nothing either.
#[test]
fn a_dead_note_is_short_and_to_be_heard() {
    for program in GUITARS.into_iter().chain(BASSES) {
        for &(string, open) in strings(program) {
            let play = |how: Value| pair(program, string, open + 3, open + 3, 100, how);
            let (picked, dead) = (play(json!({})), play(json!({"damp": "dead"})));
            let (level, lasts) = (beside(&dead, &picked), lasts(&dead, HALF));
            println!("{program}/{string}: {level:.1} dB, {lasts:.2} s");
            assert!(
                (-26.0..-2.0).contains(&level),
                "{program}/{string}: {level}"
            );
            assert!((0.01..0.12).contains(&lasts), "{program}/{string}: {lasts}");
        }
    }
}

/// The string is as long as it is, and what sounds is the overtone that the tab says.
#[test]
fn a_harmonic_has_the_pitch_that_is_written() {
    for program in GUITARS.into_iter().chain(BASSES) {
        let (string, open) = strings(program)[1];
        for (kind, partial, up) in [("natural", 2, 12), ("natural", 3, 19), ("natural", 4, 24)] {
            let how = json!({"harmonic": kind, "partial": partial});
            let list = [(0, 1920, string, open + up, 100, how)];
            let sound = hear(program, &list, 6);
            let picked = hear(program, &[(0, 1920, string, open + 5, 100, json!({}))], 6);
            let (note, own) = (open as f32 + up as f32, open as f32);
            let late = &sound[9_600..24_000];
            assert!(
                (key_of(late, note) - note).abs() < 0.2,
                "{program}/{partial}"
            );
            // (What the tension adds is why it is not looked for at one place alone.)
            let over = db(
                at_key(late, key_of(late, note)),
                at_key(late, key_of(late, own)),
            );
            let level = db(weighed(&sound[..9_600]), weighed(&picked[..9_600]));
            println!("{program}/{partial}: {over:.1} dB over the string, {level:.1} dB");
            assert!(over > 10.0, "{program}/{partial}: {over}");
            assert!(
                (-10.0..6.0).contains(&level),
                "{program}/{partial}: {level}"
            );
        }
    }
}

/// The thumb and the finger that pulls are for a bass: louder than its plain notes, but not so
/// much that they stand alone.
#[test]
fn a_slapped_bass_stands_out_a_little() {
    for program in BASSES {
        for &(string, open) in strings(program) {
            let play = |how: Value| pair(program, string, open + 2, open + 2, 100, how);
            let picked = play(json!({}));
            for strike in ["slap", "pop"] {
                let struck = play(json!({"strike": strike}));
                let level = beside(&struck, &picked);
                let peak = struck.iter().fold(0.0f32, |a, x| a.max(x.abs()));
                println!("{program}/{string} {strike}: {level:.1} dB, peak {peak:.2}");
                assert!(
                    (-4.0..9.0).contains(&level),
                    "{program}/{string} {strike}: {level}"
                );
                assert!(peak < 1.0, "{program}/{string} {strike}: {peak}");
            }
        }
    }
}

/// Whatever takes a string over, the sound goes on from where it is: no step is much larger than
/// those of a string that is picked.
#[test]
fn a_string_is_taken_over_without_a_click() {
    let ways = [
        json!({"reach": "hammer"}),
        json!({"reach": "slide"}),
        json!({"damp": "palm"}),
        json!({"damp": "dead"}),
        json!({"strike": "tap"}),
    ];
    let mut wrong = Vec::new();
    for program in GUITARS.into_iter().chain(BASSES) {
        let (string, open) = strings(program)[1];
        let picked = pair(program, string, open + 3, open + 5, 100, json!({}));
        let most = largest_step(&picked);
        for how in &ways {
            let sound = pair(program, string, open + 3, open + 5, 100, how.clone());
            let over = db(largest_step(&sound[HALF - 480..]), most);
            println!("{program} {how}: {over:.1} dB");
            if over > 4.0 {
                wrong.push(format!("{program} {how}: {over:.1} dB"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
