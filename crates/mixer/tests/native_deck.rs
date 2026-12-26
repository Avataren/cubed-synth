//! The clips and lanes of a native song as they sound: where a note starts and ends, what a
//! seek and a loop do to it, what lanes move and how fast, what an edit does to a note that
//! sounds, and keys by hand. (Cells and strips by themselves: `native_strips.rs`.)

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use std::sync::Arc;

use clip_song::*;
use common::{frequency, largest_step, Patch};
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{
    ClipPlay, LaneNodes, LanesPlay, LiveControl, NativeBuild, SongData, SongPlayer,
};
use cubed_mixer::{SongControl, SongLoop};
use cubed_tracker::native::{clip::Lanes, NativeSong, Output, Strip};
use serde_json::{json, Value};

fn playing(patch: Value, playing: Value) -> String {
    let mut patch = patch;
    patch["playing"] = playing;
    patch.to_string()
}

/// Its envelope is what is heard: 1 while a note is held, at a level of 1.
fn steady() -> String {
    playing(Patch::steady("steady"), json!({"dynamics": 1.0}))
}

/// A sine that takes 50 ms to die away.
fn sine() -> String {
    let mut patch = Patch::new("sine");
    let env = patch.env.clone();
    patch.set(&env, json!({"release": 0.05}));
    playing(patch.json(), json!({"dynamics": 1.0}))
}

fn play(rig: &mut Rig) {
    rig.player.control(SongControl::Play);
}

fn seek(rig: &mut Rig, order: u16, row: u16) {
    rig.player.control(SongControl::Seek { order, row });
}

/// How long the sound that starts at `from` lasts above a hundredth of full scale.
fn length(sound: &[f32], from: usize) -> usize {
    let sound = &sound[from..];
    let loud = sound.iter().position(|x| x.abs() >= 0.01);
    let loud = loud.expect("no sound");
    let end = sound[loud..].iter().position(|x| x.abs() < 0.01);
    end.map_or(sound.len(), |end| loud + end)
}

// ----- when -----------------------------------------------------------------

#[test]
fn a_note_on_a_row_starts_on_the_frame_a_cell_of_it_does() {
    // Tempos that put no row on a whole frame.
    for (bpm, effects) in [
        (125, vec![]),
        (133, vec![(2, "", 0, "", "F07"), (5, "", 0, "", "F61")]),
        (97, vec![(3, "", 0, "", "EE2")]),
    ] {
        let rows = [0u32, 1, 3, 4, 6, 9, 13];
        let mut by_cells = song(&[steady()], &[16], 2);
        by_cells.bpm = bpm.into();
        let mut by_clip = by_cells.clone();
        for song in [&mut by_cells, &mut by_clip] {
            cells(song, 0, 1, &effects);
        }
        let mut list = Vec::new();
        let mut played: Vec<(u32, &str, u8, &str, &str)> = Vec::new();
        for row in rows {
            played.push((row, "C-4", 1, "", ""));
            list.push((row as u16 * 240, 60, 60, 127));
        }
        // (The cells' notes have to end before the next.)
        cells(&mut by_cells, 0, 0, &played);
        put(&mut by_clip, 0, 0, clip(1, &list));
        let starts = |song: &NativeSong, row: u32| {
            let mut rig = Rig::new(song);
            seek(&mut rig, 0, row as u16);
            play(&mut rig);
            rig.run(2_000);
            rig.onsets()[0]
        };
        for row in rows {
            assert_eq!(starts(&by_cells, row), starts(&by_clip, row), "row {row}");
        }
        // And through the whole song: where the sequencer says the rows are.
        let mut rig = Rig::new(&by_clip);
        play(&mut rig);
        let mut expected = Vec::new();
        let mut row = None;
        while rig.left.len() < 16 * ROW {
            rig.run(BLOCK);
            for span in rig.player.row_spans().iter() {
                if !span.held && row.is_none_or(|row| span.clock > row) {
                    row = Some(span.clock);
                    if rows.contains(&(span.row as u32)) {
                        expected.push(span.frame_of(0.0, RATE as f64) as usize);
                    }
                }
            }
        }
        let first = rig.onsets()[0] - expected[0];
        let heard: Vec<_> = rig.onsets().iter().map(|x| x - first).collect();
        assert!(heard.len() >= 5);
        assert_eq!(heard, expected[..heard.len()], "{bpm}");
    }
}

#[test]
fn a_note_starts_and_ends_on_its_ticks() {
    let list = [
        (37, 100, 60, 127),
        (300, 333, 62, 127),
        (1000, 201, 64, 127),
    ];
    let mut song = song(&[steady()], &[16], 1);
    put(&mut song, 0, 0, clip(1, &list));
    let mut rig = Rig::new(&song);
    play(&mut rig);
    rig.run(8 * ROW);
    let onsets = rig.onsets();
    let first = onsets[0] - 37 * ROW / 240;
    assert!(first <= 1, "{first}");
    let whole = length(&rig.left, onsets[0]) as i64 - (100 * ROW / 240) as i64;
    for ((tick, len, ..), at) in list.into_iter().zip(&onsets) {
        assert_eq!(*at, tick as usize * ROW / 240 + first);
        let heard = length(&rig.left, *at) as i64;
        // (Its release is as long each time.)
        assert_eq!(heard - (len as usize * ROW / 240) as i64, whole);
    }
    assert!((0..2_000).contains(&whole), "{whole}");
}

