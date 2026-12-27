//! Recordings in a native song as they sound: which frame of one is heard when, at any rate and
//! wherever the song is started; what cuts, loops, tempo and edits do to it; the voice that
//! carries it; and the computer's input on tracks that monitor it.

#![cfg(feature = "songs")]

#[path = "common/audio_song.rs"]
mod audio_song;
#[path = "common/clip_song.rs"]
mod clip_song;

use std::sync::Arc;

use audio_song::*;
use clip_song::*;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::songs::{
    AudioPlay, LiveControl, MonitorMode, NativeBuild, SongData, SongFollow, SongPlayer, SongUpdate,
    StepDone,
};
use cubed_mixer::{SongControl, SongLoop};
use cubed_tracker::native::{AudioClip, NativeSong, Number, Recording, SongTimes, Strip};
use serde_json::json;

/// Frames of a seam.
const SEAM: usize = 96;
const SCALE: f32 = CENTRE / 32_768.0;

/// Patterns of 16 rows, three tracks, and the bare input as instrument 1.
fn empty(patterns: usize) -> NativeSong {
    song(&[listener().to_json()], &vec![16; patterns], 3)
}

fn playing(song: &NativeSong) -> Rig {
    let mut rig = Rig::new(song);
    rig.player.control(SongControl::Play);
    rig
}

fn seek(rig: &mut Rig, order: u16, row: u16) {
    rig.player.control(SongControl::Seek { order, row });
}

fn monitor(rig: &mut Rig, track: u8, mode: MonitorMode) {
    rig.player.live(LiveControl::Monitor { track, mode });
}

/// The largest difference of two stretches.
fn apart(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).fold(0.0, |m, (a, b)| m.max((a - b).abs()))
}

fn largest_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, x| m.max(x.abs()))
}

/// Checks that the frames of `sound` from `at` on are those of a ramp from `first` on, once the
/// seam is over.
fn assert_ramp(sound: &[f32], at: usize, first: usize, frames: usize, what: &str) {
    for i in SEAM..frames {
        let there = sound[at + i] / SCALE;
        let expected = (first + i + 1) as f32;
        assert!(
            (there - expected).abs() < 0.02,
            "{what}: frame {i} is {there}, not {expected}"
        );
    }
}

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
        record(&mut whole, 1, &[sound.clone()], vec![clip.clone()]);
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

// ----- edits while it plays -------------------------------------------------

#[test]
fn a_clip_that_is_still_there_goes_on_and_others_come_and_go_softly() {
    let tone = recording("r1", sine(170.0, 48_000.0, 4.0), 48_000.0);
    let base = {
        let mut song = empty(2);
        record(&mut song, 1, &[tone], vec![take(0, (0, 0), 3.5, "r1")]);
        song
    };
    let sounds = base.audio.as_ref().unwrap().recordings.clone();
    let with = |clips: Vec<AudioClip>| {
        let mut song = base.clone();
        record(&mut song, 1, &sounds, clips);
        song
    };
    let clip = base.audio.as_ref().unwrap().clips[0].clone();
    let plain = playing(&base).run(40_000).left.clone();
    // What is heard if an edit comes at frame 19 968.
    let from = 156 * BLOCK;
    let edited = |song: &NativeSong| {
        let mut rig = playing(&base);
        rig.run(from);
        let old = rig.deliver(audio_of(song, RATE));
        assert!(matches!(old, SongData::Audio(Some(_))));
        rig.run(40_000 - from);
        assert_eq!(rig.left[..from], plain[..from]);
        assert!(largest_step(&rig.left) < 0.02);
        rig.left
    };
    // Another clip on another track, and one before it on its own.
    let more = with(vec![take(1, (1, 0), 1.0, "r1"), clip.clone()]);
    assert_eq!(edited(&more), plain, "it went on as it was");
    // Half as loud from here on.
    let mut quiet = clip.clone();
    quiet.gain = 0.5;
    let sound = edited(&with(vec![quiet]));
    let half: Vec<f32> = plain.iter().map(|x| 0.5 * x).collect();
    assert!(apart(&sound[from + SEAM..], &half[from + SEAM..40_064]) < 1e-6);
    // Split under the place that is heard, before it and after it: the same sound.
    for cut in [2_u32, 3, 4, 12] {
        let times = SongTimes::new(&base);
        let at = times.seconds(0, cut * 240);
        let (mut a, mut b) = (clip.clone(), clip.clone());
        a.seconds = at;
        b.id = 99;
        (b.tick, b.seconds) = (cut * 240, 3.5 - at);
        b.takes[0].from = at;
        let sound = edited(&with(vec![a, b]));
        assert!(apart(&sound, &plain) < 1e-6, "split at {cut}");
    }
    // Gone.
    let sound = edited(&with(vec![take(1, (1, 0), 1.0, "r1")]));
    assert_eq!(peak(&sound[from + SEAM..]), 0.0);
    // Moved two rows on, under the place that is heard.
    let mut moved = clip.clone();
    moved.tick = 480;
    let sound = edited(&with(vec![moved]));
    let there = &plain[from + SEAM - 2 * ROW..40_064 - 2 * ROW];
    assert!(apart(&sound[from + SEAM..], there) < 1e-6);
}

