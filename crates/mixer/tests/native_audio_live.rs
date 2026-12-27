//! Recordings in a native song that is changed while it plays; the voice that carries them; and the
//! computer's input on tracks that monitor it.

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
use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::songs::{
    AudioPlay, LiveControl, MonitorMode, NativeBuild, SongData, SongFollow, SongPlayer, SongUpdate,
    StepDone,
};
use cubed_mixer::SongControl;
use cubed_tracker::native::{AudioClip, NativeSong, Number, SongTimes};
use serde_json::json;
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