#[test]
fn a_note_rings_over_the_end_of_its_pattern_by_the_songs_own_clock() {
    let heard = |second: &[(u32, &str, u8, &str, &str)]| {
        let mut song = song(&[steady()], &[4, 8, 8], 2);
        // From the third row, eight rows long.
        put(&mut song, 0, 0, clip(1, &[(480, 8 * 240, 60, 127)]));
        cells(&mut song, 1, 1, second);
        let mut rig = Rig::with(&song, false, &NativeBuild::default());
        play(&mut rig);
        rig.run(20 * ROW);
        let onsets = rig.onsets();
        assert_eq!(onsets.len(), 1, "{onsets:?}");
        length(&rig.left, onsets[0]) as i64 - 8 * ROW as i64
    };
    let release = heard(&[]);
    assert!((0..2_000).contains(&release), "{release}");
    // The clock of the clips goes on by a row a row, wherever they are.
    assert_eq!(heard(&[(1, "", 0, "", "D00")]), release);
    // A row that is held adds time and no ticks: two rows of it.
    assert_eq!(heard(&[(1, "", 0, "", "EE2")]), release + 2 * ROW as i64);
    // Twice the speed from its fourth row on: four rows of 60 ms for as many of 120.
    assert_eq!(
        heard(&[(2, "", 0, "", "F03")]),
        release - 4 * (ROW / 2) as i64
    );
}

#[test]
fn a_loop_lets_go_and_starts_what_covers_its_first_row_alike_each_time() {
    let mut song = song(&[steady()], &[8, 8], 1);
    // Under way at the loop's first row, and over its end.
    let list = [(240, 700, 60, 127), (1100, 800, 67, 100)];
    put(&mut song, 0, 0, clip(1, &list));
    let mut rig = Rig::new(&song);
    rig.player.control(SongControl::Loop(SongLoop::Range {
        order: 0,
        row0: 2,
        row1: 5,
    }));
    seek(&mut rig, 0, 2);
    play(&mut rig);
    rig.run(12 * ROW);
    let round = |n: usize| &rig.left[n * 4 * ROW + 480..(n + 1) * 4 * ROW - 480];
    let largest = |a: &[f32], b: &[f32]| {
        let apart = a.iter().zip(b).map(|(a, b)| (a - b).abs());
        apart.fold(0.0, f32::max)
    };
    assert!(rms(round(0)) > 0.1);
    assert!(largest(round(0), round(1)) < 0.02);
    assert_eq!(round(1), round(2));
    // The first of the notes is let go where it ends: tick 940 is 3.9 rows in.
    let end = (940 - 480) * ROW / 240;
    assert!(rig.left[end - 10] > 0.5 && rig.left[end + 1_500] < 0.01);
}

#[test]
fn a_seek_into_a_long_note_starts_it_with_the_rest_of_its_length() {
    let mut song = song(&[steady()], &[4, 4, 4], 1);
    // Ends at the third row of the last pattern.
    put(&mut song, 0, 0, clip(1, &[(120, 10 * 240 - 120, 60, 127)]));
    for (order, row) in [(0, 1), (1, 0), (1, 3), (2, 1)] {
        for playing in [false, true] {
            let mut rig = Rig::with(&song, false, &NativeBuild::default());
            if playing {
                play(&mut rig);
                rig.run(700);
            }
            let from = rig.left.len();
            seek(&mut rig, order, row);
            play(&mut rig);
            rig.run(14 * ROW);
            let left = (10 - order as usize * 4 - row as usize) * ROW;
            let sound = &rig.left[from + 1_000..];
            let heard = length(sound, 0) + 1_000;
            assert!(
                heard.abs_diff(left) < 1_500,
                "{order}.{row}: {heard}, not {left}"
            );
        }
    }
    // While the pattern is looped, there is nothing before it.
    let mut rig = Rig::new(&song);
    rig.player
        .control(SongControl::Loop(SongLoop::Pattern { order: 1 }));
    seek(&mut rig, 1, 1);
    play(&mut rig);
    rig.run(4 * ROW);
    assert!(rig.onsets().is_empty());
}

/// Songs of chance, played through, and played from every row on: the same notes sound, whatever
/// came before the row and whichever pattern it was in.
#[test]
fn a_seek_to_any_row_sounds_as_the_song_played_up_to_it_does() {
    let mut dice = 0x2545_F491_4F6C_DD1Du64;
    let mut below = move |n: usize| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        (dice >> 32) as usize % n
    };
    let voices = |playing: Value| {
        let mut playing = playing;
        playing["dynamics"] = json!(1.0);
        self::playing(Patch::steady("steady"), playing)
    };
    let patches = [
        voices(json!({"gain": 0.1, "polyphony": 32})),
        voices(json!({"gain": 0.2, "polyphony": 32})),
        voices(json!({"gain": 0.3, "mono": true, "legato": true, "polyphony": 1})),
    ];
    for round in 0..12 {
        let rows = [4, 1 + below(6) as u32, 3, 5];
        let mut song = song(&patches, &rows, 2);
        // (The same pattern twice in the list as well.)
        song.sequence.insert(2, "p1".into());
        for (pattern, rows) in rows.iter().enumerate() {
            let ticks = *rows as usize * 240;
            for track in 0..2 {
                if below(6) == 0 {
                    continue;
                }
                let mut list: Vec<_> = (0..below(12))
                    .map(|_| {
                        let len = [30 + below(200), 240 * (1 + below(12))][below(2)] as u16;
                        // (Few keys: they are struck again while they are held.)
                        let tick = (below(ticks / 60) * 60) as u16;
                        (tick, len, 50 + below(5) as u8, 1 + below(127) as u8)
                    })
                    .collect();
                list.sort_unstable();
                list.dedup_by_key(|n| (n.0, n.2));
                let slot = 1 + below(3) as u8;
                if slot == 3 {
                    // (A tied note is as loud as the first of its phrase.)
                    list.iter_mut().for_each(|n| n.3 = 100);
                }
                put(&mut song, pattern, track, clip(slot, &list));
                if below(2) == 0 {
                    let points = [(0, 1.0, false), (below(ticks) as u16, 0.5, below(2) == 0)];
                    put_lanes(&mut song, pattern, track, vec![lane("volume", &points)]);
                }
            }
        }
        let mut whole = Rig::with(&song, false, &NativeBuild::default());
        play(&mut whole);
        let order: Vec<u32> = [0, 1, 1, 2, 3].map(|p| rows[p]).into();
        let all = order.iter().sum::<u32>() as usize * ROW;
        whole.run(all);
        let mut at = 0;
        for (order, rows) in order.iter().enumerate() {
            for row in 0..*rows {
                let mut rig = Rig::with(&song, false, &NativeBuild::default());
                if below(2) == 0 {
                    play(&mut rig);
                    rig.run(below(all));
                }
                let from = rig.left.len();
                seek(&mut rig, order as u16, row as u16);
                play(&mut rig);
                rig.run(all - at);
                // (What sounded before has gone, and what the notes need to be there.)
                for i in 1_500..all - at {
                    let (a, b) = (whole.left[at + i], rig.left[from + i]);
                    assert!(
                        (a - b).abs() < 2e-3,
                        "song {round} from {order}.{row}: {b}, not {a}, {:.2} rows later",
                        i as f32 / ROW as f32
                    );
                }
                at += ROW;
            }
        }
    }
}

