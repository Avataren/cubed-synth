//! `convert_track`: cells as notes and lanes, notes as cells.

use super::*;

/// Writes `(row, note, instrument, volume, column 1, column 2)` cells on a track.
fn cells(
    d: &mut NativeDoc,
    pattern: usize,
    channel: usize,
    list: &[(u32, &str, &str, &str, &str, &str)],
) {
    for &(row, note, instrument, volume, a, b) in list {
        let text: serde_json::Map<String, Value> = [
            ("note", note),
            ("instrument", instrument),
            ("volume", volume),
            ("macro", a),
            ("macro2", b),
        ]
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k.to_owned(), json!(v)))
        .collect();
        ok(
            d,
            json!({"op": "set_cell", "pattern": pattern, "row": row, "channel": channel, "text": text}),
        );
    }
}

fn to(d: &mut NativeDoc, way: &str) -> Value {
    let op = json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": way});
    let (rev, song) = (d.revision(), d.song());
    let mut dry = op.clone();
    dry["dry"] = json!(true);
    let before = ok(d, dry);
    assert_eq!(d.revision(), rev);
    assert!(same_song(&d.song(), &song), "a dry run changes nothing");
    let mut done = ok(d, op);
    assert!(done["changed"].is_object());
    done.as_object_mut().unwrap().remove("changed");
    assert_eq!(before, done, "a dry run says what is done");
    done
}

