//! `live_edits_of`: what a playing song takes without being built again.

use super::*;
use cubed_tracker::native::{pack, unpack};

fn cell_edit(d: &NativeDoc) -> Vec<LiveEdit> {
    d.live_edits().expect("a live edit")
}

#[test]
fn a_cell_edit_is_live_with_the_exact_live_cell() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 2, "cell": [60, 1, 0x40, 10, 0x20, 11, 5]}),
    );
    assert_eq!(
        cell_edit(&d),
        vec![LiveEdit::Cell {
            pattern: 0,
            track: 2,
            row: 4,
            cell: LiveCell {
                note: 60,
                instrument: 1,
                volume: Some(0x40),
                effect: b'A',
                param: 0x20,
                effect2: b'B',
                param2: 5
            },
        }]
    );
    // The mixer's wire: the SongCell fields of the exact pack of the spec.
    let LiveEdit::Cell { cell, .. } = cell_edit(&d)[0] else {
        unreachable!()
    };
    let packed = pack(&cell);
    assert_eq!(
        (
            packed.note,
            packed.instrument,
            packed.volume,
            packed.effect,
            packed.param
        ),
        (60, 1, 0x40, b'A', 0x20)
    );
    assert_eq!(packed.period, 0x8000 | (b'B' as u16) << 8 | 5);
    assert_eq!(unpack(&packed), cell);
}

#[test]
fn the_extremes_of_every_field_travel_exactly() {
    let mut d = doc();
    // effect2 35 (Z), param2 255, volume `00` (Some(0)) against no volume, MIDI 0 as note 128, key off.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "cell": [256, 130, 256, 35, 255, 35, 255]}),
    );
    let LiveEdit::Cell { cell, .. } = cell_edit(&d)[0] else {
        unreachable!()
    };
    assert_eq!(
        cell,
        LiveCell {
            note: 128,
            instrument: 130,
            volume: Some(0),
            effect: b'Z',
            param: 255,
            effect2: b'Z',
            param2: 255
        }
    );
    assert_eq!(unpack(&pack(&cell)), cell);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "cell": [255, 0, 0, 0, 0, 0, 0]}),
    );
    let LiveEdit::Cell { cell, .. } = cell_edit(&d)[0] else {
        unreachable!()
    };
    assert_eq!(
        cell,
        LiveCell {
            note: 255,
            ..LiveCell::default()
        }
    );
    assert_eq!(cell.volume, None, "no volume is not `00`");
    assert_ne!(pack(&cell).period & 0x8000, 0x8000);
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "cell": [127, 1, 1, 0, 1, 0, 0]}),
    );
    let LiveEdit::Cell { cell, .. } = cell_edit(&d)[0] else {
        unreachable!()
    };
    assert_eq!(
        (cell.note, cell.effect, cell.param),
        (127, b'0', 1),
        "the letter 0 with a parameter is an arpeggio"
    );
    // Every field's extreme in turn.
    for note in [0u8, 1, 60, 127, 128, 255] {
        for instrument in [0u8, 1, 130] {
            for volume in [None, Some(0u8), Some(1), Some(255)] {
                let lc = LiveCell {
                    note,
                    instrument,
                    volume,
                    effect: b'0',
                    param: 1,
                    effect2: b'Z',
                    param2: 255,
                };
                assert_eq!(unpack(&pack(&lc)), lc);
            }
        }
    }
}

#[test]
fn every_effect_letter_and_parameter_in_both_columns_is_live_exact() {
    let mut d = doc();
    let mut program = fresh_program(&d);
    for effect in 0..36u32 {
        for param in (0..256u32).step_by(5).chain([255]) {
            for column in 0..2 {
                let cell = if column == 0 {
                    [60, 1, 0, effect, param, 0, 0]
                } else {
                    [60, 1, 0, 0, 0, effect, param]
                };
                let was = d.cell_numbers(0, 1, 0).unwrap();
                ok(
                    &mut d,
                    json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "cell": cell}),
                );
                let edits = d
                    .live_edits()
                    .unwrap_or_else(|| panic!("{cell:?} is not live"));
                if was == cell {
                    assert!(edits.is_empty(), "the same cell is nothing to send");
                    continue;
                }
                let [LiveEdit::Cell { cell: lc, .. }] = edits[..] else {
                    panic!("{edits:?}")
                };
                let (e, p) = if column == 0 {
                    (lc.effect, lc.param)
                } else {
                    (lc.effect2, lc.param2)
                };
                if effect == 0 && param == 0 {
                    assert_eq!((e, p), (0, 0));
                } else {
                    assert_eq!(
                        e as char,
                        "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"
                            .chars()
                            .nth(effect as usize)
                            .unwrap()
                    );
                    assert_eq!(p as u32, param);
                }
                assert!(apply_live(&mut program, &d));
                assert_eq!(program, fresh_program(&d), "{cell:?}");
            }
        }
    }
}

