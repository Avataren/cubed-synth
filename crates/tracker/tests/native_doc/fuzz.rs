//! Random sessions: every op leaves the document consistent, a refused op
//! changes nothing, a live edit keeps the player's program equal to a fresh
//! build, and undoing everything gives the song back to the byte.

use super::*;

/// What a session checks as it goes.
pub struct Options {
    /// Compare the incrementally edited program with a fresh build every this many ops.
    pub compare_every: usize,
    /// Percent of ops that touch a patch (a patch can be megabytes).
    pub patch_percent: usize,
    /// Compare the whole song after a refused op (not just the revision).
    pub deep_refusals: bool,
    /// The menu also has `begin_group`/`end_group` (a group stays open for a
    /// few ops), `patch_query` and the structural patch ops (nodes, names,
    /// voices), and a batch may hold patch ops and the ops a batch refuses.
    pub rich: bool,
    /// After every edit that made a step of its own (and every group that
    /// closes) undo it and redo it: undo must give the song back as it was
    /// before and redo as it was after, to the text of every patch.
    pub step_undo: bool,
}

pub struct Stats {
    pub ok: usize,
    pub refused: usize,
    pub live: usize,
    pub rebuilt: usize,
    pub undone: usize,
}

fn pick_pattern(d: &NativeDoc, rng: &mut Rng) -> usize {
    rng.below(d.pattern_count())
}

fn rows_of(d: &NativeDoc, p: usize) -> usize {
    d.pattern_rows(p).unwrap_or(1)
}

fn random_cell(rng: &mut Rng, slots: usize) -> Value {
    let note = match rng.below(10) {
        0 => 0,
        1 => 255,
        2 => 256,
        3 => 128 + rng.below(4),
        _ => 1 + rng.below(127),
    };
    let volume = match rng.below(5) {
        0 => 256,
        1 => 0,
        _ => rng.below(256),
    };
    json!([
        note,
        rng.below(slots + 1),
        volume,
        if rng.chance(50) { rng.below(36) } else { 0 },
        rng.below(256),
        if rng.chance(30) { rng.below(36) } else { 0 },
        rng.below(256)
    ])
}