fn lost(r: &Value) -> Vec<(String, u64, u64)> {
    r["lost"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["what"].as_str().unwrap().to_owned(),
                l["count"].as_u64().unwrap(),
                l["row"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn text(d: &NativeDoc, row: usize) -> String {
    let t = d.cell_text(0, row, 0).unwrap_or_default();
    [t.note, t.instrument, t.volume, t.macro_, t.macro2]
        .map(|c| c.unwrap_or_else(|| ".".to_owned()))
        .join(" ")
}

#[test]
fn a_note_lasts_to_the_next_note_a_key_off_or_a_cut() {
    let mut d = doc();
    cells(
        &mut d,
        0,
        0,
        &[
            (0, "C-4", "01", "", "", ""),
            (4, "D-4", "01", "80", "", ""),
            (8, "###", "", "", "", ""),
            (12, "E-4", "01", "FF", "EC3", ""),
            (16, "F-4", "01", "", "ED2", ""),
            (60, "G-4", "01", "40", "", ""),
        ],
    );
    let r = to(&mut d, "notes");
    assert_eq!(
        notes(&d, 0, 0),
        [
            [0, 960, 60, 127],
            [960, 960, 62, 64],
            [2880, 120, 64, 127],
            [3920, 14400 - 3920, 65, 127],
            [14400, 960, 67, 32],
        ]
    );
    assert_eq!(
        (&r["notes"], &r["instruments"], &r["lanes"]),
        (&json!(5), &json!([1]), &json!(0)),
        "{r}"
    );
    assert!(lost(&r).is_empty(), "{r}");
    assert!(
        d.model().patterns[0].tracks[0].entries.is_empty(),
        "no cells are left"
    );
    // One undo gives the cells back.
    d.undo();
    assert_eq!(text(&d, 12), "E-4 01 FF EC3 .");
    assert!(d.model().patterns[0].tracks[0].clip.is_none());
}

#[test]
fn the_songs_effects_stay_in_the_cells() {
    let mut d = doc();
    cells(
        &mut d,
        0,
        0,
        &[
            (0, "C-4", "01", "", "F03", ""),
            (2, "", "", "", "G20", ""),
            (4, "D-4", "01", "", "E60", ""),
            (5, "", "", "", "EE1", ""),
            (8, "", "", "", "E63", ""),
            (12, "E-4", "01", "", "478", "F06"),
            (16, "", "", "", "D00", ""),
        ],
    );
    let r = to(&mut d, "notes");
    let left: Vec<String> = [0, 2, 4, 5, 8, 12, 16].map(|r| text(&d, r)).into();
    assert_eq!(
        left,
        [
            ". . . F03 .",
            ". . . G20 .",
            ". . . E60 .",
            ". . . EE1 .",
            ". . . E63 .",
            ". . . . F06",
            ". . . D00 .",
        ]
    );
    // Loops, breaks and delays are the player's: the notes are where the rows are.
    assert_eq!(
        notes(&d, 0, 0),
        [
            [0, 960, 60, 127],
            [960, 1920, 62, 127],
            [2880, 12480, 64, 127]
        ]
    );
    assert_eq!(lost(&r), [("vibrato".to_owned(), 1, 12)]);
    // What is left counts as no cells: a second time there is nothing to do.
    let r = to(&mut d, "notes");
    assert_eq!((&r["patterns"], &r["notes"]), (&json!(0), &json!(0)));
}

#[test]
fn a_delay_and_a_cut_follow_the_speed_of_any_track() {
    let mut d = doc();
    cells(&mut d, 0, 3, &[(4, "", "", "", "F03", "")]);
    cells(
        &mut d,
        0,
        0,
        &[
            (0, "C-4", "01", "", "ED3", ""),
            (8, "D-4", "01", "", "ED1", ""),
            (9, "", "", "", "EC2", ""),
        ],
    );
    to(&mut d, "notes");
    // 3 of 6 ticks, then 1 of 3, cut 2 of 3 into row 9.
    assert_eq!(
        notes(&d, 0, 0),
        [
            [120, 2000 - 120, 60, 127],
            [2000, 2160 + 160 - 2000, 62, 127]
        ]
    );
}

#[test]
fn volumes_between_notes_become_a_lane() {
    let mut d = doc();
    cells(
        &mut d,
        0,
        0,
        &[
            (0, "C-4", "01", "FF", "", ""),
            (4, "", "", "", "C20", ""),
            (8, "D-4", "01", "80", "", ""),
            (12, "", "", "", "C40", ""),
        ],
    );
    let r = to(&mut d, "notes");
    let v = points(&d, 0, 0, "volume");
    assert_eq!(v[0], (0, 1.0, true));
    assert_eq!((v[1].0, v[1].2), (960, true));
    assert!((v[1].1 - 0.5).abs() < 0.02, "{v:?}");
    assert_eq!(
        v[2],
        (1920, 1.0, true),
        "a new note starts at its own level"
    );
    assert!((v[3].1 - 2.0).abs() < 0.04, "{v:?}");
    assert_eq!(r["lanes"], json!(1));
}

#[test]
fn a_volume_slide_is_a_line() {
    let mut d = doc();
    cells(
        &mut d,
        0,
        0,
        &[
            (0, "C-4", "01", "FF", "", ""),
            (1, "", "", "", "A02", ""),
            (2, "", "", "", "A02", ""),
            (3, "", "", "", "A02", ""),
        ],
    );
    to(&mut d, "notes");
    let v = points(&d, 0, 0, "volume");
    // Five steps of 2/64 on each of three rows, and few points for it.
    let last = v.last().unwrap();
    assert!((last.1 - (1.0 - 30.0 / 64.0)).abs() < 0.02, "{v:?}");
    assert!(v.len() < 12, "{v:?}");
    assert!(
        v.windows(2)
            .all(|w| w[0].0 < w[1].0 && w[0].1 >= w[1].1 - 1e-4),
        "{v:?}"
    );
}

#[test]
fn macros_and_ramps_become_lanes() {
    let mut d = doc();
    cells(
        &mut d,
        0,
        0,
        &[
            (0, "C-4", "01", "", "", ""),
            (4, "", "", "", "M80", ""),
            (8, "", "", "", "N7F", ""),
        ],
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 16, "row1": 32, "macro": 2, "start": 0, "end": 1, "curve": "linear"}),
    );
    ok(
        &mut d,
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 40, "row1": 48, "macro": 2, "start": 0.1, "end": 0.9, "curve": "exponential"}),
    );
    let r = to(&mut d, "notes");
    let one = points(&d, 0, 0, "macro1");
    assert_eq!((one[0].0, one[1].0), (0, 960), "{one:?}");
    assert!(one[1].1 > 0.4 && one[1].1 < 0.6, "{one:?}");
    assert_eq!(points(&d, 0, 0, "macro2")[1].0, 1920);
    let three = points(&d, 0, 0, "macro3");
    let near = |tick: u32| three.iter().find(|p| p.0.abs_diff(tick) <= 240).unwrap();
    assert!(near(3840).1 < 0.05 && near(7680).1 > 0.9, "{three:?}");
    assert!((near(11520).1 - 0.9).abs() < 0.08, "{three:?}");
    assert_eq!(r["lanes"], json!(3));
    let ranges = &d.model().patterns[0].tracks[0].interpolations;
    assert!(
        ranges.as_ref().is_none_or(|l| l.is_empty()),
        "the ramps are used up"
    );
    // The exponential one bends as the format's does: a/b by equal steps, not in the middle.
    let lanes = d.lanes(0, 0).unwrap().1;
    let lane = lanes.iter().find(|l| l.about.target == "macro3").unwrap();
    assert!(
        lane.points.iter().any(|p| p.curve > 0.2),
        "{:?}",
        lane.points
    );
}

