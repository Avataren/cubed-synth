//! LFOs in time with a song.

use super::*;
use crate::beat::NOTE_VALUES;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::steps::song::Song;

const RATE: f32 = 48_000.0;

fn division(name: &str) -> usize {
    NOTE_VALUES.iter().position(|n| *n == name).expect(name)
}

fn lfo(rate: f32, mode: LfoRetriggerMode, waveform: LfoWaveform, value: &str) -> Lfo {
    let mut lfo = Lfo::new(rate);
    lfo.set_waveform(waveform);
    lfo.set_retrigger_mode(mode);
    lfo.set_voice(0, 77);
    lfo.set_division(Some(division(value)));
    lfo
}

/// What it puts out from frame `from` to `to` while the song plays, its gate opened and closed at
/// `gate`'s frames by turns.
fn play(lfo: &mut Lfo, song: &Song, gate: &[usize], span: [usize; 2], block: usize) -> Vec<f32> {
    let mut all = Vec::new();
    for at in (span[0]..span[1]).step_by(block) {
        let n = block.min(span[1] - at);
        lfo.note(&Note {
            frequency: &[],
            key: None,
            count: 0,
            beat: song.beat(at, n),
            touch: Default::default(),
            phrase: Default::default(),
        });
        let turns = |i: usize| gate.iter().filter(|frame| **frame <= at + i).count();
        let open: Vec<f32> = (0..n).map(|i| (turns(i) % 2) as f32).collect();
        let gates = [ModulationSource {
            buffer: &open,
            amount: 1.0,
            mod_type: ModulationType::Additive,
            transformation: ModulationTransformation::None,
        }];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::CombinedGate, &gates);
        let mut out = vec![0.0; n];
        {
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut out);
            lfo.process(&inputs, &mut outputs, n);
        }
        all.extend(out);
    }
    all
}

/// The frames at which a saw is back at the bottom.
fn falls(x: &[f32]) -> Vec<usize> {
    let falls = |i: &usize| x[*i] < -0.99 && x[i - 1] >= -0.99;
    (1..x.len()).filter(falls).collect()
}

use LfoRetriggerMode::{FreeRunning, OneShot, Retrigger, StartOnGate};
use LfoWaveform::{SampleHold, Saw, Sine, SmoothRandom, Triangle};

/// Every note value lasts as long as its name says, from eight bars to a triplet of
/// thirty-seconds.
#[test]
fn a_cycle_is_a_note_value() {
    let song = Song::new(RATE, 120.0);
    // Frames of a whole note at 120 beats a minute.
    let whole = 96_000.0;
    for (i, name) in NOTE_VALUES.iter().enumerate() {
        let mut words = name.split(' ');
        let first = words.next().unwrap();
        let length = match (first.strip_prefix("1/"), words.next()) {
            (None, _) => first.parse::<f64>().unwrap(),
            (Some(part), then) => {
                let part = 1.0 / part.parse::<f64>().unwrap();
                part * match then {
                    None => 1.0,
                    Some("dotted") => 1.5,
                    Some("triplet") => 2.0 / 3.0,
                    other => panic!("{other:?}"),
                }
            }
        } * whole;
        let mut lfo = lfo(RATE, FreeRunning, Saw, NOTE_VALUES[i]);
        let x = play(&mut lfo, &song, &[], [0, 2 * length as usize + 200], 128);
        let falls = falls(&x);
        assert_eq!(falls.len(), 2, "{name}: {falls:?}");
        for (n, at) in falls.iter().enumerate() {
            let off = *at as f64 - (n + 1) as f64 * length;
            assert!((-0.01..1.01).contains(&off), "{name}: {off}");
        }
        // A saw goes up in a straight line over all of it.
        let half = x[length as usize / 2];
        assert!(half.abs() < 0.01, "{name}: {half} in the middle");
    }
}

/// "Keeps going" stands on the song's beat: a voice that begins later, one that slept, and one
/// after a seek are where one is that was there all along.
#[test]
fn one_that_keeps_going_is_where_the_song_is() {
    let song = Song::new(RATE, 120.0);
    for wave in [Sine, Saw, SampleHold, SmoothRandom] {
        let mut always = lfo(RATE, FreeRunning, wave, "1/4 dotted");
        let whole = play(&mut always, &song, &[], [0, 200_064], 128);
        let mut late = lfo(RATE, FreeRunning, wave, "1/4 dotted");
        let part = play(&mut late, &song, &[1], [100_096, 200_064], 128);
        let far = |a: &[f32], b: &[f32]| {
            let far = a.iter().zip(b).map(|(a, b)| (a - b).abs());
            far.fold(0.0, f32::max)
        };
        assert!(far(&whole[100_096..], &part) < 1e-4, "{wave:?}");
        // It sleeps while its voice is silent.
        let mut sleeper = lfo(RATE, FreeRunning, wave, "1/4 dotted");
        play(&mut sleeper, &song, &[], [0, 12_800], 128);
        sleeper.rest(5);
        let part = play(&mut sleeper, &song, &[], [100_096, 200_064], 128);
        assert!(far(&whole[100_096..], &part) < 1e-4, "{wave:?}");
        // The song goes back to its second beat.
        let sought = Song::new(RATE, 120.0).then(150_016, 120.0, Some(1.0));
        let mut lfo = lfo(RATE, FreeRunning, wave, "1/4 dotted");
        let x = play(&mut lfo, &sought, &[], [0, 200_064], 128);
        let from = 24_000;
        // (In 3 ms by a factor of e: after 40 nothing is left of the jump.)
        let there = &x[150_016 + 2_000..];
        assert!(far(there, &whole[from + 2_000..]) < 3e-4, "{wave:?}");
    }
}

