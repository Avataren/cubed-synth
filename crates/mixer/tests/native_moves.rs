//! Tracks of a playing song are taken out, put in and moved: each keeps its effects and what rings
//! in them, and at no moment sounds through those of another.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use std::sync::Arc;

use clip_song::*;
use common::Patch;
use cubed_dsp::chain_effects::ChainKind;
use cubed_mixer::songs::{
    NativeBuild, SongData, SongFollow, SongPlayer, SongReach, SongStep, SongUpdate, StepDone,
    TrackMoves,
};
use cubed_mixer::{SongControl, SongMeters};
use cubed_tracker::native::edit::NativeDoc;
use cubed_tracker::native::{Chain, ChainEffect, Key, NativeSong, Place, Strip};

fn effect(id: u32, kind: ChainKind, set: &[(&str, f32)]) -> ChainEffect {
    let mut effect = ChainEffect::new(kind).numbered(id);
    for (key, value) in set {
        effect.set(kind.param(key).expect(key), *value);
    }
    effect
}

fn put_chain(song: &mut NativeSong, track: usize, effects: Vec<ChainEffect>) {
    let studio = Arc::make_mut(song.studio.get_or_insert_with(Default::default));
    let tracks = &mut studio.chains.tracks;
    tracks.resize(tracks.len().max(track + 1), None);
    tracks[track] = Some(Arc::new(Chain {
        effects,
        ..Chain::default()
    }));
}

/// Five tracks: a loud one through a hard clipping, an echo of short notes, a held tone without
/// effects, one that makes room for the echo's notes, and one far too loud but for its effects.
/// With `cells`, tracks 3 and 5 are cells.
fn band(cells_too: bool) -> NativeSong {
    let tone = Patch::new("tone").json().to_string();
    let mut song = song(&[tone.clone(), tone.clone(), tone], &[64], 5);
    let short: Vec<_> = (0..16).map(|i| (i * 960, 240, 67, 127)).collect();
    put(&mut song, 0, 0, clip(1, &[(0, 15_360, 55, 127)]));
    put(&mut song, 0, 1, clip(1, &short));
    put(&mut song, 0, 3, clip(1, &[(0, 15_360, 76, 127)]));
    if cells_too {
        cells(&mut song, 0, 2, &[(0, "C-4", 2, "", "")]);
        cells(&mut song, 0, 4, &[(0, "A-4", 3, "", "")]);
    } else {
        put(&mut song, 0, 2, clip(1, &[(0, 15_360, 60, 127)]));
        put(&mut song, 0, 4, clip(2, &[(0, 15_360, 81, 127)]));
    }
    let hard = [("drive", 10.0), ("mix", 1.0)];
    put_chain(&mut song, 0, vec![effect(1, ChainKind::Saturation, &hard)]);
    let echo = [("time_ms", 170.0), ("mix", 0.5), ("feedback", 0.6)];
    put_chain(&mut song, 1, vec![effect(2, ChainKind::Delay, &echo)]);
    let room = [("threshold_db", -30.0), ("ratio", 8.0), ("mode", 1.0)];
    let mut room = effect(3, ChainKind::Compressor, &room);
    room.key = Some(Key {
        track: Some(1),
        ..Key::default()
    });
    put_chain(&mut song, 3, vec![room]);
    let quiet = [("threshold_db", -50.0), ("ratio", 20.0), ("mode", 1.0)];
    put_chain(&mut song, 4, vec![effect(4, ChainKind::Compressor, &quiet)]);
    // (As a document has it: every note with a number of its own.)
    NativeDoc::from_song(song).unwrap().song()
}

fn silent(song: &mut NativeSong, track: usize) {
    let none = Strip {
        volume: 0.0,
        ..Strip::default()
    };
    strip(song, track, none);
}

struct Desk {
    rig: Rig,
    follow: SongFollow,
    reach: SongReach,
    /// All of an update is given between two blocks, as the desktop does it.
    at_once: bool,
}

