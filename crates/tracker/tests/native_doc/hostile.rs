//! Hostile input: what a file or a host can hand the layer that a well-behaved session never
//! does. Patch ids that collide with ids the song already has (a slot's whose patch is not in
//! the file, an orphan's, another slot's), rows and ranges near `u32::MAX`, a model with odd
//! values everywhere; and the property that what an edit reports as changed is every
//! difference between the song before it and the song after it.

use super::fuzz::{patch_with_song_id, random_op, seeded_song};
use super::*;

use cubed_tracker::native::Number;

// ---------------------------------------------------------------------------
// Changes name every difference

/// Checks that `changes` (what the edit `op` reported) names every difference between `before`
/// and `after`. `Err` says which one it does not.
fn diff_report(
    before: &NativeSong,
    after: &NativeSong,
    c: &Changes,
    op: &Value,
) -> Result<(), String> {
    let neutral = op.to_string().contains("set_name") || op.to_string().contains("rename_node");
    let miss = |what: &str| Err(format!("{what}; changes = {c:?}"));
    if (before.title != after.title || before.author != after.author) && !c.header {
        return miss("header changed, not reported");
    }
    if (before.bpm.as_f64() != after.bpm.as_f64() || before.initial_speed != after.initial_speed)
        && !c.timing
    {
        return miss("timing changed, not reported");
    }
    if before.sequence != after.sequence && !c.orders {
        return miss("orders changed, not reported");
    }
    if before.patterns.len() != after.patterns.len() {
        if !c.layout {
            return miss("pattern count changed, layout not set");
        }
    } else {
        for (i, (p, q)) in before.patterns.iter().zip(&after.patterns).enumerate() {
            if p == q {
                continue;
            }
            if p.id != q.id {
                if !c.layout {
                    return miss(&format!("pattern {i} id changed, layout not set"));
                }
                continue;
            }
            if p.name != q.name && !c.names && !c.layout {
                return miss(&format!("pattern {i} name changed, names not set"));
            }
            if p.rows != q.rows && !c.layout {
                return miss(&format!("pattern {i} rows changed, layout not set"));
            }
            if p.tracks.len() != q.tracks.len() {
                if !c.layout {
                    return miss(&format!("pattern {i} track count changed, layout not set"));
                }
                continue;
            }
            for (t, (a, b)) in p.tracks.iter().zip(&q.tracks).enumerate() {
                if (a.name != b.name || a.color != b.color) && !c.channels && !c.layout {
                    return miss(&format!(
                        "pattern {i} track {t} meta changed, channels not set"
                    ));
                }
                if a.interpolations != b.interpolations
                    && !c.interpolations.contains(&(i, t))
                    && !c.layout
                {
                    return miss(&format!(
                        "pattern {i} track {t} ranges changed, not reported"
                    ));
                }
                if a.entries == b.entries {
                    continue;
                }
                for r in 0..p.rows.max(q.rows) {
                    let (x, y) = (a.entry_at(r), b.entry_at(r));
                    if x == y {
                        continue;
                    }
                    let listed =
                        c.cells.contains(&(i, r as usize, t)) || c.cells_overflow || c.layout;
                    if !listed {
                        return miss(&format!(
                            "cell p{i} r{r} t{t} changed ({x:?} -> {y:?}), not listed"
                        ));
                    }
                    let ranged = c
                        .patterns
                        .get(&i)
                        .is_some_and(|&(lo, hi)| (lo..=hi).contains(&(r as usize)));
                    if !ranged && !c.layout {
                        return miss(&format!(
                            "cell p{i} r{r} t{t} changed but not in the pattern's row range"
                        ));
                    }
                }
            }
        }
    }
    for (s, u) in before.slots.iter().zip(&after.slots) {
        let n = s.slot as usize;
        let text_of = |song: &NativeSong, sl: &cubed_tracker::native::NativeSlot| {
            sl.patch_id
                .as_deref()
                .and_then(|id| song.patch(id))
                .cloned()
        };
        let (pa, pb) = (text_of(before, s), text_of(after, u));
        if s.is_filled() != u.is_filled() && !c.instrument_list {
            return miss(&format!(
                "slot {n} filled or emptied, instrument_list not set"
            ));
        }
        if s.volume_f64().to_bits() != u.volume_f64().to_bits() && !c.volumes.contains(&n) {
            return miss(&format!(
                "slot {n} volume changed, volumes does not list it"
            ));
        }
        let meta_changed = s.instrument_name != u.instrument_name
            || s.bank_name != u.bank_name
            || s.patch_name != u.patch_name
            || s.patch_id != u.patch_id
            || s.volume != u.volume
            || s.source != u.source
            || s.instrument_type != u.instrument_type
            || s.extras != u.extras;
        if (meta_changed || pa != pb) && !c.instruments.contains(&n) {
            return miss(&format!("slot {n} changed, instruments does not list it"));
        }
        if pa != pb && u.is_filled() && s.is_filled() && !neutral {
            let live = c.params.iter().any(|(sl, _)| *sl == n);
            if !c.patches.contains(&n) && !live {
                return miss(&format!(
                    "slot {n} patch text changed, neither patches nor params say so"
                ));
            }
        }
        if s.patch_id != u.patch_id && s.is_filled() && u.is_filled() && !c.patches.contains(&n) {
            return miss(&format!(
                "slot {n} patch id changed, patches does not list it"
            ));
        }
    }
    Ok(())
}

