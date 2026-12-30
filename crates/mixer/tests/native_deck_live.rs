//! What is delivered to a native song while it plays: engines put in and exchanged, another
//! program, drum kits in clips and in cells, and a song with more instruments than there may
//! be engines.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use std::sync::Arc;

use clip_song::*;
use common::{largest_step, Patch};
use cubed_dsp::live::{node_key, ParamEdit};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{
    CellEngine, LiveControl, NativeBuild, SongData, SongNeeds, SongPlay, SongPlayer, SongProgram,
};
use cubed_mixer::{SongControl, SongLoop};
use cubed_tracker::native::{NativePattern, NativeProgram, NativeSong, Strip};
use serde_json::json;

fn sine(waveform: u32, gain: f32) -> String {
    let mut patch = Patch::new("sine");
    let (osc, env) = (patch.osc.clone(), patch.env.clone());
    patch.set(&osc, json!({"waveform": waveform}));
    patch.set(&env, json!({"release": 0.05}));
    let mut patch = patch.json();
    patch["playing"] = json!({"dynamics": 1.0, "gain": gain});
    patch.to_string()
}

fn play(rig: &mut Rig) {
    rig.player.control(SongControl::Play);
}

fn needs(song: &NativeSong) -> SongNeeds {
    let program = NativeProgram::build(song).unwrap();
    SongNeeds::of(song, &program, &NativeBuild::default())
}

/// Builds and delivers what an edit made necessary; gives back what was replaced.
fn bring(rig: &mut Rig, before: &NativeSong, after: &NativeSong) -> Vec<SongData> {
    let news = needs(after).news(&needs(before));
    let build = NativeBuild::default();
    let mut data = Vec::new();
    data.extend(news.paths.map(|paths| SongData::Paths(Box::new(paths))));
    for (slot, track) in &news.cells {
        let engine = CellEngine::build(slot, *track, RATE, &build).unwrap();
        data.push(SongData::Cells(engine));
    }
    for need in &news.engines {
        data.push(SongData::Engine(need.build(RATE, build.seed).unwrap()));
    }
    if news.sends {
        let sends = cubed_mixer::songs::SongSends::of_the_bank(RATE).unwrap();
        data.push(SongData::Sends(Box::new(sends)));
    }
    data.into_iter().map(|data| rig.deliver(data)).collect()
}

fn program(song: &NativeSong, keep: bool) -> SongData {
    SongData::Program(Box::new(SongProgram {
        program: NativeProgram::build(song).unwrap(),
        play: SongPlay::of_song(song),
        keep,
        moves: None,
    }))
}

fn row_level(rig: &Rig, row: usize) -> f32 {
    rms(&rig.left[row * ROW + 500..(row + 1) * ROW - 500])
}

// ----- engines --------------------------------------------------------------

#[test]
fn an_instrument_that_comes_later_starts_what_is_under_way() {
    let mut empty = song(&[sine(0, 1.0)], &[8, 8], 1);
    // The note is in the clip before there is an engine for it.
    let mut with = empty.clone();
    put(&mut with, 0, 0, clip(1, &[(0, 1_440, 69, 100)]));
    cells(&mut empty, 0, 0, &[]);
    let mut rig = Rig::new(&empty);
    assert!(!rig.player.has_engine(0, 1));
    play(&mut rig);
    rig.run(ROW);
    rig.deliver(program(&with, false));
    rig.run(ROW);
    assert_eq!(rms(&rig.left), 0.0);
    let old = bring(&mut rig, &empty, &with);
    assert!(old.iter().all(|d| matches!(d, SongData::Nothing)));
    assert!(rig.player.has_engine(0, 1));
    rig.run(14 * ROW);
    assert!(row_level(&rig, 2) > 0.1 && row_level(&rig, 5) > 0.1);
    assert!(row_level(&rig, 7) < 1e-4);
}

