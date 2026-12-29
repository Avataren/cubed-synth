//! The steps in time with a song.

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::{self, steps::song::Song};
use crate::seed::with_deterministic;

const RATE: f32 = 48_000.0;

struct Course {
    out: Vec<f32>,
    /// The frames where a pulse begins.
    pulses: Vec<usize>,
}

/// The node in its steps, with `settings` ("key=value ..."), while the song plays: its gate is
/// opened and closed at `gate`'s frames by turns.
fn play(settings: &str, song: &Song, gate: &[usize], frames: usize, block: usize) -> Course {
    let mut node = with_deterministic(7, || modules::build("stages", song.rate, block).unwrap());
    let module = node.as_module().unwrap();
    for word in format!("mode=1 tempo_sync=1 {settings}").split_whitespace() {
        let (key, value) = word.split_once('=').unwrap();
        let index = Stages::SPEC.params.iter().position(|p| p.key == key);
        module.set_param(index.expect(key), value.parse().unwrap());
    }
    let mut course = Course {
        out: Vec::with_capacity(frames),
        pulses: Vec::new(),
    };
    let (mut out, mut pulse) = (vec![0.0; block], vec![0.0; block]);
    let (mut open, mut was) = (vec![0.0; block], 0.0);
    for at in (0..frames).step_by(block) {
        let n = block.min(frames - at);
        for (i, open) in open.iter_mut().enumerate() {
            let turns = gate.iter().filter(|frame| **frame <= at + i).count();
            *open = (turns % 2) as f32;
        }
        node.note(&Note {
            frequency: &[],
            key: None,
            count: 0,
            beat: song.beat(at, n),
            touch: Default::default(),
            phrase: Default::default(),
        });
        let gates = [ModulationSource {
            buffer: &open[..n],
            amount: 1.0,
            mod_type: ModulationType::Additive,
            transformation: ModulationTransformation::None,
        }];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::CombinedGate, &gates);
        let mut outputs = Outputs::new();
        outputs.insert(PortId::AudioOutput0, &mut out[..n]);
        outputs.insert(PortId::AudioOutput1, &mut pulse[..n]);
        node.process(&inputs, &mut outputs, n);
        course.out.extend(&out[..n]);
        for (i, x) in pulse[..n].iter().enumerate() {
            if was < 0.5 && *x >= 0.5 {
                course.pulses.push(at + i);
            }
            was = *x;
        }
    }
    course
}

/// Eight levels that differ, and as many steps.
const ROW: &str = "count=8 level1=0.1 level2=0.2 level3=0.3 level4=0.4 level5=0.5 level6=0.6 \
                   level7=0.7 level8=0.8";
const LEVELS: [f32; 8] = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];

fn division(name: &str) -> usize {
    NOTE_VALUES.iter().position(|n| *n == name).expect(name)
}

/// The level in the middle of what lasts from one pulse to the next.
fn level_after(course: &Course, i: usize) -> f32 {
    let to = course
        .pulses
        .get(i + 1)
        .copied()
        .unwrap_or(course.out.len());
    course.out[(course.pulses[i] + to) / 2]
}

#[test]
fn a_step_is_a_note_value_from_the_key_on() {
    // 6,000 frames a sixteenth. The key is anywhere.
    let song = Song::new(RATE, 120.0);
    let course = play(ROW, &song, &[1_234], 60_000, 128);
    let due: Vec<usize> = (0..10).map(|i| 1_234 + 6_000 * i).collect();
    assert_eq!(course.pulses[..10], due);
    for (i, level) in LEVELS.iter().enumerate() {
        assert_eq!(level_after(&course, i), *level);
    }
    assert_eq!(level_after(&course, 8), 0.1);
    for (name, frames) in [
        ("1/8 dotted", 18_000),
        ("1/16 triplet", 4_000),
        ("1/1", 96_000),
    ] {
        let settings = format!("{ROW} division={}", division(name));
        let course = play(&settings, &song, &[0], 200_000, 128);
        for (i, pulse) in course.pulses.iter().enumerate() {
            assert_eq!(*pulse, i * frames, "{name}");
        }
    }
}