#[test]
fn what_a_clip_cannot_say_is_counted() {
    let mut d = doc();
    cells(
        &mut d,
        0,
        0,
        &[
            (0, "C-4", "01", "", "037", ""),
            (1, "", "", "", "037", ""),
            (4, "D-4", "01", "", "110", ""),
            (8, "E-4", "01", "", "305", ""),
            (12, "F-4", "02", "", "", ""),
            (16, "G-4", "01", "", "710", ""),
        ],
    );
    let r = to(&mut d, "notes");
    let mut l = lost(&r);
    l.sort();
    assert_eq!(
        l,
        [
            ("arpeggio".to_owned(), 2, 0),
            ("other instrument".to_owned(), 1, 12),
            ("pitch slide".to_owned(), 1, 4),
            ("tone portamento".to_owned(), 1, 8),
            ("tremolo".to_owned(), 1, 16),
        ]
    );
    // The note that was slid to is struck, and the other instrument's ends the one before.
    assert_eq!(
        notes(&d, 0, 0),
        [
            [0, 960, 60, 127],
            [960, 960, 62, 127],
            [1920, 960, 64, 127],
            [3840, 11520, 67, 127],
        ]
    );
}

#[test]
fn an_instrument_carried_from_the_pattern_before_is_known_and_kept() {
    let mut d = doc();
    ok(&mut d, json!({"op": "new_pattern"}));
    ok(&mut d, json!({"op": "new_pattern"}));
    for p in [1, 2] {
        ok(
            &mut d,
            json!({"op": "insert_order", "index": p, "pattern": p}),
        );
    }
    cells(&mut d, 0, 0, &[(0, "C-4", "02", "", "", "")]);
    cells(&mut d, 1, 0, &[(0, "D-4", "", "", "", "")]);
    cells(
        &mut d,
        2,
        0,
        &[(4, "E-4", "", "", "", ""), (8, "F-4", "", "", "", "")],
    );
    // The one in the middle knows it.
    assert_eq!(d.track_notes(1, 0).unwrap().instrument, Some(2));
    let r = ok(
        &mut d,
        json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "notes"}),
    );
    assert_eq!(r["instruments"], json!([2]));
    // Pattern 0 no longer hands it on: the next note that relied on it names it, once.
    assert_eq!(d.cell_numbers(1, 0, 0).unwrap()[..2], [62, 2]);
    assert_eq!(d.cell_numbers(2, 4, 0).unwrap()[..2], [64, 0]);
    // At the volume it had there, too.
    d.undo();
    cells(&mut d, 0, 0, &[(8, "", "", "80", "", "")]);
    ok(
        &mut d,
        json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "notes"}),
    );
    assert_eq!(d.cell_numbers(1, 0, 0).unwrap()[..3], [62, 2, 128]);
    assert_eq!(d.cell_numbers(2, 4, 0).unwrap()[..3], [64, 0, 0]);
    assert_eq!(d.track_notes(2, 0).unwrap().notes[0].vel, 64);
    d.undo();
    assert_eq!(d.cell_numbers(1, 0, 0).unwrap()[..2], [62, 0]);
    // All at once.
    let r = ok(
        &mut d,
        json!({"op": "convert_track", "all": true, "channel": 0, "to": "notes"}),
    );
    assert_eq!((&r["patterns"], &r["notes"]), (&json!(3), &json!(4)));
    for p in 0..3 {
        assert_eq!(clip(&d, p, 0).instrument, 2);
    }
}