#[test]
fn an_instrument_that_is_exchanged_goes_on_without_a_click() {
    // Another volume: the notes that sound go on, on their voices.
    let mut quiet = song(&[sine(0, 1.0)], &[16], 1);
    put(&mut quiet, 0, 0, clip(1, &[(0, 3_840, 69, 100)]));
    let mut loud = quiet.clone();
    loud.slots[0].volume = Some(serde_json::Number::from(2));
    let mut rig = Rig::new(&quiet);
    play(&mut rig);
    rig.run(2 * ROW);
    let old = bring(&mut rig, &quiet, &loud);
    assert!(matches!(old[..], [SongData::Engine(_)]));
    rig.run(2 * ROW);
    assert!((row_level(&rig, 3) / row_level(&rig, 1) - 2.0).abs() < 0.01);
    let top = largest_step(&rig.left[3 * ROW..]);
    assert!(largest_step(&rig.left[ROW..]) < 1.05 * top);
    assert_eq!(rig.onsets().len(), 1);

    // Another patch: the old one fades, the new one starts, and the old one is fetched later.
    let mut other = quiet.clone();
    let id = other.patches[0].0.clone();
    other.patches[0] = (id, Arc::from(sine(3, 1.0)));
    let mut rig = Rig::new(&quiet);
    play(&mut rig);
    rig.run(2 * ROW);
    let old = bring(&mut rig, &quiet, &other);
    assert!(matches!(old[..], [SongData::Nothing]));
    rig.run(2 * ROW);
    let mut alone = Rig::new(&other);
    play(&mut alone);
    alone.run(4 * ROW);
    let apart = db(row_level(&rig, 3), row_level(&alone, 3));
    assert!(apart.abs() < 0.1, "{apart} dB");
    assert!(matches!(
        rig.deliver(SongData::Nothing),
        SongData::Engine(_)
    ));
    assert!(matches!(rig.deliver(SongData::Nothing), SongData::Nothing));
}

#[test]
fn an_instrument_of_many_tracks_is_exchanged_in_one_block_without_a_click() {
    // (Each on a key of its own, so that they do not add up to one large sine.)
    let mut before = song(&[sine(0, 0.1)], &[16], 12);
    for track in 0..12 {
        let key = 57 + track as u8;
        put(&mut before, 0, track, clip(1, &[(0, 3_840, key, 100)]));
    }
    let mut after = before.clone();
    let id = after.patches[0].0.clone();
    after.patches[0] = (id, Arc::from(sine(0, 0.05)));
    let mut rig = Rig::new(&before);
    play(&mut rig);
    rig.run(2 * ROW);
    let at = rig.left.len();
    let old = bring(&mut rig, &before, &after);
    assert!(old.iter().all(|old| matches!(old, SongData::Nothing)));
    rig.run(ROW);
    let usual = largest_step(&rig.left[ROW..at]);
    let step = largest_step(&rig.left[at - 1..]);
    assert!(step < 1.5 * usual, "{step}, and {usual} before");
    // All of them come back.
    let mut back = 0;
    while matches!(rig.deliver(SongData::Nothing), SongData::Engine(_)) {
        back += 1;
    }
    assert_eq!(back, 12);
}

#[test]
fn an_engine_for_cells_is_exchanged_and_a_track_gets_its_own() {
    let mut before = song(&[sine(0, 1.0)], &[16], 2);
    let list: Vec<_> = (0..16).map(|row| (row, "A-4", 1, "", "")).collect();
    cells(&mut before, 0, 0, &list);
    cells(&mut before, 0, 1, &list);
    let mut after = before.clone();
    let pan = Strip {
        pan: 1.0,
        ..Strip::default()
    };
    strip(&mut after, 0, pan);
    let mut rig = Rig::new(&before);
    play(&mut rig);
    rig.run(2 * ROW + 1_000);
    let old = bring(&mut rig, &before, &after);
    assert!(matches!(old[..], [SongData::Paths(_), SongData::Nothing]));
    rig.player.live(LiveControl::Strip {
        track: 0,
        strip: pan,
    });
    let solo = |channel, on| SongControl::Solo { channel, on };
    rig.player.control(solo(0, true));
    rig.run(4 * ROW);
    // On the right, a little louder there, and the other track in the middle.
    let side = |x: &[f32]| rms(&x[5 * ROW..6 * ROW]);
    assert!(side(&rig.left) < 1e-5);
    let one = side(&rig.right);
    rig.player.control(solo(0, false));
    rig.player.control(solo(1, true));
    rig.run(4 * ROW);
    let middle = rms(&rig.left[9 * ROW..10 * ROW]);
    assert!((one / middle - 2f32.sqrt()).abs() < 0.01, "{one}, {middle}");
    rig.player.control(solo(1, false));
    // The slot's engine is exchanged for one of another patch: the next note is the new one's.
    let mut other = after.clone();
    let id = other.patches[0].0.clone();
    other.patches[0] = (id, Arc::from(sine(3, 0.5)));
    let from = rig.left.len();
    bring(&mut rig, &after, &other);
    rig.run(4 * ROW);
    let mut alone = Rig::new(&other);
    play(&mut alone);
    alone.run(4 * ROW);
    let apart = db(
        rms(&rig.left[from + 2 * ROW..from + 3 * ROW]),
        rms(&alone.left[2 * ROW..3 * ROW]),
    );
    assert!(apart.abs() < 0.2, "{apart} dB");
}