impl Desk {
    fn new(song: &NativeSong) -> Desk {
        let build = NativeBuild::default();
        let mut rig = Rig::new(song);
        rig.player.control(SongControl::Meters(true));
        rig.player.control(SongControl::Play);
        Desk {
            rig,
            follow: SongFollow::new(song.clone(), build.clone(), RATE),
            reach: SongReach::of(song, &build).unwrap(),
            at_once: false,
        }
    }

    /// Brings the player to the song. A page does it with 16 ms after everything that is built.
    fn update(&mut self, song: &NativeSong) -> Option<TrackMoves> {
        let update = SongUpdate {
            song: song.clone(),
            armed: Vec::new(),
            extra_slots: Vec::new(),
            heard: Vec::new(),
            turned: Vec::new(),
        };
        let mut moves = None;
        for step in self.follow.update(update).unwrap() {
            if let SongStep::Give(SongData::Program(program)) = &step {
                moves = program.moves;
            }
            let waits = step.builds() || matches!(step, SongStep::Fetch);
            match self.follow.take(step).unwrap() {
                StepDone::Data(data) => drop(self.rig.deliver(data)),
                StepDone::Control(control) => self.rig.player.live(control),
            }
            if waits && !self.at_once {
                self.rig.run(6 * BLOCK);
            }
        }
        self.reach.follow(song, &NativeBuild::default()).unwrap();
        assert_eq!(self.reach.engines(), self.follow.engines());
        for (t, track) in song.patterns[0].tracks.iter().enumerate() {
            if let Some(clip) = &track.clip {
                assert!(self.rig.player.has_engine(t as u8, clip.instrument));
            }
        }
        moves
    }
}

/// The largest difference of two sounds from a frame on.
fn apart(a: &Rig, b: &Rig, from: usize) -> f32 {
    let both = a.left.iter().zip(&b.left).skip(from);
    both.fold(0.0, |most, (a, b)| most.max((a - b).abs()))
}

const EDIT_AT: usize = 40_000;
const END: usize = 120_000;

/// Plays both songs, brings the first to `edited` in the middle, and holds them against each
/// other: they are to sound alike from `from` frames after that on.
fn sounds_as(song: &NativeSong, edited: &NativeSong, other: &NativeSong, from: usize, what: &str) {
    let mut bare = Rig::new(other);
    bare.player.control(SongControl::Play);
    bare.run_to(END);
    assert!(rms(&bare.left[EDIT_AT..]) > 0.05, "{what}");
    let edit = EDIT_AT.next_multiple_of(BLOCK);
    let from = if from == 0 { 0 } else { edit + from };
    for at_once in [false, true] {
        let mut desk = Desk::new(song);
        desk.at_once = at_once;
        desk.rig.run_to(EDIT_AT);
        assert!(desk.update(edited).is_some(), "{what}");
        desk.rig.run_to(END);
        let apart = apart(&desk.rig, &bare, from);
        assert!(apart < 1e-3, "{what}, at once {at_once}: {apart}");
    }
}

#[test]
fn a_track_that_goes_takes_nothing_of_the_others_along() {
    for cells in [false, true] {
        // It was not heard: nothing is to change at all.
        let mut song = band(cells);
        silent(&mut song, 0);
        let mut doc = NativeDoc::from_song(song.clone()).unwrap();
        doc.remove_track(0, true).unwrap();
        sounds_as(&song, &doc.song(), &song, 0, "a silent track goes");
        // It was: it is gone at once.
        let loud = band(cells);
        let mut doc = NativeDoc::from_song(loud.clone()).unwrap();
        doc.remove_track(0, true).unwrap();
        sounds_as(&loud, &doc.song(), &song, 480, "a loud track goes");
    }
}

#[test]
fn a_track_that_comes_back_leaves_the_others_as_they_are() {
    for cells in [false, true] {
        let mut whole = band(cells);
        silent(&mut whole, 0);
        let mut doc = NativeDoc::from_song(whole.clone()).unwrap();
        doc.remove_track(0, true).unwrap();
        let without = doc.song();
        doc.undo().unwrap();
        sounds_as(&without, &doc.song(), &whole, 0, "undone");
    }
}

