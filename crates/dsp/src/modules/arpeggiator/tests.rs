//! What the arpeggiator plays, and when.

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::{self, steps::song::Song};
use crate::seed::with_deterministic;

const SECOND: f32 = 48_000.0;

/// A note it plays: the frames where its gate opens and shuts, its pitch and its accent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Played {
    at: usize,
    to: usize,
    pitch: f32,
    accent: bool,
}

struct Course {
    pitch: Vec<f32>,
    notes: Vec<Played>,
}

impl Course {
    fn starts(&self) -> Vec<usize> {
        self.notes.iter().map(|n| n.at).collect()
    }

    fn pitches(&self) -> Vec<f32> {
        self.notes.iter().map(|n| n.pitch).collect()
    }
}

fn node(settings: &str, rate: f32, block: usize, seed: u64) -> Box<dyn crate::AudioNode> {
    let build = || modules::build("arpeggiator", rate, block).unwrap();
    let mut node = with_deterministic(seed, build);
    let module = node.as_module().unwrap();
    for word in settings.split_whitespace() {
        let (key, value) = word.split_once('=').unwrap();
        let index = Arpeggiator::SPEC.param_index(key).expect(key);
        module.set_param(index, value.parse().unwrap());
    }
    node
}

/// The node with `settings` ("key=value ...") while the song plays: the key goes down and up at
/// `key`'s frames by turns.
fn play(settings: &str, song: &Song, key: &[usize], frames: usize, block: usize) -> Course {
    let mut node = node(settings, song.rate, block, 7);
    let mut course = Course {
        pitch: Vec::with_capacity(frames),
        notes: Vec::new(),
    };
    let [mut pitch, mut gate, mut accent, mut open] = [(); 4].map(|_| vec![0.0; block]);
    let mut was = 0.0;
    for at in (0..frames).step_by(block) {
        let n = block.min(frames - at);
        for (i, open) in open.iter_mut().enumerate() {
            let turns = key.iter().filter(|frame| **frame <= at + i).count();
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
        inputs.insert(PortId::GlobalGate, &gates);
        {
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut pitch[..n]);
            outputs.insert(PortId::ArpGate, &mut gate[..n]);
            outputs.insert(PortId::AudioOutput1, &mut accent[..n]);
            node.process(&inputs, &mut outputs, n);
        }
        course.pitch.extend(&pitch[..n]);
        for i in 0..n {
            // What the gate mixer makes of it.
            let now = gate[i] * open[i];
            if was == 0.0 && now > 0.0 {
                course.notes.push(Played {
                    at: at + i,
                    to: frames,
                    pitch: pitch[i],
                    accent: false,
                });
            }
            if now > 0.0 {
                // (It takes a moment to come and to go.)
                course.notes.last_mut().unwrap().accent = accent[i] > 0.5;
            }
            if was > 0.0 && now == 0.0 {
                course.notes.last_mut().unwrap().to = at + i;
            }
            was = now;
        }
    }
    course
}

fn division(name: &str) -> usize {
    NOTE_VALUES.iter().position(|n| *n == name).expect(name)
}

#[test]
fn it_plays_the_notes_of_its_chord() {
    let song = Song::new(SECOND, 120.0);
    let pitches = |settings: &str| play(settings, &song, &[0], 54_000, 128).pitches();
    let of = |name: &str| CHORD_NAMES.iter().position(|n| *n == name).unwrap();
    assert_eq!(of("Own steps"), CHORDS.len());
    let one =
        |chord: &str, order: i32| pitches(&format!("chord={} octaves=1 order={order}", of(chord)));
    assert_eq!(one("Major", 0), [0., 4., 7., 0., 4., 7., 0., 4., 7.]);
    assert_eq!(one("Minor", 1), [7., 3., 0., 7., 3., 0., 7., 3., 0.]);
    assert_eq!(one("Seventh", 2), [0., 4., 7., 10., 7., 4., 0., 4., 7.]);
    assert_eq!(one("One note", 2), [0.; 9]);
    let two = |order: i32| {
        let chord = of("Added ninth");
        pitches(&format!("chord={chord} octaves=2 order={order}"))
    };
    // Up is up: the ninth of the lower octave comes after the note above its root.
    assert_eq!(two(0), [0., 4., 7., 12., 14., 16., 19., 26., 0.]);
    assert_eq!(two(4), [0., 4., 7., 14., 12., 16., 19., 26., 0.]);
    assert_eq!(two(1), [26., 19., 16., 14., 12., 7., 4., 0., 26.]);
}