// ----- another program ------------------------------------------------------

fn three() -> NativeSong {
    let mut song = song(&[sine(0, 1.0), sine(0, 0.5)], &[4, 4, 4], 2);
    // From the first pattern into the second.
    put(&mut song, 0, 0, clip(1, &[(480, 960, 69, 100)]));
    put(
        &mut song,
        1,
        1,
        clip(2, &[(0, 240, 76, 100), (720, 200, 76, 100)]),
    );
    cells(&mut song, 2, 0, &[(1, "C-5", 1, "", "")]);
    song
}

/// Adds a pattern in front.
fn with_a_new_one(song: &NativeSong, tracks: usize) -> NativeSong {
    let mut song = song.clone();
    let mut new = NativePattern::new("new", "New", 8, tracks);
    new.tracks[tracks - 1].clip = Some(Arc::new(clip(1, &[(0, 240, 60, 100)])));
    song.patterns.insert(0, Arc::new(new));
    song.sequence.insert(0, "new".into());
    song
}

#[test]
fn a_pattern_put_in_before_the_playhead_is_not_heard_until_it_is_reached() {
    let song = three();
    let render = |swap: Option<(NativeSong, bool)>| {
        let mut rig = Rig::new(&song);
        play(&mut rig);
        // In the second pattern, with the first's note still sounding.
        rig.run(4 * ROW + 2_000);
        if let Some((to, keep)) = swap {
            let old = rig.deliver(program(&to, keep));
            assert!(matches!(old, SongData::Program(_)));
            bring(&mut rig, &song, &to);
            assert_eq!(rig.player.status().order, 2);
            rig.run(BLOCK);
            assert_eq!(rig.player.status().pattern, 2);
        }
        rig.run_to(12 * ROW - BLOCK);
        rig
    };
    let plain = render(None);
    for keep in [false, true] {
        let swapped = render(Some((with_a_new_one(&song, 2), keep)));
        assert_eq!(swapped.left, plain.left, "keep {keep}");
    }
    // With `keep`, blocks of the old patterns in the new table are left aside.
    let mut other = with_a_new_one(&song, 2);
    put(&mut other, 2, 1, clip(2, &[]));
    assert_eq!(render(Some((other, true))).left, plain.left);
}

#[test]
fn a_pattern_that_is_taken_out_lets_its_notes_go() {
    let song = three();
    let mut rig = Rig::new(&song);
    play(&mut rig);
    rig.run(3 * ROW);
    // The first, in the middle of its note.
    let mut without = song.clone();
    without.patterns.remove(0);
    without.sequence.remove(0);
    rig.deliver(program(&without, true));
    rig.run(9 * ROW);
    assert!(rms(&rig.left[3 * ROW + 4_000..4 * ROW]) < 1e-4);
    // What was the second pattern is the first now, where the playhead is: it goes on in it.
    let status = rig.player.status();
    assert!(status.playing);
    assert!(rig.left.iter().all(|x| x.is_finite()));
}