#[test]
fn a_stop_and_the_end_of_the_song_let_everything_go() {
    let mut song = song(&[steady()], &[4], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 60_000, 60, 127)]));
    let mut rig = Rig::with(&song, false, &NativeBuild::default());
    play(&mut rig);
    rig.run(6 * ROW);
    let end = length(&rig.left, 100) + 100;
    assert!((4 * ROW..4 * ROW + 1_500).contains(&end), "{end}");
    let from = rig.left.len();
    play(&mut rig);
    rig.run(1_000);
    rig.player.control(SongControl::Stop);
    rig.run(4_000);
    let end = length(&rig.left, from + 100) + 100;
    assert!(end < 2_600, "{end}");
}

#[test]
fn a_muted_note_is_not_played_and_a_muted_track_is_silent() {
    let mut song = song(&[steady()], &[4], 1);
    let mut one = clip(1, &[(0, 200, 60, 127), (480, 200, 60, 127)]);
    one.notes[0].mute = true;
    put(&mut song, 0, 0, one);
    let mut rig = Rig::with(&song, false, &NativeBuild::default());
    play(&mut rig);
    rig.run(5 * ROW);
    assert_eq!(rig.onsets().len(), 1);
    let mut rig = Rig::with(&song, false, &NativeBuild::default());
    rig.player.control(SongControl::Mute {
        channel: 0,
        on: true,
    });
    play(&mut rig);
    rig.run(5 * ROW);
    assert!(rig.onsets().is_empty());
}

// ----- lanes ----------------------------------------------------------------

/// What a steady note makes of a track's lanes, a value a row in its middle.
fn by_rows(rig: &Rig, rows: usize) -> Vec<(f32, f32)> {
    (0..rows)
        .map(|row| {
            let at = row * ROW + ROW / 2;
            (rig.left[at], rig.right[at])
        })
        .collect()
}

#[test]
fn a_volume_lane_is_heard_as_it_is_drawn_and_left_with_its_pattern() {
    let mut song = song(&[steady()], &[8, 8], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 16 * 240, 60, 127)]));
    let points = [
        (0, 1.0, false),
        (480, 0.25, false),
        (960, 1.5, true),
        (1440, 0.5, true),
    ];
    put_lanes(&mut song, 0, 0, vec![lane("volume", &points)]);
    strip(
        &mut song,
        0,
        Strip {
            volume: 0.8,
            ..Strip::default()
        },
    );
    let mut rig = Rig::new(&song);
    play(&mut rig);
    rig.run(16 * ROW);
    // (The patch's own level, from the strip's after the lane's pattern.)
    let full = rig.left[12 * ROW] / 0.8;
    assert!(full > 0.1);
    for frame in (2_000..8 * ROW - 100).step_by(77) {
        let tick = frame as f64 / ROW as f64 * 240.0;
        let expected = match tick {
            t if t < 480.0 => 1.0 - 0.75 * t / 480.0,
            t if t < 960.0 => 0.25 + 1.25 * (t - 480.0) / 480.0,
            t if t < 1440.0 => 1.5,
            _ => 0.5,
        } as f32;
        // (Within 20 ms of a step it is on its way.)
        if [960.0, 1440.0]
            .iter()
            .any(|at| (0.0..40.0).contains(&(tick - at)))
        {
            continue;
        }
        let heard = rig.left[frame] / full;
        assert!(
            (heard - expected).abs() < 0.025,
            "tick {tick}: {heard}, not {expected}"
        );
    }
    let step = largest_step(&rig.left[2_000..]);
    assert!(step < 0.02 * full, "{step}");
}

#[test]
fn every_lane_of_a_strip_does_its_own_and_goes_back() {
    let macro_patch = |m: usize| {
        let patch = Patch::steady_by("steady", Some(m));
        playing(patch, json!({"dynamics": 1.0, "vibrato": {"wheel": 0.0}}))
    };
    let mut song = song(&[steady(), sine(), macro_patch(0)], &[4, 4], 3);
    for track in 0..3 {
        let list = [(0, 8 * 240, 69, 127)];
        put(&mut song, 0, track, clip(track as u8 + 1, &list));
    }
    put_lanes(&mut song, 0, 0, vec![lane("pan", &[(0, -1.0, true)])]);
    put_lanes(&mut song, 0, 1, vec![lane("pitch", &[(0, 7.0, true)])]);
    put_lanes(&mut song, 0, 2, vec![lane("macro1", &[(0, 1.0, true)])]);
    let alone = |track: u8| {
        let mut rig = Rig::new(&song);
        rig.player.control(SongControl::Solo {
            channel: track,
            on: true,
        });
        play(&mut rig);
        rig.run(8 * ROW);
        rig
    };
    let pan = by_rows(&alone(0), 8);
    assert!(pan[1].1.abs() < 1e-6 && pan[1].0 > 1.35 * pan[6].0);
    assert!((pan[6].0 - pan[6].1).abs() < 1e-5, "{:?}", pan[6]);
    let pitch = alone(1);
    let note = |from: usize| {
        69.0 + 12.0 * (frequency(&pitch.left[from..from + 9_600], RATE) / 440.0).log2()
    };
    assert!((note(ROW) - 76.0).abs() < 0.01, "{}", note(ROW));
    assert!((note(5 * ROW) - 69.0).abs() < 0.01, "{}", note(5 * ROW));
    let step = largest_step(&pitch.left[2_000..]);
    let still = largest_step(&pitch.left[ROW..2 * ROW]);
    assert!(step < 1.1 * still, "{step}, {still}");
    let by_macro = by_rows(&alone(2), 8);
    assert!(
        by_macro[1].0 > 0.1 && by_macro[6].0.abs() < 1e-3,
        "{by_macro:?}"
    );
}