#[test]
fn a_track_that_moves_or_is_doubled_plays_on() {
    for cells in [false, true] {
        let song = band(cells);
        for (from, to) in [(0, 3), (4, 1), (1, 2)] {
            let mut doc = NativeDoc::from_song(song.clone()).unwrap();
            doc.move_track(from, to).unwrap();
            let what = format!("{from} to {to}");
            sounds_as(&song, &doc.song(), &song, 0, &what);
        }
        let mut quiet = song.clone();
        silent(&mut quiet, 1);
        let mut doc = NativeDoc::from_song(quiet.clone()).unwrap();
        doc.duplicate_track(1).unwrap();
        sounds_as(&quiet, &doc.song(), &quiet, 0, "doubled");
    }
}

#[test]
fn how_loud_a_track_is_goes_with_it() {
    let song = band(false);
    let mut desk = Desk::new(&song);
    desk.rig.run_to(7 * RATE as usize);
    let loud = |desk: &Desk| {
        let mut meters = SongMeters::default();
        desk.rig.player.meters().unwrap().read(&mut meters);
        meters.loud
    };
    // (That of the short notes is not known yet.)
    let before = loud(&desk);
    assert!(before[2..5].iter().all(|x| x.is_finite()), "{before:?}");
    let mut doc = NativeDoc::from_song(song).unwrap();
    doc.remove_track(0, true).unwrap();
    desk.update(&doc.song());
    let after = loud(&desk);
    assert!(after[0].is_nan());
    for t in 1..4 {
        assert!((after[t] - before[t + 1]).abs() < 0.5, "{t}: {after:?}");
    }
    assert!(after[4].is_nan());
}

#[test]
fn a_song_without_effects_goes_the_way_it_always_went() {
    let mut song = band(false);
    Arc::make_mut(song.studio.as_mut().unwrap()).chains = Default::default();
    let mut doc = NativeDoc::from_song(song.clone()).unwrap();
    doc.remove_track(0, true).unwrap();
    let mut desk = Desk::new(&song);
    desk.rig.run_to(EDIT_AT);
    assert_eq!(desk.update(&doc.song()), None);
    // But one that got some while it plays.
    let mut desk = Desk::new(&song);
    desk.rig.run_to(EDIT_AT);
    put_chain(&mut song, 1, vec![effect(1, ChainKind::Delay, &[])]);
    let place = Place::Track(1);
    let chain = song.chain(place).cloned();
    assert!(desk.reach.takes_chain(place, chain.as_deref()).is_some());
    for data in desk.follow.chain(place, chain.as_deref()).unwrap() {
        desk.rig.deliver(data);
    }
    let mut doc = NativeDoc::from_song(song).unwrap();
    doc.remove_track(0, true).unwrap();
    assert!(desk.update(&doc.song()).is_some());
}

/// The loudest sample from a frame on.
fn loudest(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |most, x| most.max(x.abs()))
}