#[test]
fn a_track_that_is_added_plays_and_one_that_is_gone_is_silent() {
    let song = three();
    let mut rig = Rig::new(&song);
    rig.player
        .control(SongControl::Loop(SongLoop::Pattern { order: 0 }));
    play(&mut rig);
    rig.run(2_000);
    let more = with_a_new_one(&song, 5);
    rig.deliver(program(&more, false));
    bring(&mut rig, &song, &more);
    assert_eq!(rig.player.channels(), 5);
    // (The pattern that was looped still is.)
    rig.run(8 * ROW);
    assert_eq!(rig.player.status().order, 1);
    rig.player.control(SongControl::Loop(SongLoop::None));
    let from = rig.left.len();
    rig.player.control(SongControl::Seek { order: 0, row: 0 });
    rig.run(ROW);
    assert!(rms(&rig.left[from + 2_000..]) > 0.05);
    let mut levels = [0.0; 5];
    rig.player.levels(&mut levels);
    assert!(levels[4] > 0.05, "{levels:?}");
    rig.deliver(program(&song, false));
    assert_eq!(rig.player.channels(), 2);
    rig.run(4 * ROW);
}

#[test]
fn a_program_can_be_exchanged_at_any_moment() {
    let song = three();
    let others = [
        with_a_new_one(&song, 3),
        song.clone(),
        {
            let mut song = song.clone();
            song.sequence.truncate(1);
            song
        },
        {
            let mut song = song.clone();
            song.sequence.reverse();
            song.bpm = 180.into();
            Arc::make_mut(&mut song.patterns[1]).rows = 1;
            song
        },
    ];
    let mut rig = Rig::new(&song);
    play(&mut rig);
    for i in 0..400 {
        rig.run(BLOCK * (1 + i * 7 % 40));
        rig.deliver(program(&others[i % 4], i % 3 == 0));
        match i % 50 {
            20 => rig.player.control(SongControl::Stop),
            25 => play(&mut rig),
            40 => rig.player.control(SongControl::Seek { order: 1, row: 2 }),
            _ => {}
        }
    }
    assert!(rig.left.iter().all(|x| x.abs() < 4.0));
    rig.player.control(SongControl::Stop);
    let from = rig.left.len();
    rig.run(ROW);
    assert!(rms(&rig.left[from + 4_000..]) < 1e-5);
}

// ----- drum kits ------------------------------------------------------------

const NAMES: [(&str, u8); 5] = [
    ("C-2", 36),
    ("D-2", 38),
    ("F#2", 42),
    ("A#2", 46),
    ("C#3", 49),
];

fn kit() -> String {
    let bank = MidiBank::general_midi();
    bank.kit_patch(&bank.kits()[0])
}

#[test]
fn cells_and_clips_play_the_same_drums() {
    let blank = song(&[kit()], &[16], 1);
    let (mut by_cells, mut by_clip) = (blank.clone(), blank);
    let mut list = Vec::new();
    let mut played = Vec::new();
    for (i, (name, key)) in NAMES.into_iter().enumerate() {
        played.push((3 * i as u32, name, 1, "80", ""));
        list.push((3 * i as u16 * 240, 60, key, 64));
    }
    cells(&mut by_cells, 0, 0, &played);
    put(&mut by_clip, 0, 0, clip(1, &list));
    let render = |song: &NativeSong| {
        let mut rig = Rig::with(song, false, &NativeBuild::default());
        assert_eq!(rig.player.deck_load().0, 5);
        play(&mut rig);
        rig.run(16 * ROW);
        rig
    };
    let (a, b) = (render(&by_cells), render(&by_clip));
    for drum in 0..5 {
        let part = 3 * drum * ROW..(3 * drum + 3) * ROW;
        let (a, b) = (rms(&a.left[part.clone()]), rms(&b.left[part]));
        assert!(a > 1e-3, "drum {drum} is silent");
        assert!(db(a, b).abs() < 0.1, "drum {drum}: {} dB", db(a, b));
    }
    // `Cxx` is a level on top of the strike.
    let mut half = by_cells.clone();
    let track = &mut Arc::make_mut(&mut half.patterns[0]).tracks[0];
    track.entries[1].macro_ = Some("C20".into());
    let half = render(&half);
    let part = 3 * ROW..6 * ROW;
    let apart = db(rms(&half.left[part.clone()]), rms(&a.left[part]));
    assert!((apart + 6.02).abs() < 0.1, "{apart}");
}