/// Without `restart` the first level is where the song begins, and every eight steps after it,
/// whenever the key comes.
#[test]
fn a_row_stands_on_the_songs_beat() {
    let song = Song::new(RATE, 120.0);
    let settings = format!("{ROW} restart=0");
    let course = play(&settings, &song, &[13_000, 50_500, 76_900], 120_000, 128);
    // A key in the middle of the third step plays what is left of it.
    assert_eq!(course.pulses[..3], [13_000, 18_000, 24_000]);
    assert_eq!(level_after(&course, 0), 0.3);
    assert_eq!(level_after(&course, 1), 0.4);
    // One that comes a little before the thirteenth means that: 1,100 frames of 6,000 early.
    let key = course.pulses.iter().position(|p| *p == 76_900).unwrap();
    assert_eq!(course.pulses[key + 1], 78_000 + 6_000);
    assert_eq!(level_after(&course, key), 0.6);
    // The orders, by the number of the step.
    for (order, first) in [
        (1, [0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2, 0.1, 0.8]),
        (2, [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.7]),
    ] {
        let settings = format!("{settings} order={order}");
        let whole = play(&settings, &song, &[0], 200_000, 128);
        let levels: Vec<f32> = (0..9).map(|i| level_after(&whole, i)).collect();
        assert_eq!(levels, first);
        let late = play(&settings, &song, &[96_000], 200_000, 128);
        assert_eq!(whole.out[96_100..], late.out[96_100..]);
    }
    // And at random: all keys agree, each step moves.
    let settings = format!("{settings} order=3");
    let whole = play(&settings, &song, &[0], 400_000, 128);
    let late = play(&settings, &song, &[96_000], 400_000, 128);
    assert_eq!(whole.out[96_100..], late.out[96_100..]);
    for i in 1..whole.pulses.len() - 1 {
        assert_ne!(level_after(&whole, i), level_after(&whole, i - 1));
    }
}

/// Ten minutes of thirty-second triplets at a tempo that divides nothing: the last step is as near
/// its time as the first.
#[test]
fn ten_minutes_later_it_is_still_on_the_beat() {
    let (rate, bpm) = (44_100.0, 137.31);
    let song = Song::new(rate, bpm);
    let step = 60.0 / bpm / 12.0 * rate as f64;
    let frames = 600 * rate as usize;
    for restart in [0, 1] {
        let settings = format!(
            "{ROW} restart={restart} division={}",
            division("1/32 triplet")
        );
        let course = play(&settings, &song, &[0], frames, 512);
        assert_eq!(course.pulses.len(), (frames as f64 / step).ceil() as usize);
        let mut worst = 0.0f64;
        for (i, pulse) in course.pulses.iter().enumerate() {
            worst = worst.max((*pulse as f64 - i as f64 * step).abs());
        }
        // (A step begins on the first frame that is not before it.)
        assert!(worst < 1.01, "restart {restart}: {worst} frames off");
    }
}

/// The tempo changes in the middle of a step, and again in the same one: the step goes on from as
/// far as it was, the level without a corner, and none is left out.
#[test]
fn a_new_tempo_counts_at_once() {
    for restart in [0, 1] {
        for block in [128, 100, 1_024] {
            let song = Song::new(RATE, 120.0)
                .then(9_000, 60.0, None)
                .then(12_000, 240.0, None);
            let settings = format!("{ROW} restart={restart} glide=1");
            let course = play(&settings, &song, &[0], 60_000, block);
            // Half of the second step at 120, a quarter at 60, the last quarter at 240.
            let due = [0, 6_000, 12_750, 15_750, 18_750, 21_750];
            assert_eq!(course.pulses[..6], due, "restart {restart}, {block}");
            // The way to a level is 0.1 in 3,000 frames at the fastest, steepest at its start
            // (3.2 times the mean, with a `curve` of 3).
            let steepest = course.out[..30_000].windows(2);
            let steepest = steepest.map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(steepest < 0.1 / 3_000.0 * 3.2, "{steepest}");
        }
    }
}