#[test]
fn no_track_is_heard_without_its_effects_when_it_comes_or_goes() {
    for (cells, at_once) in [(false, false), (false, true), (true, false), (true, true)] {
        // Track 5 alone is heard, with a note at any time, and far down by its effects: gates
        // that nothing opens. (Two of them: one step each.)
        let mut song = band(cells);
        (0..4).for_each(|t| silent(&mut song, t));
        if cells {
            let track = &mut Arc::make_mut(&mut song.patterns[0]).tracks[4];
            track.entries.clear();
            let rows: Vec<_> = (0..64).map(|row| (row, "A-4", 3, "", "")).collect();
            clip_song::cells(&mut song, 0, 4, &rows);
        } else {
            let short: Vec<_> = (0..256).map(|i| (i * 60, 50, 81, 127)).collect();
            put(&mut song, 0, 4, clip(2, &short));
        }
        let quiet = [("threshold_db", 0.0), ("range_db", 20.0)];
        let quiet = |id| effect(id, ChainKind::Gate, &quiet);
        put_chain(&mut song, 4, vec![quiet(4), quiet(5)]);
        let mut doc = NativeDoc::from_song(song).unwrap();
        let whole = doc.song();
        doc.remove_track(4, true).unwrap();
        let without = doc.song();
        doc.undo().unwrap();
        doc.move_track(4, 0).unwrap();
        doc.duplicate_track(0).unwrap();
        let doubled = doc.song();
        let mut desk = Desk::new(&whole);
        desk.at_once = at_once;
        desk.rig.run_to(EDIT_AT);
        // (Without them it would be at 0.5. A gate takes a moment to shut.)
        let (first, later) = (
            loudest(&desk.rig.left),
            loudest(&desk.rig.left[EDIT_AT / 2..]),
        );
        assert!(later > 0.0 && first < 0.1, "{first}, then {later}");
        let edits = [
            (&without, later),
            (&whole, first),
            (&doubled, 2.0 * first),
            (&without, 2.0 * later),
        ];
        for (i, (song, level)) in edits.into_iter().enumerate() {
            let from = desk.rig.left.len();
            desk.update(song);
            desk.rig.run(RATE as usize / 2);
            let most = loudest(&desk.rig.left[from..]);
            let what = format!("cells {cells}, at once {at_once}, edit {i}: {most}, not {level}");
            assert!(most < level * 1.01, "{what}");
            let last = loudest(&desk.rig.left[from + 4_800..]);
            assert_eq!(last > 0.0, i == 1 || i == 2, "{what}, then {last}");
        }
    }
}

#[test]
fn an_engine_stays_with_the_track_whose_effects_it_plays_through() {
    // Track 2 holds a note on instrument 3, 12 dB down; the others are silent.
    let mut song = band(false);
    Arc::make_mut(song.studio.as_mut().unwrap()).chains = Default::default();
    for t in 0..5 {
        Arc::make_mut(&mut song.patterns[0]).tracks[t].clip = None;
    }
    cells(&mut song, 0, 1, &[(0, "A-4", 3, "", "")]);
    let quiet = [("threshold_db", 0.0), ("range_db", 20.0)];
    put_chain(&mut song, 1, vec![effect(1, ChainKind::Gate, &quiet)]);
    silent(&mut song, 0);
    silent(&mut song, 2);
    let doc = |song: &NativeSong| NativeDoc::from_song(song.clone()).unwrap();
    let song = doc(&song).song();
    // Another track plays the instrument as well, before it or behind it; its own cell is gone;
    // and then the track, with another one on the instrument or without.
    let with = |song: &NativeSong, track: usize| {
        let mut song = song.clone();
        cells(&mut song, 0, track, &[(32, "A-5", 3, "", "")]);
        song
    };
    let mut no_cell = song.clone();
    let track = &mut Arc::make_mut(&mut no_cell.patterns[0]).tracks[1];
    track.entries.clear();
    let gone = |song: &NativeSong| {
        let mut doc = doc(song);
        doc.remove_track(1, true).unwrap();
        doc.song()
    };
    let ways = [
        vec![with(&song, 0), gone(&with(&song, 0))],
        vec![with(&song, 2), gone(&with(&song, 2))],
        vec![no_cell.clone(), with(&no_cell, 0), gone(&with(&no_cell, 0))],
        vec![gone(&song), song.clone()],
    ];
    for (i, way) in ways.iter().enumerate() {
        let mut desk = Desk::new(&song);
        desk.rig.run_to(EDIT_AT);
        let level = loudest(&desk.rig.left[EDIT_AT / 2..]);
        assert!(level > 0.1 && level < 0.15, "{level}");
        for (n, song) in way.iter().enumerate() {
            let from = desk.rig.left.len();
            desk.update(song);
            desk.rig.run(4_800);
            let most = loudest(&desk.rig.left[from..]);
            assert!(
                most < level * 1.01,
                "way {i}, edit {n}: {most}, not {level}"
            );
        }
    }
}
