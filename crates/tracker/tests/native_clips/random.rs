//! Long random sessions: after every step the clips keep their rules, and undoing and doing
//! again gives equal songs with equal ids and revs.

use cubed_tracker::native::Play;

use super::*;

/// The rules every clip and lane keeps after edits.
pub fn check(d: &NativeDoc, what: &str) {
    let song = d.model();
    let mut ids = std::collections::HashSet::new();
    let mut revs = std::collections::HashSet::new();
    for (pi, p) in song.patterns.iter().enumerate() {
        for (ti, t) in p.tracks.iter().enumerate() {
            let at = format!("{what}: pattern {pi}, track {ti}");
            if let Some(c) = &t.clip {
                assert!(revs.insert(c.rev) && c.rev > 0, "{at}: rev {}", c.rev);
                assert!(
                    c.notes.len() <= 4096 && (1..=130).contains(&c.instrument),
                    "{at}"
                );
                let place = |n: &Note| (n.tick, n.pitch, n.play.string);
                assert!(
                    c.notes.windows(2).all(|w| place(&w[0]) < place(&w[1])),
                    "{at}: in order, one of a pitch and a string on a tick"
                );
                for n in &c.notes {
                    assert!(n.id > 0 && ids.insert(n.id), "{at}: id {}", n.id);
                    assert!(
                        (1..=61440).contains(&n.len) && n.pitch < 128 && (1..128).contains(&n.vel),
                        "{at}: {n:?}"
                    );
                }
                assert!(no_overlap(&c.notes), "{at}: overlapping notes");
                assert!(c.notes.iter().all(|n| {
                    // (What an object can say: it is read back from the file.)
                    Play::from_json(&n.play.to_json()).is_ok()
                }));
            }
            if let Some(l) = &t.lanes {
                assert!(revs.insert(l.rev) && l.rev > 0, "{at}: rev {}", l.rev);
                assert!(
                    !l.list.is_empty() || !l.kept.is_empty(),
                    "{at}: no empty lanes"
                );
                for lane in &l.list {
                    assert!(
                        !lane.points.is_empty() && lane.points.len() <= 2048,
                        "{at}: {}",
                        lane.target
                    );
                    assert!(
                        lane.points.windows(2).all(|w| w[0].tick < w[1].tick),
                        "{at}: {}",
                        lane.target
                    );
                    for p in &lane.points {
                        assert!(p.id > 0 && ids.insert(p.id), "{at}: id {}", p.id);
                        assert!(p.value.is_finite() && p.curve.abs() <= 1.0, "{at}: {p:?}");
                        assert!(!p.hold || p.curve == 0.0, "{at}: {p:?}");
                    }
                }
            }
        }
    }
}

/// No two notes of a pitch overlap, but on two strings.
pub fn no_overlap(notes: &[Note]) -> bool {
    let mut held: Vec<Vec<&Note>> = vec![Vec::new(); 128];
    notes.iter().all(|n| {
        let held = &mut held[n.pitch as usize];
        held.retain(|o| o.end() > n.tick as u32);
        let alone = held.iter().all(|o| {
            let (a, b) = (o.play.string, n.play.string);
            a != b && a != 0 && b != 0
        });
        held.push(n);
        alone
    })
}

/// Asks everything a view can.
pub fn ask(d: &NativeDoc) {
    d.info();
    d.instruments();
    d.patterns();
    d.mix();
    for p in 0..d.pattern_count().min(3) {
        d.revs(p).unwrap();
        d.track_info(p).unwrap();
        d.overview(p, 32).unwrap();
        for t in 0..d.tracks().min(4) {
            d.track_notes(p, t).unwrap().to_json();
            for l in d.lanes(p, t).unwrap().1 {
                l.to_json();
            }
        }
    }
    for t in 0..d.tracks() {
        assert_eq!(d.fretboard(t).is_some(), d.tab_revs()[t] > 0);
    }
    let _ = d.targets(0, None);
    for n in 1..4 {
        let _ = d.play_settings(n).map(|p| p.to_json());
        let _ = d.kit(n).map(|k| k.map(|k| k.to_json()));
    }
}

