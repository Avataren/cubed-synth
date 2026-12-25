//! Values at and past what a clip, a lane and the mix can hold, from JSON and from Rust: they
//! are held or refused, and never written so that the file cannot be read back.

use super::*;
use cubed_tracker::native::edit::{LaneEdit, NoteSet, NotesEdit, PointSet};
use cubed_tracker::native::Target;

/// The longest a note can be.
const MAX_NOTE_LEN: u32 = 61_440;

/// Saved and opened: the same song, and nothing in it that is only kept.
fn opened_again(d: &NativeDoc) -> NativeDoc {
    let saved = to_json(&d.song(), WriteMode::Lossless).unwrap();
    let song = read_cmod(saved.as_bytes()).unwrap();
    for (p, pattern) in song.patterns.iter().enumerate() {
        for (t, track) in pattern.tracks.iter().enumerate() {
            let why = track
                .kept_clip()
                .or(track.kept_lanes())
                .and_then(|k| k.why());
            assert_eq!(why, None, "pattern {p}, track {t}");
        }
    }
    assert!(song.kept_studio().is_none(), "the studio");
    assert_eq!(song, d.song());
    NativeDoc::from_song(song).unwrap()
}

#[test]
fn notes_from_rust_are_checked_like_those_from_json() {
    let mut d = doc();
    let id = add(&mut d, 0, 0, &[[0, 240, 60, 100], [240, 240, 72, 90]])[0];
    let set = |f: &dyn Fn(&mut NoteSet)| {
        let mut set = NoteSet {
            id,
            ..NoteSet::default()
        };
        f(&mut set);
        NotesEdit {
            set: vec![set],
            ..NotesEdit::default()
        }
    };
    let long = NotesEdit {
        add: vec![Note {
            tick: 480,
            len: MAX_NOTE_LEN as u16 + 1,
            pitch: 60,
            vel: 1,
            ..Note::default()
        }],
        ..NotesEdit::default()
    };
    let wrong = [
        set(&|n| n.len = Some(0)),
        set(&|n| n.len = Some(MAX_NOTE_LEN as u16 + 1)),
        set(&|n| n.vel = Some(0)),
        set(&|n| n.vel = Some(128)),
        set(&|n| n.pitch = Some(128)),
        set(&|n| n.pitch = Some(255)),
        long,
    ];
    for (i, edit) in wrong.iter().enumerate() {
        let before = d.song();
        assert!(d.edit_notes(0, 0, edit).is_err(), "edit {i}: {edit:?}");
        assert!(same_song(&d.song(), &before));
    }
    opened_again(&d);
}

#[test]
fn a_velocity_ramp_from_nowhere_is_held_to_the_scale() {
    let mut d = doc();
    add(
        &mut d,
        0,
        0,
        &[[0, 240, 60, 100], [240, 240, 72, 90], [480, 240, 74, 90]],
    );
    for (from, to) in [(-1.7e308, 1.7e308), (1.7e308, -1.7e308), (0.0, 1e300)] {
        ok(
            &mut d,
            json!({"op": "transform_notes", "pattern": 0, "channel": 0, "action": "velocity", "from": from, "to": to}),
        );
        for [_, _, _, vel] in notes(&d, 0, 0) {
            assert!((1..=127).contains(&vel), "{from} to {to}: {vel}");
        }
        opened_again(&d);
    }
}

#[test]
fn no_line_of_a_grid_lies_past_the_end() {
    let mut d = doc();
    for rows in [1, 2, 3, 5] {
        ok(
            &mut d,
            json!({"op": "set_pattern_rows", "pattern": 0, "rows": rows, "force": true}),
        );
        let last = rows * 240 - 1;
        for grid in 1..=rows * 240 {
            for swing in [0.0, 0.5, 0.97, 0.995, 1.0] {
                ok(
                    &mut d,
                    json!({"op": "clear_clip", "pattern": 0, "channel": 0}),
                );
                add(
                    &mut d,
                    0,
                    0,
                    &[[last, 240, 60, 100], [last / 2, 1, 62, 100]],
                );
                ok(
                    &mut d,
                    json!({"op": "transform_notes", "pattern": 0, "channel": 0, "action": "quantise", "grid": grid, "swing": swing}),
                );
            }
            d.clear_history();
        }
    }
}