#[test]
fn the_size_of_the_blocks_and_the_rate_change_nothing() {
    let song = |rate: f32| {
        let frame = |seconds: f32| (seconds * rate) as usize;
        Song::new(rate, 133.0)
            .then(frame(0.7), 97.0, None)
            .then(frame(1.5), 97.0, Some(1.0))
            .then(frame(2.25), 171.0, None)
    };
    for settings in [
        "restart=1 length=0.6",
        "restart=0 glide=0.4",
        "restart=0 order=3",
    ] {
        let settings = format!("{ROW} {settings} division={}", division("1/16 triplet"));
        let gate = |rate: f32| [0.05, 1.0, 1.1].map(|s| (s * rate) as usize);
        let whole = play(&settings, &song(RATE), &gate(RATE), 144_000, 128);
        for block in [1, 64, 100, 441, 2_048] {
            let other = play(&settings, &song(RATE), &gate(RATE), 144_000, block);
            assert_eq!(whole.pulses, other.pulses, "{settings} in {block}");
            let apart = whole.out.iter().zip(&other.out);
            let apart = apart.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(apart < 2e-5, "{settings} in {block}: {apart}");
        }
        for rate in [44_100.0, 96_000.0] {
            let frames = (3.0 * rate) as usize;
            let other = play(&settings, &song(rate), &gate(rate), frames, 128);
            assert_eq!(whole.pulses.len(), other.pulses.len());
            for (a, b) in whole.pulses.iter().zip(&other.pulses) {
                let apart = *a as f32 / RATE - *b as f32 / rate;
                assert!(apart.abs() < 6e-5, "{settings} at {rate}: {apart} s");
            }
        }
    }
}

/// A loop that comes back, and a seek: the row on the beat goes where the song goes, one that
/// began with the key goes on.
#[test]
fn it_goes_where_the_song_goes() {
    // From 2.1 beats back to 1.35: from the ninth step into the sixth.
    let song = Song::new(RATE, 120.0).then(50_400, 120.0, Some(1.35));
    let on_beat = play(&format!("{ROW} restart=0"), &song, &[0], 100_000, 128);
    let jump = on_beat.pulses.iter().position(|p| *p == 50_400).unwrap();
    assert_eq!(on_beat.pulses[jump + 1], 50_400 + 3_600);
    assert_eq!(level_after(&on_beat, jump), 0.6);
    assert_eq!(level_after(&on_beat, jump + 1), 0.7);
    // It moves to the level in a millisecond.
    let around = &on_beat.out[50_390..50_460];
    let step = around.windows(2).map(|w| (w[1] - w[0]).abs());
    assert!(step.fold(0.0, f32::max) < 0.05);
    let with_key = play(ROW, &song, &[0], 100_000, 128);
    let due: Vec<usize> = (0..17).map(|i| i * 6_000).collect();
    assert_eq!(with_key.pulses, due);
    // Eight steps back, into the same one: nothing is struck again.
    let song = Song::new(RATE, 120.0).then(60_000 + 2_000, 120.0, Some(0.5 + 2_000.0 / 24_000.0));
    let round = play(&format!("{ROW} restart=0"), &song, &[0], 100_000, 128);
    assert_eq!(round.pulses, due);
}

/// While no song runs a key begins a step, and the steps last as long as the tempo that is set
/// says; when a song starts under a held key, the row goes to its beat.
#[test]
fn without_a_song_the_tempo_that_is_set_counts() {
    let still = Song {
        runs: false,
        ..Song::new(RATE, 90.0)
    };
    for restart in [0, 1] {
        let settings = format!("{ROW} restart={restart}");
        let course = play(&settings, &still, &[500, 20_000, 30_000], 60_000, 128);
        assert_eq!(
            course.pulses[..6],
            [500, 8_500, 16_500, 30_000, 38_000, 46_000]
        );
        // It starts anew, or goes on.
        let next = if restart == 1 { 0.1 } else { 0.4 };
        assert_eq!(level_after(&course, 3), next);
    }
}

/// A patch that says nothing of a tempo sounds as if there was none, and `rate` holds.
#[test]
fn unless_it_is_told_to_it_does_not_follow() {
    let song = Song::new(RATE, 200.0).then(5_000, 70.0, Some(9.0));
    for restart in [0, 1] {
        let settings = format!("{ROW} tempo_sync=0 rate=10 restart={restart}");
        let course = play(&settings, &song, &[0], 48_000, 128);
        assert_eq!(course.pulses.len(), 10);
        assert!(course
            .pulses
            .iter()
            .enumerate()
            .all(|(i, p)| p.abs_diff(i * 4_800) <= 1));
    }
    let state = crate::catalog::node_spec("stages").unwrap();
    assert_eq!(state.default_state("a")["tempo_sync"], false);
    assert_eq!(state.new_state("a")["tempo_sync"], true);
}