#[test]
fn cells_beside_a_clip_join_it_and_give_way() {
    let mut d = doc();
    let ids = add(&mut d, 0, 0, &[[960, 480, 60, 90]]);
    cells(
        &mut d,
        0,
        0,
        &[(0, "C-4", "01", "", "", ""), (8, "E-4", "01", "", "", "")],
    );
    assert_eq!(d.track_notes(0, 0).unwrap().cell_notes, 2);
    let r = to(&mut d, "notes");
    assert_eq!(
        notes(&d, 0, 0),
        [
            [0, 960, 60, 127],
            [960, 480, 60, 90],
            [1920, 13440, 64, 127]
        ]
    );
    assert_eq!(
        clip(&d, 0, 0).notes[1].id,
        ids[0],
        "the clip's own note is the same one"
    );
    assert_eq!(r["notes"], json!(2));
}

#[test]
fn notes_become_cells() {
    let mut d = doc();
    add(
        &mut d,
        0,
        0,
        &[
            [0, 480, 60, 127],
            [480, 240, 62, 64],
            // 2 ticks of 6 late.
            [1040, 160, 64, 127],
            // Not on a tick of the speed: to the nearest row.
            [1450, 230, 65, 127],
            // Shorter than a row.
            [2400, 80, 67, 127],
            [15300, 240, 69, 127],
        ],
    );
    let r = to(&mut d, "cells");
    let got: Vec<String> = [0, 2, 3, 4, 5, 6, 7, 10, 11, 63]
        .map(|r| text(&d, r))
        .into();
    assert_eq!(
        got,
        [
            "C-4 01 . . .",
            "D-4 01 81 . .",
            "### . . . .",
            "E-4 01 . ED2 .",
            "### . . . .",
            "F-4 01 . . .",
            "### . . . .",
            "G-4 01 . EC2 .",
            ". . . . .",
            "A-4 01 . . .",
        ],
        "{r}"
    );
    assert!(d.model().patterns[0].tracks[0].clip.is_none());
    assert_eq!(
        (
            &r["notes"],
            &r["moved"],
            &r["max_move"],
            &r["cut"],
            &r["dropped"],
            &r["tracks_needed"]
        ),
        (
            &json!(6),
            &json!(2),
            &json!(180),
            &json!(1),
            &json!(0),
            &json!(0)
        ),
        "{r}"
    );
}

#[test]
fn a_chord_goes_to_empty_tracks_or_keeps_its_top() {
    let chord = [
        [0, 480, 60, 100],
        [0, 480, 64, 100],
        [0, 480, 67, 100],
        [480, 240, 72, 100],
    ];
    let make = || {
        let mut d = doc();
        add(&mut d, 0, 0, &chord);
        d
    };
    let mut d = make();
    let r = to(&mut d, "cells");
    let row = |d: &NativeDoc, r: usize| -> Vec<u32> {
        (0..4)
            .map(|t| d.cell_numbers(0, r, t).unwrap()[0])
            .collect()
    };
    assert_eq!(row(&d, 0), [67, 64, 60, 0]);
    assert_eq!(row(&d, 2), [72, 255, 255, 0]);
    assert_eq!((&r["dropped"], &r["tracks_needed"]), (&json!(0), &json!(0)));
    // One of the others is taken.
    let mut d = make();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 9, "channel": 1, "note": 40, "instrument": 1}),
    );
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 9, "channel": 3, "note": 40, "instrument": 1}),
    );
    let r = to(&mut d, "cells");
    assert_eq!(row(&d, 0), [67, 0, 64, 0]);
    assert_eq!(
        (&r["dropped"], &r["tracks_needed"]),
        (&json!(1), &json!(1)),
        "{r}"
    );
    assert_eq!(lost(&r), [("chord note".to_owned(), 1, 0)]);
    let mut d = make();
    let op =
        json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "cells", "chords": "top"});
    let r = ok(&mut d, op);
    assert_eq!(row(&d, 0), [67, 0, 0, 0]);
    assert_eq!((&r["dropped"], &r["notes"]), (&json!(2), &json!(2)));
}