/// The others begin with the key, and stop or go on when it comes up as they always do.
#[test]
fn the_other_modes_begin_with_the_key() {
    let song = Song::new(RATE, 120.0);
    let gate = [10_000, 34_000, 70_000, 90_000];
    let at = |x: &[f32], i: usize| x[i];
    // A half note is 48,000 frames: after a quarter of it a saw is at -0.5.
    let mut restarts = lfo(RATE, StartOnGate, Saw, "1/2");
    let x = play(&mut restarts, &song, &gate, [0, 140_000], 128);
    for (frame, value) in [
        (5_000, -1.0),
        (22_000, -0.5),
        (34_000, 0.0),
        // It goes on without the key.
        (46_000, 0.5),
        (70_000, -1.0),
        (94_000, 0.0),
        (106_000, 0.5),
    ] {
        assert!(
            (at(&x, frame) - value).abs() < 1e-3,
            "{frame}: {}",
            at(&x, frame)
        );
    }
    let mut stops = lfo(RATE, Retrigger, Saw, "1/2");
    let x = play(&mut stops, &song, &gate, [0, 140_000], 128);
    for (frame, value) in [(22_000, -0.5), (34_010, 0.0), (69_000, 0.0), (82_000, -0.5)] {
        assert!(
            (at(&x, frame) - value).abs() < 1e-3,
            "{frame}: {}",
            at(&x, frame)
        );
    }
    let mut once = lfo(RATE, OneShot, Saw, "1/4");
    let x = play(&mut once, &song, &gate, [0, 140_000], 128);
    for (frame, value) in [
        (22_000, 0.0),
        (34_010, 1.0),
        (69_000, 1.0),
        (82_000, 0.0),
        (95_000, 1.0),
    ] {
        assert!(
            (at(&x, frame) - value).abs() < 2e-3,
            "{frame}: {}",
            at(&x, frame)
        );
    }
}

/// With the song at a tempo that makes a cycle as long as a frequency does, it is what the
/// frequency makes, in every mode, waveform and loop.
#[test]
fn at_the_same_speed_it_is_the_same_wave() {
    // Quarters at 150 are 2.5 Hz.
    let song = Song::new(RATE, 150.0);
    let gate = [3_000, 40_000, 60_000, 100_000];
    for mode in [FreeRunning, StartOnGate, Retrigger, OneShot] {
        for wave in [Sine, Saw, SampleHold, SmoothRandom] {
            if mode == FreeRunning && wave.is_random() {
                // Which values those are is the song's matter.
                continue;
            }
            for loops in [LfoLoopMode::Off, LfoLoopMode::Loop, LfoLoopMode::PingPong] {
                let both = [None, Some(division("1/4"))].map(|value| {
                    let mut lfo = Lfo::new(RATE);
                    lfo.set_waveform(wave);
                    lfo.set_retrigger_mode(mode);
                    lfo.set_loop_mode(loops);
                    lfo.set_loop_end(0.8);
                    lfo.set_loop_start(0.3);
                    lfo.set_voice(3, 77);
                    lfo.set_frequency(2.5);
                    lfo.set_onset(0.05, 0.1);
                    lfo.set_division(value);
                    play(&mut lfo, &song, &gate, [0, 150_000], 128)
                });
                // (The phase that a frequency moves is a single, and is some frames off by the end.)
                let shift = |i: &usize| {
                    let near = i.saturating_sub(60)..(i + 61).min(both[0].len());
                    let x = both[1][*i];
                    let (low, high) = both[0][near]
                        .iter()
                        .fold((9.0f32, -9.0f32), |a, y| (a.0.min(*y), a.1.max(*y)));
                    x < low - 0.02 || x > high + 0.02
                };
                let off = (0..150_000).find(shift);
                assert_eq!(off, None, "{mode:?} {wave:?} {loops:?}");
            }
        }
    }
}