#[test]
fn a_recording_that_comes_late_sounds_from_the_right_frame_on() {
    let whole = recording("r1", ramp(30_000), 48_000.0);
    let nothing = Arc::new(whole.with_samples(Arc::default()));
    assert!(nothing.is_missing());
    let mut song = empty(2);
    record(&mut song, 1, &[nothing], vec![take(0, (0, 0), 0.6, "r1")]);
    let mut rig = playing(&song);
    rig.run(4_000);
    assert_eq!(peak(&rig.left), 0.0);
    let play = AudioPlay::new(&song, &SongTimes::new(&song), RATE).unwrap();
    // A first part of it, and then all.
    let mut from = rig.left.len();
    for frames in [12_000, 30_000] {
        let part = Arc::new(whole.samples[..frames].to_vec());
        let play = play.with_recordings(|old| Some(Arc::new(old.with_samples(part.clone()))));
        rig.deliver(SongData::Audio(Some(Arc::new(play))));
        rig.run(6_000);
        let to = rig.left.len().min(frames);
        assert_ramp(&rig.left, from, from, to - from, "what has come");
        from = rig.left.len();
    }
}

/// Brings a player to an edited song as a host does.
fn follow(rig: &mut Rig, follow: &mut SongFollow, song: &NativeSong) {
    let update = SongUpdate {
        song: song.clone(),
        armed: Vec::new(),
        extra_slots: Vec::new(),
        heard: Vec::new(),
        turned: Vec::new(),
    };
    for step in follow.update(update).unwrap() {
        match follow.take(step).unwrap() {
            StepDone::Data(data) => drop(rig.deliver(data)),
            StepDone::Control(control) => rig.player.live(control),
        }
    }
}

#[test]
fn an_update_of_the_song_leaves_what_is_under_way_alone() {
    let mut song = empty(3);
    record(
        &mut song,
        1,
        &[recording("r1", ramp(32_000), 48_000.0)],
        vec![take(0, (0, 0), 0.6, "r1")],
    );
    let plain = playing(&song).run(40_000).left.clone();
    let mut rig = playing(&song);
    rig.run(4_000);
    let mut follower = SongFollow::new(song.clone(), NativeBuild::default(), RATE);
    // Another tempo from the next row on: the clip is as long as it was.
    song.bpm = Number::from(90);
    follow(&mut rig, &mut follower, &song);
    rig.run(4_000);
    // A track that had none gets a clip, whose engine comes with the update.
    let mut audio = (**song.audio.as_ref().unwrap()).clone();
    let clips = vec![audio.clips.remove(0), take(1, (0, 6 * 240), 0.2, "r1")];
    record(&mut song, 1, &audio.recordings, clips);
    follow(&mut rig, &mut follower, &song);
    rig.run(4_000);
    assert_eq!(rig.left, plain[..rig.left.len()]);
    assert!(rig.player.has_engine(1, 1));
    rig.run(80_000);
    let later = rig.left[32_000..].iter().position(|x| *x != 0.0);
    assert!(later.is_some(), "the new clip is heard");
    // All of it is taken out again.
    song.audio = None;
    follow(&mut rig, &mut follower, &song);
    let from = rig.left.len();
    rig.run(60_000);
    assert_eq!(peak(&rig.left[from + SEAM..]), 0.0);
}

