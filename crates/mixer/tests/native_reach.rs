//! Whether an edit of a playing native song is one block or one control to it: asked of a
//! `SongReach`, and held against what the edited song needs when it is read whole.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;

use std::sync::Arc;
use std::time::Instant;

use clip_song::*;
use cubed_dsp::chain_effects::ChainKind;
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{CellPath, NativeBuild, SongNeeds, SongReach, StripUse};
use cubed_tracker::native::{
    Chain, ChainEffect, Key, Lanes, NativeProgram, NativeSong, Place, Strip, Target,
};

/// (A generator of its own, so that a failure comes again.)
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32 % sides
    }
}

const TRACKS: usize = 5;
/// Slots 1 to 3 are instruments, 4 is a kit; 5 is empty.
const SLOTS: u32 = 5;

fn start() -> NativeSong {
    let bank = MidiBank::general_midi();
    let patch = |p| bank.song_patch(bank.program(0, 0, p).unwrap()).to_string();
    let mut patches: Vec<String> = [0, 48, 81].map(patch).into();
    patches.push(bank.kit_patch(&bank.kits()[0]));
    let mut song = song(&patches, &[16, 16], TRACKS);
    cells(
        &mut song,
        0,
        0,
        &[(0, "C-4", 1, "", ""), (4, "E-4", 0, "", "")],
    );
    cells(
        &mut song,
        0,
        1,
        &[(0, "C-3", 1, "", ""), (4, "E-4", 2, "", "")],
    );
    cells(
        &mut song,
        1,
        2,
        // (One drum: each sound of a kit is an engine of its own.)
        &[(0, "C-3", 4, "", ""), (4, "C-3", 0, "", "")],
    );
    put(&mut song, 0, 3, clip(3, &[(0, 480, 60, 100)]));
    song
}

/// One edit, done to the song; whether the reach takes it (asked before it is done).
fn edit(song: &mut NativeSong, reach: &mut SongReach, dice: &mut Dice) -> (bool, String) {
    let (pattern, track) = (dice.roll(2) as usize, dice.roll(TRACKS as u32) as usize);
    let t = track as u8;
    match dice.roll(9) {
        // Notes, now and then on another instrument.
        0..=3 => {
            let had = song.patterns[pattern].tracks[track].clip.as_ref();
            let slot = match had {
                Some(clip) if dice.roll(6) > 0 => clip.instrument,
                _ => 1 + dice.roll(SLOTS) as u8,
            };
            let pitch = 36 + dice.roll(8) as u8;
            let new = clip(slot, &[(dice.roll(3_000) as u16, 200, pitch, 100)]);
            let takes = reach.takes_clip(song, t, &new);
            put(song, pattern, track, new);
            (takes, format!("clip {pattern} {track}: {slot} {pitch}"))
        }
        4 | 5 => {
            let target = ["volume", "pan", "pitch", "macro1", "reverb", "chorus"];
            let kinds = if dice.roll(3) == 0 { 6 } else { 1 };
            let target = target[dice.roll(kinds) as usize];
            let lanes = Lanes {
                list: vec![lane(target, &[(dice.roll(960) as u16, 0.5, false)])],
                ..Lanes::default()
            };
            let takes = reach.takes_lanes(t, &lanes);
            put_lanes(song, pattern, track, lanes.list);
            (takes, format!("lane {pattern} {track}: {target}"))
        }
        6 => {
            let mut set = Strip::default();
            match dice.roll(6) {
                0 => set.pan = 0.5,
                1 => set.reverb = 0.25,
                2 => {}
                _ => set.volume = dice.roll(100) as f32 / 100.0,
            }
            let takes = reach.takes_strip(t, &set);
            let what = format!("strip {track}: {set:?}");
            strip(song, track, set);
            (takes, what)
        }
        // An effect on the track, which now and then listens to another; or none.
        7 => {
            let mut effect = ChainEffect::new(ChainKind::Compressor).numbered(1 + t as u32);
            effect.key = (dice.roll(3) == 0).then(|| Key {
                track: Some(dice.roll(TRACKS as u32) as u8),
                ..Key::default()
            });
            let chain = (dice.roll(3) > 0).then(|| Chain {
                effects: vec![effect],
                ..Chain::default()
            });
            let takes = reach.takes_chain(Place::Track(t), chain.as_ref());
            let what = format!("chain {track}: {chain:?}");
            let studio = Arc::make_mut(song.studio.get_or_insert_with(Default::default));
            let tracks = &mut studio.chains.tracks;
            tracks.resize(tracks.len().max(track + 1), None);
            tracks[track] = chain.map(Arc::new);
            (takes.is_some(), what)
        }
        _ => {
            let slot = dice.roll(SLOTS + 1) as u8;
            let (name, key) =
                [("", None), ("C-3", Some(48)), ("D-3", Some(50))][dice.roll(3) as usize];
            let row = dice.roll(16);
            let takes = reach.takes_cell(song, t, slot, key);
            let entries = &mut Arc::make_mut(&mut song.patterns[pattern]).tracks[track].entries;
            entries.retain(|e| e.row_index() != Some(row));
            cells(song, pattern, track, &[(row, name, slot, "", "")]);
            (
                takes,
                format!("cell {pattern} {track} {row}: {slot} {name}"),
            )
        }
    }
}