fn some_ids(d: &NativeDoc, p: usize, t: usize, rng: &mut Rng) -> Vec<u32> {
    let track = &d.model().patterns[p].tracks.get(t);
    let Some(c) = track.and_then(|t| t.clip.as_ref()) else {
        return Vec::new();
    };
    let n = rng.below(6);
    (0..n)
        .filter(|_| !c.notes.is_empty())
        .map(|_| c.notes[rng.below(c.notes.len())].id)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn note(rng: &mut Rng, ticks: usize) -> Value {
    if rng.one(3) {
        return json!({"tick": rng.below(ticks), "len": 1 + rng.below(900), "pitch": 55 + rng.below(12),
            "play": {"string": rng.below(7), "bend": [[0, 0], [0.5, rng.below(3)]], "ring": rng.one(2)}});
    }
    json!([
        rng.below(ticks),
        1 + rng.below(900),
        55 + rng.below(12),
        1 + rng.below(127),
        rng.below(2)
    ])
}

fn op(d: &NativeDoc, rng: &mut Rng, targets: &[(String, f32, f32)], patches: &[String]) -> Value {
    let p = rng.below(d.pattern_count());
    let t = rng.below(d.tracks());
    let rows = d.pattern_rows(p).unwrap();
    let ticks = rows * 240;
    let (target, min, max) = targets[rng.below(targets.len())].clone();
    let value = |rng: &mut Rng| {
        (min + (max - min) * rng.below(101) as f32 / 100.0)
            .clamp(min, max)
            .round()
            .clamp(min, max)
    };
    let mut o = match rng.below(33) {
        0..=4 => {
            json!({"op": "edit_notes", "instrument": 1 + rng.below(2), "add": (0..1 + rng.below(8)).map(|_| note(rng, ticks)).collect::<Vec<_>>()})
        }
        5 | 6 => {
            let set: Vec<Value> = some_ids(d, p, t, rng)
                .iter()
                .map(|id| match rng.below(3) {
                    0 => json!({"id": id, "tick": rng.below(ticks)}),
                    1 => json!({"id": id, "len": 1 + rng.below(1000), "pitch": 55 + rng.below(12)}),
                    _ => json!({"id": id, "vel": 1 + rng.below(127), "mute": rng.below(2)}),
                })
                .collect();
            json!({"op": "edit_notes", "set": set})
        }
        7 => json!({"op": "edit_notes", "remove": some_ids(d, p, t, rng)}),
        8..=10 => {
            let mut o = match rng.below(9) {
                0 => {
                    json!({"action": "move", "ticks": rng.below(480) as i64 - 240, "pitch": rng.below(5) as i64 - 2})
                }
                1 => json!({"action": "length", "factor": 1.5}),
                2 => json!({"action": "velocity", "add": 10}),
                3 => {
                    json!({"action": "quantise", "grid": ([60, 80, 120, 240][rng.below(4)]), "what": (["start", "end", "both"][rng.below(3)]), "swing": 0.5})
                }
                4 => json!({"action": "legato"}),
                5 => json!({"action": "duplicate", "ticks": 240, "copies": 1 + rng.below(2)}),
                6 => json!({"action": "split", "tick": rng.below(ticks)}),
                7 => json!({"action": "join"}),
                _ => json!({"action": "mute"}),
            };
            o["op"] = json!("transform_notes");
            if rng.one(2) {
                o["ids"] = json!(some_ids(d, p, t, rng));
            }
            o
        }
        11..=13 => {
            json!({"op": "edit_lane", "target": target, "add": (0..1 + rng.below(4)).map(|_| json!([rng.below(ticks), value(rng)])).collect::<Vec<_>>()})
        }
        14 => json!({"op": "edit_lane", "target": target, "replace": [0, rng.below(ticks)]}),
        15 => json!({"op": "clear_lane", "target": target}),
        16 => {
            let mut o = json!({"op": "set_clip", "instrument": 1 + rng.below(2)});
            if rng.one(2) {
                o["touch"] = json!(rng.below(5) as f32 / 4.0);
            }
            o
        }
        17 => json!({"op": "convert_track", "to": (["notes", "cells"][rng.below(2)])}),
        18 => {
            json!({"op": (["insert_row", "delete_row"][rng.below(2)]), "row": rng.below(rows), "count": 1 + rng.below(3)})
        }
        19 => json!({"op": "transpose", "semitones": rng.below(5) as i64 - 2, "clamp": true}),
        20 => {
            json!({"op": "clear_range", "row0": rng.below(rows), "columns": [(["clip", "lanes", "note"][rng.below(3)])]})
        }
        21 => {
            let mut from = json!({"op": "copy_range", "pattern": p, "row0": 0, "row1": rows / 2, "channel0": 0, "channel1": 1});
            from["op"] = json!("copy_range");
            json!({"op": "paste", "row": rng.below(rows), "from": from, "mode": (["mix", "overwrite"][rng.below(2)])})
        }
        22 => {
            json!({"op": "set_cell", "row": rng.below(rows), "note": 40 + rng.below(40), "instrument": 1 + rng.below(2), "volume": rng.below(256)})
        }
        23 => match rng.below(5) {
            0 if d.pattern_count() < 5 => json!({"op": "duplicate_pattern"}),
            1 if d.pattern_count() > 1 => json!({"op": "delete_pattern"}),
            2 => json!({"op": "set_channels", "count": 2 + rng.below(4), "force": true}),
            _ => json!({"op": "set_pattern_rows", "rows": 16 + rng.below(60), "force": true}),
        },
        25 => {
            return json!({"op": "set_instrument", "instrument": 1, "patch_json": patches[rng.below(3)]})
        }
        26 => match rng.below(3) {
            0 => return json!({"op": "remove_instrument", "instrument": 2, "force": true}),
            1 => return json!({"op": "copy_instrument", "from": 1, "to": 2}),
            _ => {
                return json!({"op": "set_playing", "instrument": 1, "gain": rng.below(9) as f32 / 4.0})
            }
        },
        24 => json!({"op": "set_strip", "volume": rng.below(20) as f32 / 10.0}),
        28 => json!({"op": "move_track", "to": rng.below(d.tracks())}),
        29 => match rng.below(3) {
            0 if d.tracks() < 8 => json!({"op": "duplicate_track"}),
            // (A copied range is two tracks.)
            _ if d.tracks() > 2 => json!({"op": "remove_track", "force": rng.below(4) > 0}),
            _ => json!({"op": "move_track", "to": 0}),
        },
        30 => {
            return json!({"op": "set_fretboard", "channel": t, "tuning": ([json!([64, 59, 55, 50, 45, 40]), json!([62, 57, 53]), json!(null)][rng.below(3)]), "keep": (["pitches", "frets"][rng.below(2)])})
        }
        31 => json!({"op": "suggest_strings", "all": rng.one(2)}),
        32 => {
            json!({"op": "finger_note", "id": some_ids(d, p, t, rng).first(), "string": 1 + rng.below(6)})
        }
        _ => json!({"op": "set_meter", "rows_per_beat": 1 + rng.below(8), "rows_per_bar": 16}),
    };
    let name = o["op"].as_str().unwrap().to_owned();
    if name != "set_strip" && !name.ends_with("_track") || name == "convert_track" {
        o["pattern"] = json!(p);
    }
    if !matches!(
        name.as_str(),
        "duplicate_pattern" | "delete_pattern" | "set_channels" | "set_pattern_rows" | "set_meter"
    ) {
        o["channel"] = json!(t);
    }
    o
}

fn session(seed: u64, ops: usize) -> (usize, usize) {
    let mut rng = Rng(seed);
    let mut d = doc();
    d.set_history_limits(100_000, usize::MAX);
    ok(&mut d, json!({"op": "duplicate_pattern", "pattern": 0}));
    d.clear_history();
    let mut targets: Vec<(String, f32, f32)> = d
        .targets(0, Some(1))
        .unwrap()
        .iter()
        .flat_map(|g| &g.targets)
        .map(|t| (t.target.clone(), t.min, t.max))
        .filter(|t| t.1.fract() == 0.0 && t.2.fract() == 0.0 && t.2 - t.1 >= 1.0)
        .collect();
    targets.truncate(16);
    // The sound of instrument 1 comes and goes with other nodes.
    let patches = {
        let one = d.patch_json(1).unwrap().to_string();
        let two = one.replace(
            &node(&d, 1, "filter"),
            "0c0c0c0c-1111-4222-8333-444455556666",
        );
        [one, two, PatchDoc::new("Bare").to_json()]
    };
    // The song after each step.
    let mut states = vec![d.song()];
    let (mut done, mut refused) = (0, 0);
    let mut group = 0;
    for i in 0..ops {
        let mut o = op(&d, &mut rng, &targets, &patches);
        if let Some(from) = o.get("from").cloned().filter(Value::is_object) {
            o.as_object_mut().unwrap().remove("from");
            o["cells"] = ok(&mut d, from);
        }
        if rng.one(3) {
            o["group"] = json!(format!("g{group}"));
            if rng.one(4) {
                group += 1;
            }
        }
        let before = d.info()["undo_steps"].as_u64().unwrap();
        let (was, rev) = (d.song(), d.revision());
        match d.apply(&o) {
            Ok(r) => {
                done += 1;
                check(&d, &format!("seed {seed}, op {i} {o}"));
                let after = d.info()["undo_steps"].as_u64().unwrap();
                if after > before {
                    states.push(d.song());
                } else {
                    // It joined, or changed nothing.
                    *states.last_mut().unwrap() = d.song();
                }
                if d.revision() == rev {
                    assert!(
                        same_song(&d.song(), &was),
                        "seed {seed}, op {i} {o} counted no revision: {r}"
                    );
                }
            }
            Err(e) => {
                refused += 1;
                assert!(same_song(&d.song(), &was), "seed {seed}, op {i} {o}: {e}");
            }
        }
        // Back and forth for a while.
        if rng.one(12) {
            let n = rng.below(states.len().min(10));
            for back in 1..=n {
                d.undo().unwrap();
                let want = &states[states.len() - 1 - back];
                assert!(
                    same_song(&d.song(), want),
                    "seed {seed}, op {i}: undo {back}"
                );
            }
            for back in (0..n).rev() {
                d.redo().unwrap();
                let want = &states[states.len() - 1 - back];
                assert!(same_song(&d.song(), want), "seed {seed}, op {i}: redo");
            }
        }
    }
    // The file says it all.
    let file = d.to_bytes().unwrap();
    let back = NativeDoc::from_bytes(&file).unwrap();
    assert_eq!(back.song(), d.song());
    assert_eq!(back.to_bytes().unwrap(), file);
    // All the way back, all the way forth.
    for want in states.iter().rev().skip(1) {
        d.undo().unwrap();
        assert!(same_song(&d.song(), want), "seed {seed}: the way back");
    }
    assert!(d.undo().is_none());
    for want in states.iter().skip(1) {
        d.redo().unwrap();
        assert!(same_song(&d.song(), want), "seed {seed}: the way forth");
    }
    (done, refused)
}

macro_rules! sessions {
    ($($name:ident $seed:expr;)*) => {$(
        #[test]
        fn $name() {
            let (done, refused) = session($seed, 500);
            assert!(done > 250, "{done} done, {refused} refused");
        }
    )*};
}

/// Many more of them, by hand: `cargo test --release .. -- --ignored many`.
#[test]
#[ignore = "takes minutes in a debug build"]
fn many_sessions() {
    let all: usize = (1..=400u64)
        .map(|i| session(i.wrapping_mul(0x9E37_79B9_7F4A_7C15), 250).0)
        .sum();
    println!("{all} operations");
}

// 2,500 operations, side by side.
sessions! {
    session_a 0x1111_2222_3333_4444;
    session_b 0x5555_6666_7777_8888;
    session_c 0x9999_AAAA_BBBB_CCCC;
    session_d 0xDDDD_EEEE_FFFF_0001;
    session_e 0x0F1E_2D3C_4B5A_6978;
}