#[test]
fn another_patch_takes_over_without_a_gap() {
    let mut song = empty(2);
    let tone = recording("r1", sine(170.0, 48_000.0, 4.0), 48_000.0);
    record(&mut song, 1, &[tone], vec![take(0, (0, 0), 3.5, "r1")]);
    let plain = playing(&song).run(30_000).left.clone();
    let mut rig = playing(&song);
    rig.run(10_000);
    let from = rig.left.len();
    let mut follower = SongFollow::new(song.clone(), NativeBuild::default(), RATE);
    let mut doc = listener();
    let input = node(&doc, "audio_input");
    doc.set_param(&input, "gain", &json!(0.5)).unwrap();
    // (An edit by hand would be told to the engine; this is an engine of its own.)
    song.patches[0].1 = Arc::from(doc.to_json().as_str());
    follow(&mut rig, &mut follower, &song);
    rig.run(10_000);
    let to = rig.left.len();
    let half: Vec<f32> = plain[from..to].iter().map(|x| 0.5 * x).collect();
    assert!(apart(&rig.left[from + 400..], &half[400..]) < 1e-6);
    assert!(largest_step(&rig.left) < 0.02);
    // Another instrument for the track.
    let mut other = song.clone();
    other
        .patches
        .push(("other".into(), Arc::from(listener().to_json().as_str())));
    other.slots[1].patch_id = Some("other".into());
    let audio = other.audio.as_ref().unwrap();
    let (sounds, clips) = (audio.recordings.clone(), audio.clips.clone());
    record(&mut other, 2, &sounds, clips);
    follow(&mut rig, &mut follower, &other);
    rig.run(8_000);
    let end = rig.left.len();
    assert!(apart(&rig.left[to + 400..], &plain[to + 400..end]) < 1e-6);
    assert!(largest_step(&rig.left) < 0.02);
}

// ----- the voice that carries it --------------------------------------------

/// The input, with an envelope that lets it in.
fn with_envelope(release: f32) -> PatchDoc {
    use cubed_dsp::traits::PortId;
    let mut doc = listener();
    let (input, env) = (node(&doc, "audio_input"), doc.add_node("envelope").unwrap());
    for (key, value) in [("attack", 0.0), ("decay", 0.0), ("sustain", 1.0)] {
        doc.set_param(&env, key, &json!(value)).unwrap();
    }
    doc.set_param(&env, "release", &json!(release)).unwrap();
    doc.connect(
        &env,
        PortId::AudioOutput0,
        &input,
        PortId::GainMod,
        1.0,
        0,
        0,
    )
    .unwrap();
    doc
}

#[test]
fn the_voice_waits_through_a_pause_and_sleeps_when_all_is_over() {
    // A second of sound, five of silence, and sound again: one breath of a singer.
    let mut sound = sine(200.0, 48_000.0, 1.0);
    sound.extend(vec![0; 5 * 48_000]);
    sound.extend(sine(200.0, 48_000.0, 1.0));
    let mut song = song(&[with_envelope(0.1).to_json()], &[64; 2], 2);
    record(
        &mut song,
        1,
        &[recording("r1", sound, 48_000.0)],
        vec![take(0, (0, 0), 7.0, "r1")],
    );
    let mut rig = Rig::new(&song);
    assert_eq!(
        rig.player.deck_load(),
        (1, 0),
        "nothing is open before the start"
    );
    rig.player.control(SongControl::Play);
    rig.run(7 * 48_000);
    let (first, second) = (&rig.left[500..40_000], &rig.left[288_500..328_000]);
    assert!(peak(first) > 0.3 && apart(first, second) < 1e-6);
    assert_eq!(rig.player.deck_load().1, 1);
    rig.run(48_000);
    assert_eq!(rig.player.deck_load().1, 0, "it is let go");
}

