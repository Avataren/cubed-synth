//! The patterns in time with a song.

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::steps::song::Song;

const RATE: f32 = 48_000.0;

/// The sound of the node and the frames where its gate rises, while the song plays: its key goes
/// down and up at `key`'s frames by turns.
fn play(
    settings: &str,
    song: &Song,
    key: &[usize],
    frames: usize,
    block: usize,
) -> (Vec<f32>, Vec<usize>) {
    let mut node = Acid::new(&Context {
        sample_rate: song.rate,
        block_size: block,
        seed: 3,
    });
    for word in format!("pattern=1 {settings}").split_whitespace() {
        let (key, value) = word.split_once('=').unwrap();
        let index = Acid::SPEC.params.iter().position(|p| p.key == key);
        node.set_param(index.expect(key), value.parse().unwrap());
    }
    let (mut sound, mut rises, mut was) = (Vec::new(), Vec::new(), 0.0);
    for at in (0..frames).step_by(block) {
        let n = block.min(frames - at);
        let turns = |i: usize| key.iter().filter(|frame| **frame <= at + i).count();
        let gate: Vec<f32> = (0..n).map(|i| (turns(i) % 2) as f32).collect();
        node.note(&Note {
            frequency: &[],
            key: None,
            count: 0,
            beat: song.beat(at, n),
            touch: Default::default(),
            phrase: Default::default(),
        });
        let source = |buffer| {
            [ModulationSource {
                buffer,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }]
        };
        let (hz, velocity) = (vec![65.4; n], vec![0.5; n]);
        let (hz, velocity, gate) = (source(&hz), source(&velocity), source(&gate));
        let mut inputs = Inputs::new();
        inputs.insert(PortId::GlobalFrequency, &hz);
        inputs.insert(PortId::GlobalVelocity, &velocity);
        inputs.insert(PortId::CombinedGate, &gate);
        let (mut left, mut up) = (vec![0.0; n], vec![0.0; n]);
        {
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left);
            outputs.insert(PortId::AudioOutput2, &mut up);
            node.render(&inputs, &mut outputs, n);
        }
        for (i, x) in up.iter().enumerate() {
            if was < 0.5 && *x >= 0.5 {
                rises.push(at + i);
            }
            was = *x;
        }
        sound.extend(left);
    }
    (sound, rises)
}

/// Sixteen notes, but for the second, the seventh and the twelfth.
const GAPS: &str = "step2=0 step7=0 step12=0 note1=0 note4=12 note9=-5";

/// The steps of a song that begin a note of [`GAPS`], up to a frame.
fn due(frames_a_step: usize, to: usize) -> Vec<usize> {
    let sounds = |step: &usize| ![1, 6, 11].contains(&(step % 16));
    let steps = (0..).filter(sounds).map(|step| step * frames_a_step);
    steps.take_while(|at| *at < to).collect()
}

/// `1` begins with the key and `2` stands on the beat; the node's own tempo counts for neither.
#[test]
fn a_pattern_goes_at_the_songs_tempo() {
    let song = Song::new(RATE, 150.0);
    let settings = format!("{GAPS} tempo=90 tempo_sync=1");
    let (_, rises) = play(&settings, &song, &[1_000], 96_000, 128);
    // 4,800 frames a sixteenth.
    let from_the_key: Vec<usize> = due(4_800, 95_000).iter().map(|at| at + 1_000).collect();
    assert_eq!(rises, from_the_key);
    let settings = format!("{GAPS} tempo=90 tempo_sync=2");
    // The key comes in the middle of the third step, whose gate is still up; so it plays what is
    // left of it.
    let (_, rises) = play(&settings, &song, &[11_000], 96_000, 128);
    let on_the_beat: Vec<usize> = due(4_800, 96_000).into_iter().skip(1).collect();
    assert_eq!(rises[0], 11_000);
    assert_eq!(rises[1..], on_the_beat[1..]);
    // A little before a step: it is that one which was meant, and it is played once.
    let (_, rises) = play(&settings, &song, &[14_000], 96_000, 128);
    assert_eq!(rises[..2], [14_000, 19_200]);
    // A triplet is a triplet.
    let song = Song::new(RATE, 120.0);
    let (_, rises) = play("division=1 tempo_sync=2", &song, &[0], 48_000, 128);
    assert_eq!(rises[..4], [0, 8_000, 16_000, 24_000]);
}

/// What a stored pattern does is as it was, whatever the song does.
#[test]
fn its_own_tempo_is_its_own() {
    let still = Song::new(RATE, 120.0);
    let song = Song::new(RATE, 163.0).then(30_000, 80.0, Some(100.0));
    let settings = format!("{GAPS} tempo=125 step3=3");
    let a = play(&settings, &still, &[0, 60_000], 72_000, 128);
    let b = play(&settings, &song, &[0, 60_000], 72_000, 128);
    assert_eq!(a, b);
    assert_eq!(a.1[0..3], [0, 11_520, 23_040]);
}

/// At the node's own tempo a pattern that follows the song is, to the bit, the one that did not.
#[test]
fn at_the_same_tempo_it_is_the_same() {
    let song = Song::new(RATE, 125.0);
    let settings = format!("{GAPS} tempo=125 step3=3 step5=2");
    let own = play(&settings, &song, &[700, 60_000], 72_000, 128);
    let from_key = play(
        &format!("{settings} tempo_sync=1"),
        &song,
        &[700, 60_000],
        72_000,
        128,
    );
    assert_eq!(own.1, from_key.1);
    let far = own.0.iter().zip(&from_key.0).map(|(a, b)| (a - b).abs());
    assert!(far.fold(0.0, f32::max) < 1e-6);
}

