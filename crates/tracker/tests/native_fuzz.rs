//! Broken song files and hostile operations together (feature `native-edit`): a file with
//! subtrees swapped, cut and doubled is opened, edited with values at and past every limit,
//! undone, done again, saved and opened again.
//!
//! What must hold: nothing panics (run it in a debug build too: overflows are caught there),
//! a refused operation changes nothing, undo gives back the very song, and a song that is
//! saved and opened is the song that was edited: no clip, lane or fader turns into text that
//! cannot be read on the way.
//!
//! A few seconds by default. `NATIVE_FUZZ=60` goes on through new seeds for a minute.
#![cfg(feature = "native-edit")]

use std::collections::{BTreeMap, HashMap};

use cubed_dsp::patch_edit::PatchDoc;
use cubed_tracker::native::edit::{NativeDoc, NewSong, SongEdit};
use cubed_tracker::native::{
    read_cmod, to_json, Meter, NativeSong, Output, Returns, Strip, WriteMode,
};
use serde_json::{json, Value};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 32) as usize) % n.max(1)
    }
    fn one(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    fn of<T: Clone>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())].clone()
    }
}

fn text(song: &NativeSong) -> String {
    to_json(song, WriteMode::Lossless).unwrap()
}

/// A song without what stood in an old key and was no value for it: that is written only as
/// long as the key has no value.
fn plain(song: &NativeSong) -> NativeSong {
    let mut song = song.clone();
    for e in song
        .patterns
        .iter_mut()
        .flat_map(|p| &mut std::sync::Arc::make_mut(p).tracks)
        .flat_map(|t| &mut t.entries)
    {
        e.extras.clear();
    }
    for slot in &mut song.slots {
        slot.extras = Default::default();
    }
    song
}

/// Two songs are the same; if not, the first place where they differ.
fn same(a: &NativeSong, b: &NativeSong, what: impl Fn() -> String) {
    if a == b {
        return;
    }
    let (a, b) = (format!("{a:#?}"), format!("{b:#?}"));
    let lines: Vec<_> = a.lines().zip(b.lines()).collect();
    // (The numbers of notes and points are no part of a song.)
    let number = |s: &str| s.trim().starts_with("rev: ") || s.trim().starts_with("id: ");
    let differ = |(a, b): &(&str, &str)| a != b && !(number(a) && number(b));
    let at = lines.iter().position(differ).unwrap_or(0);
    let near: Vec<_> = lines[at.saturating_sub(12)..(at + 6).min(lines.len())]
        .iter()
        .map(|(a, b)| format!("{}{a} | {}", if a == b { "  " } else { "* " }, b.trim()))
        .collect();
    panic!("{}: line {at}\n{}", what(), near.join("\n"));
}

/// Ids and revs in order, and how much of the song can be read.
fn numbers(song: &NativeSong) -> Vec<u64> {
    let mut out = Vec::new();
    for t in song.patterns.iter().flat_map(|p| &p.tracks) {
        for c in t.clip.iter() {
            out.push(c.rev);
            out.extend(c.notes.iter().map(|n| n.id as u64));
        }
        for l in t.lanes.iter() {
            out.push(l.rev);
            out.extend(l.list.iter().flat_map(|l| &l.points).map(|p| p.id as u64));
        }
    }
    out
}

/// A `rev` belongs to a content: whatever has one that was seen before holds what that had.
fn same_rev_same_content(song: &NativeSong, seen: &mut HashMap<(bool, u64), String>, what: &str) {
    let mut check = |clip: bool, rev: u64, content: String| {
        let held = seen.entry((clip, rev)).or_insert_with(|| content.clone());
        assert_eq!(*held, content, "{what}: rev {rev} was another content");
    };
    for t in song.patterns.iter().flat_map(|p| &p.tracks) {
        if let Some(c) = &t.clip {
            let notes = c.notes.iter().map(|n| (n, n.id));
            check(
                true,
                c.rev,
                format!("{} {:?}", c.instrument, notes.collect::<Vec<_>>()),
            );
        }
        if let Some(l) = &t.lanes {
            check(false, l.rev, format!("{:?}", l.list));
        }
    }
}