#[test]
fn the_players_program_after_live_cells_is_a_fresh_build_of_the_edited_song() {
    let mut d = doc();
    ok(&mut d, json!({"op": "new_pattern"}));
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 1, "pattern": 1}),
    );
    let mut program = fresh_program(&d);
    let ops = [
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "cell": [60, 1, 0, 3, 0x20, 0, 0]}),
        json!({"op": "set_cell", "pattern": 1, "row": 7, "channel": 0, "cell": [62, 1, 0, 3, 0, 0, 0]}),
        json!({"op": "set_cell", "pattern": 0, "row": 9, "channel": 2, "cell": [64, 2, 0x10, 22, 0x80, 15, 0x20]}),
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 9}),
        json!({"op": "paste", "pattern": 1, "row": 0, "channel": 1, "cells": [[[60, 3, 0, 0, 0, 0, 0], [61, 0, 0, 12, 0x40, 0, 0]]]}),
        json!({"op": "transpose", "pattern": 1, "row0": 0, "row1": 63, "semitones": 7, "clamp": true}),
        json!({"op": "set_cell", "pattern": 0, "row": 2, "channel": 0, "note": 255}),
        json!({"op": "batch", "ops": [
            {"op": "set_cell", "pattern": 0, "row": 3, "channel": 0, "cell": [48, 1, 0, 0, 0, 0, 0]},
            {"op": "set_cell", "pattern": 1, "row": 3, "channel": 0, "cell": [48, 1, 0, 0, 0, 0, 0]},
        ]}),
        json!({"op": "undo"}),
        json!({"op": "undo"}),
        json!({"op": "redo"}),
    ];
    let mut lived = 0;
    for op in ops {
        ok(&mut d, op.clone());
        if apply_live(&mut program, &d) {
            lived += 1;
        } else {
            program = fresh_program(&d);
        }
        assert_eq!(program, fresh_program(&d), "after {op}");
    }
    assert_eq!(lived, 11, "every one of these is a live edit");
}

#[test]
fn text_a_live_cell_cannot_carry_is_a_rebuild() {
    let mut d = doc();
    // `M.5` is macro 0 at 0x05; the numbers M05 would play macro 0 at 0x50.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "note": 60, "text": {"macro": "M.5"}}),
    );
    assert_eq!(d.live_edits(), None);
    // A note past 127, as the number or the text.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 0, "note": 130}),
    );
    assert_eq!(d.live_edits(), None);
    // The instrument text `00` names no slot but states one.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 2, "channel": 0, "note": 60, "text": {"instrument": "00"}}),
    );
    assert_eq!(d.live_edits(), None);
    // The first column of a cell with an imported raw effect byte.
    // Text that only differs in spelling from what a live cell says is live: the player parses both alike.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 3, "channel": 0, "note": 60, "text": {"macro": "a40", "volume": "4."}}),
    );
    assert!(d.live_edits().is_some());
    // A letter that is no effect plays nothing either way.
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 4, "channel": 0, "note": 60, "effect": "I", "param": 0x40}),
    );
    assert!(d.live_edits().is_some());
    // One non-exact cell makes the whole edit a rebuild.
    let e = ok(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "set_cell", "pattern": 0, "row": 5, "channel": 0, "note": 60},
            {"op": "set_cell", "pattern": 0, "row": 6, "channel": 0, "note": 131},
        ]}),
    );
    assert_eq!(e["results"].as_array().unwrap().len(), 2);
    assert_eq!(d.live_edits(), None);
}

#[test]
fn the_shape_of_the_song_is_a_rebuild() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    for op in [
        json!({"op": "new_pattern"}),
        json!({"op": "duplicate_pattern", "pattern": 0}),
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 32}),
        json!({"op": "set_channels", "count": 9}),
        json!({"op": "insert_order", "index": 1, "pattern": 0}),
        json!({"op": "move_order", "from": 0, "to": 1}),
        json!({"op": "delete_order", "index": 1}),
        json!({"op": "set_speed", "speed": 5}),
        json!({"op": "set_tempo", "tempo": 150}),
        json!({"op": "add_interpolation", "pattern": 0, "channel": 0, "row0": 1, "row1": 4, "macro": 0, "start": 0.0, "end": 1.0}),
        json!({"op": "clear_interpolations", "pattern": 0, "channel": 0}),
        json!({"op": "add_instrument", "name": "y"}),
        json!({"op": "clear_instrument", "instrument": 2}),
        json!({"op": "set_instrument", "instrument": 1, "patch_json": patch("z")}),
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "add_node", "type": "lfo"}}),
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_voices", "count": 4}}),
        json!({"op": "delete_pattern", "pattern": 1}),
    ] {
        // Every one is valid here: an op that is refused would test nothing.
        d.apply(&op).unwrap_or_else(|e| panic!("{op}: {e}"));
        assert_eq!(d.live_edits(), None, "{op}");
    }
    // A parameter is not.
    let osc = node_of(&d, 1, "oscillator");
    ok(
        &mut d,
        json!({"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.2}}),
    );
    assert!(d.live_edits().is_some());
    // Undo of a structure edit is a rebuild, undo of a parameter is not... a patch swap is.
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.live_edits(), None, "the patch text is back: build again");
}

