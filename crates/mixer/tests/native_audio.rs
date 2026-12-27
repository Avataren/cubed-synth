//! Recordings in a native song as they sound: which frame of one is heard when, at any rate and
//! wherever the song is started; what cuts, loops and tempo do to it, and how loud it is.

#![cfg(feature = "songs")]

#[path = "common/audio_rig.rs"]
mod audio_rig;
#[path = "common/audio_song.rs"]
mod audio_song;
#[path = "common/clip_song.rs"]
mod clip_song;

use std::sync::Arc;

use audio_rig::*;
use audio_song::*;
use clip_song::*;
use cubed_mixer::songs::{open_native_bytes, NativeBuild, SongNeeds, SongOptions, SongPlayer};
use cubed_mixer::{SongControl, SongLoop};
use cubed_tracker::native::{write_cmod, NativeProgram, Number, Recording, SongTimes, Strip};
// ----- which frame when -----------------------------------------------------

#[test]
fn every_frame_of_a_recording_is_heard_in_its_place() {
    for (order, tick) in [(0, 0), (0, 37), (0, 3 * 240 + 100), (1, 5 * 240 + 239)] {
        let mut song = empty(2);
        let mut clip = take(1, (order, tick), 0.4, "r1");
        clip.takes[0].from = 480.0 / RATE as f64;
        record(
            &mut song,
            1,
            &[recording("r1", ramp(30_000), 48_000.0)],
            vec![clip],
        );
        let mut rig = playing(&song);
        rig.run(28 * ROW);
        // (A tick is 24 frames.)
        let at = order as usize * 16 * ROW + tick as usize * 24;
        let what = format!("{order}, {tick}");
        assert_eq!(peak(&rig.left[..at]), 0.0, "{what}");
        assert_ramp(&rig.left, at, 480, 19_200, &what);
        assert_eq!(rig.left, rig.right);
        // It comes and goes over the seam, and is over then.
        assert!(rig.left[at] < 0.01 && largest_step(&rig.left) < 0.02);
        assert!(rig.left[at + 19_200 + SEAM - 5] > 0.0);
        assert_eq!(peak(&rig.left[at + 19_200 + SEAM..]), 0.0, "{what}");
    }
}

/// The part of a tone that is off, against the tone it should be.
fn tone_error(sound: &[f32], at: usize, hz: f64, frames: usize) -> f32 {
    let turn = std::f64::consts::TAU * hz / RATE as f64;
    (SEAM..frames)
        .map(|i| (sound[at + i] / SCALE - ((i as f64 * turn).sin() * 16_000.0) as f32).abs())
        .fold(0.0, f32::max)
        / 16_000.0
}

#[test]
fn a_recording_of_another_rate_is_in_time_and_in_tune() {
    // (Not a frame apart after four seconds: 0.005 of a turn would be an error of 0.03.)
    for rate in [44_100.0, 47_998.6, 48_003.1, 96_000.0, 22_050.0] {
        let mut song = empty(3);
        let clip = take(0, (0, 480), 4.0, "r1");
        record(
            &mut song,
            1,
            &[recording("r1", sine(997.0, rate, 5.0), rate)],
            vec![clip],
        );
        let mut rig = playing(&song);
        rig.run(2 * ROW + 200_000);
        let error = tone_error(&rig.left, 2 * ROW, 997.0, 192_000);
        assert!(error < 1.5e-4, "{rate}: {error}");
    }
}

#[test]
fn a_clip_that_was_split_sounds_like_the_whole() {
    for rate in [48_000.0, 44_100.0] {
        let sound = recording("r1", sine(313.0, rate, 3.0), rate);
        let mut whole = empty(2);
        let mut clip = take(0, (0, 100), 2.5, "r1");
        clip.takes[0].from = 0.1234;
        record(
            &mut whole,
            1,
            std::slice::from_ref(&sound),
            vec![clip.clone()],
        );
        let times = SongTimes::new(&whole);
        let start = times.seconds(0, 100);
        // Pieces at any ticks, one of them in the next pattern.
        let cuts = [(0, 333), (0, 2_000), (0, 2_012), (1, 7)];
        let mut pieces = Vec::new();
        let mut from = (0, 100);
        for to in cuts.into_iter().map(Some).chain([None]) {
            let at = times.seconds(from.0, from.1) - start;
            let end = to.map_or(2.5, |(order, tick)| times.seconds(order, tick) - start);
            let mut piece = take(0, from, end - at, "r1");
            piece.takes[0].from = 0.1234 + at;
            pieces.push(piece);
            from = to.unwrap_or(from);
        }
        let mut split = empty(2);
        record(&mut split, 1, &[sound], pieces);
        let [whole, split] = [whole, split].map(|song| playing(&song).run(150_000).left.clone());
        assert!(peak(&whole) > 0.3);
        assert!(apart(&whole, &split) < 1e-6, "{rate}");
    }
}