/// One checked session: every op is run, a refused op or an op that moved no revision changed
/// nothing, an edit's `Changes` name every difference, and undoing everything gives the file
/// back to the byte (and redoing everything the end of the session). Returns the number of
/// edits checked.
fn checked_session(
    d: &mut NativeDoc,
    rng: &mut Rng,
    steps: usize,
    patch_percent: usize,
    label: &str,
) -> usize {
    d.set_history_limits(1_000_000, usize::MAX);
    let start = file_text(d);
    let mut checked = 0;
    let mut groups = 0usize;
    for step in 0..steps {
        let before = d.song();
        let revision = d.revision();
        let op = if groups == 0 && rng.chance(10) && d.can_undo() {
            json!({"op": "undo"})
        } else if groups == 0 && rng.chance(6) && d.can_redo() {
            json!({"op": "redo"})
        } else if rng.chance(5) {
            if groups > 0 {
                json!({"op": "end_group"})
            } else {
                json!({"op": "begin_group"})
            }
        } else {
            random_op(d, rng, patch_percent, true)
        };
        let name = op["op"].as_str().unwrap_or("").to_owned();
        let result = d.apply(&op);
        match (&result, name.as_str()) {
            (Ok(_), "begin_group") => {
                groups += 1;
                continue;
            }
            (Ok(_), "end_group") => {
                groups -= 1;
                continue;
            }
            _ => {}
        }
        if let Err(e) = &result {
            assert_eq!(
                d.revision(),
                revision,
                "{label} step {step}: {op}: refused ({e}) but the revision moved"
            );
            assert!(
                d.song() == before,
                "{label} step {step}: {op}: refused ({e}) but the song changed: {}",
                first_difference(&d.song(), &before)
            );
            continue;
        }
        let after = d.song();
        if d.revision() == revision {
            assert!(
                after == before,
                "{label} step {step}: {op}: no new revision but the song changed: {}",
                first_difference(&after, &before)
            );
            continue;
        }
        if name != "patch_query" {
            if let Err(e) = diff_report(&before, &after, d.last_changes(), &op) {
                panic!("{label} step {step}: {op}\n  {e}");
            }
        }
        checked += 1;
    }
    while groups > 0 {
        d.end_group();
        groups -= 1;
    }
    while d.can_redo() {
        d.redo().unwrap();
    }
    let end = file_text(d);
    while d.can_undo() {
        d.undo().unwrap();
    }
    assert!(
        file_text(d) == start,
        "{label}: everything undone is not the file we started with"
    );
    while d.can_redo() {
        d.redo().unwrap();
    }
    assert!(
        file_text(d) == end,
        "{label}: everything redone is not the end of the session"
    );
    checked
}