/// What a playing song has of the clips, lanes and faders, kept up by the edits it is sent.
#[derive(Clone, Debug, PartialEq)]
struct Player {
    clips: BTreeMap<(usize, usize), u64>,
    lanes: BTreeMap<(usize, usize), u64>,
    strips: Vec<Strip>,
    returns: Returns,
    output: Option<Output>,
    meter: Meter,
}

impl Player {
    fn open(song: &NativeSong) -> Player {
        let places = || {
            let patterns = song.patterns.iter().enumerate();
            patterns.flat_map(|(p, pattern)| {
                let tracks = pattern.tracks.iter().enumerate();
                tracks.map(move |(t, track)| ((p, t), track))
            })
        };
        Player {
            clips: places()
                .filter_map(|(at, t)| Some((at, t.clip.as_ref()?.rev)))
                .collect(),
            lanes: places()
                .filter_map(|(at, t)| Some((at, t.lanes.as_ref()?.rev)))
                .collect(),
            strips: (0..32).map(|t| song.strip(t)).collect(),
            returns: song.returns(),
            output: song.output(),
            meter: song.song_meter(),
        }
    }

    /// Takes the last change of the song, or opens it again if it must; then it has the song.
    fn follow(&mut self, d: &NativeDoc, what: &str) {
        let put = |map: &mut BTreeMap<_, _>, at, rev: Option<u64>| match rev {
            Some(rev) => drop(map.insert(at, rev)),
            None => drop(map.remove(&at)),
        };
        for edit in d.song_edits().into_iter().flatten() {
            match edit {
                SongEdit::Live(_) => {}
                SongEdit::Clip {
                    pattern,
                    channel,
                    clip,
                } => put(
                    &mut self.clips,
                    (pattern as usize, channel as usize),
                    clip.map(|c| c.rev),
                ),
                SongEdit::Lanes {
                    pattern,
                    channel,
                    lanes,
                } => put(
                    &mut self.lanes,
                    (pattern as usize, channel as usize),
                    lanes.map(|l| l.rev),
                ),
                SongEdit::Strip { channel, strip } => self.strips[channel as usize] = strip,
                SongEdit::Returns(returns) => self.returns = returns,
                SongEdit::Output(output) => self.output = output,
                SongEdit::Meter(meter) => self.meter = meter,
            }
        }
        let now = Player::open(d.model());
        if d.song_edits().is_none() {
            *self = now;
        } else {
            assert_eq!(*self, now, "{what}: the player was not told");
        }
    }
}

/// No two notes of a pitch in a clip overlap, once it was edited.
fn no_overlaps(song: &NativeSong, pattern: usize, track: usize, what: &dyn Fn() -> String) {
    let mut ends = [0u32; 128];
    let clip = song.patterns[pattern]
        .tracks
        .get(track)
        .and_then(|t| t.clip.as_ref());
    for n in clip.iter().flat_map(|c| &c.notes) {
        let end = std::mem::replace(&mut ends[n.pitch as usize], n.end());
        assert!(
            end <= n.tick as u32,
            "{}: {n:?} starts before {end}",
            what()
        );
    }
}

/// Clips, lanes, points and studios that are played, and those that are only kept.
fn readable(song: &NativeSong) -> (usize, usize, usize, usize, bool) {
    let tracks = || song.patterns.iter().flat_map(|p| &p.tracks);
    let (_, points) = song.note_and_point_count();
    (
        tracks().filter(|t| t.clip.is_some()).count(),
        tracks()
            .filter_map(|t| t.lanes.as_ref())
            .map(|l| l.list.len())
            .sum(),
        points,
        tracks()
            .map(|t| {
                t.kept_clip().is_some() as usize
                    + t.kept_lanes().is_some() as usize
                    + t.lanes.as_ref().map_or(0, |l| l.kept.len())
            })
            .sum(),
        song.kept_studio().is_some(),
    )
}

