//! Echoes that are notes of the song: the tape's, the digital one's and the older delay's.

use crate::beat::NOTE_VALUES;
use crate::modules::{self, steps::song::Song};
use crate::nodes::Delay;
use crate::traits::AudioNode;

const RATE: f32 = 48_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Tape,
    Digital,
    Older,
}
use Kind::{Digital, Older, Tape};

const ALL: [Kind; 3] = [Tape, Digital, Older];

fn division(name: &str) -> usize {
    NOTE_VALUES.iter().position(|n| *n == name).expect(name)
}

/// An echo alone, without the sound itself, as even and as open as it goes.
fn echo(kind: Kind, rate: f32, value: &str, feedback: f32) -> Box<dyn AudioNode> {
    if kind == Older {
        let mut delay = Delay::new(rate, 2_000.0, 333.0, feedback, 1.0);
        delay.set_tempo_sync(true);
        delay.set_division(division(value));
        return Box::new(delay);
    }
    let mut node = modules::build("tape_delay", rate, 128).unwrap();
    for (key, value) in [
        ("mode", (kind == Digital) as u8 as f32),
        ("time", 333.0),
        ("feedback", feedback),
        ("low_cut", 20.0),
        ("high_cut", 20_000.0),
        ("wow", 0.0),
        ("drive", 0.0),
        ("mix", 1.0),
        ("tempo_sync", 1.0),
        ("division", division(value) as f32),
    ] {
        set(node.as_mut(), key, value);
    }
    node
}

fn set(node: &mut dyn AudioNode, key: &str, value: f32) {
    let module = node.as_module().expect("a module");
    let index = module.spec().param_index(key).expect(key);
    module.set_param(index, value);
}

/// Both sides of what comes back of `sound` while the song plays.
fn play(node: &mut dyn AudioNode, song: &Song, sound: &[f32], block: usize) -> [Vec<f32>; 2] {
    let (mut left, mut right) = (sound.to_vec(), sound.to_vec());
    let mut at = 0;
    for (l, r) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
        let effect = node.as_stereo_effect().expect("an effect");
        effect.beat(&song.beat(at, l.len()));
        effect.process_stereo(l, r);
        at += l.len();
    }
    [left, right]
}

/// Silence with short sounds in it: a period of a sine at 1 kHz, which begins at these frames.
fn ticks(rate: f32, frames: usize, at: &[usize]) -> Vec<f32> {
    let mut sound = vec![0.0; frames];
    let period = (rate / 1_000.0) as usize;
    for start in at {
        for i in 0..period {
            sound[start + i] = 0.5 * (std::f32::consts::TAU * i as f32 / period as f32).sin();
        }
    }
    sound
}

/// The frames where a sound begins after silence.
fn onsets(sound: &[f32]) -> Vec<usize> {
    let (mut found, mut silent) = (Vec::new(), usize::MAX / 2);
    for (i, x) in sound.iter().enumerate() {
        if x.abs() > 0.02 {
            if silent > 400 {
                found.push(i);
            }
            silent = 0;
        } else {
            silent += 1;
        }
    }
    found
}

fn near(found: &[usize], due: &[usize], within: usize, what: &str) {
    assert_eq!(found.len(), due.len(), "{what}: {found:?}, not {due:?}");
    for (a, b) in found.iter().zip(due) {
        assert!(a.abs_diff(*b) <= within, "{what}: {found:?}, not {due:?}");
    }
}

/// A dotted eighth at 120 is 375 ms, at 90 half a second; what would be longer than the line of
/// two seconds is halved until it fits.
#[test]
fn an_echo_comes_a_note_later() {
    for kind in ALL {
        for (bpm, value, frames) in [
            (120.0, "1/8 dotted", 18_000),
            (90.0, "1/8 dotted", 24_000),
            (137.31, "1/16 triplet", 3_496),
            (120.0, "1/1", 96_000),
            (120.0, "4 bars", 96_000),
            (100.0, "1/1", 57_600),
            (100.0, "1/1 dotted", 86_400),
            (100.0, "8 bars", 57_600),
        ] {
            let song = Song::new(RATE, bpm);
            let mut node = echo(kind, RATE, value, 0.0);
            let sound = ticks(RATE, 110_000, &[1_000]);
            let [left, right] = play(node.as_mut(), &song, &sound, 128);
            let what = format!("{kind:?}, {value} at {bpm}");
            near(&onsets(&left), &[1_000 + frames], 3, &what);
            assert_eq!(left, right);
        }
    }
}

/// Eight rounds of an echo in quarters are on the eight quarters after the sound, at any size of
/// block and rate.
#[test]
fn echoes_stay_on_the_beat() {
    for kind in ALL {
        for (rate, block) in [
            (44_100.0, 128),
            (RATE, 1),
            (RATE, 100),
            (RATE, 1_024),
            (96_000.0, 512),
        ] {
            let song = Song::new(rate, 150.0);
            let beat = (rate * 0.4) as usize;
            let mut node = echo(kind, rate, "1/4", 0.8);
            let sound = ticks(rate, 9 * beat, &[0]);
            let [left, _] = play(node.as_mut(), &song, &sound, block);
            let due: Vec<usize> = (1..9).map(|i| i * beat).collect();
            near(
                &onsets(&left),
                &due,
                6,
                &format!("{kind:?}, {rate}, {block}"),
            );
        }
    }
}