#[test]
fn keys_and_notes_play_the_voice_and_leave_it_open() {
    let mut song = empty(2);
    record(
        &mut song,
        1,
        &[recording("r1", sine(170.0, 48_000.0, 4.0), 48_000.0)],
        vec![take(0, (0, 0), 3.5, "r1")],
    );
    let plain = playing(&song).run(60_000).left.clone();
    // A note of the track's own on the same instrument, which ends under the clip.
    put(
        &mut song,
        0,
        0,
        clip(1, &[(240, 400, 69, 30), (1_000, 300, 72, 90)]),
    );
    let mut rig = playing(&song);
    let key = |rig: &mut Rig, pitch: u8, on: bool| {
        rig.player.live(match on {
            true => LiveControl::KeyOn {
                track: 0,
                slot: 1,
                pitch,
                velocity: 20,
                touch: 1.0,
            },
            false => LiveControl::KeyOff { track: 0, pitch },
        });
        rig.run(1_500);
    };
    for (pitch, on) in [(60, true), (64, true), (64, false), (60, false)] {
        key(&mut rig, pitch, on);
        assert_eq!(rig.player.deck_load(), (1, 1));
    }
    // The same key twice, and all keys up.
    for (pitch, on) in [(50, true), (50, true), (52, true), (255, false)] {
        key(&mut rig, pitch, on);
    }
    rig.run_to(60_000);
    assert_eq!(rig.left, plain);
    // A key that is down before the song starts goes on when it stops.
    let mut rig = Rig::new(&song);
    key(&mut rig, 60, true);
    let from = rig.left.len();
    rig.player.control(SongControl::Play);
    rig.run(20_000);
    // (Its level glides to that of the voice it carries: 4 ms.)
    let there = &plain[3_000..rig.left.len() - from];
    assert!(apart(&rig.left[from + 3_000..], there) < 1e-5);
    rig.player.control(SongControl::Stop);
    rig.run(48_000);
    assert_eq!(rig.player.deck_load().1, 1);
    key(&mut rig, 60, false);
    rig.run(20_000);
    assert_eq!(rig.player.deck_load().1, 0);
}

// ----- the computer's input -------------------------------------------------

/// Renders a block that hears a stretch of `input`.
fn hear(rig: &mut Rig, input: &[f32]) {
    let n = input.len();
    let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
    rig.player.hear(input, input);
    rig.player.render(&mut l, &mut r);
    rig.left.extend(l);
    rig.right.extend(r);
}

fn input(frames: usize) -> Vec<f32> {
    let turn = std::f32::consts::TAU * 220.0 / RATE;
    (0..frames).map(|i| 0.4 * (i as f32 * turn).sin()).collect()
}