/// A song of `tracks` tracks with two instruments (one a kit, one with `playing`), clips, lanes,
/// cells with effects and a studio.
fn base(tracks: usize) -> Value {
    let mut d = NativeDoc::new(&NewSong {
        tracks,
        ..NewSong::default()
    })
    .unwrap();
    let mut p = PatchDoc::new("Lead");
    for kind in ["filter", "lfo", "envelope", "filter"] {
        p.apply(&json!({"op": "add_node", "type": kind})).unwrap();
    }
    let mut kit: Value = serde_json::from_str(&PatchDoc::new("Kit").to_json()).unwrap();
    kit["kit"] = json!({"name": "K", "program": 0, "patches": {"a": {}},
        "keys": [{"key": 60, "patch": "a", "name": "Snare"}, {"key": 62, "patch": "a", "set": [["1", "gain", 0.5]]}]});
    let mut ops = vec![
        json!({"op": "add_instrument", "patch_json": p.to_json()}),
        json!({"op": "add_instrument", "patch_json": kit.to_string()}),
        json!({"op": "set_playing", "instrument": 1, "gain": 1.2, "polyphony": 10}),
        json!({"op": "set_meter", "pattern": 0, "rows_per_beat": 4, "rows_per_bar": 12}),
        json!({"op": "set_strip", "channel": 1, "volume": 0.8, "reverb": 0.3}),
        json!({"op": "set_output", "level": 0.99}),
        json!({"op": "set_returns", "decay": 3, "style": "plate"}),
        json!({"op": "set_ui", "key": "roll", "value": {"zoom": 1.5}}),
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 24}),
    ];
    for t in 0..2 {
        ops.push(json!({"op": "edit_notes", "pattern": 0, "channel": t, "instrument": t + 1, "add": [
            [0, 240, 60, 100], [120, 700, 64, 90], [240, 120, 60, 90, 1], [5500, 900, 62, 1], [700, 61440, 67, 127]]}));
        ops.push(json!({"op": "edit_lane", "pattern": 0, "channel": t, "target": (["volume", "macro1"][t]),
            "add": [[0, 1], [960, 0.5, "hold"], [1920, 0.8, -0.4]]}));
    }
    for (row, cell) in [
        json!([60, 1, 200, 0, 0, 0, 0]),
        json!([0, 0, 0, 14, 0xC2, 0, 0]),
        json!([62, 2, 0, 0, 0, 14, 0xD3]),
        json!([0, 0, 100, 10, 0x0F, 0, 0]),
        json!([65, 0, 0, 3, 0x20, 0, 0]),
        json!([0, 0, 0, 15, 4, 0, 0]),
        json!([129, 0, 0, 13, 2, 0, 0]),
        json!([70, 1, 0, 14, 0x92, 0, 0]),
    ]
    .into_iter()
    .enumerate()
    {
        ops.push(
            json!({"op": "set_cell", "pattern": 0, "row": row * 2, "channel": 2, "cell": cell}),
        );
    }
    ops.push(json!({"op": "duplicate_pattern", "pattern": 0}));
    ops.push(json!({"op": "insert_order", "index": 1, "pattern": 1}));
    for op in ops {
        let _ = d.apply(&op).map_err(|e| panic!("{op}: {e}"));
    }
    let node = d.targets(0, Some(1)).unwrap();
    let cutoff = node
        .iter()
        .flat_map(|g| &g.targets)
        .find(|t| t.target.ends_with("/cutoff"))
        .unwrap()
        .target
        .clone();
    d.apply(&json!({"op": "edit_lane", "pattern": 0, "channel": 0, "target": cutoff, "add": [[0, 800], [900, 90]]}))
        .unwrap();
    serde_json::from_str(&text(&d.song())).unwrap()
}