#[test]
fn a_start_in_the_middle_is_the_same_stretch_of_the_whole() {
    let (at, rate) = ((0, 240 * 2 + 17), 44_100.0);
    let mut song = empty(3);
    let mut clip = take(0, at, 4.0, "r1");
    (clip.fade_in, clip.fade_out) = (0.5, 1.0);
    record(
        &mut song,
        1,
        &[recording("r1", sine(440.0, rate, 5.0), rate)],
        vec![clip],
    );
    let whole = playing(&song).run(40 * ROW).left.clone();
    for (order, row) in [(0, 3), (0, 9), (1, 0), (1, 15), (2, 3)] {
        let from = (order as usize * 16 + row as usize) * ROW;
        for playing in [true, false] {
            let mut rig = Rig::new(&song);
            if playing {
                rig.player.control(SongControl::Play);
                // (A multiple of a block, so that the frames agree.)
                rig.run(45 * BLOCK);
            }
            seek(&mut rig, order, row);
            rig.player.control(SongControl::Play);
            let before = rig.left.len();
            rig.run(5_000);
            let part = &rig.left[before..];
            let (part, there) = (&part[SEAM..5_000], &whole[from + SEAM..from + 5_000]);
            assert!(peak(there) > 0.01);
            assert!(apart(part, there) < 1e-6, "{order}, {row}");
        }
    }
}

// ----- the song's time ------------------------------------------------------

#[test]
fn a_clip_goes_by_seconds_whatever_the_tempo_does() {
    let mut song = empty(3);
    // Slower before it, much faster and then slower again under it, and a row that is held.
    let tempo = [
        (2, "", 0, "", "F50"),
        (8, "", 0, "", "FF0"),
        (10, "", 0, "", "EE3"),
        (12, "", 0, "", "F60"),
    ];
    cells(&mut song, 0, 2, &tempo);
    let clip = take(0, (0, 6 * 240), 0.6, "r1");
    record(
        &mut song,
        1,
        &[recording("r1", ramp(30_000), 48_000.0)],
        vec![clip],
    );
    let times = SongTimes::new(&song);
    let at = (times.seconds(0, 6 * 240) * 48_000.0).ceil() as usize;
    assert_ne!(at, 6 * ROW);
    let mut rig = playing(&song);
    rig.run(20 * ROW);
    assert_ramp(&rig.left, at, 0, 28_800, "played");
    // From a place after two of the changes.
    let row = 9;
    let into = (times.seconds(0, row * 240) - times.seconds(0, 6 * 240)) * 48_000.0;
    let mut rig = Rig::new(&song);
    seek(&mut rig, 0, row as u16);
    rig.player.control(SongControl::Play);
    rig.run(7_000);
    let first = rig.left[2_000] / SCALE - 2_001.0;
    assert!((first as f64 - into).abs() <= 1.0, "{first} {into}");
    assert_ramp(&rig.left, 0, first.round() as usize, 7_000, "sought");
}

#[test]
fn a_clip_rings_over_the_ends_of_patterns_and_jumps() {
    let mut song = empty(3);
    // The first pattern goes on at the third, in its row 4.
    cells(&mut song, 0, 2, &[(7, "", 0, "", "B02")]);
    let clip = take(0, (0, 5 * 240), 0.65, "r1");
    let late = take(0, (1, 0), 0.5, "r1");
    record(
        &mut song,
        1,
        &[recording("r1", ramp(32_000), 48_000.0)],
        vec![clip, late],
    );
    let mut rig = playing(&song);
    rig.run(20 * ROW);
    assert_ramp(&rig.left, 5 * ROW, 0, 31_200, "over the jump");
    // What lies where the song never comes is not heard.
    assert_eq!(peak(&rig.left[5 * ROW + 31_200 + SEAM..]), 0.0);
}