/// What the song asks for that a player with `had` lacks.
fn lacks(song: &NativeSong, had: &SongNeeds) -> Option<String> {
    let program = NativeProgram::build(song).unwrap();
    let needs = SongNeeds::of(song, &program, &NativeBuild::default());
    let news = needs.news(had);
    let slot = news.cells.iter().any(|(_, track)| track.is_none());
    if slot || !news.engines.is_empty() || news.sends {
        return Some(format!("{news:?}").chars().take(300).collect());
    }
    let uses = StripUse::of_song(song);
    // The way of a track's cells is as good as what it asks for now.
    for pattern in 0..program.pattern_count() {
        for row in 0..program.pattern_rows(pattern).unwrap_or(0) {
            for track in 0..TRACKS {
                let step = program.step(pattern, row, track);
                // (A kit plays on engines of the track, and the last slot is empty.)
                let slot = step.and_then(|s| s.instrument).filter(|slot| *slot < 4);
                let Some(slot) = slot else {
                    continue;
                };
                let (now, laid) = (
                    needs.paths.path(track as u8, slot),
                    had.paths.path(track as u8, slot),
                );
                let good = match now {
                    // (Of a slot that is another track's strip's it would sound by that.)
                    CellPath::Plain if laid == CellPath::Plain => (0..TRACKS as u8)
                        .all(|other| had.paths.path(other, slot) != CellPath::Strip),
                    CellPath::Plain => true,
                    CellPath::Voices => laid != CellPath::Plain,
                    // (Which track is alone on the slot's engine may be another now. A volume is
                    // the same in the voices.)
                    CellPath::Strip | CellPath::Own => match laid {
                        CellPath::Strip | CellPath::Own => true,
                        CellPath::Voices => !uses[track].rest,
                        CellPath::Plain => false,
                    },
                };
                if !good {
                    return Some(format!("track {track} slot {slot}: {now:?} on {laid:?}"));
                }
            }
        }
    }
    None
}