/// Of a row with rests the rests stay in their places, whatever the order.
#[test]
fn own_steps_may_rest() {
    let song = Song::new(SECOND, 120.0);
    let row = "chord=17 octaves=1 steps=5 note1=0 note2=12 on3=0 note4=-5 note5=7";
    let go = |order: i32| {
        let course = play(&format!("{row} order={order}"), &song, &[0], 60_000, 128);
        let at = course.notes.iter().map(|n| n.at / 6_000);
        let notes: Vec<(usize, f32)> = at.zip(course.pitches()).collect();
        notes[..4].to_vec()
    };
    assert_eq!(go(4), [(0, 0.), (1, 12.), (3, -5.), (4, 7.)]);
    assert_eq!(go(0), [(0, -5.), (1, 0.), (3, 7.), (4, 12.)]);
    assert_eq!(go(1), [(0, 12.), (1, 7.), (3, 0.), (4, -5.)]);
    let all = play(&format!("{row} order=3"), &song, &[0], 600_000, 128);
    assert!(all.starts().iter().all(|at| at / 6_000 % 5 != 2));
    for pitch in [-5.0, 0.0, 7.0, 12.0] {
        let count = all.pitches().iter().filter(|p| **p == pitch).count();
        assert!((12..=28).contains(&count), "{pitch}: {count} of 80");
    }
    // A row of rests alone is silent.
    let none = "chord=17 steps=2 on1=0 on2=0";
    for order in 0..5 {
        let course = play(&format!("{none} order={order}"), &song, &[0], 60_000, 128);
        assert!(course.notes.is_empty());
    }
}

/// Every note is on its frame and as long as it should be: from the key on, with a swing, and as a
/// part of a second.
#[test]
fn a_note_is_a_note_value_from_the_key_on() {
    let song = Song::new(SECOND, 120.0);
    let course = play("gate=0.5", &song, &[1_234, 60_000], 80_000, 128);
    assert_eq!(
        course.starts(),
        Vec::from_iter((0..10).map(|i| 1_234 + 6_000 * i))
    );
    assert!(course.notes[..9].iter().all(|n| n.to - n.at == 3_000));
    // The key is let go in the middle of a note.
    assert_eq!(course.notes[9].to, 60_000.min(course.notes[9].at + 3_000));
    for (name, frames) in [
        ("1/8 dotted", 18_000),
        ("1/16 triplet", 4_000),
        ("1/1", 96_000),
    ] {
        let settings = format!("division={}", division(name));
        let course = play(&settings, &song, &[0], 200_000, 128);
        let due = Vec::from_iter((0..200_000).step_by(frames));
        assert_eq!(course.starts(), due, "{name}");
    }
    let course = play("swing=0.25 gate=0.5", &song, &[0], 30_000, 128);
    assert_eq!(course.starts(), [0, 7_500, 12_000, 19_500, 24_000]);
    let long: Vec<usize> = course.notes.iter().map(|n| n.to - n.at).collect();
    assert_eq!(long[..4], [3_750, 2_250, 3_750, 2_250]);
    // (The knob's number has 32 bits: the last digit may make it a frame.)
    let course = play("tempo_sync=0 rate=10", &song, &[5], 30_000, 128);
    assert_eq!(course.notes.len(), 7);
    for (i, note) in course.notes.iter().enumerate() {
        assert!(note.at.abs_diff(5 + 4_800 * i) <= 1, "{note:?}");
    }
}

#[test]
fn accents_come_every_so_many_notes() {
    let song = Song::new(SECOND, 120.0);
    let accents = |settings: &str| {
        let course = play(settings, &song, &[0], 60_000, 128);
        Vec::from_iter(course.notes.iter().map(|n| n.accent as u8))
    };
    assert_eq!(accents("accent=3"), [1, 0, 0, 1, 0, 0, 1, 0, 0, 1]);
    assert_eq!(accents("accent=0"), [0; 10]);
    assert_eq!(accents("accent=1"), [1; 10]);
}

