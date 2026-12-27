//! Recordings that are packed a little at a time (`Recording::pack_some`): the same bytes as in
//! one go, whatever the steps and whoever else asks.
#![cfg(feature = "native")]

use std::sync::Arc;

use cubed_tracker::native::*;

fn recording(frames: usize, channels: u8) -> Recording {
    let mut x = frames as u64 | 1;
    let samples = (0..frames * channels as usize)
        .map(|i| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x as i16 >> 5) + (9000.0 * (i as f64 * 0.013).sin()) as i16
        })
        .collect();
    Recording::new("Take", samples, channels, 48_000.0, 0.5).unwrap()
}

/// A song that is only this recording.
fn song(r: &Recording) -> NativeSong {
    let mut r = r.clone();
    r.id = "r1".to_owned();
    let take = Take {
        recording: "r1".to_owned(),
        from: 0.0,
    };
    let clip = AudioClip {
        id: 1,
        track: 0,
        order: 0,
        tick: 0,
        seconds: 0.005,
        takes: vec![take],
        take: 0,
        gain: 1.0,
        fade_in: 0.0,
        fade_out: 0.0,
        mute: false,
        name: None,
    };
    let mut song = NativeSong::empty();
    song.audio = Some(Arc::new(SongAudio {
        tracks: vec![AudioTrack { track: 0, slot: 1 }],
        recordings: vec![Arc::new(r)],
        clips: vec![clip],
        rev: 1,
    }));
    song
}

#[test]
fn the_steps_do_not_show_in_the_bytes() {
    let mut x = 5u64;
    let mut random = || {
        x = x.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
        (x >> 33) as usize % 12_000
    };
    for channels in [1, 2] {
        for frames in [1, 2, 31, 4095, 4096, 4097, 8192, 30_011] {
            let whole = recording(frames, channels);
            let bytes = whole.packed().unwrap();
            let file = write_cmod(&song(&whole)).unwrap();
            assert!(whole.pack_some(0), "it is there already");
            for step in [1, 4095, 4096, 4097, 0] {
                let what = format!("{frames} frames of {channels} by {step}");
                let r = recording(frames, channels);
                let (mut calls, mut asked) = (0, 0);
                loop {
                    let now = if step == 0 { random() } else { step };
                    asked += now;
                    calls += 1;
                    let done = r.pack_some(now);
                    // Neither earlier than it was asked for, nor later.
                    assert_eq!(done, asked >= frames, "{what}: call {calls}");
                    if done {
                        break;
                    }
                }
                assert!(r.packed().unwrap() == bytes, "{what}");
                // In a file its checksum counts too: it was made in steps.
                assert!(write_cmod(&song(&r)).unwrap() == file, "{what}");
            }
            let back = read_cmod(&file).unwrap().audio.unwrap();
            assert_eq!(back.recordings[0].samples, whole.samples);
        }
    }
}

#[test]
fn what_is_begun_is_finished_by_whoever_asks() {
    let whole = recording(50_000, 2);
    let bytes = whole.packed().unwrap();
    let r = recording(50_000, 2);
    assert!(!r.pack_some(0) && !r.pack_some(20_000));
    // A clone begins anew, and does not take from the first.
    let copy = r.clone();
    assert!(!copy.pack_some(49_999) && copy.pack_some(1));
    assert!(copy.packed().unwrap() == bytes);
    assert!(!r.pack_some(29_999));
    assert!(r.packed().unwrap() == bytes);
    assert!(r.pack_some(1) && r.clone().pack_some(0));
    // The first bytes stay where they are.
    assert!(std::ptr::eq(r.packed().unwrap(), r.packed().unwrap()));
}

#[test]
fn a_recording_without_sound_has_nothing_to_pack() {
    let missing = Recording::missing(7, 48_000.0, 1, 1.0, 5000);
    assert!(missing.pack_some(100) && missing.packed().is_none());
    // Of no length at all: a file with a head and no sound.
    let empty = Recording::missing(0, 48_000.0, 2, 1.0, 0);
    let other = empty.clone();
    assert!(empty.pack_some(0));
    assert_eq!(empty.packed().unwrap().len(), 42);
    assert_eq!(empty.packed(), other.packed());
}

#[test]
fn many_may_ask_at_once() {
    let bytes = recording(150_000, 1).packed().unwrap().to_vec();
    for round in 0..20 {
        let r = Arc::new(recording(150_000, 1));
        std::thread::scope(|s| {
            for who in 0..4 {
                let (r, bytes) = (r.clone(), &bytes);
                s.spawn(move || {
                    if who > 0 {
                        // (`packed` comes in while the others are somewhere in the middle.)
                        let steps = if who == 1 { usize::MAX } else { round * who };
                        for _ in 0..steps {
                            if r.pack_some(1000 * who) {
                                break;
                            }
                        }
                    } else {
                        for _ in 0..round {
                            r.pack_some(3000);
                        }
                    }
                    assert!(r.packed().unwrap() == &bytes[..], "round {round}");
                });
            }
        });
    }
}