#[test]
fn a_loop_lets_go_and_starts_anew() {
    let mut song = empty(3);
    let first = take(0, (0, 14 * 240), 0.6, "r1");
    let second = take(0, (1, 12 * 240), 0.6, "r1");
    record(
        &mut song,
        1,
        &[recording("r1", ramp(30_000), 48_000.0)],
        vec![first, second],
    );
    let mut rig = Rig::new(&song);
    rig.player
        .control(SongControl::Loop(SongLoop::Pattern { order: 1 }));
    seek(&mut rig, 1, 0);
    rig.player.control(SongControl::Play);
    rig.run(40 * ROW);
    for round in 0..2 {
        let start = round * 16 * ROW;
        // The end of the first clip, which began in the pattern before.
        assert_ramp(
            &rig.left,
            start,
            2 * ROW,
            28_800 - 2 * ROW,
            "what lies over the start",
        );
        let gap = &rig.left[start + 28_800 - 2 * ROW + SEAM..start + 12 * ROW];
        assert_eq!(peak(gap), 0.0);
        // The second is let go where the loop comes back.
        assert_ramp(&rig.left, start + 12 * ROW, 0, 4 * ROW, "the second");
    }
    // Together no louder than either, over the seam.
    let back = &rig.left[16 * ROW - 10..16 * ROW + SEAM + 10];
    let most = SCALE * (4 * ROW + SEAM) as f32;
    assert!(peak(back) <= most * 1.001, "{} {most}", peak(back));
    assert!(largest_step(back) < 0.02, "{}", largest_step(back));

    // The whole song around: its last clip hangs over the end.
    let mut song = empty(1);
    let clip = take(0, (0, 14 * 240), 0.6, "r1");
    record(
        &mut song,
        1,
        &[recording("r1", ramp(30_000), 48_000.0)],
        vec![clip],
    );
    let mut rig = playing(&song);
    rig.run(31 * ROW);
    assert_eq!(peak(&rig.left[16 * ROW + SEAM..30 * ROW]), 0.0);
    assert_ramp(&rig.left, 30 * ROW, 0, ROW, "the second round");
}

#[test]
fn a_row_that_is_played_again_starts_its_clips_again() {
    let mut song = empty(2);
    cells(
        &mut song,
        0,
        2,
        &[(4, "", 0, "", "E60"), (6, "", 0, "", "E62")],
    );
    let clip = take(0, (0, 5 * 240), 0.5, "r1");
    record(
        &mut song,
        1,
        &[recording("r1", ramp(30_000), 48_000.0)],
        vec![clip],
    );
    let mut rig = playing(&song);
    rig.run(24 * ROW);
    for round in 0..3 {
        let frames = if round < 2 { 3 * ROW } else { 24_000 };
        assert_ramp(&rig.left, (5 + 3 * round) * ROW, 0, frames, "a round");
    }
}

#[test]
fn a_stop_a_seek_and_the_end_let_go_at_once_without_a_click() {
    let sound = recording("r1", sine(150.0, 48_000.0, 4.0), 48_000.0);
    let mut song = empty(2);
    record(&mut song, 1, &[sound], vec![take(0, (0, 0), 3.9, "r1")]);
    let quietly = |sound: &[f32], from: usize| {
        assert!(peak(&sound[..from]) > 0.3);
        assert!(largest_step(sound) < 0.02, "{}", largest_step(sound));
        assert_eq!(peak(&sound[from + SEAM..]), 0.0);
    };
    let mut rig = playing(&song);
    let from = rig.run(20_000).left.len();
    rig.player.control(SongControl::Stop);
    rig.run(9_600);
    quietly(&rig.left, from);
    // Where a song that is not looped ends, in a block's middle.
    let mut short = song.clone();
    short.sequence.truncate(1);
    short.bpm = Number::from(133);
    let end = (SongTimes::new(&short).end() * 48_000.0).ceil() as usize;
    let mut rig = Rig::with(&short, false, &NativeBuild::default());
    rig.player.control(SongControl::Play);
    rig.run(end + 9_600);
    assert_ne!(end % BLOCK, 0);
    quietly(&rig.left, end);
    // To a place where nothing is.
    let mut rig = playing(&song);
    let from = rig.run(20_000).left.len();
    let mut two = song.clone();
    let clips = vec![take(0, (0, 0), 1.9, "r1")];
    let sounds = song.audio.as_ref().unwrap().recordings.clone();
    record(&mut two, 1, &sounds, clips);
    rig.deliver(audio_of(&two, RATE));
    seek(&mut rig, 1, 4);
    rig.run(9_600);
    quietly(&rig.left, from);
}