/// A patch of the bank whose low-pass is heard: shut, it leaves a tenth at most. The patch, the
/// target of its cutoff in slot 1, and the patch with the filter wide open and shut.
fn filtered() -> (String, String, [String; 2]) {
    let bank = cubed_mixer::midi::MidiBank::general_midi();
    let row = |patch: &str| {
        let mut song = song(&[patch.into()], &[4], 1);
        put(&mut song, 0, 0, clip(1, &[(0, 960, 48, 110)]));
        let mut rig = Rig::new(&song);
        play(&mut rig);
        rms(&rig.run(2 * ROW).left[ROW..])
    };
    let mut programs = bank.programs().iter();
    let found = programs.find_map(|program| {
        let patch = bank.song_patch(program).to_string();
        let doc = cubed_dsp::patch_edit::PatchDoc::from_json(&patch).ok()?;
        let nodes = doc.nodes();
        let filter = nodes.iter().find(|n| n.type_name == "zdf_filter")?;
        let at = |cutoff: f64| {
            let mut doc = cubed_dsp::patch_edit::PatchDoc::from_json(&patch).unwrap();
            doc.set_param(&filter.id, "cutoff", &json!(cutoff)).unwrap();
            doc.to_json()
        };
        let spec = cubed_dsp::catalog::node_spec("zdf_filter").unwrap();
        let cutoff = &spec.params[spec.param_index("cutoff").unwrap()];
        let ends = [1e9, -1e9].map(|x: f32| at(cutoff.sanitize(x) as f64));
        let heard = row(&ends[1]) < 0.1 * row(&ends[0]);
        heard.then(|| (patch.clone(), format!("1/{}/cutoff", filter.id), ends))
    });
    found.expect("a filter that is heard")
}

#[test]
fn a_parameter_goes_where_its_lane_says_no_faster_than_it_may_and_comes_back() {
    let (patch, target, [open, shut]) = filtered();
    let song_of = |patch: &str| {
        let mut song = song(&[patch.into()], &[8, 8], 2);
        for track in 0..2 {
            put(&mut song, 0, track, clip(1, &[(0, 16 * 240, 48, 110)]));
        }
        song
    };
    let mut with = song_of(&patch);
    // Far above and below anything it can be: held to the range.
    let points = [(0, 1e30, true), (480, -1e30, true)];
    put_lanes(&mut with, 0, 0, vec![lane(&target, &points)]);
    let alone = |track: u8, song: &NativeSong| {
        let mut rig = Rig::new(song);
        rig.player.control(SongControl::Solo {
            channel: track,
            on: true,
        });
        play(&mut rig);
        rig.run(16 * ROW);
        rig
    };
    let rig = alone(0, &with);
    let power = |rig: &Rig, row: usize| rms(&rig.left[row * ROW..(row + 1) * ROW]);
    for (row, like) in [(1, &open), (6, &shut), (13, &patch)] {
        let like = alone(0, &song_of(like));
        let apart = db(power(&rig, row), power(&like, row));
        assert!(apart.abs() < 1.0, "row {row}: {apart} dB");
    }
    // Shutting takes the time a full move takes at least, and is no step.
    assert!(power(&rig, 2) > 2.0 * power(&rig, 6));
    let still = largest_step(&alone(0, &song_of(&open)).left);
    assert!(largest_step(&rig.left) < 1.5 * still);
    // The other track of the same patch hears nothing of it.
    let (other, plain) = (alone(1, &with), alone(1, &song_of(&patch)));
    assert!(other.left == plain.left && other.right == plain.right);
}

#[test]
fn a_cells_track_follows_its_lanes_beside_its_own_effects() {
    let mut song = song(&[steady()], &[4, 4], 2);
    cells(
        &mut song,
        0,
        0,
        &[(0, "A-4", 1, "", ""), (2, "", 0, "", "C20")],
    );
    // Another track on the same slot, which must not hear of it.
    let points = [(0, 0.5, true)];
    put_lanes(
        &mut song,
        0,
        0,
        vec![lane("volume", &points), lane("pan", &[(0, 1.0, true)])],
    );
    let mut rig = Rig::new(&song);
    play(&mut rig);
    rig.run(8 * ROW);
    let rows = by_rows(&rig, 8);
    let full = rows[5].0 / 0.5;
    assert!(
        (rows[1].1 / full - 0.5 * 2f32.sqrt()).abs() < 0.01,
        "{rows:?}"
    );
    assert!(
        (rows[3].1 / full - 0.25 * 2f32.sqrt()).abs() < 0.01,
        "{rows:?}"
    );
    assert!(rows[1].0.abs() < 1e-5);
}

/// An engine stays awake for some time after its last note, and after a stop or a seek. The
/// track's volume must not glide into the first note then from where it rested.
#[test]
fn a_track_that_fades_in_does_so_at_every_start() {
    let mut patch: Value = serde_json::from_str(&steady()).unwrap();
    let delay =
        json!({"id": "10001", "delayMs": 300.0, "feedback": 0.4, "wetMix": 1e-6, "active": true});
    patch["synthState"]["delays"] = json!({"10001": delay});
    let blank = song(&[patch.to_string()], &[8], 1);
    let (mut by_cells, mut by_clip) = (blank.clone(), blank);
    cells(&mut by_cells, 0, 0, &[(0, "A-4", 1, "80", "")]);
    put(&mut by_clip, 0, 0, clip(1, &[(0, 8 * 240, 60, 127)]));
    let points = [(0, 0.0, false), (960, 1.0, false)];
    for (what, mut song) in [("cells", by_cells), ("clip", by_clip)] {
        put_lanes(&mut song, 0, 0, vec![lane("volume", &points)]);
        let mut rig = Rig::new(&song);
        let mut starts = Vec::new();
        for _ in 0..3 {
            seek(&mut rig, 0, 0);
            rig.run(4_800);
            let from = rig.left.len();
            play(&mut rig);
            rig.run(6 * ROW);
            // (By then the lane is at a hundredth.)
            let first = &rig.left[from..from + ROW / 25];
            starts.push(first.iter().fold(0.0f32, |peak, x| peak.max(x.abs())));
            assert!(rms(&rig.left[from + 5 * ROW..]) > 0.1, "{what}");
            rig.player.control(SongControl::Stop);
            rig.run(4_800);
        }
        assert!(starts.iter().all(|top| *top < 0.011), "{what}: {starts:?}");
    }
}