#[test]
fn what_nobody_hears_is_live_with_nothing_to_send() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    for op in [
        json!({"op": "set_title", "title": "t"}),
        json!({"op": "set_author", "author": "a"}),
        json!({"op": "set_pattern_name", "pattern": 0, "name": "p"}),
        json!({"op": "set_channel", "channel": 0, "name": "n", "color": "#abcdef"}),
        json!({"op": "set_instrument", "instrument": 1, "name": "renamed"}),
        json!({"op": "set_instrument", "instrument": 1, "bank_name": "bank"}),
    ] {
        ok(&mut d, op.clone());
        assert_eq!(d.live_edits(), Some(vec![]), "{op}");
    }
}

#[test]
fn parameters_volumes_and_cells_come_in_that_order_and_the_last_parameter_wins() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    ok(&mut d, json!({"op": "add_instrument", "name": "y"}));
    let osc = node_of(&d, 1, "oscillator");
    ok(
        &mut d,
        json!({"op": "batch", "ops": [
            {"op": "set_cell", "pattern": 0, "row": 0, "channel": 0, "cell": [60, 1, 0, 0, 0, 0, 0]},
            {"op": "set_instrument", "instrument": 2, "volume": 0.5},
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.1}},
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": 0.9}},
            {"op": "patch_op", "instrument": 1, "patch_edit": {"op": "set_param", "id": osc, "key": "detune_cents", "value": 5}},
        ]}),
    );
    let live = d.live_edits().unwrap();
    assert_eq!(live.len(), 4, "{live:?}");
    assert!(
        matches!(live[0], LiveEdit::PatchParam { instrument: 1, edit } if (edit.value - 0.9).abs() < 1e-6)
    );
    assert!(matches!(
        live[1],
        LiveEdit::PatchParam { instrument: 1, .. }
    ));
    assert_eq!(
        live[2],
        LiveEdit::PatchParam {
            instrument: 2,
            edit: ParamEdit::gain(0.5)
        }
    );
    assert!(matches!(live[3], LiveEdit::Cell { .. }));
}

#[test]
fn more_than_1024_cells_in_one_edit_is_a_rebuild() {
    let mut d = NativeDoc::new(&NewSong {
        rows: 256,
        ..NewSong::default()
    })
    .unwrap();
    let cells = |rows: usize| -> Value {
        Value::Array(
            (0..rows)
                .map(|_| Value::Array((0..8).map(|c| json!([60 + c, 1, 0, 0, 0, 0, 0])).collect()))
                .collect(),
        )
    };
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 0, "channel": 0, "cells": cells(128)}),
    );
    assert_eq!(cell_edit(&d).len(), 1024, "exactly the most a change lists");
    assert!(!d.last_changes().cells_overflow);
    let different: Value = Value::Array(
        (0..129)
            .map(|_| Value::Array((0..8).map(|c| json!([70 + c, 2, 0, 0, 0, 0, 0])).collect()))
            .collect(),
    );
    ok(
        &mut d,
        json!({"op": "paste", "pattern": 0, "row": 0, "channel": 0, "cells": different}),
    );
    assert!(d.last_changes().cells_overflow);
    assert_eq!(d.live_edits(), None);
    ok(
        &mut d,
        json!({"op": "clear_range", "pattern": 0, "row0": 0, "row1": 255}),
    );
    assert_eq!(d.live_edits(), None);
}

#[test]
fn undo_and_redo_of_cells_and_volumes_are_live_too() {
    let mut d = doc();
    ok(&mut d, json!({"op": "add_instrument", "name": "x"}));
    set(&mut d, 0, 3, 1, [60, 1, 0, 0, 0, 0, 0]);
    ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": 1, "volume": 0.4}),
    );
    let mut program = fresh_program(&d);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(
        d.live_edits(),
        Some(vec![LiveEdit::PatchParam {
            instrument: 1,
            edit: ParamEdit::gain(1.0)
        }])
    );
    ok(&mut d, json!({"op": "undo"}));
    let LiveEdit::Cell {
        cell,
        pattern,
        track,
        row,
    } = d.live_edits().unwrap()[0]
    else {
        unreachable!()
    };
    assert_eq!((pattern, track, row), (0, 1, 3));
    assert_eq!(cell, LiveCell::default(), "the cell is empty again");
    assert!(apply_live(&mut program, &d));
    assert_eq!(program, fresh_program(&d));
    ok(&mut d, json!({"op": "redo"}));
    assert!(apply_live(&mut program, &d));
    assert_eq!(program, fresh_program(&d));
}

#[test]
fn a_live_edit_op_reads_as_json() {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_cell", "pattern": 0, "row": 1, "channel": 3, "cell": [60, 1, 64, 10, 32, 0, 0]}),
    );
    let r = ok(&mut d, json!({"op": "live_edits"}));
    assert_eq!(r["edits"][0]["kind"], "cell");
    assert_eq!(r["edits"][0]["cell"]["effect"], b'A');
    assert_eq!(r["edits"][0]["channel"], 3);
    ok(&mut d, json!({"op": "new_pattern"}));
    assert_eq!(
        ok(&mut d, json!({"op": "live_edits"}))["edits"],
        Value::Null
    );
}