/// The file the document would write, as `song.json` text (what a byte comparison needs, without
/// compressing megabytes of patches in a debug build).
fn file_text(d: &NativeDoc) -> String {
    to_json(&d.song(), WriteMode::Lossless).unwrap()
}

fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
fn every_difference_an_edit_makes_is_in_what_it_reports() {
    let seeds = env_number("CUBED_HOSTILE_SEEDS", 40);
    let steps = env_number("CUBED_HOSTILE_STEPS", 60) as usize;
    let mut checked = 0;
    for seed in 1..=seeds {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut d = seeded_song(&mut rng);
        checked += checked_session(&mut d, &mut rng, steps, 25, &format!("seed {seed}"));
    }
    assert!(
        seeds < 40 || checked > 800,
        "{checked} edits were checked: the menu reaches the edits"
    );
}

// ---------------------------------------------------------------------------
// Patches whose ids collide with the song's

fn patch_with_id(name: &str, id: &str) -> String {
    let mut v: Value = serde_json::from_str(&patch(name)).unwrap();
    v["metadata"]["id"] = json!(id);
    v.to_string()
}

/// The slot (its number) whose `patchId` names no patch of the file, in a song that has one.
fn dangling_slot(d: &NativeDoc) -> usize {
    let m = d.model();
    m.slots
        .iter()
        .find(|s| {
            s.is_filled()
                && s.patch_id
                    .as_deref()
                    .is_some_and(|id| m.patch(id).is_none())
        })
        .map(|s| s.slot as usize)
        .expect("the song has a slot whose patch is not in the file")
}

#[test]
fn a_patch_carrying_the_id_a_dangling_slot_names_undoes_to_the_byte() {
    // n76 has a slot whose `patchId` is in no `songPatches` entry: it plays nothing. A patch
    // put into it that carries that very id must not leave a text behind when it is undone.
    let mut d = NativeDoc::from_bytes(&bytes_of(&["n76_norm_slots.cmod"])).unwrap();
    let n = dangling_slot(&d);
    let id = d.model().slots[n - 1].patch_id.clone().unwrap();
    let start = file_text(&d);
    let start_song = d.song();
    let r = ok(
        &mut d,
        json!({"op": "set_instrument", "instrument": n, "patch_json": patch_with_id("A", &id)}),
    );
    let after = file_text(&d);
    assert!(
        d.patch_json(n).is_ok(),
        "the slot plays the patch it was given"
    );
    assert!(r["patch_id"].is_string());
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(
        d.song().patches,
        start_song.patches,
        "undo takes the inserted patch out again"
    );
    assert!(
        file_text(&d) == start,
        "undo of the patch put in a dangling slot gives the file back to the byte"
    );
    assert!(
        d.model().patch(&id).is_none(),
        "the slot is as silent as it was"
    );
    ok(&mut d, json!({"op": "redo"}));
    assert!(
        file_text(&d) == after,
        "redo gives the filled slot back to the byte"
    );
}