#[test]
fn convert_refuses_by_name() {
    let mut d = doc();
    for (op, says) in [
        (json!({"pattern": 0, "channel": 0}), "to"),
        (json!({"pattern": 0, "channel": 0, "to": "midi"}), "midi"),
        (json!({"channel": 0, "to": "notes"}), "pattern"),
        (
            json!({"pattern": 0, "all": true, "channel": 0, "to": "notes"}),
            "all",
        ),
        (
            json!({"pattern": 0, "channel": 9, "to": "notes"}),
            "track 9",
        ),
        (
            json!({"pattern": 0, "channel": 0, "to": "cells", "chords": "all"}),
            "all",
        ),
        (
            json!({"pattern": 0, "channel": 0, "to": "cells", "tracks": 3}),
            "tracks",
        ),
    ] {
        let mut o = json!({"op": "convert_track"});
        o.as_object_mut()
            .unwrap()
            .extend(op.as_object().unwrap().clone());
        let e = err(&mut d, o);
        assert!(e.contains(says), "{op}: {e}");
    }
}

/// What notes and cells can both say goes there and back unchanged.
#[test]
fn there_and_back_is_the_same() {
    for seed in 1..=60u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut d = doc();
        let speed = [3, 4, 5, 6, 8, 12][rng.below(6)];
        ok(&mut d, json!({"op": "set_speed", "speed": speed}));
        let mut list = Vec::new();
        let mut row = rng.below(3) as u32;
        while row < 64 {
            let tick = 240 / speed;
            let late = if rng.one(3) {
                rng.below(speed as usize) as u32
            } else {
                0
            };
            let start = row * 240 + late * tick;
            let rows = 1 + rng.below(6) as u32;
            // To a row's start (a key off or the next note), or a cut inside the first row.
            let end = if late == 0 && rng.one(4) {
                start + (1 + rng.below(speed as usize - 1) as u32) * tick
            } else {
                (row + rows) * 240
            };
            list.push([
                start,
                end.min(64 * 240) - start,
                1 + rng.below(119) as u32,
                1 + rng.below(127) as u32,
            ]);
            // (A key off and a late note have no room in one row.)
            row += rows + 1 + rng.below(3) as u32;
        }
        add(&mut d, 0, 0, &list);
        let before = notes(&d, 0, 0);
        let r = to(&mut d, "cells");
        assert_eq!(
            (&r["moved"], &r["dropped"]),
            (&json!(0), &json!(0)),
            "seed {seed}: {r}"
        );
        let r = to(&mut d, "notes");
        assert!(lost(&r).is_empty(), "seed {seed}: {r}");
        assert_eq!(notes(&d, 0, 0), before, "seed {seed}, speed {speed}");
        assert_eq!(r["lanes"], json!(0), "seed {seed}");
    }
}

#[test]
fn every_track_of_every_song_converts_both_ways() {
    let mut count = (0, 0);
    for (name, mut d) in songs() {
        let start = d.to_bytes().unwrap();
        let steps = d.info()["undo_steps"].as_u64().unwrap();
        for t in 0..d.tracks() {
            let dry = ok(
                &mut d,
                json!({"op": "convert_track", "all": true, "channel": t, "to": "notes", "dry": true}),
            );
            let mut done = ok(
                &mut d,
                json!({"op": "convert_track", "all": true, "channel": t, "to": "notes"}),
            );
            done.as_object_mut().unwrap().remove("changed");
            assert_eq!(dry, done, "{name}, track {t}");
            count.0 += done["notes"].as_u64().unwrap();
            super::random::check(&d, &name);
        }
        for t in 0..d.tracks() {
            let done = ok(
                &mut d,
                json!({"op": "convert_track", "all": true, "channel": t, "to": "cells", "chords": "top"}),
            );
            count.1 += done["notes"].as_u64().unwrap();
        }
        super::random::check(&d, &name);
        while d.info()["undo_steps"].as_u64().unwrap() > steps {
            d.undo().unwrap();
        }
        assert!(
            d.to_bytes().unwrap() == start,
            "{name}: undo gives the file back"
        );
    }
    assert!(count.0 > 500 && count.1 > 500, "{count:?}");
}