/// The right side's part of the time and the ping-pong are as they are without a song.
#[test]
fn the_right_side_and_the_ping_pong_stay() {
    let song = Song::new(RATE, 120.0);
    let mut node = echo(Digital, RATE, "1/4", 0.0);
    set(node.as_mut(), "right_time", 0.75);
    let sound = ticks(RATE, 40_000, &[0]);
    let [left, right] = play(node.as_mut(), &song, &sound, 128);
    near(&onsets(&left), &[24_000], 1, "left");
    near(&onsets(&right), &[18_000], 1, "right");
    let mut node = echo(Digital, RATE, "1/8", 0.9);
    set(node.as_mut(), "ping_pong", 1.0);
    let sound = ticks(RATE, 70_000, &[0]);
    let [left, right] = play(node.as_mut(), &song, &sound, 128);
    near(&onsets(&left), &[12_000, 36_000, 60_000], 1, "left");
    near(&onsets(&right), &[24_000, 48_000], 1, "right");
}

/// The tempo changes while a tone goes round: no step that would click, no jump of the level, and
/// after a moment the echoes come at the new time.
#[test]
fn a_new_tempo_is_a_new_time_without_a_click() {
    for kind in ALL {
        for (from, to) in [(120.0, 90.0), (90.0, 120.0), (120.0, 180.0)] {
            let turn = 96_037;
            let song = Song::new(RATE, from).then(turn, to, None);
            let step = std::f32::consts::TAU * 220.0 / RATE;
            // A steady tone, and later ticks into silence.
            let mut sound = ticks(RATE, 400_000, &[330_000]);
            for (i, x) in sound.iter_mut().enumerate().take(192_000) {
                *x = 0.25 * (step * i as f32).sin();
            }
            let mut node = echo(kind, RATE, "1/8 dotted", 0.0);
            let [left, _] = play(node.as_mut(), &song, &sound, 128);
            let what = format!("{kind:?}, {from} to {to}");
            // (A bend of the pitch to twice makes a tone twice as steep, and four times as bent.)
            let kink = |x: &[f32]| {
                let kinks = x.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs());
                kinks.fold(0.0f32, f32::max)
            };
            let before = kink(&left[72_000..turn]);
            let after = kink(&left[turn - 2..turn + 48_000]);
            assert!(
                after < 4.5 * before + 1e-4,
                "{what}: {after} after {before}"
            );
            let level = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32;
            let usual = level(&left[72_000..turn]);
            for (i, x) in left[turn..turn + 72_000].chunks(4_800).enumerate() {
                let db = 10.0 * (level(x) / usual).log10();
                // (A tone that is faded over into itself at another place takes some of it away.)
                assert!(
                    (-6.0..1.0).contains(&db),
                    "{what}: {db} dB in the {i}th tenth"
                );
            }
            let time = (0.75 * 60.0 / to * f64::from(RATE)) as usize;
            let heard = onsets(&left[325_000..]);
            near(&heard[..1], &[5_000 + time], 4, &what);
        }
    }
}

/// A tempo that changes inside a block counts from its frame on, whatever the size of the blocks.
#[test]
fn the_size_of_the_blocks_does_not_matter() {
    let song = Song::new(RATE, 120.0)
        .then(20_011, 97.0, None)
        .then(60_333, 140.0, Some(3.0));
    let sound: Vec<f32> = (0..96_000)
        .map(|i| 0.3 * (0.05 * i as f32).sin() * ((i / 6_000) % 2) as f32)
        .collect();
    for kind in ALL {
        let go = |block: usize| {
            let mut node = echo(kind, RATE, "1/16 dotted", 0.5);
            play(node.as_mut(), &song, &sound, block)
        };
        let wanted = go(128);
        for block in [1, 37, 480, 2_048] {
            let [left, _] = go(block);
            let far = left.iter().zip(&wanted[0]).map(|(a, b)| (a - b).abs());
            // (The tape's motor is looked after every sixteen frames.)
            let far = far.fold(0.0, f32::max);
            assert!(
                far < if kind == Tape { 2e-2 } else { 1e-3 },
                "{kind:?}, {block}: {far}"
            );
        }
    }
}

/// Built at 120, it finds a song at 90: the first echo comes right already, and at its own pitch.
#[test]
fn the_first_echo_of_a_song_is_on_time() {
    let song = Song::new(RATE, 90.0);
    for kind in ALL {
        let mut node = echo(kind, RATE, "1/8", 0.0);
        let effect = node.as_stereo_effect().unwrap();
        // (A host runs a block to have all buffers grown, and does not always clear it after.)
        effect.process_stereo(&mut [0.0; 128], &mut [0.0; 128]);
        let [left, _] = play(node.as_mut(), &song, &ticks(RATE, 30_000, &[0]), 128);
        near(&onsets(&left), &[16_000], 3, &format!("{kind:?}"));
    }
}

/// Without sync the tempo is nothing to it.
#[test]
fn a_time_in_milliseconds_does_not_follow() {
    for kind in ALL {
        let go = |song: &Song| {
            let mut node = echo(kind, RATE, "1/8", 0.5);
            if kind == Older {
                let delay = node.as_any_mut().downcast_mut::<Delay>().unwrap();
                delay.set_tempo_sync(false);
            } else {
                set(node.as_mut(), "tempo_sync", 0.0);
            }
            play(node.as_mut(), song, &ticks(RATE, 60_000, &[0, 7_000]), 128)
        };
        let still = go(&Song::new(RATE, 120.0));
        let moving = go(&Song::new(RATE, 60.0).then(5_000, 200.0, Some(9.0)));
        assert_eq!(still, moving, "{kind:?}");
        near(&onsets(&still[0])[..1], &[15_984], 3, "333 ms");
    }
}