/// Every place in a value, as JSON pointers.
fn places(v: &Value, at: &str, out: &mut Vec<String>) {
    out.push(at.to_owned());
    match v {
        Value::Array(list) => {
            for (i, v) in list.iter().enumerate() {
                places(v, &format!("{at}/{i}"), out);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                let k = k.replace('~', "~0").replace('/', "~1");
                places(v, &format!("{at}/{k}"), out);
            }
        }
        _ => {}
    }
}

const EDGES: [f64; 26] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.5,
    2.0,
    2.000001,
    24.0,
    32.0,
    33.0,
    127.0,
    128.0,
    130.0,
    131.0,
    255.0,
    256.0,
    257.0,
    61439.0,
    61440.0,
    61441.0,
    65535.0,
    65536.0,
    4294967295.0,
    4294967296.0,
    1e300,
    -1.7e308,
];

fn odd_value(rng: &mut Rng) -> Value {
    match rng.below(12) {
        0 => Value::Null,
        1 => json!([]),
        2 => json!({}),
        3 => json!(""),
        4 => json!(true),
        5 => json!("volume"),
        6 => json!("hold"),
        7 => json!(u64::MAX),
        8 => json!(i64::MIN),
        _ => json!(rng.of(&EDGES)),
    }
}

/// Changes places in the file's own structure.
fn break_it(v: &mut Value, rng: &mut Rng) {
    let mut all = Vec::new();
    places(&v["data"], "/data", &mut all);
    let young = |at: &&String| {
        ["/clip", "/lanes", "/studio", "/meter"]
            .iter()
            .any(|k| at.contains(k))
    };
    let young: Vec<String> = all.iter().filter(young).cloned().collect();
    for _ in 0..1 + rng.below(4) {
        let from = if rng.one(3) { &all } else { &young };
        let at = rng.of(from);
        let other = v.pointer(&rng.of(&all)).cloned();
        let Some(place) = v.pointer_mut(&at) else {
            continue;
        };
        match (rng.below(6), place) {
            (0 | 1, place) => *place = odd_value(rng),
            (2, place) => {
                if let Some(other) = other {
                    // (Not a copy of the whole song into itself again and again.)
                    if other.to_string().len() < 50_000 {
                        *place = other;
                    }
                }
            }
            (3, Value::Array(list)) if !list.is_empty() => {
                let i = rng.below(list.len());
                let twice = list[i].clone();
                list.insert(rng.below(list.len() + 1), twice);
            }
            (3, Value::Object(map)) => {
                map.insert(
                    rng.of(&["ids", "clip", "x", "playing", "kit", "lanes"])
                        .into(),
                    odd_value(rng),
                );
            }
            (4, Value::Array(list)) if !list.is_empty() => {
                list.remove(rng.below(list.len()));
            }
            (4, Value::Object(map)) if !map.is_empty() => {
                let key = map.keys().nth(rng.below(map.len())).cloned();
                map.remove(&key.unwrap_or_default());
            }
            (5, Value::Number(n)) => {
                let by = rng.of(&[1.0, -1.0, 0.25, 239.0, 240.0]);
                let sum = n.as_f64().unwrap_or(0.0) + by;
                *place_number(n) = json!(sum).as_number().cloned().unwrap_or_else(|| 0.into());
            }
            _ => {}
        }
    }
}

fn place_number(n: &mut serde_json::Number) -> &mut serde_json::Number {
    n
}

struct Known {
    targets: Vec<String>,
    patches: Vec<String>,
}

/// A number that is mostly fine and sometimes at or past an edge.
fn num(rng: &mut Rng, max: usize) -> Value {
    if rng.one(25) {
        return odd_value(rng);
    }
    if rng.one(12) {
        return json!(max);
    }
    json!(rng.below(max))
}

