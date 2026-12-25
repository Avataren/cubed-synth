//! A playing native song is brought to where its document is: whatever an edit did to it, the
//! player ends with the song's cells, clips, lanes and instruments, and what sounds goes on.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use clip_song::*;
use common::{largest_step, Patch};
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{
    NativeBuild, PatchShelf, SongFollow, SongPlay, SongPlayer, SongStep, SongUpdate, StepDone,
};
use cubed_mixer::SongControl;
use cubed_tracker::native::{
    read_cmod, write_cmod_snapshot, NativePattern, NativeProgram, NativeSong, Strip,
};
use serde_json::json;

fn update(song: &NativeSong) -> SongUpdate {
    SongUpdate {
        song: song.clone(),
        armed: Vec::new(),
        extra_slots: Vec::new(),
        heard: Vec::new(),
        turned: Vec::new(),
    }
}

/// Takes every step of the update; how many engines were built for it.
fn follow(rig: &mut Rig, follow: &mut SongFollow, update: SongUpdate) -> usize {
    let mut built = 0;
    for step in follow.update(update).unwrap() {
        built += step.builds() as usize;
        match follow.take(step).unwrap() {
            StepDone::Data(data) => drop(rig.deliver(data)),
            StepDone::Control(control) => rig.player.live(control),
        }
    }
    built
}

fn bank_patches(programs: &[u8], kit: bool) -> Vec<String> {
    let bank = MidiBank::general_midi();
    let mut patches: Vec<String> = programs
        .iter()
        .map(|&p| bank.song_patch(bank.program(0, 0, p).unwrap()).to_string())
        .collect();
    if kit {
        patches.push(bank.kit_patch(&bank.kits()[0]));
    }
    patches
}

/// The player has what the song says, and an engine for every clip.
fn assert_there(rig: &Rig, song: &NativeSong, what: &str) {
    assert!(
        *rig.player.clips() == SongPlay::of_song(song),
        "{what}: clips"
    );
    let program = NativeProgram::build(song).unwrap();
    assert!(
        *rig.player.sequencer().program() == program,
        "{what}: program"
    );
    for pattern in &song.patterns {
        for (t, track) in pattern.tracks.iter().enumerate() {
            if let Some(clip) = &track.clip {
                let there = rig.player.has_engine(t as u8, clip.instrument);
                assert!(there, "{what}: track {t}, instrument {}", clip.instrument);
            }
        }
    }
}

#[test]
fn whatever_was_edited_the_player_has_it_and_only_what_is_new_is_built() {
    let mut song = song(&bank_patches(&[0, 48, 81], true), &[16, 32], 4);
    put(&mut song, 0, 0, clip(1, &[(0, 2_000, 60, 100)]));
    let mut rig = Rig::new(&song);
    let mut f = SongFollow::new(song.clone(), NativeBuild::default(), RATE);
    rig.player.control(SongControl::Play);
    rig.run(4_800);
    assert_eq!(follow(&mut rig, &mut f, update(&song)), 0, "nothing is new");
    assert_there(&rig, &song, "the same song");

    // Another instrument on a track, a kit, another pattern and another order, more tracks.
    put(&mut song, 1, 2, clip(2, &[(0, 500, 64, 80)]));
    put(
        &mut song,
        1,
        3,
        clip(4, &[(0, 100, 36, 80), (240, 100, 42, 80)]),
    );
    assert_eq!(follow(&mut rig, &mut f, update(&song)), 2);
    assert_there(&rig, &song, "two instruments");
    rig.run(4_800);

    let mut added = NativePattern::new("new", "P", 48, 6);
    added.tracks[5].clip = Some(Arc::new(clip(3, &[(0, 100, 50, 80)])));
    song.patterns.insert(0, Arc::new(added));
    for pattern in song.patterns.iter_mut().skip(1) {
        let pattern = Arc::make_mut(pattern);
        let more = NativePattern::new("x", "x", 1, 6).tracks;
        pattern.tracks.extend(more.into_iter().skip(4));
    }
    song.sequence.insert(1, "new".into());
    assert_eq!(follow(&mut rig, &mut f, update(&song)), 1);
    assert_there(&rig, &song, "a pattern and two tracks");
    assert_eq!(rig.player.channels(), 6);
    rig.run(4_800);

    // A kit's sound that was not played yet: the kit is built again. A pattern that goes takes
    // nothing with it that is asked for again.
    let gone = song.patterns.remove(0);
    song.sequence.remove(1);
    put(
        &mut song,
        1,
        3,
        clip(4, &[(0, 100, 36, 80), (240, 100, 49, 80)]),
    );
    assert_eq!(follow(&mut rig, &mut f, update(&song)), 1);
    assert_there(&rig, &song, "without the pattern");
    rig.run(4_800);
    song.patterns.push(gone);
    song.sequence.push("new".into());
    assert_eq!(follow(&mut rig, &mut f, update(&song)), 0, "undone");
    assert_there(&rig, &song, "with it again");
    rig.run(9_600);
    assert!(rms(&rig.left[rig.left.len() - 9_600..]) > 1e-3, "it plays");
}