#[test]
fn a_step_wider_than_the_numbers_hold_is_refused() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[200, 240, 60, 100]]);
    for by in [i64::MAX, i64::MIN, i64::MAX / 2, 1 << 40] {
        for op in [
            json!({"action": "move", "ticks": by}),
            json!({"action": "move", "ticks": 0, "pitch": by}),
            json!({"action": "duplicate", "ticks": by, "copies": 5}),
            json!({"action": "stretch", "factor": 1000, "origin": by}),
            json!({"action": "split", "tick": by}),
        ] {
            let mut op = op;
            op["op"] = json!("transform_notes");
            op["pattern"] = json!(0);
            op["channel"] = json!(0);
            err(&mut d, op);
        }
    }
}

#[test]
fn a_lane_that_was_not_played_does_not_come_alive_when_its_double_goes() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "add": [[0, 1], [960, 0.5]]}),
    );
    let mut v = json_of(&d.song());
    v["data"]["patterns"][0]["tracks"][0]["lanes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"target": "volume", "points": [[0, 0]]}));
    for op in [
        json!({"op": "clear_lane", "pattern": 0, "channel": 0, "target": "volume"}),
        json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": "volume", "replace": [0, 61440]}),
    ] {
        let mut d = NativeDoc::from_song(read(&v)).unwrap();
        assert_eq!(points(&d, 0, 0, "volume").len(), 2);
        ok(&mut d, op.clone());
        let live = |song: &NativeSong| {
            let lanes = song.patterns[0].tracks[0].lanes.clone();
            lanes.map_or(0, |l| l.list.len())
        };
        assert_eq!(live(&d.song()), 0);
        let again = read(&json_of(&d.song()));
        assert_eq!(live(&again), 0, "{op}: the unread one is played now");
    }
}

#[test]
fn points_from_rust_are_checked_like_those_from_json() {
    let mut d = doc();
    for curve in [f32::NAN, f32::INFINITY, 1.5, -2.0] {
        let mut edit = LaneEdit::new(Target::Volume);
        edit.add = vec![PointSet {
            tick: Some(0),
            value: Some(json!(1)),
            curve: Some(curve),
            ..PointSet::default()
        }];
        assert!(d.edit_lane(0, 0, &edit).is_err(), "a curve of {curve}");
    }
}

#[test]
fn a_lane_with_values_of_another_patch_can_be_copied() {
    let mut d = doc();
    let cutoff = format!("1/{}/cutoff", node(&d, 1, "filter"));
    let semi = format!("1/{}/detune_semi", node(&d, 1, "oscillator"));
    add(&mut d, 0, 0, &[[0, 240, 60, 100]]);
    for target in [&cutoff, &semi] {
        ok(
            &mut d,
            json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": target, "set": [], "add": [[0, if target == &cutoff { 100 } else { 1 }]]}),
        );
    }
    let mut v = json_of(&d.song());
    let lanes = v["data"]["patterns"][0]["tracks"][0]["lanes"]
        .as_array_mut()
        .unwrap();
    for lane in lanes {
        lane["points"] = json!([[0, -500, "hold"], [960, 1.4, "hold"], [1920, 1e9, 0.5]]);
    }
    let mut d = NativeDoc::from_song(read(&v)).unwrap();
    let block = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "row0": 0, "row1": 15, "channel0": 0, "channel1": 0}),
    );
    let r = ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 32, "channel": 0, "cells": block}),
    );
    println!("{r} {:?}", points(&d, 0, 0, &cutoff));
    opened_again(&d);
}

#[test]
fn tracks_that_go_take_their_faders_along() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_strip", "channel": 3, "volume": 0.25}),
    );
    let before = d.song();
    ok(
        &mut d,
        json!({"op": "set_channels", "count": 2, "force": true}),
    );
    ok(&mut d, json!({"op": "set_channels", "count": 4}));
    let studio = d.model().studio.clone();
    let strip = studio.and_then(|s| s.tracks.get(3).cloned().flatten());
    assert_eq!(strip, None, "a new track is at rest");
    d.undo();
    d.undo();
    assert!(same_song(&d.song(), &before));
}