fn filled_slots(d: &NativeDoc) -> Vec<usize> {
    d.instruments()["instruments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["n"].as_u64().unwrap() as usize)
        .collect()
}

/// One random op as JSON (it may well be refused).
fn random_op(d: &NativeDoc, rng: &mut Rng, patch_percent: usize, rich: bool) -> Value {
    let p = pick_pattern(d, rng);
    let rows = rows_of(d, p);
    let tracks = d.tracks();
    let row = rng.below(rows);
    let row1 = (row + rng.below(8)).min(rows - 1);
    let ch = rng.below(tracks);
    let ch1 = (ch + rng.below(3)).min(tracks - 1);
    let slots = filled_slots(d);
    let slot_count = slots.len();
    if rng.chance(patch_percent) && !slots.is_empty() {
        let n = slots[rng.below(slots.len())];
        let info = d.instrument(n).unwrap();
        let osc = info["nodes"]
            .as_array()
            .and_then(|nodes| nodes.iter().find(|x| x["type"] == "oscillator"))
            .and_then(|x| x["id"].as_str());
        let group = if rng.chance(50) {
            json!("drag")
        } else {
            Value::Null
        };
        let nodes: Vec<String> = info["nodes"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x["id"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        return match (rng.below(if rich { 11 } else { 4 }), osc) {
            (0, Some(osc)) => {
                json!({"op": "patch_op", "instrument": n, "group": group,
                "patch_edit": {"op": "set_param", "id": osc, "key": "gain", "value": rng.below(100) as f64 / 100.0}})
            }
            (1, _) => {
                json!({"op": "patch_op", "instrument": n, "patch_edit": {"op": "set_macro", "index": rng.below(4), "value": rng.below(100) as f64 / 100.0}})
            }
            (2, _) => {
                json!({"op": "set_instrument", "instrument": n, "volume": rng.below(250) as f64 / 100.0})
            }
            (4, _) => {
                let q = ["history", "wavetable_presets", "nope", "sample_info"][rng.below(4)];
                json!({"op": "patch_query", "instrument": n, "question": {"query": q}})
            }
            (5, _) => {
                let ty = ["oscillator", "filter", "lfo", "delay", "chorus", "noise"][rng.below(6)];
                json!({"op": "patch_op", "instrument": n, "patch_edit": {"op": "add_node", "type": ty}})
            }
            (6, _) if !nodes.is_empty() => {
                let id = &nodes[rng.below(nodes.len())];
                json!({"op": "patch_op", "instrument": n, "patch_edit": {"op": "remove_node", "id": id}})
            }
            (7, _) => {
                json!({"op": "patch_op", "instrument": n, "patch_edit": {"op": "set_name", "name": format!("p{}", rng.below(20))}})
            }
            (8, _) if !nodes.is_empty() => {
                let id = &nodes[rng.below(nodes.len())];
                json!({"op": "patch_op", "instrument": n, "patch_edit": {"op": "rename_node", "id": id, "name": format!("r{}", rng.below(9))}})
            }
            (9, _) => {
                json!({"op": "patch_op", "instrument": n, "patch_edit": {"op": "set_voices", "count": 1 + rng.below(8)}})
            }
            (10, _) => {
                json!({"op": "set_instrument", "instrument": n, "name": format!("n{}", rng.below(50)), "volume": rng.below(250) as f64 / 100.0})
            }
            _ => {
                json!({"op": "set_instrument", "instrument": n, "name": format!("n{}", rng.below(50))})
            }
        };
    }
    match rng.below(36) {
        0..=5 => {
            json!({"op": "set_cell", "pattern": p, "row": row, "channel": ch, "cell": random_cell(rng, slot_count.max(2))})
        }
        6 => {
            json!({"op": "set_cell", "pattern": p, "row": row, "channel": ch, "note": rng.below(130), "volume": rng.below(257)})
        }
        7 => {
            json!({"op": "set_cell", "pattern": p, "row": row, "channel": ch, "effect": rng.below(36), "instrument": rng.below(3)})
        }
        8 => {
            let m = ["M.5", "M40", "N80", "A10", "0..", "E52"][rng.below(6)];
            let v = ["4.", "FF", "00", ".."][rng.below(4)];
            json!({"op": "set_cell", "pattern": p, "row": row, "channel": ch, "text": {"macro": m, "volume": v}})
        }
        9 | 10 => {
            let columns: Vec<&str> = [
                vec!["note"],
                vec!["instrument", "volume"],
                vec!["effect"],
                vec!["effect2", "note"],
                vec!["note", "instrument", "volume", "effect", "effect2"],
            ][rng.below(5)]
            .clone();
            json!({"op": "clear_range", "pattern": p, "row0": row, "row1": row1, "channel0": ch, "channel1": ch1, "columns": columns})
        }
        11 => {
            json!({"op": "insert_row", "pattern": p, "row": row, "count": 1 + rng.below(4), "channel0": ch, "channel1": ch1})
        }
        12 => json!({"op": "delete_row", "pattern": p, "row": row, "count": 1 + rng.below(4)}),
        13 => {
            json!({"op": "transpose", "pattern": p, "row0": row, "row1": row1, "channel0": ch, "channel1": ch1, "semitones": rng.below(25) as i64 - 12, "clamp": rng.chance(70)})
        }
        14 | 15 => {
            let clip = d
                .copy_range(Region {
                    pattern: p,
                    row0: row,
                    row1,
                    channel0: ch,
                    channel1: ch1,
                })
                .unwrap()
                .to_json();
            let q = pick_pattern(d, rng);
            json!({"op": "paste", "pattern": q, "row": rng.below(rows_of(d, q)), "channel": rng.below(tracks), "cells": clip,
                "mode": if rng.chance(50) { "mix" } else { "overwrite" }})
        }
        16 => {
            json!({"op": "set_pattern_rows", "pattern": p, "rows": 1 + rng.below(80), "force": rng.chance(70)})
        }
        17 => json!({"op": "new_pattern", "rows": 4 + rng.below(60)}),
        18 => json!({"op": "duplicate_pattern", "pattern": p}),
        19 => json!({"op": "delete_pattern", "pattern": p}),
        20 => {
            json!({"op": "set_pattern_name", "pattern": p, "name": format!("pat{}", rng.below(9))})
        }
        21 => json!({"op": "set_channels", "count": 1 + rng.below(10), "force": rng.chance(80)}),
        22 => {
            json!({"op": "set_channel", "channel": ch, "name": format!("t{}", rng.below(9)), "color": "#123456"})
        }
        23 => match rng.below(4) {
            0 => {
                json!({"op": "insert_order", "index": rng.below(d.orders().len() + 1), "pattern": p})
            }
            1 => json!({"op": "delete_order", "index": rng.below(d.orders().len())}),
            2 => json!({"op": "set_order", "index": rng.below(d.orders().len()), "pattern": p}),
            _ => {
                json!({"op": "move_order", "from": rng.below(d.orders().len()), "to": rng.below(d.orders().len())})
            }
        },
        24 => {
            json!({"op": "add_interpolation", "pattern": p, "channel": ch, "row0": row, "row1": (row + 1 + rng.below(10)).min(rows - 1),
            "macro": rng.below(4), "start": rng.below(11) as f64 / 10.0, "end": rng.below(11) as f64 / 10.0})
        }
        25 => {
            json!({"op": "remove_interpolation", "pattern": p, "channel": ch, "index": rng.below(3)})
        }
        26 => json!({"op": "toggle_interpolation", "pattern": p, "channel": ch, "row": row}),
        27 => json!({"op": "interpolate", "pattern": p, "channel": ch, "row0": row, "row1": row1}),
        28 => match rng.below(4) {
            0 => json!({"op": "set_title", "title": format!("song {}", rng.below(5))}),
            1 => json!({"op": "set_author", "author": format!("a{}", rng.below(5))}),
            2 => json!({"op": "set_speed", "speed": 1 + rng.below(31)}),
            _ => json!({"op": "set_tempo", "tempo": 32 + rng.below(224)}),
        },
        29 => json!({"op": "add_instrument", "name": format!("i{}", rng.below(9))}),
        30 => json!({"op": "clear_instrument", "instrument": 1 + rng.below(6)}),
        31 => json!({"op": "copy_instrument", "from": 1 + rng.below(6)}),
        32 => {
            json!({"op": "set_instrument", "instrument": 1 + rng.below(6), "patch_json": patch("fz")})
        }
        33 => {
            let mut ops = Vec::new();
            for _ in 0..2 + rng.below(3) {
                if rich && rng.chance(4) {
                    // What a batch refuses: it is one step, so it cannot open or close a group
                    // or walk the history.
                    let op = ["begin_group", "end_group", "undo", "redo"][rng.below(4)];
                    ops.push(json!({"op": op}));
                } else {
                    ops.push(random_op(d, rng, if rich { 35 } else { 0 }, rich));
                }
            }
            json!({"op": "batch", "ops": ops})
        }
        _ => {
            json!({"op": "set_cell", "pattern": p, "row": row, "channel": ch, "cell": [0, 0, 0, 0, 0, 0, 0]})
        }
    }
}

/// Undoes the step just made and redoes it: the song must be what it was before
/// the step and what it is after it (a patch's text to the byte, as `NativeSong`
/// equality compares it).
fn check_step(d: &mut NativeDoc, before: &NativeSong, after: &NativeSong, what: &str) {
    assert!(d.can_undo(), "{what}: the step is not on the log");
    d.undo().unwrap();
    assert!(
        d.song() == *before,
        "{what}: undo does not give the song back: {}",
        first_difference(&d.song(), before)
    );
    d.redo().unwrap();
    assert!(
        d.song() == *after,
        "{what}: redo does not give the song back: {}",
        first_difference(&d.song(), after)
    );
}

/// Runs `steps` random ops on `d`, checking the invariants. The history is
/// unbounded so that everything can be undone. Every group a session opened is
/// closed when it ends.
pub fn session(d: &mut NativeDoc, rng: &mut Rng, steps: usize, o: &Options) -> Stats {
    d.set_history_limits(1_000_000, usize::MAX);
    let mut stats = Stats {
        ok: 0,
        refused: 0,
        live: 0,
        rebuilt: 0,
        undone: 0,
    };
    let mut program = NativeProgram::build(&d.song()).unwrap();
    // The groups the session has open, and the song at the start of the outermost.
    let mut groups = 0usize;
    let mut group_start: Option<(NativeSong, u64)> = None;
    for step in 0..steps {
        let op = if groups == 0 && rng.chance(12) && d.can_undo() {
            stats.undone += 1;
            json!({"op": "undo"})
        } else if groups == 0 && rng.chance(6) && d.can_redo() {
            json!({"op": "redo"})
        } else if o.rich && rng.chance(8) {
            if groups > 0 && (groups >= 2 || rng.chance(50)) {
                json!({"op": "end_group"})
            } else {
                json!({"op": "begin_group"})
            }
        } else {
            random_op(d, rng, o.patch_percent, o.rich)
        };
        let name = op["op"].as_str().unwrap_or("").to_owned();
        let revision = d.revision();
        let steps_before = d.info()["undo_steps"].as_u64().unwrap();
        let before = (o.deep_refusals || o.step_undo).then(|| d.song());
        match d.apply(&op) {
            Err(e) => {
                stats.refused += 1;
                assert_eq!(
                    d.revision(),
                    revision,
                    "{op}: refused ({e}) but the revision moved"
                );
                if let Some(b) = before.filter(|_| o.deep_refusals) {
                    assert!(
                        d.song() == b,
                        "{op}: refused ({e}) but the song changed: {}",
                        first_difference(&d.song(), &b)
                    );
                }
                // The groups are as they were: a refused op closes none and opens none.
                assert_eq!(
                    d.can_undo(),
                    groups == 0 && steps_before > 0,
                    "{op}: refused ({e}) but the groups are not as they were"
                );
            }
            Ok(_) => {
                stats.ok += 1;
                match name.as_str() {
                    "begin_group" => {
                        if groups == 0 {
                            group_start = Some((d.song(), d.revision()));
                        }
                        groups += 1;
                        continue;
                    }
                    "end_group" => {
                        if groups > 0 {
                            groups -= 1;
                            if groups == 0 && o.step_undo {
                                let (start, rev) = group_start.take().unwrap();
                                if d.revision() != rev {
                                    let end = d.song();
                                    check_step(
                                        d,
                                        &start,
                                        &end,
                                        &format!("group ending at step {step}"),
                                    );
                                }
                            }
                        }
                        continue;
                    }
                    _ => {}
                }
                if name != "patch_query" {
                    if apply_live(&mut program, d) {
                        stats.live += 1;
                    } else {
                        stats.rebuilt += 1;
                        program = NativeProgram::build(&d.song()).unwrap();
                    }
                }
                if step % o.compare_every == 0 {
                    let fresh = NativeProgram::build(&d.song()).unwrap();
                    assert!(
                        program == fresh,
                        "after {op} (step {step}): {}",
                        program_difference(&program, &fresh)
                    );
                }
                // An edit that made a step of its own is undone and redone.
                let edit = !matches!(name.as_str(), "undo" | "redo" | "patch_query");
                if o.step_undo
                    && rng.chance(35)
                    && edit
                    && groups == 0
                    && d.revision() != revision
                    && d.info()["undo_steps"].as_u64().unwrap() > steps_before
                {
                    let after = d.song();
                    check_step(
                        d,
                        before.as_ref().unwrap(),
                        &after,
                        &format!("{op} (step {step})"),
                    );
                }
            }
        }
        assert!(d.tracks() <= 32);
    }
    while groups > 0 {
        d.end_group();
        groups -= 1;
    }
    let fresh = NativeProgram::build(&d.song()).unwrap();
    assert!(
        program == fresh,
        "at the end: {}",
        program_difference(&program, &fresh)
    );
    stats
}

/// After a session: the song writes and reads back, and undo and redo walk to the
/// start and back to the end exactly.
pub fn finish(d: &mut NativeDoc, start: &NativeSong, start_bytes: &[u8], label: &str) {
    // The session may end with steps that were undone: redo them, so that "the end" is where
    // redo can take the song, and redoing everything again after undoing everything is checked.
    while d.can_redo() {
        d.redo().unwrap();
    }
    let end = d.song();
    let end_bytes = d.to_bytes().unwrap();
    let back = NativeDoc::from_bytes(&end_bytes).unwrap_or_else(|e| panic!("{label}: {e}"));
    let mut written = end.clone();
    written.version = 5;
    assert_eq!(
        back.song(),
        written,
        "{label}: write and read back: {}",
        first_difference(&back.song(), &written)
    );
    assert_eq!(
        back.to_bytes().unwrap(),
        end_bytes,
        "{label}: a fixed point"
    );
    d.validate();
    let mut undone = 0;
    while d.can_undo() {
        d.undo().unwrap();
        undone += 1;
    }
    assert_eq!(
        d.song(),
        *start,
        "{label}: {undone} steps undone: {}",
        first_difference(&d.song(), start)
    );
    assert_eq!(
        d.to_bytes().unwrap(),
        start_bytes,
        "{label}: undone to the byte"
    );
    while d.can_redo() {
        d.redo().unwrap();
    }
    assert_eq!(
        d.song(),
        end,
        "{label}: redone: {}",
        first_difference(&d.song(), &end)
    );
    assert_eq!(
        d.to_bytes().unwrap(),
        end_bytes,
        "{label}: redone to the byte"
    );
}

fn seeded_song(rng: &mut Rng) -> NativeDoc {
    let mut d = NativeDoc::new(&NewSong {
        tracks: 1 + rng.below(8),
        rows: 8 + rng.below(57),
        ..NewSong::default()
    })
    .unwrap();
    for _ in 0..1 + rng.below(3) {
        ok(&mut d, json!({"op": "add_instrument"}));
    }
    // Some cells, two patterns and an order list with a revisit.
    ok(&mut d, json!({"op": "new_pattern"}));
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 1, "pattern": 1}),
    );
    ok(
        &mut d,
        json!({"op": "insert_order", "index": 2, "pattern": 0}),
    );
    for _ in 0..rng.below(30) {
        let (p, t) = (rng.below(2), rng.below(d.tracks()));
        let r = rng.below(d.pattern_rows(p).unwrap());
        let _ = d.apply(&json!({"op": "set_cell", "pattern": p, "row": r, "channel": t, "cell": random_cell(rng, 2)}));
    }
    d.clear_history();
    d
}