/// The ids of the song a patch can collide with: a slot whose patch is not in the file, an
/// orphan, another slot's, and one nothing has.
#[test]
fn patches_with_the_songs_own_ids_undo_and_redo_exactly() {
    let bytes = bytes_of(&["n76_norm_slots.cmod"]);
    let probe = NativeDoc::from_bytes(&bytes).unwrap();
    let mut ids: Vec<String> = probe
        .model()
        .slots
        .iter()
        .filter_map(|s| s.patch_id.clone())
        .filter(|id| !id.is_empty())
        .collect();
    ids.extend(probe.model().patches.iter().map(|(k, _)| k.clone()));
    ids.push("an-id-the-song-lacks".to_owned());
    ids.sort();
    ids.dedup();
    assert!(ids.len() >= 4, "{ids:?}");
    let mut failures = Vec::new();
    let mut edits = 0;
    for seed in 1..=env_number("CUBED_COLLIDE_SEEDS", 60) {
        let mut rng = Rng(seed * 6007 + 3);
        let mut d = NativeDoc::from_bytes(&bytes).unwrap();
        d.set_history_limits(1_000_000, usize::MAX);
        let start = file_text(&d);
        for step in 0..14 {
            let id = &ids[rng.below(ids.len())];
            let text = patch_with_id("A", id);
            let n = 1 + rng.below(6);
            let op = match rng.below(6) {
                0 | 1 => json!({"op": "set_instrument", "instrument": n, "patch_json": text}),
                2 => json!({"op": "add_instrument", "patch_json": text}),
                3 => json!({"op": "clear_instrument", "instrument": n}),
                4 => json!({"op": "copy_instrument", "from": n}),
                _ => continue,
            };
            let before = file_text(&d);
            let revision = d.revision();
            if d.apply(&op).is_err() || d.revision() == revision {
                continue;
            }
            edits += 1;
            let after = file_text(&d);
            d.undo().unwrap();
            if file_text(&d) != before {
                failures.push(format!(
                    "seed {seed} step {step}: {}: undo is not exact",
                    op["op"]
                ));
                break;
            }
            d.redo().unwrap();
            if file_text(&d) != after {
                failures.push(format!(
                    "seed {seed} step {step}: {}: redo is not exact",
                    op["op"]
                ));
                break;
            }
        }
        while d.can_undo() {
            d.undo().unwrap();
        }
        if file_text(&d) != start {
            failures.push(format!("seed {seed}: undoing everything is not the file"));
        }
    }
    assert!(edits > 150, "{edits} edits were made");
    assert!(
        failures.is_empty(),
        "{} failures: {failures:?}",
        failures.len()
    );
}

#[test]
fn the_fuzz_menu_reaches_the_songs_own_ids() {
    // The session menu (`fuzz::random_op`) must name ids the song has, or the collisions above
    // are only checked on one fixture: the dangling slot and the orphan of `seeded_song`.
    let mut rng = Rng(77);
    let mut hits = 0;
    for _ in 0..200 {
        let d = seeded_song(&mut rng);
        let m = d.model();
        if m.patch("orphan-patch").is_none() {
            continue;
        }
        let text = patch_with_song_id(&d, &mut rng);
        let v: Value = serde_json::from_str(&text).unwrap();
        let id = v["metadata"]["id"].as_str().unwrap();
        if id == "a-patch-the-file-lacks" || id == "orphan-patch" {
            hits += 1;
        }
    }
    assert!(hits > 10, "{hits}");
}

// ---------------------------------------------------------------------------
// Rows and ranges near u32::MAX

const BIG: u64 = u32::MAX as u64;

fn range_of(start: u64, end: u64) -> Interpolation {
    Interpolation {
        start_row: Some(Number::from(start)),
        end_row: Some(Number::from(end)),
        macro_index: Some(Number::from(0)),
        start_value: Some(Number::from(0)),
        end_value: Some(Number::from(1)),
        ..Interpolation::default()
    }
}

/// A document whose pattern 0 has `ranges` on track 0 (rows as the file says them).
fn doc_with_ranges(ranges: &[(u64, u64)]) -> NativeDoc {
    let mut song = NativeSong::empty();
    let mut p = (*song.patterns[0]).clone();
    p.tracks[0].interpolations = Some(ranges.iter().map(|&(s, e)| range_of(s, e)).collect());
    song.patterns[0] = Arc::new(p);
    NativeDoc::from_song(song).unwrap()
}

fn ranges_of(d: &NativeDoc) -> Vec<(u64, u64)> {
    d.model().patterns[0].tracks[0]
        .interpolations
        .iter()
        .flatten()
        .map(|r| {
            (
                r.start_row_index().unwrap() as u64,
                r.end_row_index().unwrap() as u64,
            )
        })
        .collect()
}