/// The real sequencer plays every committed song; each note it strikes on a pattern's first
/// visit is in the notes that pattern's track is shown as.
#[test]
fn the_notes_of_cells_are_the_ones_the_song_plays() {
    use cubed_tracker::native::{
        NativeCommand, NativeCtx, NativeObserver, NativeOptions, NativePlayer, NativeProgram,
    };
    #[derive(Default)]
    struct Heard(Vec<(usize, usize, usize, u8, f64, u8)>);
    impl NativeObserver for Heard {
        fn command(&mut self, ctx: &NativeCtx, c: &NativeCommand) {
            if let NativeCommand::NoteOn { midi, velocity, .. } = c {
                self.0.push((
                    ctx.order,
                    ctx.track,
                    ctx.row,
                    ctx.instrument,
                    *midi,
                    *velocity,
                ));
            }
        }
    }
    let (mut same, mut other_level) = (0, 0);
    for (name, d) in songs() {
        let options = NativeOptions {
            looped: false,
            daw_pitch: false,
        };
        let program = NativeProgram::build(&d.song()).unwrap();
        let mut player = NativePlayer::new(program, 48_000.0, options);
        let mut heard = Heard::default();
        player.play(0);
        player.advance_to(48_000 * 600, &mut heard);
        let orders = d.orders();
        for (order, track, row, instrument, midi, velocity) in heard.0 {
            let Some(&pattern) = orders.get(order) else {
                continue;
            };
            if orders.iter().position(|p| *p == pattern) != Some(order) {
                continue;
            }
            let t = d.track_notes(pattern, track).unwrap();
            // A note cut on the tick it starts is not heard and is no note of a clip.
            let cell = d.cell_text(pattern, row, track).unwrap_or_default();
            let cut = |c: &Option<String>| matches!(c.as_deref(), Some("EC0" | "K00"));
            if cut(&cell.macro_) || cut(&cell.macro2) {
                continue;
            }
            if t.instrument != Some(instrument) || !(0.0..=127.0).contains(&midi) {
                continue;
            }
            let there = t
                .notes
                .iter()
                .find(|n| n.pitch == midi as u8 && n.tick as usize / 240 == row);
            let n = there.unwrap_or_else(|| {
                panic!("{name}: pattern {pattern}, track {track}, row {row}: no note {midi}")
            });
            // (A note struck silent is a full one under a lane at 0.)
            let level = if velocity == 0 { 127 } else { velocity };
            if n.vel == level {
                same += 1;
            } else {
                other_level += 1;
                println!(
                    "{name}: pattern {pattern}, track {track}, row {row}: {} for {level}",
                    n.vel
                );
            }
        }
    }
    println!("{same} notes the same, {other_level} of another level");
    assert!(
        same > 300 && other_level * 100 <= same,
        "{same} {other_level}"
    );
}

/// A chord is not laid on an empty track whose lane would then move its notes.
#[test]
fn a_chord_leaves_an_empty_track_with_a_lane_alone() {
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 240, 60, 100], [0, 240, 64, 100]]);
    ok(
        &mut d,
        json!({"op": "edit_lane", "pattern": 0, "channel": 1, "target": "pitch", "add": [[0, 5]]}),
    );
    ok(
        &mut d,
        json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "cells", "chords": "tracks"}),
    );
    let note = |t: usize| d.cell_text(0, 0, t).and_then(|c| c.note.clone());
    assert!(note(0).is_some());
    assert_eq!(note(1), None, "its lane would bend the note");
    assert!(note(2).is_some());
    assert_eq!(points(&d, 0, 1, "pitch").len(), 1);
}