/// `CUBED_FUZZ_SEEDS=<n>` (120) sessions of `CUBED_FUZZ_STEPS=<n>` (70) ops, `CUBED_FUZZ_PATCH=<percent>`
/// (8) of them on patches: more of the same
/// when looking for a rare failure (`--nocapture` prints each seed as it starts).
fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
fn random_sessions_keep_every_invariant() {
    let mut total = (0, 0, 0, 0, 0);
    let (seeds, steps) = (
        env_number("CUBED_FUZZ_SEEDS", 120),
        env_number("CUBED_FUZZ_STEPS", 70) as usize,
    );
    for seed in 1..=seeds {
        if seeds != 120 {
            eprintln!("seed {seed}");
        }
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut d = seeded_song(&mut rng);
        let (start, start_bytes) = (d.song(), d.to_bytes().unwrap());
        let s = session(
            &mut d,
            &mut rng,
            steps,
            &Options {
                compare_every: 1,
                patch_percent: env_number("CUBED_FUZZ_PATCH", 8) as usize,
                deep_refusals: true,
                rich: true,
                step_undo: true,
            },
        );
        finish(&mut d, &start, &start_bytes, &format!("seed {seed}"));
        total = (
            total.0 + s.ok,
            total.1 + s.refused,
            total.2 + s.live,
            total.3 + s.rebuilt,
            total.4 + s.undone,
        );
    }
    println!(
        "fuzz: {} ok, {} refused, {} live, {} rebuilt, {} undos",
        total.0, total.1, total.2, total.3, total.4
    );
    assert!(
        seeds < 120 || (total.0 > 3000 && total.2 > 1000 && total.3 > 500),
        "{total:?}: the menu reaches every kind of edit"
    );
}