/// What an insert or a delete of `k` rows at `row` of a pattern of `total` rows does to a list
/// of ranges, in u64 so that nothing wraps: a range that begins past the end goes, one that
/// reaches past it is cut to the last row, one with nothing left goes.
fn model_shift(list: &[(u64, u64)], row: u64, k: u64, total: u64, insert: bool) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for &(s, e) in list {
        let map = |p: u64| {
            if insert {
                if p >= row {
                    p + k
                } else {
                    p
                }
            } else if p >= row + k {
                p - k
            } else if p >= row {
                row
            } else {
                p
            }
        };
        let (s2, e2) = (map(s), map(e));
        if s2 >= total {
            continue;
        }
        let e2 = e2.min(total - 1);
        if (s2, e2) == (s, e) {
            out.push((s, e));
        } else if s2 < e2 {
            out.push((s2, e2));
        }
    }
    out
}

/// What shortening a pattern to `rows` does to ranges.
fn model_shorten(list: &[(u64, u64)], rows: u64) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for &(s, e) in list {
        if s >= rows {
            continue;
        }
        if e >= rows {
            if s + 1 < rows {
                out.push((s, rows - 1));
            }
        } else {
            out.push((s, e));
        }
    }
    out
}

#[test]
fn ranges_with_rows_near_u32_max_are_no_overflow() {
    let list: Vec<(u64, u64)> = vec![
        (BIG, BIG),
        (BIG - 1, BIG),
        (BIG - 1, BIG - 1),
        (BIG - 4, BIG),
        (1, BIG),
        (0, BIG),
        (BIG, 2),
        (5, 9),
        (3, 4),
    ];
    for &(s, e) in &list {
        // Alone and among ranges that are in the pattern.
        for ranges in [vec![(s, e)], vec![(2, 6), (s, e), (10, 12)]] {
            let rows = doc_with_ranges(&ranges).pattern_rows(0).unwrap() as u64;
            assert!(rows >= 16);
            let ops: Vec<(Value, Vec<(u64, u64)>)> = vec![
                (
                    json!({"op": "insert_row", "pattern": 0, "row": 0, "count": 3}),
                    model_shift(&ranges, 0, 3, rows, true),
                ),
                (
                    json!({"op": "insert_row", "pattern": 0, "row": 4, "count": 1}),
                    model_shift(&ranges, 4, 1, rows, true),
                ),
                (
                    json!({"op": "insert_row", "pattern": 0, "row": rows - 1, "count": 1_000_000}),
                    model_shift(&ranges, rows - 1, rows, rows, true),
                ),
                (
                    json!({"op": "delete_row", "pattern": 0, "row": 0, "count": 3}),
                    model_shift(&ranges, 0, 3, rows, false),
                ),
                (
                    json!({"op": "delete_row", "pattern": 0, "row": 8, "count": 2}),
                    model_shift(&ranges, 8, 2, rows, false),
                ),
                (
                    json!({"op": "set_pattern_rows", "pattern": 0, "rows": 10, "force": true}),
                    model_shorten(&ranges, 10),
                ),
                (
                    json!({"op": "set_pattern_rows", "pattern": 0, "rows": 256, "force": true}),
                    ranges.clone(),
                ),
            ];
            for (op, want) in ops {
                let mut d = doc_with_ranges(&ranges);
                let (song, bytes) = (d.song(), d.to_bytes().unwrap());
                let label = format!("{op} on {ranges:?}");
                d.apply(&op).unwrap_or_else(|e| panic!("{label}: {e}"));
                assert_eq!(ranges_of(&d), want, "{label}");
                // An edit that changes nothing makes no step.
                if d.can_undo() {
                    ok(&mut d, json!({"op": "undo"}));
                }
                assert!(d.song() == song, "{label}: undo");
                assert_eq!(d.to_bytes().unwrap(), bytes, "{label}: undo to the byte");
            }
        }
    }
}