fn a_note(rng: &mut Rng, ticks: usize) -> Value {
    let longest = if rng.one(5) { 61440 } else { 900 };
    json!([
        num(rng, ticks),
        1 + rng.below(longest),
        56 + rng.below(12),
        1 + rng.below(127),
        rng.below(2)
    ])
}

fn ids_of(d: &NativeDoc, p: usize, t: usize, rng: &mut Rng) -> Vec<u32> {
    let track = d.model().patterns.get(p).and_then(|p| p.tracks.get(t));
    let Some(c) = track.and_then(|t| t.clip.as_ref()) else {
        return Vec::new();
    };
    let mut ids: Vec<u32> = (0..rng.below(5))
        .filter_map(|_| c.notes.get(rng.below(c.notes.len().max(1))))
        .map(|n| n.id)
        .collect();
    ids.dedup();
    ids
}

fn an_op(d: &NativeDoc, rng: &mut Rng, known: &Known) -> Value {
    let p = rng.below(d.pattern_count());
    let t = if rng.one(6) {
        d.tracks() - 1
    } else {
        rng.below(d.tracks().min(5))
    };
    let rows = d.pattern_rows(p).unwrap_or(1);
    let ticks = rows * 240;
    let target = rng.of(&known.targets);
    let mut o = match rng.below(34) {
        0..=3 => {
            json!({"op": "edit_notes", "instrument": 1 + rng.below(3), "add": (0..rng.below(7)).map(|_| a_note(rng, ticks)).collect::<Vec<_>>()})
        }
        4..=6 => {
            let set: Vec<Value> = ids_of(d, p, t, rng)
                .into_iter()
                .map(|id| {
                    let mut v = json!({"id": id});
                    for (key, most) in [
                        ("tick", ticks),
                        ("len", 61441),
                        ("pitch", 128),
                        ("vel", 128),
                    ] {
                        if rng.one(3) {
                            v[key] = num(rng, most);
                        }
                    }
                    v
                })
                .collect();
            json!({"op": "edit_notes", "set": set, "remove": ids_of(d, p, t, rng)})
        }
        7..=10 => {
            let mut o = match rng.below(11) {
                0 => {
                    json!({"action": "move", "ticks": num(rng, 480), "pitch": rng.below(9) as i64 - 4})
                }
                1 => json!({"action": "length", "factor": rng.of(&EDGES), "add": rng.of(&EDGES)}),
                2 => json!({"action": "velocity", "factor": rng.of(&EDGES), "add": rng.of(&EDGES)}),
                3 => {
                    json!({"action": "velocity", "from": rng.of(&EDGES), "to": rng.of(&[1.7e308, 0.0, 200.0, -5.0])})
                }
                4 | 5 => {
                    json!({"action": "quantise", "grid": 1 + rng.below(ticks), "swing": rng.of(&[0.0, 0.33, 0.97, 0.995, 1.0]), "strength": rng.of(&[1.0, 0.5, 0.01]), "what": rng.of(&["start", "end", "both"])})
                }
                6 => json!({"action": "legato"}),
                7 => json!({"action": "duplicate", "ticks": num(rng, 400), "copies": num(rng, 5)}),
                8 => {
                    json!({"action": "stretch", "factor": rng.of(&[0.001, 0.5, 1.5, 2.0, 1000.0]), "origin": num(rng, ticks)})
                }
                9 => json!({"action": "split", "tick": num(rng, ticks + 500)}),
                _ => json!({"action": rng.of(&["join", "mute"])}),
            };
            o["op"] = json!("transform_notes");
            if rng.one(2) {
                o["ids"] = json!(ids_of(d, p, t, rng));
            }
            o
        }
        11..=14 => {
            let points: Vec<Value> = (0..rng.below(5))
                .map(|_| match rng.below(3) {
                    0 => json!([num(rng, ticks), rng.of(&EDGES)]),
                    1 => json!([num(rng, ticks), rng.of(&[0.0, 0.5, 1.0]), "hold"]),
                    _ => json!([
                        num(rng, ticks),
                        rng.of(&[0.0, 0.25, 1.0]),
                        rng.of(&[-1.0, 0.3, 1.0])
                    ]),
                })
                .collect();
            let mut o = json!({"op": "edit_lane", "target": target, "add": points});
            if rng.one(3) {
                o["replace"] = json!([num(rng, ticks), num(rng, ticks + 240)]);
            }
            if rng.one(4) {
                o["off"] = json!(rng.one(2));
            }
            o
        }
        15 => json!({"op": "clear_lane", "target": target}),
        16 => json!({"op": "set_clip", "instrument": 1 + rng.below(4)}),
        17 => json!({"op": "clear_clip"}),
        18 | 19 => {
            json!({"op": "convert_track", "to": rng.of(&["notes", "cells"]), "chords": rng.of(&["tracks", "top"])})
        }
        20 => {
            json!({"op": rng.of(&["insert_row", "delete_row"]), "row": num(rng, rows), "count": num(rng, rows)})
        }
        21 => {
            json!({"op": "transpose", "semitones": rng.of(&[-128, -3, 1, 12, 127]), "clamp": rng.one(2)})
        }
        22 => {
            json!({"op": "clear_range", "row0": rng.below(rows), "columns": [rng.of(&["clip", "lanes", "note"])]})
        }
        23 | 24 => {
            let from = json!({"op": "copy_range", "pattern": p, "row0": 0, "row1": rng.below(rows), "channel0": 0, "channel1": t});
            let mut o = json!({"op": "paste", "row": num(rng, rows), "mode": rng.of(&["mix", "overwrite"])});
            o["from"] = from;
            o["to"] = json!(rng.below(d.pattern_count()));
            o
        }
        25 => {
            json!({"op": "set_cell", "row": num(rng, rows), "note": rng.below(130), "instrument": rng.below(4), "volume": rng.below(257), "effect": rng.below(36), "param": rng.below(256)})
        }
        26 => match rng.below(5) {
            0 if d.pattern_count() < 6 => json!({"op": "duplicate_pattern"}),
            1 if d.pattern_count() > 1 => json!({"op": "delete_pattern"}),
            2 => {
                json!({"op": "set_channels", "count": rng.of(&[1, 2, 4, 32, 33]), "force": rng.one(2)})
            }
            _ => {
                json!({"op": "set_pattern_rows", "rows": rng.of(&[1, 7, 24, 256, 257]), "force": rng.one(2)})
            }
        },
        27 => {
            json!({"op": "set_instrument", "instrument": 1 + rng.below(3), "patch_json": rng.of(&known.patches)})
        }
        28 => rng.of(&[
            json!({"op": "remove_instrument", "instrument": 2, "force": true}),
            json!({"op": "copy_instrument", "from": 1, "to": 2}),
            json!({"op": "copy_instrument", "from": 2, "to": 1}),
        ]),
        29 => {
            json!({"op": "set_playing", "instrument": 1 + rng.below(2), "gain": rng.of(&EDGES), "transpose": rng.of(&[0.0, -48.0, 48.0]), "vibrato": {"rate": rng.of(&[0.1, 5.0])}})
        }
        30 | 31 => {
            json!({"op": "set_strip", "volume": rng.of(&EDGES).abs() % 2.1, "pan": rng.of(&[-1.0, 0.0, 0.1, 1.0]), "reverb": rng.of(&[0.0, 0.3, 1.0])})
        }
        32 => json!({"op": "set_output", "level": rng.of(&EDGES), "limiter": rng.one(2)}),
        _ => {
            json!({"op": "set_meter", "rows_per_beat": num(rng, 32), "rows_per_bar": num(rng, 256)})
        }
    };
    let name = o["op"].as_str().unwrap_or_default().to_owned();
    let song_wide = matches!(
        name.as_str(),
        "set_strip"
            | "set_output"
            | "set_returns"
            | "set_instrument"
            | "remove_instrument"
            | "copy_instrument"
            | "set_playing"
    );
    if !song_wide && !(name == "set_meter" && rng.one(2)) {
        o["pattern"] = json!(p);
    }
    let no_track = matches!(
        name.as_str(),
        "duplicate_pattern" | "delete_pattern" | "set_channels" | "set_pattern_rows" | "set_meter"
    );
    if !no_track && (name == "set_strip" || !song_wide) {
        o["channel"] = json!(t);
    }
    o
}