/// Cells turned into notes and back are played by the real sequencer as the cells they were:
/// the same strikes at the same times, and each note over at the same time.
#[test]
fn cells_that_were_notes_for_a_while_play_as_before() {
    use cubed_tracker::native::{
        NativeCommand, NativeCtx, NativeObserver, NativeOptions, NativePlayer, NativeProgram,
    };
    /// `(track, ms, pitch, velocity, end in ms)` of every note.
    #[derive(Default)]
    struct Heard(Vec<(usize, i64, i64, u8, Option<i64>)>);
    impl NativeObserver for Heard {
        fn command(&mut self, ctx: &NativeCtx, c: &NativeCommand) {
            let ms = (ctx.time * 1e3).round() as i64;
            let over = match c {
                NativeCommand::NoteOn { .. } | NativeCommand::NoteOff { .. } => true,
                // (Of these cells only a cut.)
                NativeCommand::Volume { volume, .. } => *volume == 0.0,
                _ => return,
            };
            let mut ours = self.0.iter_mut().rev();
            let last = ours.find(|n| n.0 == ctx.track);
            if let Some(last) = last.filter(|n| over && n.4.is_none()) {
                last.4 = Some(ms);
            }
            if let NativeCommand::NoteOn { midi, velocity, .. } = c {
                self.0
                    .push((ctx.track, ms, midi.round() as i64, *velocity, None));
            }
        }
    }
    let played = |d: &NativeDoc| {
        let options = NativeOptions {
            looped: false,
            daw_pitch: false,
        };
        let mut player =
            NativePlayer::new(NativeProgram::build(&d.song()).unwrap(), 48_000.0, options);
        let mut heard = Heard::default();
        player.play(0);
        player.advance_to(48_000 * 120, &mut heard);
        heard.0
    };
    let (mut whole, mut struck) = (0, 0);
    for seed in 1..=400u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut d = doc();
        let mut speed = [2, 3, 5, 6, 7, 9, 16][rng.below(7)];
        ok(&mut d, json!({"op": "set_speed", "speed": speed}));
        let mut list = Vec::new();
        for row in 0..64 {
            if rng.one(12) {
                // (The speed is set on another track.)
                speed = [2, 3, 6, 10][rng.below(4)];
                ok(
                    &mut d,
                    json!({"op": "set_cell", "pattern": 0, "row": row, "channel": 3, "effect": 15, "param": speed}),
                );
            }
            if !rng.one(3) {
                continue;
            }
            let note = if rng.one(5) {
                "###".to_owned()
            } else {
                format!(
                    "{}-{}",
                    ["C", "D", "E", "G"][rng.below(4)],
                    2 + rng.below(4)
                )
            };
            let late = 1 + rng.below((speed as usize + 1).min(15));
            let effect = match rng.below(5) {
                0 => format!("ED{late:X}"),
                1 => format!("EC{late:X}"),
                _ => String::new(),
            };
            let volume = if rng.one(3) {
                format!("{:02X}", 2 * (1 + rng.below(127)))
            } else {
                String::new()
            };
            list.push((row, note, volume, effect));
        }
        for (row, note, volume, effect) in &list {
            let instrument = if note == "###" { "" } else { "01" };
            cells(
                &mut d,
                0,
                0,
                &[(*row, note, instrument, volume, effect, "")],
            );
        }
        let before = played(&d);
        let there = to(&mut d, "notes");
        if !lost(&there).is_empty() || there["lanes"] != json!(0) {
            continue;
        }
        let back = to(&mut d, "cells");
        let said = (&back["moved"], &back["dropped"], &back["lost"]);
        if said != (&json!(0), &json!(0), &json!([])) {
            continue;
        }
        let after = played(&d);
        whole += 1;
        struck += before.len();
        assert_eq!(after, before, "seed {seed}: {there} {back} {list:?}");
    }
    println!("{whole} tracks, {struck} notes the same");
    assert!(whole > 50 && struck > 500, "{whole}, {struck}");
}