#[test]
fn a_ramp_made_from_a_macro_cell_at_a_huge_row_survives_row_edits() {
    // `toggle_interpolation` takes the nearest macro cell of the track as the DAW does, without
    // asking whether the row is in the pattern: a cell a converted file has at row u32::MAX
    // makes a range that ends there. Row edits must not wrap it.
    let mut song = NativeSong::empty();
    let mut p = (*song.patterns[0]).clone();
    let mut a = NativeEntry::new(2);
    a.macro_ = Some("M40".to_owned());
    let mut b = NativeEntry::new(0);
    b.row = Some(Number::from(BIG));
    b.macro_ = Some("M80".to_owned());
    p.tracks[0].entries = vec![a, b];
    song.patterns[0] = Arc::new(p);
    let mut d = NativeDoc::from_song(song).unwrap();
    let rows = d.pattern_rows(0).unwrap() as u64;
    let r = ok(
        &mut d,
        json!({"op": "toggle_interpolation", "pattern": 0, "channel": 0, "row": 5}),
    );
    assert_eq!(r["action"], "created", "{r}");
    assert_eq!(ranges_of(&d), vec![(2, BIG)]);
    let made = d.song();
    for (op, want) in [
        (
            json!({"op": "insert_row", "pattern": 0, "row": 0, "count": 3}),
            model_shift(&[(2, BIG)], 0, 3, rows, true),
        ),
        (
            json!({"op": "delete_row", "pattern": 0, "row": 0, "count": 3}),
            model_shift(&[(2, BIG)], 0, 3, rows, false),
        ),
        (
            json!({"op": "set_pattern_rows", "pattern": 0, "rows": 10, "force": true}),
            model_shorten(&[(2, BIG)], 10),
        ),
    ] {
        ok(&mut d, op.clone());
        assert_eq!(ranges_of(&d), want, "{op}");
        for (s, e) in ranges_of(&d) {
            assert!(s < e && e < rows, "{op}: {s}..{e} is inside the pattern");
        }
        ok(&mut d, json!({"op": "undo"}));
        assert!(d.song() == made, "{op}: undo");
    }
}

#[test]
fn transposing_by_the_extremes_of_i32_neither_overflows_nor_wraps() {
    let mut d = doc();
    set(&mut d, 0, 0, 0, [60, 1, 0, 0, 0, 0, 0]);
    let region = Region {
        pattern: 0,
        row0: 0,
        row1: 3,
        channel0: 0,
        channel1: 0,
    };
    let song = d.song();
    for semitones in [i32::MAX, i32::MIN, i32::MAX - 59, i32::MIN + 60] {
        assert!(
            d.transpose(region, semitones, false, None).is_err(),
            "{semitones}: out of range refuses"
        );
        assert!(d.song() == song, "{semitones}: a refusal changes nothing");
    }
    let (count, _) = d.transpose(region, i32::MAX, true, None).unwrap();
    assert_eq!(count, 1);
    assert_eq!(cell(&d, 0, 0, 0)[0], 127, "held at the top");
    d.undo().unwrap();
    let (count, _) = d.transpose(region, i32::MIN, true, None).unwrap();
    assert_eq!(count, 1);
    assert_eq!(cell(&d, 0, 0, 0)[0], NOTE_MIDI0_NUMBER, "held at MIDI 0");
}

/// The number a cell shows for MIDI note 0.
const NOTE_MIDI0_NUMBER: u32 = 256;

// ---------------------------------------------------------------------------
// A model full of odd values