// ----- how loud -------------------------------------------------------------

#[test]
fn gain_fades_and_several_clips_at_once() {
    let flat = recording("r1", vec![8_192; 60_000], 48_000.0);
    let quiet = {
        let mut other = Recording::new("r2", vec![-32_768; 60_000], 1, 48_000.0, 0.125).unwrap();
        other.id = "r2".into();
        Arc::new(other)
    };
    let mut song = empty(2);
    let mut one = take(0, (0, 0), 1.0, "r1");
    (one.gain, one.fade_in, one.fade_out) = (2.0, 0.25, 0.5);
    let two = take(0, (0, 480), 0.1, "r2");
    let mut mute = take(0, (0, 0), 1.0, "r1");
    mute.mute = true;
    record(&mut song, 1, &[flat, quiet], vec![one, two, mute]);
    let mut rig = playing(&song);
    rig.run(60_000);
    let level = |i: usize| rig.left[i] / CENTRE;
    let sine = |x: f32| (x * std::f32::consts::FRAC_PI_2).sin();
    for (frame, expected) in [
        (3_000, 0.5 * sine(0.25)),
        (6_000, 0.5 * sine(0.5)),
        (11_000, 0.5 * sine(11.0 / 12.0)),
        (15_000, 0.5 - 0.125),
        (20_000, 0.5),
        (24_000, 0.5),
        (30_000, 0.5 * sine(0.75)),
        (45_000, 0.5 * sine(0.125)),
        (48_010, 0.0),
    ] {
        let there = level(frame);
        assert!(
            (there - expected).abs() < 1e-4,
            "{frame}: {there} {expected}"
        );
    }
}

#[test]
fn both_sides_of_a_stereo_recording_are_heard() {
    let samples: Vec<i16> = (0..40_000)
        .map(|i| if i % 2 == 0 { 8_000 } else { -4_000 })
        .collect();
    for rate in [48_000.0, 32_000.0] {
        let mut sound = Recording::new("r1", samples.clone(), 2, rate, 1.0).unwrap();
        sound.id = "r1".into();
        let mut song = empty(1);
        record(
            &mut song,
            1,
            &[Arc::new(sound)],
            vec![take(0, (0, 0), 0.3, "r1")],
        );
        let mut rig = playing(&song);
        rig.run(10_000);
        let (l, r) = (rig.left[5_000] / SCALE, rig.right[5_000] / SCALE);
        assert!(
            (l - 8_000.0).abs() < 1.0 && (r + 4_000.0).abs() < 1.0,
            "{l} {r}"
        );
    }
}

#[test]
fn a_recording_goes_through_the_strip_and_shows_in_levels_and_scopes() {
    let mut song = empty(2);
    record(
        &mut song,
        1,
        &[recording("r1", sine(200.0, 48_000.0, 3.0), 48_000.0)],
        vec![take(1, (0, 0), 3.0, "r1")],
    );
    let plain = playing(&song).run(20_000).left.clone();
    strip(
        &mut song,
        1,
        Strip {
            volume: 0.5,
            pan: 1.0,
            ..Strip::default()
        },
    );
    let mut rig = playing(&song);
    rig.player.set_scopes(true);
    rig.run(20_000);
    assert!(peak(&rig.left[2_000..]) < 1e-4);
    let side = 0.5 * std::f32::consts::SQRT_2;
    let there: Vec<f32> = plain.iter().map(|x| x * side).collect();
    assert!(apart(&rig.right[2_000..], &there[2_000..]) < 1e-3);
    let mut levels = [0.0; 3];
    rig.player.levels(&mut levels);
    assert!(
        levels[1] > 0.1 && levels[0] == 0.0 && levels[2] == 0.0,
        "{levels:?}"
    );
    let mut scope = [0.0; 256];
    assert_eq!(rig.player.scope(1, &mut scope), 256);
    assert!(peak(&scope) > 0.1);
}