#[test]
fn a_closed_hat_cuts_an_open_one_and_a_seek_strikes_no_drum() {
    let mut song = song(&[kit()], &[8], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 1_900, 46, 120)]));
    let open = |song: &NativeSong, row: u16| {
        let mut rig = Rig::with(song, false, &NativeBuild::default());
        rig.player.control(SongControl::Seek { order: 0, row });
        play(&mut rig);
        rig.run(4 * ROW);
        rig
    };
    let rings = open(&song, 0);
    put(
        &mut song,
        0,
        0,
        clip(1, &[(0, 1_900, 46, 120), (120, 60, 42, 1)]),
    );
    let cut = open(&song, 0);
    let after = ROW * 3 / 4..ROW * 3 / 2;
    let (rings, cut) = (rms(&rings.left[after.clone()]), rms(&cut.left[after]));
    assert!(cut < 0.1 * rings, "{cut}, {rings}");
    assert_eq!(rms(&open(&song, 2).left), 0.0);
}

#[test]
fn a_drum_can_be_previewed_over_a_stopped_song() {
    let mut song = song(&[kit()], &[8], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 100, 38, 120)]));
    let mut rig = Rig::new(&song);
    let preview = |note| SongControl::PreviewOn {
        instrument: 1,
        note,
        velocity: 1.0,
        duration: 0,
    };
    rig.run(BLOCK);
    rig.player.control(preview(38));
    rig.run(4_000);
    assert!(rms(&rig.left) > 1e-3 && rig.player.status().preview);
    rig.player.control(SongControl::PreviewOff);
}

/// The patch around a kit is one more, for programs that know no kits. Its nodes have the names of
/// the snare's, and it is what an edit of the instrument changes in the document.
#[test]
fn the_patch_around_a_kit_is_turned_and_its_drums_stay() {
    let patch = kit();
    let mut song = song(std::slice::from_ref(&patch), &[8], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 400, 38, 120)]));
    cells(&mut song, 0, 0, &[(4, "D-2", 1, "80", "")]);
    let render = |turned: bool| {
        let mut rig = Rig::with(&song, false, &NativeBuild::default());
        let around = PatchDoc::from_json(&patch).unwrap();
        for node in around.nodes().into_iter().filter(|_| turned) {
            for param in 0..4 {
                let edit = ParamEdit {
                    node: node_key(&node.id).unwrap(),
                    param,
                    value: 0.9,
                };
                let instrument = 1;
                rig.player
                    .control(SongControl::SetPatchParam { instrument, edit });
            }
        }
        play(&mut rig);
        rig.run(8 * ROW);
        rig.left
    };
    let (as_it_is, turned) = (render(false), render(true));
    assert!(rms(&as_it_is) > 1e-3);
    assert!(as_it_is == turned, "the snare is not the document's");
}

// ----- too many -------------------------------------------------------------

#[test]
fn a_song_with_too_many_instruments_plays_and_says_who_is_left_out() {
    let patches = [sine(0, 1.0), sine(0, 0.5), sine(0, 0.25)];
    let mut song = song(&patches, &[8], 3);
    for track in 0..3 {
        let pitch = 60 + 5 * track as u8;
        put(
            &mut song,
            0,
            track,
            clip(track as u8 + 1, &[(0, 960, pitch, 100)]),
        );
    }
    let build = |engine_limit| NativeBuild {
        engine_limit,
        ..NativeBuild::default()
    };
    let all = Rig::with(&song, true, &build(3));
    assert!(all.player.left_out().is_empty() && all.player.warnings().is_empty());
    let mut rig = Rig::with(&song, true, &build(2));
    assert_eq!(rig.player.left_out(), [(2, 3)]);
    assert_eq!(
        rig.player.warnings(),
        ["track 3: too many instruments, number 03 is not played"]
    );
    play(&mut rig);
    rig.run(2 * ROW);
    assert!(rms(&rig.left) > 0.05);
    let mut levels = [0.0; 3];
    rig.player.levels(&mut levels);
    assert!(levels[0] > 0.01 && levels[1] > 0.01 && levels[2] == 0.0);
}