/// A song with values a hand-made or converted file can have and the editor never writes: rows
/// near `u32::MAX`, rows that are no whole number, negative ones, entries with junk text,
/// ranges with odd fields, a slot numbered `u32::MAX`, two slots with one number, a tempo that
/// is huge.
fn hostile(song: &mut NativeSong, rng: &mut Rng) {
    let rows: Vec<Option<Number>> = vec![
        Some(Number::from(BIG - 5000)),
        Some(Number::from(BIG)),
        Some(Number::from_f64(1.5).unwrap()),
        Some(Number::from(-1i64)),
        Some(Number::from_f64(2.0).unwrap()),
        Some(Number::from(3)),
        Some(Number::from(3)),
        Some(Number::from(0)),
        None,
    ];
    let notes = [
        "C-4", "", "   ", "zzz", "C#4", "###", "C--1", "G#9", "c-4", "C-10",
    ];
    let insts = [
        "01", "00", "999", "1e1", "abc", "0x10", " 3 ", "130", "131", "2",
    ];
    let vols = ["..", "4.", "FF", "0", "1FF", "-5", "", "7"];
    let macros = [
        "M.5",
        "M05",
        "M40",
        "A40",
        "...",
        "???",
        "M",
        "\u{1F600}1",
        "N80",
        "000",
        "0..",
        "E52",
    ];
    let vals = [
        Number::from(BIG - 5000),
        Number::from(BIG),
        Number::from(-1i64),
        Number::from_f64(1.5).unwrap(),
        Number::from_f64(1e300).unwrap(),
        Number::from(0),
        Number::from(3),
        Number::from(1),
    ];
    let opt = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    for pi in 0..song.patterns.len() {
        let mut p = (*song.patterns[pi]).clone();
        for t in &mut p.tracks {
            for _ in 0..rng.below(8) {
                let mut e = NativeEntry {
                    row: rows[rng.below(rows.len())].clone(),
                    note: opt(notes[rng.below(notes.len())]),
                    instrument: opt(insts[rng.below(insts.len())]),
                    volume: opt(vols[rng.below(vols.len())]),
                    macro_: opt(macros[rng.below(macros.len())]),
                    macro2: opt(macros[rng.below(macros.len())]),
                    ..NativeEntry::default()
                };
                if rng.chance(15) {
                    e.extras
                        .insert("effectCommand".into(), json!(rng.below(40)));
                    e.extras.insert("effectParam".into(), json!(rng.below(300)));
                }
                if rng.chance(10) {
                    e.extras.insert("unknown".into(), json!({"a": [1, 2]}));
                }
                let at = rng.below(t.entries.len() + 1);
                t.entries.insert(at, e);
            }
            if rng.chance(60) {
                let list = t.interpolations.get_or_insert_with(Vec::new);
                for _ in 0..rng.below(4) {
                    list.push(Interpolation {
                        start_row: Some(vals[rng.below(vals.len())].clone()),
                        end_row: Some(vals[rng.below(vals.len())].clone()),
                        macro_index: rng.chance(80).then(|| vals[rng.below(vals.len())].clone()),
                        start_value: Some(vals[rng.below(vals.len())].clone()),
                        end_value: None,
                        ..Interpolation::default()
                    });
                }
            }
        }
        song.patterns[pi] = Arc::new(p);
    }
    for s in song.slots.iter_mut().take(8) {
        if rng.chance(30) {
            s.volume = Some(vals[rng.below(vals.len())].clone());
        }
    }
    if rng.chance(30) {
        song.slots[6].slot = u32::MAX;
    }
    if rng.chance(30) {
        song.slots[7].slot = 2; // two slots with one number
    }
    if rng.chance(30) {
        song.bpm = Number::from_f64(1e300).unwrap();
    }
}

#[test]
fn a_hostile_model_survives_random_sessions() {
    let seeds = env_number("CUBED_HOSTILE_MODELS", 60);
    let steps = env_number("CUBED_HOSTILE_MODEL_STEPS", 50) as usize;
    let (mut opened, mut checked) = (0, 0);
    for seed in 1..=seeds {
        let mut rng = Rng(seed * 92821 + 17);
        let mut song = seeded_song(&mut rng).song();
        hostile(&mut song, &mut rng);
        let Ok(mut d) = NativeDoc::from_song(song) else {
            continue;
        };
        opened += 1;
        checked += checked_session(&mut d, &mut rng, steps, 8, &format!("hostile model {seed}"));
    }
    assert!(
        opened * 10 >= seeds * 8,
        "{opened} of {seeds} models opened"
    );
    assert!(
        seeds < 60 || checked > 700,
        "{checked} edits were checked on {opened} models"
    );
}