/// Two tracks whose cells share an instrument, and the fader of one opens and shuts over its
/// release, in which its voice alone says that it is not over.
#[test]
fn a_fader_that_opens_in_a_release_is_no_step() {
    let mut patch = Patch::new("long");
    let env = patch.env.clone();
    patch.set(&env, json!({"release": 3.0, "attack": 0.0}));
    let patch = playing(patch.json(), json!({"dynamics": 1.0}));
    let mut open = song(&[patch], &[16], 2);
    cells(
        &mut open,
        0,
        0,
        &[(0, "A-3", 1, "", ""), (2, "###", 0, "", "")],
    );
    // (The other says nothing until the end.)
    cells(&mut open, 0, 1, &[(15, "A-1", 1, "01", "")]);
    let mut gated = open.clone();
    let points: Vec<_> = (0..14u16)
        .map(|i| (i * 240 + 480, (i % 2) as f32, true))
        .collect();
    put_lanes(&mut gated, 0, 0, vec![lane("volume", &points)]);
    let render = |song: &NativeSong| {
        let mut rig = Rig::new(song);
        play(&mut rig);
        rig.run(15 * ROW);
        rig.left
    };
    let (open, gated) = (render(&open), render(&gated));
    let part = 3 * ROW + ROW / 2..4 * ROW;
    assert!(rms(&open[part.clone()]) > 0.02 && rms(&gated[part]) > 0.02);
    for row in 3..12 {
        let part = row * ROW - 200..row * ROW + 1_000;
        let (still, step) = (largest_step(&open[..ROW]), largest_step(&gated[part]));
        assert!(step < 1.5 * still, "row {row}: {step}, not {still}");
    }
}

#[test]
fn a_cells_track_with_its_first_lane_is_as_loud_as_before() {
    let mut plain = song(&[sine()], &[8], 1);
    cells(&mut plain, 0, 0, &[(0, "A-4", 1, "C0", "")]);
    let mut with = plain.clone();
    put_lanes(&mut with, 0, 0, vec![lane("volume", &[(0, 1.0, false)])]);
    let level = |song: &NativeSong| {
        let mut rig = Rig::new(song);
        play(&mut rig);
        rms(&rig.run(6 * ROW).left[ROW..])
    };
    let apart = db(level(&with), level(&plain));
    assert!(apart.abs() < 0.1, "{apart} dB");
}

// ----- edits while it sounds ------------------------------------------------

/// One long sine, and what replaces its clip after two rows.
fn edited(change: &[(u16, u16, u8, u8, u32)]) -> (Rig, usize) {
    let mut song = song(&[sine()], &[16], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 2_400, 69, 100)]));
    let mut rig = Rig::new(&song);
    play(&mut rig);
    rig.run(2 * ROW);
    let mut list = notes(
        &change
            .iter()
            .map(|n| (n.0, n.1, n.2, n.3))
            .collect::<Vec<_>>(),
    );
    for (note, n) in list.iter_mut().zip(change) {
        note.id = n.4;
    }
    let at = rig.left.len();
    let old = rig.deliver(SongData::Clip {
        pattern: 0,
        track: 0,
        clip: Some(Arc::new(ClipPlay::of_notes(1, list))),
    });
    assert!(matches!(old, SongData::Clip { clip: Some(old), .. } if old.notes()[0].pitch == 69));
    rig.run(14 * ROW);
    (rig, at)
}

fn pitch(sound: &[f32]) -> f64 {
    69.0 + 12.0 * (frequency(sound, RATE) / 440.0).log2()
}

#[test]
fn a_note_that_sounds_goes_on_as_the_edited_clip_has_it() {
    let (still, at) = edited(&[(0, 2_400, 69, 100, 1)]);
    let still_step = largest_step(&still.left[ROW..2 * ROW]);
    let still_end = length_of_sine(&still, 0);
    let level = |rig: &Rig, row: usize| rms(&rig.left[row * ROW..(row + 1) * ROW]);
    let quiet = |rig: &Rig| largest_step(&rig.left[at - 200..at + 4_000]);

    // Longer and shorter.
    let (longer, _) = edited(&[(0, 2_880, 69, 100, 1)]);
    assert!(length_of_sine(&longer, 0).abs_diff(still_end + 2 * ROW) < 200);
    let (shorter, _) = edited(&[(0, 720, 69, 100, 1)]);
    assert!(length_of_sine(&shorter, 0).abs_diff(still_end - 7 * ROW) < 200);
    // Its end is past already: let go now.
    let (past, _) = edited(&[(0, 100, 69, 100, 1)]);
    assert!(length_of_sine(&past, 0).abs_diff(still_end - 8 * ROW) < 200);

    // Moved, and the playhead is still in it: it ends later. Not in it: let go.
    let (moved, _) = edited(&[(240, 2_400, 69, 100, 1)]);
    assert!(length_of_sine(&moved, 0).abs_diff(still_end + ROW) < 200);
    let (away, _) = edited(&[(960, 480, 69, 100, 1)]);
    assert!(length_of_sine(&away, 0).abs_diff(still_end - 8 * ROW) < 200);
    assert!(level(&away, 3) < 1e-3 && level(&away, 5) > 0.05);

    // Another pitch and another level, without a new attack.
    let (higher, _) = edited(&[(0, 2_400, 74, 100, 1)]);
    assert!((pitch(&higher.left[at + 1_000..at + 9_000]) - 74.0).abs() < 0.01);
    assert!(quiet(&higher) < 1.02 * largest_step(&higher.left[3 * ROW..4 * ROW]));
    let (softer, _) = edited(&[(0, 2_400, 69, 50, 1)]);
    let share = level(&softer, 4) / level(&still, 4);
    assert!((share - 0.25).abs() < 0.01, "{share}");
    assert!(quiet(&softer) < 1.05 * still_step);

    // Gone; and a new note that covers the playhead is not struck late.
    for list in [&[][..], &[(0, 2_400, 69, 100, 2)]] {
        let (gone, _) = edited(list);
        assert!(length_of_sine(&gone, 0).abs_diff(still_end - 8 * ROW) < 200);
        assert!(level(&gone, 5) < 1e-4);
        // As a note that ends by itself.
        let release = largest_step(&still.left[10 * ROW - 200..10 * ROW + 4_000]);
        assert!(quiet(&gone) < 1.05 * release, "{}, {release}", quiet(&gone));
    }
}