/// Ten minutes at an odd tempo, in blocks that do not divide a step: no step is a frame late.
#[test]
fn ten_minutes_do_not_shift_it() {
    let (rate, bpm) = (44_100.0, 137.31);
    let song = Song::new(rate, bpm);
    let frames = 600 * 44_100;
    for sync in [1, 2] {
        let settings = format!("volume_decay=0.1 tempo_sync={sync}");
        let (_, rises) = play(&settings, &song, &[0], frames, 1_024);
        let step = 60.0 * f64::from(rate) / bpm / 4.0;
        assert_eq!(rises.len(), (frames as f64 / step).ceil() as usize);
        for (i, at) in rises.iter().enumerate() {
            let off = *at as f64 - i as f64 * step;
            assert!(
                (-0.01..1.01).contains(&off),
                "{sync}: step {i} is {off} off"
            );
        }
    }
}

/// The tempo changes in the middle of the third step: what is left of it goes by at the new one.
#[test]
fn a_new_tempo_counts_at_once() {
    for block in [1, 64, 128, 1_000] {
        let song = Song::new(RATE, 120.0).then(15_000, 60.0, None);
        for sync in [1, 2] {
            let (sound, rises) = play(&format!("tempo_sync={sync}"), &song, &[0], 60_000, block);
            assert_eq!(
                rises,
                [0, 6_000, 12_000, 21_000, 33_000, 45_000, 57_000],
                "{block}"
            );
            // No click: the sound's steps are no larger there than elsewhere.
            let steps: Vec<f32> = sound.windows(2).map(|x| (x[1] - x[0]).abs()).collect();
            let most = |x: &[f32]| x.iter().fold(0.0f32, |a, b| a.max(*b));
            assert!(most(&steps[14_990..15_010]) <= most(&steps[12_000..14_990]));
        }
    }
}

#[test]
fn blocks_and_rates_do_not_matter() {
    let settings = format!("{GAPS} step3=3 swing=0.3 tempo_sync=2");
    let song = |rate: f32, by: usize| {
        Song::new(rate, 120.0)
            .then(15_000 * by, 97.0, None)
            .then(40_000 * by, 180.0, Some(3.3))
    };
    let (_, wanted) = play(&settings, &song(RATE, 1), &[2_000], 90_000, 128);
    assert!(wanted.len() > 10);
    for block in [1, 37, 480, 2_048] {
        let (_, rises) = play(&settings, &song(RATE, 1), &[2_000], 90_000, block);
        assert_eq!(rises, wanted, "blocks of {block}");
    }
    let (_, twice) = play(&settings, &song(2.0 * RATE, 2), &[4_000], 180_000, 128);
    assert_eq!(twice.len(), wanted.len());
    for (a, b) in twice.iter().zip(&wanted) {
        assert!(a.abs_diff(2 * b) <= 2, "{a} and {b}");
    }
}

/// A song that goes round after a bar of twelve steps, one that goes somewhere else, and one that
/// stops: the pattern is where the song is, or goes on by itself.
#[test]
fn it_goes_where_the_song_goes() {
    let song = Song::new(RATE, 120.0).then(72_000, 120.0, Some(0.0));
    let (_, rises) = play(&format!("{GAPS} tempo_sync=2"), &song, &[0], 100_000, 128);
    let first = due(6_000, 72_000);
    let again: Vec<usize> = due(6_000, 28_000).iter().map(|at| at + 72_000).collect();
    assert_eq!(rises, [first, again].concat());
    // From the third step to the last quarter of the eighth, whose note is over: the ninth comes.
    let song = Song::new(RATE, 120.0).then(14_000, 120.0, Some(7.75 / 4.0));
    let (_, rises) = play("tempo_sync=2", &song, &[0], 30_000, 128);
    assert_eq!(rises, [0, 6_000, 12_000, 15_500, 21_500, 27_500]);
    // A pattern that begins with the key does not care.
    let (_, rises) = play("tempo_sync=1", &song, &[0], 30_000, 128);
    assert_eq!(rises, [0, 6_000, 12_000, 18_000, 24_000]);
    let mut still = Song::new(RATE, 120.0);
    still.runs = false;
    let (_, rises) = play("tempo_sync=2", &still, &[1_000], 30_000, 128);
    assert_eq!(rises, [1_000, 7_000, 13_000, 19_000, 25_000]);
}

/// The last step slides into the first: also where a song of one pattern goes round.
#[test]
fn a_slide_goes_over_the_end_of_a_song_that_goes_round() {
    let round = Song::new(RATE, 120.0).then(96_000, 120.0, Some(0.0));
    let on = Song::new(RATE, 120.0);
    let settings = "step16=3 note16=12 tempo_sync=2";
    let (a, rises) = play(settings, &round, &[0], 110_000, 128);
    let (b, wanted) = play(settings, &on, &[0], 110_000, 128);
    assert_eq!(rises, wanted);
    assert!(!rises.contains(&96_000));
    let far = a.iter().zip(&b).map(|(a, b)| (a - b).abs());
    assert!(far.fold(0.0, f32::max) < 1e-6);
}

/// Swing: every second step of the song is late, whatever number of steps goes round.
#[test]
fn swing_is_the_songs() {
    let song = Song::new(RATE, 120.0);
    for sync in [1, 2] {
        let settings = format!("steps=3 swing=0.25 tempo_sync={sync}");
        let (_, rises) = play(&settings, &song, &[0], 40_000, 128);
        assert_eq!(rises, [0, 7_500, 12_000, 19_500, 24_000, 31_500, 36_000]);
    }
}