#[test]
fn keys_and_previews_get_their_engines() {
    let mut song = song(&bank_patches(&[0, 48], false), &[16], 2);
    put(&mut song, 0, 0, clip(1, &[(0, 2_000, 60, 100)]));
    let mut rig = Rig::new(&song);
    let mut f = SongFollow::new(song.clone(), NativeBuild::default(), RATE);
    let armed = SongUpdate {
        armed: vec![(1, 2)],
        extra_slots: vec![2],
        ..update(&song)
    };
    assert_eq!(
        follow(&mut rig, &mut f, armed),
        2,
        "keys, and the preview's"
    );
    assert!(rig.player.has_engine(1, 2));
    // Another pair: the one before stays, so that going back is quick.
    let armed = |pair| SongUpdate {
        armed: vec![pair],
        ..update(&song)
    };
    assert_eq!(follow(&mut rig, &mut f, armed((0, 2))), 1);
    assert_eq!(follow(&mut rig, &mut f, armed((1, 2))), 0);
}

#[test]
fn what_the_player_was_told_is_not_built_again() {
    let mut song = song(&bank_patches(&[0, 48], false), &[16], 2);
    put(&mut song, 0, 0, clip(1, &[(0, 2_000, 60, 100)]));
    put(&mut song, 0, 1, clip(2, &[(0, 2_000, 60, 100)]));
    let mut rig = Rig::new(&song);
    let mut f = SongFollow::new(song.clone(), NativeBuild::default(), RATE);
    let edited = |song: &mut NativeSong| {
        let patch = song.patches[0].1.replacen('{', "{ ", 1);
        song.patches[0].1 = patch.into();
    };
    edited(&mut song);
    let heard = SongUpdate {
        heard: vec![1],
        ..update(&song)
    };
    assert_eq!(follow(&mut rig, &mut f, heard), 0);
    assert_eq!(follow(&mut rig, &mut f, update(&song)), 0, "nor later");
    edited(&mut song);
    assert_eq!(
        follow(&mut rig, &mut f, update(&song)),
        1,
        "it was not told"
    );
}

#[test]
fn a_held_note_goes_on_through_an_update_without_a_gap_or_a_click() {
    let mut patch = Patch::new("sine");
    let osc = patch.osc.clone();
    patch.set(&osc, json!({"waveform": 0}));
    let patch = patch.json().to_string();
    let mut song = song(&[patch.clone(), patch], &[64], 2);
    put(&mut song, 0, 0, clip(1, &[(0, 15_000, 60, 100)]));
    strip(
        &mut song,
        0,
        Strip {
            volume: 0.5,
            ..Strip::default()
        },
    );
    let mut rig = Rig::new(&song);
    let mut f = SongFollow::new(song.clone(), NativeBuild::default(), RATE);
    rig.player.control(SongControl::Play);
    rig.run(24_000);
    let (level, step) = (rms(&rig.left[12_000..]), largest_step(&rig.left[12_000..]));
    for i in 0..8 {
        let id = format!("more{i}");
        let pattern = NativePattern::new(id.clone(), "P", 16, 2);
        song.patterns.insert(0, Arc::new(pattern));
        song.sequence.push(id);
        put(&mut song, 0, 1, clip(2, &[(0, 100, 60, 100)]));
        follow(&mut rig, &mut f, update(&song));
        rig.run(4_800);
    }
    let after = &rig.left[24_000..];
    for (i, part) in after.chunks(1_200).enumerate() {
        let change = db(rms(part), level).abs();
        assert!(change < 0.5, "part {i}: {change} dB");
    }
    assert!(largest_step(after) < 1.1 * step);
}