/// At a length of 1 the gate stays open and only the pitch moves; a rest shuts it.
#[test]
fn full_notes_are_tied() {
    let song = Song::new(SECOND, 120.0);
    for restart in [0, 1] {
        let settings = format!(
            "gate=1 chord=17 octaves=1 steps=4 note2=5 note3=9 on4=0 order=4 restart={restart}"
        );
        let course = play(&settings, &song, &[0], 48_000, 128);
        assert_eq!(course.starts(), [0, 24_000]);
        assert_eq!(course.notes[0].to, 18_000);
        let at = |i: usize| course.pitch[i * 6_000];
        assert_eq!([0, 1, 2, 3, 4].map(at), [0.0, 5.0, 9.0, 9.0, 0.0]);
        assert_eq!(course.pitch[5_999], 0.0);
    }
    // Nearly full ones still strike, however fast they are.
    for division in ["1/32 triplet", "1/16"].map(division) {
        let settings = format!("gate=0.999 division={division}");
        let course = play(&settings, &Song::new(SECOND, 300.0), &[0], 48_000, 128);
        let gaps = course.notes.windows(2).map(|w| w[1].at - w[0].to);
        assert!(
            gaps.clone().all(|gap| gap >= 40),
            "{:?}",
            Vec::from_iter(gaps)
        );
    }
}

/// Without `restart` a note is known by its place in the song, whenever its key comes.
#[test]
fn it_stands_on_the_songs_beat() {
    let song = Song::new(SECOND, 120.0);
    let settings = "chord=12 octaves=1 restart=0 gate=0.5";
    // (0, 3, 7 and 10 by turns, 6,000 frames each.)
    let course = play(settings, &song, &[13_000, 40_000, 46_900], 70_000, 128);
    assert_eq!(
        course.starts(),
        [13_000, 18_000, 24_000, 30_000, 36_000, 46_900, 54_000, 60_000, 66_000]
    );
    assert_eq!(course.pitches(), [7., 10., 0., 3., 7., 0., 3., 7., 10.]);
    // The first had begun before its key, and ends where it would have.
    assert_eq!(course.notes[0].to, 15_000);
    // One that comes after its note's end waits for the next.
    let late = play(settings, &song, &[15_500], 20_000, 128);
    assert_eq!(late.starts(), [18_000]);
    // Two voices agree, on a random order as well.
    let settings = "chord=12 octaves=3 restart=0 order=3";
    let a = play(settings, &song, &[0], 300_000, 128);
    let b = play(settings, &song, &[90_000], 300_000, 480);
    assert_eq!(a.notes[15..], b.notes[..]);
}

/// The song goes round, elsewhere, stops and starts, all in the middle of a block.
#[test]
fn a_loop_a_seek_and_a_pause() {
    let settings = "chord=12 octaves=1 restart=0 gate=0.5";
    // Round after seven notes: the next is the first again.
    let song = Song::new(SECOND, 120.0).then(42_000, 120.0, Some(0.0));
    let course = play(settings, &song, &[0], 60_000, 128);
    assert_eq!(course.starts(), Vec::from_iter((0..60_000).step_by(6_000)));
    assert_eq!(course.pitches(), [0., 3., 7., 10., 0., 3., 7., 0., 3., 7.]);
    // On to the middle of the sixteenth note.
    let song = Song::new(SECOND, 120.0).then(20_011, 120.0, Some(15.25 / 4.0));
    let course = play(settings, &song, &[0], 40_000, 128);
    assert_eq!(course.pitches()[..6], [0., 3., 7., 10., 10., 0.]);
    assert_eq!(course.starts()[4..6], [20_011 + 1, 20_011 + 4_500]);
    // A tied one goes on through a loop without a new stroke.
    let song = Song::new(SECOND, 120.0).then(42_000, 120.0, Some(0.0));
    let course = play("restart=0 gate=1", &song, &[0], 60_000, 128);
    assert_eq!(course.starts(), [0]);
    // It stops: the notes go on by themselves, as fast as before.
    let mut song = Song::new(SECOND, 120.0);
    song.runs = false;
    let course = play(settings, &song, &[1_000], 30_000, 128);
    assert_eq!(
        course.starts(),
        Vec::from_iter((1_000..30_000).step_by(6_000))
    );
}