#[test]
fn what_the_reach_takes_needs_nothing_and_what_it_does_not_is_there_after_an_update() {
    let build = NativeBuild::default();
    let needs =
        |song: &NativeSong| SongNeeds::of(song, &NativeProgram::build(song).unwrap(), &build);
    let mut dice = Dice(0x1234_5678_9ABC_DEF1);
    let (mut taken, mut edits) = (0, 0);
    for round in 0..12 {
        let mut song = start();
        let mut reach = SongReach::of(&song, &build).unwrap();
        let mut had = needs(&song);
        for step in 0..60 {
            let (takes, what) = edit(&mut song, &mut reach, &mut dice);
            edits += 1;
            if takes {
                taken += 1;
                let lacks = lacks(&song, &had);
                assert_eq!(lacks, None, "round {round}, edit {step}: {what}");
                continue;
            }
            reach.follow(&song, &build).unwrap();
            let mut now = needs(&song);
            now.keep(&had, &song);
            had = now;
            assert_eq!(reach.engines(), had.count());
            // The same once more is nothing new.
            let pattern = &song.patterns[0];
            for (t, track) in pattern.tracks.iter().enumerate() {
                let clip = track.clip.as_ref();
                assert!(
                    clip.is_none_or(|c| reach.takes_clip(&song, t as u8, c)),
                    "{what}"
                );
                let lanes = track.lanes.as_ref();
                assert!(
                    lanes.is_none_or(|l| reach.takes_lanes(t as u8, l)),
                    "{what}"
                );
            }
        }
    }
    println!("{taken} of {edits} edits were one block or control");
    assert!(taken * 10 > edits * 6, "{taken} of {edits}");
}

#[test]
fn a_kits_preview_and_keys_ask_for_an_engine_of_a_track() {
    let song = start();
    let mut reach = SongReach::of(&song, &NativeBuild::default()).unwrap();
    assert!(reach.is_kit(4) && !reach.is_kit(1));
    assert!(reach.has_preview(&song, 1, 60), "the cells' engine");
    assert!(reach.has_preview(&song, 3, 60), "the clip's");
    assert!(
        reach.has_preview(&song, 4, 48) && !reach.has_preview(&song, 4, 36),
        "a kit's key"
    );
    assert!(reach.has_preview(&song, 5, 60), "nothing to play it with");
    assert!(
        reach.is_armed(&song, 3, 3) && !reach.is_armed(&song, 0, 1) && !reach.is_armed(&song, 2, 4)
    );
    let armed = NativeBuild {
        armed: vec![(0, 1), (0, 4)],
        ..NativeBuild::default()
    };
    reach.follow(&song, &armed).unwrap();
    assert!(reach.is_armed(&song, 0, 1) && reach.is_armed(&song, 0, 4));
    assert!(reach.has_preview(&song, 4, 36));
    assert_eq!(reach.unused(), 0);
    // Let go of again: the player keeps them, and they are counted.
    reach.follow(&song, &NativeBuild::default()).unwrap();
    assert!(reach.is_armed(&song, 0, 1));
    assert!(reach.unused() > 1, "{}", reach.unused());
}

#[test]
fn a_song_with_no_room_says_so_once() {
    let mut song = start();
    let build = NativeBuild {
        engine_limit: 3,
        ..NativeBuild::default()
    };
    for (pattern, track, slot) in [(1, 3, 1), (1, 4, 1), (0, 3, 2), (0, 4, 3)] {
        put(&mut song, pattern, track, clip(slot, &[(0, 100, 60, 100)]));
    }
    let mut reach = SongReach::of(&song, &build).unwrap();
    assert!(!reach.left_out().is_empty());
    for &(track, slot) in reach.left_out() {
        let new = clip(slot, &[(0, 200, 48, 100)]);
        assert!(reach.takes_clip(&song, track, &new), "silent either way");
    }
    // Keys go before clips, and what sounded goes on.
    let (track, slot) = *reach.left_out().last().unwrap();
    assert!(!reach.is_armed(&song, track, slot));
    let had = reach.engines();
    let left_out = reach.left_out().len();
    let armed = NativeBuild {
        armed: vec![(track, slot)],
        ..build.clone()
    };
    reach.follow(&song, &armed).unwrap();
    assert!(reach.is_armed(&song, track, slot));
    assert_eq!(
        (reach.engines(), reach.left_out().len()),
        (had + 1, left_out - 1)
    );
    assert!(!reach.left_out().contains(&(track, slot)));
    // One key after the other: the song still wants one more than it may, not one more each.
    let mut unused = reach.unused();
    assert!(left_out > 2, "{left_out}");
    for (track, slot) in reach.left_out().to_vec() {
        let armed = NativeBuild {
            armed: vec![(track, slot)],
            ..build.clone()
        };
        reach.follow(&song, &armed).unwrap();
        assert!(reach.is_armed(&song, track, slot));
        assert_eq!(reach.left_out().len(), left_out - 1);
        // (What an earlier key had is the player's until it has too many of those.)
        unused += 1;
        assert_eq!(reach.unused(), unused);
        assert_eq!(reach.engines(), had + 1 + unused);
    }
    // Where cells take every engine there is, there is none for a key.
    let none = NativeBuild {
        engine_limit: 0,
        ..armed
    };
    let reach = SongReach::of(&song, &none).unwrap();
    assert!(!reach.is_armed(&song, track, slot));
}