/// Ten minutes of a triplet, and of eight bars, which is a slow one.
#[test]
fn ten_minutes_do_not_shift_it() {
    let (rate, bpm) = (44_100.0, 137.31);
    let song = Song::new(rate, bpm);
    for (value, beats) in [("1/16 triplet", 1.0 / 6.0), ("8 bars", 32.0)] {
        for mode in [FreeRunning, StartOnGate] {
            let mut lfo = lfo(rate, mode, Saw, value);
            let x = play(&mut lfo, &song, &[0], [0, 600 * 44_100], 1_024);
            let falls = falls(&x);
            let cycle = 60.0 * f64::from(rate) / bpm * beats;
            assert_eq!(falls.len(), (x.len() as f64 / cycle) as usize);
            for (i, at) in falls.iter().enumerate() {
                let off = *at as f64 - (i + 1) as f64 * cycle;
                assert!(
                    (-0.3..1.02).contains(&off),
                    "{value} {mode:?}: {off} at {i}"
                );
            }
        }
    }
}

/// The tempo halves in the middle of a cycle: from there it goes up half as steep, and there is no
/// step.
#[test]
fn a_new_tempo_bends_it_and_does_not_break_it() {
    let song = Song::new(RATE, 120.0).then(50_000, 60.0, None);
    for mode in [FreeRunning, StartOnGate] {
        for block in [1, 64, 128, 1_000] {
            let mut lfo = lfo(RATE, mode, Saw, "1/1");
            let x = play(&mut lfo, &song, &[0], [0, 140_000], block);
            let slope = |i: usize| f64::from(x[i + 1_000] - x[i]) / 1_000.0 * 48_000.0;
            assert!((slope(30_000) - 1.0).abs() < 1e-3, "{}", slope(30_000));
            assert!((slope(60_000) - 0.5).abs() < 1e-3, "{}", slope(60_000));
            assert!((x[50_001] - x[49_999]).abs() < 1e-4);
            assert_eq!(falls(&x), [142_000; 0]);
        }
    }
}

/// A jump of the song to where the wave is elsewhere takes no step that would click.
#[test]
fn a_jump_of_the_song_is_gone_over() {
    // From the bottom of a triangle to its top.
    let song = Song::new(RATE, 120.0).then(24_000, 120.0, Some(3.0));
    let mut lfo = lfo(RATE, FreeRunning, Triangle, "1/1");
    let x = play(&mut lfo, &song, &[], [0, 48_000], 128);
    assert!(
        x[23_999] < -0.99 && x[24_800] > 0.9,
        "{} {}",
        x[23_999],
        x[24_800]
    );
    let steps = x.windows(2).map(|w| (w[1] - w[0]).abs());
    let most = steps.fold(0.0, f32::max);
    assert!(most < 0.02, "a step of {most}");
}

#[test]
fn blocks_and_rates_do_not_matter() {
    let song = |rate: f32, by: usize| {
        Song::new(rate, 120.0)
            .then(15_000 * by, 97.0, None)
            .then(40_000 * by, 180.0, Some(3.3))
    };
    for (mode, wave) in [
        (FreeRunning, SampleHold),
        (StartOnGate, Sine),
        (OneShot, Saw),
    ] {
        let go = |rate: f32, by: usize, block: usize| {
            let mut lfo = lfo(rate, mode, wave, "1/8");
            play(
                &mut lfo,
                &song(rate, by),
                &[2_000 * by],
                [0, 60_000 * by],
                block,
            )
        };
        let wanted = go(RATE, 1, 128);
        for block in [1, 37, 480, 2_048] {
            for (i, (a, b)) in go(RATE, 1, block).iter().zip(&wanted).enumerate() {
                assert!(
                    (a - b).abs() < 1e-3,
                    "{mode:?}, {block}: {a} and {b} at {i}"
                );
            }
        }
        for (i, (a, b)) in (go(2.0 * RATE, 2, 128).iter().step_by(2))
            .zip(&wanted)
            .enumerate()
        {
            assert!((a - b).abs() < 0.03, "{mode:?}: {a} and {b} at {i}");
        }
    }
}

/// Turned on and off while it sounds, it goes on from where it is.
#[test]
fn it_can_be_switched_while_it_runs() {
    let song = Song::new(RATE, 120.0);
    for mode in [FreeRunning, StartOnGate] {
        for loops in [LfoLoopMode::Off, LfoLoopMode::PingPong] {
            let mut lfo = Lfo::new(RATE);
            lfo.set_retrigger_mode(mode);
            lfo.set_loop_mode(loops);
            lfo.set_frequency(1.7);
            let mut x = play(&mut lfo, &song, &[0], [0, 30_080], 128);
            lfo.set_division(Some(division("1/2")));
            x.extend(play(&mut lfo, &song, &[], [30_080, 60_160], 128));
            lfo.set_division(Some(division("1/4 dotted")));
            x.extend(play(&mut lfo, &song, &[], [60_160, 90_112], 128));
            lfo.set_division(None);
            x.extend(play(&mut lfo, &song, &[], [90_112, 120_064], 128));
            let most = x
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max);
            assert!(most < 0.02, "{mode:?} {loops:?}: a step of {most}");
        }
    }
}