/// How long there is a sine from a frame on.
fn length_of_sine(rig: &Rig, from: usize) -> usize {
    rig.left[from..]
        .chunks(64)
        .position(|c| c.iter().all(|x| x.abs() < 1e-3))
        .map_or(rig.left.len() - from, |n| n * 64)
}

#[test]
fn a_lane_that_is_put_in_and_taken_out_glides() {
    let mut song = song(&[sine()], &[16], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 3_840, 69, 127)]));
    let mut rig = Rig::new(&song);
    play(&mut rig);
    rig.run(2 * ROW);
    let lanes = Lanes {
        list: vec![
            lane("volume", &[(0, 0.25, true)]),
            lane("pan", &[(0, 0.5, true)]),
        ],
        ..Lanes::default()
    };
    let lanes = Arc::new(LanesPlay::new(&lanes, &LaneNodes::default()));
    let put = |lanes| SongData::Lanes {
        pattern: 0,
        track: 0,
        lanes,
    };
    rig.deliver(put(Some(lanes)));
    rig.run(2 * ROW);
    let old = rig.deliver(put(None));
    assert!(matches!(old, SongData::Lanes { lanes: Some(_), .. }));
    rig.run(2 * ROW);
    let level = |row: usize| rms(&rig.right[row * ROW + 1_000..(row + 1) * ROW]);
    assert!((level(3) / level(1) - 0.25 * 1.3066).abs() < 0.01);
    assert!((level(5) / level(1) - 1.0).abs() < 0.01);
    let still = largest_step(&rig.left[ROW..2 * ROW]);
    assert!(largest_step(&rig.left[2_000..]) < 1.1 * still);
}

// ----- by hand --------------------------------------------------------------

fn armed(song: &NativeSong, armed: &[(u8, u8)]) -> Rig {
    let build = NativeBuild {
        armed: armed.to_vec(),
        ..NativeBuild::default()
    };
    Rig::with(song, true, &build)
}

#[test]
fn keys_play_while_the_song_stands_and_on_a_muted_track() {
    let mut song = song(&[sine()], &[8], 1);
    put(&mut song, 0, 0, clip(1, &[(960, 480, 60, 127)]));
    let mut rig = armed(&song, &[(0, 1)]);
    rig.player.control(SongControl::Mute {
        channel: 0,
        on: true,
    });
    rig.run(1_000);
    let on = LiveControl::KeyOn {
        track: 0,
        slot: 1,
        pitch: 69,
        velocity: 100,
        touch: 1.0,
    };
    rig.player.live(on);
    let from = rig.left.len();
    rig.run(9_600);
    assert!(rig.onsets()[0] - from < 130);
    assert!((pitch(&rig.left[from + 1_000..]) - 69.0).abs() < 0.01);
    let mut levels = [0.0; 1];
    rig.player.levels(&mut levels);
    assert!(levels[0] > 0.05);
    // The wheel, and what it leaves.
    rig.player.live(LiveControl::Bend {
        track: 0,
        semitones: 2.0,
    });
    let from = rig.left.len();
    rig.run(9_600);
    assert!((pitch(&rig.left[from + 1_000..]) - 71.0).abs() < 0.01);
    rig.player.live(LiveControl::Bend {
        track: 0,
        semitones: f32::NAN,
    });
    let from = rig.left.len();
    rig.run(9_600);
    assert!((pitch(&rig.left[from + 1_000..]) - 69.0).abs() < 0.01);
    // The pedal holds it.
    let pedal = |down| LiveControl::Pedal { track: 0, down };
    let off = LiveControl::KeyOff {
        track: 0,
        pitch: 69,
    };
    rig.player.live(pedal(true));
    rig.run(256);
    rig.player.live(off);
    let from = rig.left.len();
    rig.run(9_600);
    assert!(length_of_sine(&rig, from) >= 9_600);
    rig.player.live(pedal(false));
    let from = rig.left.len();
    rig.run(9_600);
    assert!(length_of_sine(&rig, from) < 3_000);
    // The clip's note stays muted.
    let from = rig.left.len();
    play(&mut rig);
    rig.run(8 * ROW);
    assert!(rms(&rig.left[from..]) < 1e-6);
}

#[test]
fn a_mono_patch_slides_and_goes_back_to_the_note_below() {
    let mono = playing(
        Patch::new("sine").json(),
        json!({"mono": true, "legato": true, "glide": 0.0, "dynamics": 1.0}),
    );
    let mut song = song(&[mono], &[8], 1);
    // A note under another, then the first alone again.
    let list = [(0, 1_680, 69, 100), (480, 480, 76, 100)];
    put(&mut song, 0, 0, clip(1, &list));
    let mut rig = Rig::new(&song);
    play(&mut rig);
    rig.run(8 * ROW);
    let at = |row: usize| pitch(&rig.left[row * ROW + 500..(row + 1) * ROW - 100]);
    assert!((at(1) - 69.0).abs() < 0.02, "{}", at(1));
    assert!((at(3) - 76.0).abs() < 0.02, "{}", at(3));
    assert!((at(5) - 69.0).abs() < 0.02, "{}", at(5));
    // One voice all along: no attack, so no gap and no step.
    assert_eq!(rig.onsets().len(), 1);
    assert!(length_of_sine(&rig, 0) > 6 * ROW);
}