#[test]
fn the_price_of_asking() {
    let bank = MidiBank::general_midi();
    let patches: Vec<String> = (0..12)
        .map(|p| {
            bank.song_patch(bank.program(0, 0, p * 8).unwrap())
                .to_string()
        })
        .collect();
    let mut song = song(&patches, &[64; 32], 12);
    let drag: Vec<_> = (0..24).map(|i| (i * 600, 480, 40 + i as u8, 100)).collect();
    for p in 0..32 {
        for t in 0..12 {
            put(&mut song, p, t, clip(t as u8 + 1, &drag));
        }
    }
    let begun = Instant::now();
    let mut reach = SongReach::of(&song, &NativeBuild::default()).unwrap();
    let of = begun.elapsed();
    let begun = Instant::now();
    let target = Target::Param {
        slot: 1,
        node: "x".into(),
        key: "y".into(),
    };
    let lanes = Lanes {
        list: vec![cubed_tracker::native::Lane::new(target)],
        ..Lanes::default()
    };
    for _ in 0..1_000 {
        let clip = song.patterns[3].tracks[4].clip.clone().unwrap();
        assert!(reach.takes_clip(&song, 4, &clip));
        assert!(reach.takes_lanes(4, &lanes));
        std::hint::black_box(reach.nodes(&song, &lanes));
    }
    println!(
        "{of:?} to read a song of 9,216 notes, {:?} to ask",
        begun.elapsed() / 1_000
    );
}

#[test]
fn an_instrument_nobody_plays_is_idle_until_something_names_it() {
    let build = NativeBuild::default();
    let mut song = start();
    let mut reach = SongReach::of(&song, &build).unwrap();
    // Cells play 1, 2 and the kit in 4, a clip plays 3; 5 is empty.
    let idle = |reach: &SongReach, song: &NativeSong| -> Vec<u8> {
        (1..=6).filter(|&slot| reach.is_idle(song, slot)).collect()
    };
    assert_eq!(idle(&reach, &song), [5, 6]);
    // A clip names 5 before it has a patch: filling it is heard.
    put(&mut song, 1, 4, clip(5, &[(0, 480, 60, 100)]));
    assert_eq!(idle(&reach, &song), [6]);
    // The clip of 3 goes; the engine it had is still there, with the old patch.
    song.patterns[1] = start().patterns[1].clone();
    let mut without = (*song.patterns[0]).clone();
    without.tracks[3].clip = None;
    song.patterns[0] = Arc::new(without);
    reach.follow(&song, &build).unwrap();
    assert_eq!(idle(&reach, &song), [5, 6]);
    assert_eq!(reach.unused(), 1);
    // One that is previewed has an engine.
    let asked = NativeBuild {
        extra_slots: vec![5],
        ..build
    };
    song.slots[4].patch_id = song.slots[0].patch_id.clone();
    reach.follow(&song, &asked).unwrap();
    assert_eq!(idle(&reach, &song), [6]);
}