#[test]
fn a_muted_track_is_silent_and_comes_back_in_time() {
    let mut song = empty(2);
    record(
        &mut song,
        1,
        &[recording("r1", ramp(32_000), 48_000.0)],
        vec![take(0, (0, 0), 0.6, "r1")],
    );
    let mute = |rig: &mut Rig, on| rig.player.control(SongControl::Mute { channel: 0, on });
    let mut rig = playing(&song);
    rig.run(8_000);
    mute(&mut rig, true);
    let from = rig.left.len();
    rig.run(8_000);
    assert_eq!(peak(&rig.left[from + 128..]), 0.0);
    let mut levels = [1.0; 3];
    rig.player.levels(&mut levels);
    assert_eq!(levels[0], 0.0);
    mute(&mut rig, false);
    let from = rig.left.len();
    rig.run(8_000);
    assert_ramp(&rig.left, from, from, 8_000, "heard again");
    assert!(largest_step(&rig.left) < 0.01);
    // Another track alone.
    rig.player.control(SongControl::Solo {
        channel: 2,
        on: true,
    });
    let from = rig.left.len();
    rig.run(2_000);
    assert_eq!(peak(&rig.left[from + 128..]), 0.0);
}

// ----- renders and limits ---------------------------------------------------

/// A song as a render to a file asks for it: from its bytes, in blocks as large as one likes.
#[test]
fn a_render_from_the_file_is_what_is_heard() {
    let mut song = empty(3);
    let sound = recording("r", sine(330.0, 44_100.0, 4.0), 44_100.0);
    let clips = vec![take(0, (0, 700), 1.5, "r"), take(1, (1, 5), 0.8, "r")];
    record(&mut song, 1, &[sound], clips);
    let mut rig = playing(&song);
    rig.run(4 * 48_000);
    assert!(peak(&rig.left) > 0.05);
    let bytes = write_cmod(&song).unwrap();
    for block in [480, 1_024, 77] {
        let options = SongOptions {
            looped: true,
            ..SongOptions::default()
        };
        let build = NativeBuild::default();
        let mut source = open_native_bytes(&bytes, RATE, options, false, &build).unwrap();
        let mut heard = Vec::new();
        while heard.len() < 3 * 48_000 {
            let (mut l, mut r) = (vec![0.0; block], vec![0.0; block]);
            assert!(source.render(&mut l, &mut r));
            heard.extend(l);
        }
        let off = apart(&heard, &rig.left[..heard.len()]);
        assert!(off == 0.0, "in blocks of {block}: {off}");
    }
}

#[test]
fn an_audio_track_has_its_engine_and_counts_among_them() {
    let mut song = empty(1);
    let sound = recording("r", ramp(48_000), 48_000.0);
    let clips = vec![take(0, (0, 0), 1.0, "r"), take(2, (0, 0), 1.0, "r")];
    record(&mut song, 1, &[sound], clips);
    let program = NativeProgram::build(&song).unwrap();
    let needs = |engine_limit| {
        let build = NativeBuild {
            engine_limit,
            ..NativeBuild::default()
        };
        SongNeeds::of(&song, &program, &build)
    };
    let of =
        |needs: &SongNeeds| -> Vec<_> { needs.engines.iter().map(|e| (e.track, e.slot)).collect() };
    let all = needs(24);
    assert_eq!(of(&all), [(0, 1), (2, 1)]);
    assert!(all.left_out.is_empty());
    let one = needs(1);
    assert_eq!(of(&one), [(0, 1)]);
    assert_eq!(one.left_out, [(2, 1)], "and the host is told");
}