#[test]
fn the_metronome_clicks_on_the_beats_and_is_in_no_level() {
    let mut song = song(&[sine()], &[16], 1);
    cells(&mut song, 0, 0, &[(0, "", 0, "", "F06")]);
    let mut rig = Rig::new(&song);
    rig.player.live(LiveControl::Metronome { level: 0.5 });
    rig.run(3 * ROW);
    assert!(rig.onsets().is_empty(), "a click while the song stands");
    let from = rig.left.len();
    play(&mut rig);
    rig.run(16 * ROW);
    let beats: Vec<_> = rig.onsets().iter().map(|x| x - from).collect();
    let expected: Vec<_> = (0..4).map(|beat| beat * 4 * ROW + 1).collect();
    assert_eq!(beats, expected);
    let click = |beat: usize| {
        let at = from + beat * 4 * ROW;
        frequency(&rig.left[at..at + 1_200], RATE)
    };
    assert!((click(0) - 1_600.0).abs() < 10.0 && (click(1) - 1_100.0).abs() < 10.0);
    let mut levels = [0.0; 1];
    rig.player.levels(&mut levels);
    assert_eq!(levels[0], 0.0);
}

#[test]
fn a_count_in_stands_still_and_starts_the_song_on_its_beat() {
    let mut song = song(&[steady()], &[16], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 240, 60, 127)]));
    let mut rig = Rig::new(&song);
    rig.player.live(LiveControl::CountIn { beats: 4 });
    play(&mut rig);
    assert_eq!(rig.player.count_in_left(), 4);
    rig.run(3 * 4 * ROW);
    let status = rig.player.status();
    assert!(status.playing && status.row == 0 && status.rows == 0);
    rig.run(6 * ROW);
    let onsets = rig.onsets();
    assert_eq!(onsets.len(), 5, "{onsets:?}");
    for (beat, at) in onsets[..4].iter().enumerate() {
        assert_eq!(*at, beat * 4 * ROW + 1);
    }
    // To the frame where the fifth beat would have been.
    assert!(onsets[4] - 16 * ROW <= 1, "{}", onsets[4] - 16 * ROW);
    assert_eq!(rig.player.status().row, 2);
    // A stop ends it.
    rig.player.control(SongControl::Stop);
    play(&mut rig);
    rig.run(ROW);
    rig.player.control(SongControl::Stop);
    let from = rig.left.len();
    rig.run(20 * ROW);
    assert!(rms(&rig.left[from + 2_000..]) < 1e-6);
    assert_eq!(rig.player.count_in_left(), 0);
}

#[test]
fn the_place_in_a_row_is_in_the_status() {
    let song = song(&[sine()], &[16], 1);
    let mut rig = Rig::new(&song);
    play(&mut rig);
    for _ in 0..200 {
        rig.run(BLOCK);
        let status = rig.player.status();
        let rows = rig.left.len() as f64 / ROW as f64;
        assert_eq!(status.row as usize, rows as usize);
        assert_eq!(status.tick, (rows.fract() * 256.0) as u8);
    }
    rig.player.control(SongControl::Stop);
    rig.run(BLOCK);
    assert_eq!(rig.player.status().tick, 0);
}

#[test]
fn an_output_stage_is_put_in_and_taken_out_without_a_step() {
    let mut song = song(&[sine()], &[16], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 3_840, 69, 127)]));
    let mut rig = Rig::new(&song);
    play(&mut rig);
    rig.run(3 * ROW);
    let output = |level, limiter| LiveControl::Output(Some(Output { level, limiter }));
    rig.player.live(output(0.5, false));
    rig.run(2 * ROW);
    rig.player.live(output(4.0, true));
    rig.run(2 * ROW);
    rig.player.live(LiveControl::Output(None));
    rig.run(3 * ROW);
    let top = |row: usize| {
        let part = &rig.left[row * ROW + 1_000..(row + 1) * ROW];
        part.iter().fold(0.0f32, |top, x| top.max(x.abs()))
    };
    assert!((top(4) / top(2) - 0.5).abs() < 0.001);
    assert!(top(6) < 0.99 && top(6) > top(2));
    assert_eq!(top(9), top(2));
    let loudest = largest_step(&rig.left[6 * ROW + 1_000..7 * ROW]);
    let step = largest_step(&rig.left[2_000..]);
    let changes: Vec<_> = (2..10)
        .map(|row| largest_step(&rig.left[row * ROW..(row + 1) * ROW]))
        .collect();
    // (The limiter takes a moment to answer a level eight times as high.)
    assert!(step < 1.9 * loudest, "{step}, {loudest}, {changes:?}");
}

#[test]
fn a_lane_that_is_switched_off_or_muted_with_its_track_changes_nothing() {
    let mut plain = song(&[steady()], &[8], 1);
    put(&mut plain, 0, 0, clip(1, &[(0, 1_920, 60, 127)]));
    let mut with = plain.clone();
    let mut off = lane("volume", &[(0, 0.1, true)]);
    off.off = true;
    put_lanes(&mut with, 0, 0, vec![off]);
    let render = |song: &NativeSong| {
        let mut rig = Rig::new(song);
        play(&mut rig);
        rig.run(8 * ROW);
        rig.left
    };
    assert_eq!(render(&with), render(&plain));
}