#[test]
fn the_input_is_heard_on_tracks_that_monitor_it() {
    let sound = input(48_000);
    let heard = |rig: &mut Rig, from: usize, to: usize| {
        for block in sound[from..to].chunks(BLOCK) {
            hear(rig, block);
        }
    };
    let mut song = empty(2);
    record(
        &mut song,
        1,
        &[recording("r1", vec![6_000; 90_000], 48_000.0)],
        vec![take(0, (0, 4 * 240), 1.5, "r1")],
    );
    let mut rig = Rig::new(&song);
    assert!(!rig.player.listens());
    heard(&mut rig, 0, 2_560);
    assert_eq!(peak(&rig.left), 0.0, "nobody monitors it");
    // The song stands still, and the track is mute.
    rig.player.control(SongControl::Mute {
        channel: 0,
        on: true,
    });
    monitor(&mut rig, 0, MonitorMode::With);
    assert!(rig.player.listens());
    heard(&mut rig, 2_560, 12_800);
    let expected: Vec<f32> = sound.iter().map(|x| x * CENTRE).collect();
    assert!(
        apart(&rig.left[4_000..12_800], &expected[4_000..12_800]) < 1e-6,
        "in the very block"
    );
    assert!(largest_step(&rig.left) < 0.02);
    let mut levels = [0.0; 3];
    rig.player.levels(&mut levels);
    assert!(levels[0] > 0.1);
    // With the clip, on a track that is heard.
    rig.player.control(SongControl::Mute {
        channel: 0,
        on: false,
    });
    rig.player.control(SongControl::Play);
    heard(&mut rig, 12_800, 40_960);
    let at = 12_800 + 4 * ROW + SEAM;
    let clip = 6_000.0 * SCALE;
    let both: Vec<f32> = expected[at..40_960].iter().map(|x| x + clip).collect();
    assert!(apart(&rig.left[at..40_960], &both) < 1e-5);
    // Alone: the clip rests, and comes back.
    monitor(&mut rig, 0, MonitorMode::Only);
    heard(&mut rig, 40_960, 46_080);
    assert!(
        apart(
            &rig.left[40_960 + SEAM..46_080],
            &expected[40_960 + SEAM..46_080]
        ) < 1e-6
    );
    monitor(&mut rig, 0, MonitorMode::Off);
    let from = rig.left.len();
    heard(&mut rig, 46_080, 48_000);
    rig.run(4_000);
    assert!(!rig.player.listens());
    let there = &rig.left[from + 1_000..];
    assert!(there.iter().all(|x| (x - clip).abs() < 1e-6));
    assert!(largest_step(&rig.left) < 0.02);
}

#[test]
fn blocks_of_any_length_bring_the_input_through_and_what_is_not_brought_is_silence() {
    let sound = input(60_000);
    for sizes in [&[128][..], &[128, 128, 128, 57], &[100], &[256, 7], &[33]] {
        let mut song = empty(1);
        record(
            &mut song,
            1,
            &[recording("r1", ramp(10), 48_000.0)],
            vec![take(0, (0, 240), 0.1, "r1")],
        );
        let mut rig = Rig::new(&song);
        monitor(&mut rig, 0, MonitorMode::With);
        let mut at = 0;
        for n in sizes.iter().cycle() {
            hear(&mut rig, &sound[at..at + n]);
            at += n;
            if at > 40_000 {
                break;
            }
        }
        let late = (0..BLOCK).find(|late| {
            (20_000..40_000).all(|i| (rig.left[i] - CENTRE * sound[i - late]).abs() < 1e-3)
        });
        let late = late.unwrap_or_else(|| panic!("{sizes:?}: it is not all there"));
        assert!(late == 0 || sizes != [128], "{late}");
        // Three blocks without it.
        let from = rig.left.len();
        rig.run(3 * BLOCK);
        assert!(peak(&rig.left[from + BLOCK..]) < 1e-3, "{sizes:?}");
    }
}

#[test]
fn a_monitor_of_a_track_that_has_no_recordings_any_more_ends() {
    let mut song = empty(1);
    record(
        &mut song,
        1,
        &[recording("r1", ramp(10), 48_000.0)],
        vec![take(0, (0, 240), 0.1, "r1")],
    );
    let mut rig = Rig::new(&song);
    monitor(&mut rig, 0, MonitorMode::With);
    let sound = input(4_096);
    sound.chunks(BLOCK).for_each(|block| hear(&mut rig, block));
    rig.deliver(SongData::Audio(None));
    sound.chunks(BLOCK).for_each(|block| hear(&mut rig, block));
    assert!(peak(&rig.left[..4_096]) > 0.1);
    assert_eq!(peak(&rig.left[5_000..]), 0.0);
    monitor(&mut rig, 0, MonitorMode::Off);
    rig.run(4_096);
    assert!(!rig.player.listens());
    assert_eq!(rig.player.deck_load().1, 0);
}