/// One file, edited; panics say the seed.
fn one(base: &Value, seed: u64) -> (bool, usize) {
    let mut rng = Rng(seed | 1);
    let mut v = base.clone();
    if !rng.one(8) {
        break_it(&mut v, &mut rng);
    }
    let Ok(song) = read_cmod(v.to_string().as_bytes()) else {
        return (false, 0);
    };
    let first = text(&song);
    let again = read_cmod(first.as_bytes()).unwrap();
    assert_eq!(text(&again), first, "seed {seed}: it writes what it read");
    assert_eq!(readable(&again), readable(&song), "seed {seed}");
    // (What stood in an old key and was no value for it is gone by now.)
    let Ok(mut d) = NativeDoc::from_song(again) else {
        return (false, 0);
    };
    d.validate();
    let known = Known {
        targets: [
            "volume", "pan", "pitch", "macro1", "macro4", "reverb", "chorus",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain(
            d.targets(0, Some(1))
                .iter()
                .flatten()
                .flat_map(|g| &g.targets)
                .filter(|t| t.target.contains('/'))
                .map(|t| t.target.clone())
                .take(12),
        )
        .collect(),
        patches: vec![
            PatchDoc::new("Bare").to_json(),
            d.patch_json(1).map(|p| p.to_string()).unwrap_or_default(),
            d.patch_json(2).map(|p| p.to_string()).unwrap_or_default(),
        ],
    };
    let mut done = 0;
    let mut group = 0;
    let mut seen = HashMap::new();
    same_rev_same_content(d.model(), &mut seen, "opened");
    let mut player = Player::open(d.model());
    for i in 0..40 {
        let mut o = an_op(&d, &mut rng, &known);
        if let Some(from) = o.as_object_mut().and_then(|o| o.remove("from")) {
            let Ok(cells) = d.apply(&from) else { continue };
            o["pattern"] = o["to"].clone();
            o.as_object_mut().unwrap().remove("to");
            o["cells"] = cells;
        }
        if rng.one(3) {
            o["group"] = json!(format!("g{group}"));
        }
        if rng.one(4) {
            group += 1;
        }
        let (was, nums, rev) = (d.song(), numbers(d.model()), d.revision());
        let what = || format!("seed {seed}, op {i} {o}");
        match d.apply(&o) {
            Ok(_) => {
                done += 1;
                let now = d.song();
                if d.revision() != rev {
                    player.follow(&d, &what());
                }
                same_rev_same_content(&now, &mut seen, &format!("seed {seed}, op {i}"));
                if matches!(o["op"].as_str(), Some("edit_notes" | "transform_notes")) {
                    let at = |k: &str| o[k].as_u64().unwrap_or(0) as usize;
                    no_overlaps(&now, at("pattern"), at("channel"), &what);
                }
                if d.revision() == rev {
                    assert!(now == was && numbers(&now) == nums, "{}: silent", what());
                }
                // Undo and redo give back the very song.
                if d.revision() != rev && rng.one(3) {
                    let after = numbers(&now);
                    let steps = 1 + rng.below(4);
                    let mut back = |d: &mut NativeDoc| {
                        let went = d.undo().is_some();
                        if went {
                            player.follow(d, &format!("{}: undo", what()));
                        }
                        went
                    };
                    let went = (0..steps).take_while(|_| back(&mut d)).count();
                    same_rev_same_content(d.model(), &mut seen, "undone");
                    if rng.one(4) {
                        // The way back is given up; what comes next has new numbers.
                        continue;
                    }
                    for _ in 0..went {
                        d.redo().unwrap();
                        player.follow(&d, &format!("{}: redo", what()));
                    }
                    same(&d.song(), &now, || format!("{}: redo", what()));
                    assert_eq!(numbers(d.model()), after, "{}: redo", what());
                }
                // Saved and opened it is the same song, and as much of it can be read.
                let saved = text(&now);
                let back =
                    read_cmod(saved.as_bytes()).unwrap_or_else(|e| panic!("{}: {e}", what()));
                same(&plain(&back), &plain(&now), || {
                    format!("{}: opened again", what())
                });
                assert_eq!(readable(&back), readable(&now), "{}: opened again", what());
                assert_eq!(text(&back), saved, "{}: opened again", what());
            }
            Err(e) => {
                assert_eq!(d.revision(), rev, "{}: {e}", what());
                same(&d.song(), &was, || format!("{}: {e}", what()));
                assert_eq!(numbers(d.model()), nums, "{}: {e}", what());
            }
        }
    }
    // What a view asks.
    d.info();
    d.instruments();
    d.patterns();
    d.mix();
    d.engine_count();
    for p in 0..d.pattern_count().min(2) {
        d.overview(p, 1 + rng.below(1024)).unwrap();
        for t in 0..d.tracks().min(4) {
            let _ = d.track_notes(p, t).unwrap().to_json();
            for l in d.lanes(p, t).unwrap().1 {
                l.to_json();
                if let Some(target) = cubed_tracker::native::Target::parse(&l.about.target) {
                    let ticks = d.pattern_rows(p).unwrap() * 240;
                    if let Ok(v) = d.lane_curve((p, t), &target, (0, ticks), 33) {
                        assert!(
                            v.iter().all(|v| v.is_finite()),
                            "seed {seed}: {target} {v:?}"
                        );
                    }
                }
            }
        }
    }
    d.validate();
    d.to_snapshot().unwrap();
    while d.undo().is_some() {}
    let undone = text(&d.song());
    if undone != first {
        let pairs = || undone.lines().zip(first.lines());
        let differ: Vec<_> = pairs().filter(|(a, b)| a != b).take(6).collect();
        panic!("seed {seed}: all undone, but {differ:#?}");
    }
    (true, done)
}

fn many(tracks: usize, first_seed: u64) {
    let base = base(tracks);
    let long: Option<u64> = std::env::var("NATIVE_FUZZ")
        .ok()
        .and_then(|s| s.parse().ok());
    let start = std::time::Instant::now();
    let (mut files, mut opened, mut ops) = (0u64, 0, 0);
    loop {
        let more = match long {
            Some(seconds) => start.elapsed().as_secs() < seconds,
            None => files < 60,
        };
        if !more {
            break;
        }
        let seed = (first_seed + files).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let (open, done) = one(&base, seed);
        files += 1;
        opened += open as usize;
        ops += done;
    }
    println!("{tracks} tracks: {files} files, {opened} opened, {ops} edits done");
    assert!(opened > 10 && ops > 100, "{opened} opened, {ops} edits");
}

#[test]
fn four_tracks() {
    many(4, 1);
}

#[test]
fn four_tracks_again() {
    many(4, 1 << 40);
}

#[test]
fn thirty_two_tracks() {
    many(32, 1 << 50);
}

/// One seed of the tests with four tracks again, by itself.
#[test]
#[ignore = "needs a seed in NATIVE_FUZZ_SEED"]
fn one_seed() {
    let seed = std::env::var("NATIVE_FUZZ_SEED").unwrap();
    one(&base(4), seed.parse().unwrap());
}