/// A tempo that changes in the middle of a note counts from its frame on, for what is left of it.
#[test]
fn a_new_tempo_counts_at_once() {
    // A quarter of the fourth note was played: three quarters are left, twice as long.
    let song = Song::new(SECOND, 120.0).then(19_500, 60.0, None);
    for restart in [0, 1] {
        for block in [1, 64, 1_000] {
            let settings = format!("restart={restart} gate=0.5");
            let course = play(&settings, &song, &[0], 60_000, block);
            assert_eq!(
                course.starts(),
                [0, 6_000, 12_000, 18_000, 28_500, 40_500, 52_500]
            );
            assert_eq!(course.notes[3].to, 19_500 + 3_000);
        }
    }
}

/// The same notes at any size of block, and on the same places at any rate.
#[test]
fn blocks_and_rates_do_not_matter() {
    let settings = "chord=16 octaves=2 order=3 swing=0.2";
    for restart in [0, 1] {
        let settings = format!("{settings} restart={restart}");
        let song = |rate: f32| {
            let at = |frame: usize| (frame as f32 * rate / SECOND) as usize;
            (Song::new(rate, 133.7).then(at(50_000), 91.3, None)).then(at(90_000), 160.0, Some(2.1))
        };
        let wanted = play(&settings, &song(SECOND), &[3_000], 144_000, 128);
        for block in [1, 13, 100, 480, 2_048] {
            let other = play(&settings, &song(SECOND), &[3_000], 144_000, block);
            assert_eq!(other.notes, wanted.notes, "{block}");
        }
        for rate in [44_100.0, 96_000.0] {
            let factor = rate / SECOND;
            let frames = (144_000.0 * factor) as usize;
            let other = play(
                &settings,
                &song(rate),
                &[(3_000.0 * factor) as usize],
                frames,
                128,
            );
            assert_eq!(other.pitches(), wanted.pitches());
            for (a, b) in other.notes.iter().zip(&wanted.notes) {
                assert!(
                    (a.at as f32 / factor - b.at as f32).abs() <= 3.0,
                    "{a:?} {b:?}"
                );
            }
        }
    }
}

/// After ten minutes every note is still within a frame of where it belongs.
#[test]
fn ten_minutes_do_not_shift_it() {
    let bpm = 133.7;
    let song = Song::new(SECOND, bpm);
    let step = 60.0 / bpm / 6.0 * f64::from(SECOND);
    let frames = 600 * SECOND as usize;
    for restart in [0, 1] {
        let settings = format!("restart={restart} division={}", division("1/16 triplet"));
        let course = play(&settings, &song, &[0], frames, 1_024);
        assert_eq!(course.notes.len(), (frames as f64 / step).ceil() as usize);
        for (i, note) in course.notes.iter().enumerate() {
            let due = i as f64 * step;
            assert!(
                (note.at as f64 - due).abs() <= 1.0,
                "{i}: {} for {due}",
                note.at
            );
        }
    }
}

/// Every key of a random order throws its own dice.
#[test]
fn random_never_repeats_a_note() {
    let song = Song::new(SECOND, 240.0);
    let keys = [0, 299_990, 300_000];
    let course = play("chord=12 octaves=2 order=3", &song, &keys, 600_000, 128);
    let notes = course.pitches();
    let (first, second) = notes.split_at(100);
    for notes in [first, second] {
        assert!(notes.windows(2).all(|w| w[0] != w[1]));
    }
    assert_ne!(first, second);
}

/// Off, it leaves the voice alone.
#[test]
fn off_it_lets_the_key_through() {
    let course = play(
        "active=0",
        &Song::new(SECOND, 120.0),
        &[100, 9_000],
        10_000,
        128,
    );
    assert_eq!(course.starts(), [100]);
    assert_eq!(course.notes[0].to, 9_000);
    assert!(course.pitch.iter().all(|x| *x == 0.0));
}