#[test]
fn no_more_notes_sound_than_may_and_the_lowest_stays() {
    let mut song = song(&[sine(0, 0.1)], &[8], 1);
    let list: Vec<_> = (0..20)
        .map(|i| (i * 40, 1_900, 40 + i as u8, 100))
        .collect();
    put(&mut song, 0, 0, clip(1, &list));
    let build = NativeBuild {
        note_limit: 6,
        ..NativeBuild::default()
    };
    let mut rig = Rig::with(&song, true, &build);
    play(&mut rig);
    for _ in 0..5 * ROW / BLOCK {
        rig.run(BLOCK);
        assert!(rig.player.deck_load().1 <= 6);
    }
    assert_eq!(rig.player.deck_load().1, 6);
}

#[test]
fn an_edit_asks_only_for_what_is_new() {
    let mut song = song(&[sine(0, 1.0), kit()], &[8], 2);
    put(&mut song, 0, 0, clip(1, &[(0, 960, 60, 100)]));
    put(
        &mut song,
        0,
        1,
        clip(2, &[(0, 960, 38, 100), (0, 9, 42, 1)]),
    );
    let before = needs(&song);
    assert_eq!(before.engines.len(), 2);
    assert_eq!(before.count(), 3);
    let mut edited = song.clone();
    put(&mut edited, 0, 0, clip(1, &[(0, 960, 72, 100)]));
    put(&mut edited, 0, 1, clip(2, &[(0, 960, 42, 100)]));
    assert!(needs(&edited).news(&before).is_empty());
    // Another drum.
    put(&mut edited, 0, 1, clip(2, &[(0, 960, 46, 100)]));
    let news = needs(&edited).news(&before);
    assert_eq!((news.engines.len(), news.engines[0].slot), (1, 2));
    // Another instrument, and a send.
    put(&mut edited, 0, 1, clip(1, &[(0, 960, 46, 100)]));
    let reverb = Strip {
        reverb: 0.5,
        ..Strip::default()
    };
    strip(&mut edited, 0, reverb);
    let news = needs(&edited).news(&before);
    assert_eq!((news.engines[0].track, news.engines[0].slot), (1, 1));
    assert!(news.sends && news.cells.is_empty());
    // What was there is kept in mind.
    let mut now = needs(&edited);
    now.keep(&before, &edited);
    assert!(needs(&song).news(&now).is_empty());
}

/// A track that is muted takes the place of one that is not: what sounds at its old place, clips
/// and cells, is not heard there. Its next notes would be, and a held note of a clip is.
#[test]
fn what_sounds_on_a_muted_track_can_be_ended() {
    let mut patch = Patch::new("long");
    let env = patch.env.clone();
    patch.set(&env, json!({"release": 3.0}));
    let hush = LiveControl::Hush { tracks: 1 };
    let mute = |on| SongControl::Mute { channel: 0, on };
    let after = |whole: &NativeSong, hushed: bool| {
        let mut rig = Rig::new(whole);
        play(&mut rig);
        rig.run(4 * ROW);
        rig.player.control(mute(true));
        rig.run(4 * ROW);
        if hushed {
            rig.player.live(hush);
        }
        rig.player.control(mute(false));
        rig.run(8 * ROW);
        (row_level(&rig, 8), row_level(&rig, 13))
    };
    let empty = song(&[patch.json().to_string()], &[64], 1);
    // A note to row 4 that rings, or one to row 40; and another at row 12.
    let mut whole = [empty.clone(), empty.clone(), empty];
    let next = (2_880, 480, 60, 127);
    put(&mut whole[0], 0, 0, clip(1, &[(0, 480, 60, 127), next]));
    put(&mut whole[1], 0, 0, clip(1, &[(0, 9_600, 60, 127), next]));
    let notes = [(0, "C-5", 1, "", ""), (12, "C-5", 1, "", "")];
    cells(&mut whole[2], 0, 0, &notes);
    for (whole, held) in whole.iter().zip([false, true, false]) {
        let (rings, plays) = after(whole, false);
        assert!(rings > 1e-3 && plays > 1e-2, "{rings} {plays}");
        let (rang, played) = after(whole, true);
        assert_eq!(rang, if held { rings } else { 0.0 });
        assert!(played > 1e-2, "the next note is heard: {played}");
    }
}