/// A song of cells alone goes the way it always went, until somebody touches it while it
/// plays: from there on it goes through strips, which nobody hears.
#[test]
fn a_song_of_cells_is_touched_without_a_step() {
    let mut song = song(&[sine()], &[16], 2);
    let list = [
        (0, "A-4", 1, "80", ""),
        (6, "C-5", 1, "", "C30"),
        (9, "", 0, "", "G08"),
    ];
    cells(&mut song, 0, 0, &list);
    cells(&mut song, 0, 1, &[(1, "E-4", 1, "", "")]);
    let render = |touch: bool| {
        let mut rig = Rig::new(&song);
        play(&mut rig);
        rig.run(3 * ROW + 1_000);
        if touch {
            rig.player.live(LiveControl::Strip {
                track: 0,
                strip: Strip::default(),
            });
        }
        rig.run(12 * ROW);
        rig
    };
    let (plain, touched) = (render(false), render(true));
    let apart = plain.left.iter().zip(&touched.left);
    let apart = apart.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    println!("touched, it is {apart} apart");
    assert!(rms(&plain.left) > 0.05 && apart < 1e-6);
}

#[test]
fn the_adapter_passes_blocks_and_controls_on() {
    use cubed_mixer::songs::{NativeSongPlayer, PlayerSong, SongOptions};
    use cubed_mixer::{Source, SourceEvent};
    let mut song = song(&[sine()], &[8], 1);
    put(&mut song, 0, 0, clip(1, &[]));
    let options = SongOptions::default();
    let build = NativeBuild::default();
    let player = NativeSongPlayer::new(song, RATE, options, true, &build).unwrap();
    let mut source = PlayerSong::new(player, true, true);
    let mut data = SongData::Clip {
        pattern: 0,
        track: 0,
        clip: Some(Arc::new(ClipPlay::of_notes(1, notes(&[(0, 900, 69, 100)])))),
    };
    source.deliver(&mut data);
    assert!(matches!(data, SongData::Clip { clip: Some(ref old), .. } if old.notes().is_empty()));
    source.live(LiveControl::Metronome { level: 0.0 });
    source.event(SourceEvent::Song(SongControl::Play));
    let (mut l, mut r) = (vec![0.0; 4_800], vec![0.0; 4_800]);
    assert!(source.render(&mut l, &mut r));
    assert!(rms(&l) > 0.05);
}

/// The same notes as cells and as a clip, on instruments of the bank that differ in how they
/// take a velocity: as loud as each other. Each note is alone in its song, since a track of
/// cells cuts what still rings of the note before and a clip does not; and it is four seconds
/// long, since voices that are out of tune with each other beat from wherever they start,
/// which is not the same in the two. No two strokes on a string are alike either, so that each
/// level is the mean of sixteen.
#[test]
fn a_clip_is_as_loud_as_the_cells_it_was_made_of() {
    let bank = cubed_mixer::midi::MidiBank::general_midi();
    let level = |patch: &str, clips: bool, velocity: u8| {
        let mut song = song(&[patch.to_string()], &[64], 1);
        if clips {
            put(&mut song, 0, 0, clip(1, &[(0, 32 * 240, 60, velocity)]));
        } else {
            // (The volume column counts to FF.)
            let volume = format!("{:02X}", (velocity as u32 * 255 + 63) / 127);
            cells(&mut song, 0, 0, &[(0, "C-4", 1, &volume, "")]);
        }
        let power = (0..16).map(|seed| {
            let build = NativeBuild {
                seed: 77 + 1_000 * seed,
                ..NativeBuild::default()
            };
            let mut rig = Rig::with(&song, false, &build);
            play(&mut rig);
            rms(&rig.run(32 * ROW).left).powi(2)
        });
        10.0 * power.sum::<f32>().log10()
    };
    for number in [0, 11, 24, 33, 48, 56, 73, 81] {
        let program = bank.program(0, 0, number).unwrap();
        let patch = bank.song_patch(program).to_string();
        let apart = [24, 64, 120].map(|v| level(&patch, true, v) - level(&patch, false, v));
        println!("{}: {apart:.2?} dB apart", program.name);
        assert!(apart.iter().all(|x| x.abs() < 0.5), "{}", program.name);
    }
}

/// A clip's `touch` is how much of the velocities its patch is told: with 0 a note struck softly is
/// quieter and nothing else. A key is told as much as it is said to be.
#[test]
fn touch_is_what_a_patch_is_told_of_the_velocity() {
    let bank = MidiBank::general_midi();
    let piano = bank.song_patch(bank.program(0, 0, 0).unwrap());
    let brightness = |x: &[f32]| {
        let steps: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
        rms(&steps) / rms(x)
    };
    let by_clip = |velocity: u8, touch: f32| {
        let mut song = song(std::slice::from_ref(&piano), &[8], 1);
        let mut notes = clip(1, &[(0, 960, 60, velocity)]);
        notes.touch = touch;
        put(&mut song, 0, 0, notes);
        let mut rig = Rig::new(&song);
        play(&mut rig);
        rig.run(9_600);
        rig.left
    };
    let by_hand = |velocity: u8, touch: f32| {
        let song = song(std::slice::from_ref(&piano), &[8], 1);
        let mut rig = armed(&song, &[(0, 1)]);
        rig.player.live(LiveControl::KeyOn {
            track: 0,
            slot: 1,
            pitch: 60,
            velocity,
            touch,
        });
        rig.run(9_600);
        rig.left
    };
    let ways: [&dyn Fn(u8, f32) -> Vec<f32>; 2] = [&by_clip, &by_hand];
    for (which, way) in ways.into_iter().enumerate() {
        let [soft, hard] = [30, 127].map(|v| way(v, 1.0));
        let louder = db(rms(&hard), rms(&soft));
        let ratio = brightness(&hard) / brightness(&soft);
        assert!(
            louder > 10.0 && ratio > 1.05,
            "{which}: {louder} dB, {ratio}"
        );
        // Untold, the same tone at two levels.
        let [soft, hard] = [30, 127].map(|v| way(v, 0.0));
        let apart = brightness(&hard) / brightness(&soft);
        assert!((apart - 1.0).abs() < 0.01, "{which}: {apart}");
        assert!(db(rms(&hard), rms(&soft)) > 10.0, "{which}");
        // And some of it is some of it.
        let half = brightness(&way(127, 0.5));
        assert!(
            half > brightness(&hard) && half < brightness(&way(127, 1.0)),
            "{which}"
        );
    }
}