#[test]
fn a_song_that_is_sent_again_carries_each_patch_once() {
    let mut song = song(&bank_patches(&[0, 48, 81], true), &[16], 4);
    let (mut sent, mut shelf) = (HashSet::new(), PatchShelf::default());
    let mut send = |song: &NativeSong| {
        let mut out = song.clone();
        PatchShelf::take_out(&mut out, &mut sent);
        write_cmod_snapshot(&out).unwrap()
    };
    let mut receive = |bytes: &[u8]| {
        let mut song = read_cmod(bytes)?;
        shelf.put_back(&mut song)?;
        Ok::<_, String>(song)
    };
    let first = send(&song);
    assert!(receive(&first).unwrap().patches == song.patches);
    put(&mut song, 0, 0, clip(1, &[(0, 100, 60, 100)]));
    song.patches[1].1 = song.patches[1].1.replacen('{', "{ ", 1).into();
    let second = send(&song);
    let third = send(&song);
    for bytes in [&second, &third] {
        let got = receive(bytes).unwrap();
        assert!(got.patches == song.patches);
        assert!(SongPlay::of_song(&got) == SongPlay::of_song(&song));
    }
    println!(
        "the song's file: {} bytes, then {}, then {}",
        first.len(),
        second.len(),
        third.len()
    );
    assert!(third.len() < first.len() / 4);
    let mut other = PatchShelf::default();
    let error = other.put_back(&mut read_cmod(&third).unwrap()).unwrap_err();
    assert!(error.contains("was not sent"), "{error}");
}

/// Prints what an update costs whoever makes it.
#[test]
fn the_price_of_an_update() {
    let programs = [0, 48, 81, 89, 33, 25, 61, 73, 11, 52, 5];
    let mut song = song(&bank_patches(&programs, true), &[64; 32], 12);
    for p in 0..32 {
        for t in 0..12 {
            let notes: Vec<_> = (0..24u16)
                .map(|i| (i * 640, 600, 36 + (i * 7 % 40) as u8, 90))
                .collect();
            put(&mut song, p, t, clip(t as u8 + 1, &notes));
        }
    }
    let mut follow = SongFollow::new(song.clone(), NativeBuild::default(), RATE);
    let mut build = |song: &NativeSong| {
        let start = Instant::now();
        let steps = follow.update(update(song)).unwrap();
        let took = start.elapsed().as_secs_f64() * 1e3;
        (took, steps.iter().filter(|s| SongStep::builds(s)).count())
    };
    let (first, _) = build(&song);
    song.sequence.swap(0, 1);
    let (second, built) = build(&song);
    assert_eq!(built, 0);
    let (mut sent, mut out) = (HashSet::new(), song.clone());
    PatchShelf::take_out(&mut out.clone(), &mut sent);
    let start = Instant::now();
    PatchShelf::take_out(&mut out, &mut sent);
    let bytes = write_cmod_snapshot(&out).unwrap();
    let written = start.elapsed().as_secs_f64() * 1e3;
    let start = Instant::now();
    read_cmod(&bytes).unwrap();
    let read = start.elapsed().as_secs_f64() * 1e3;
    println!(
        "12 tracks, 32 patterns, 9,216 notes, a kit: the first update {first:.1} ms, the next {second:.1} ms; its file {} kB, written in {written:.1} ms, read in {read:.1} ms",
        bytes.len() / 1000
    );
}
