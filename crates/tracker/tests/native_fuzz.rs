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
use std::sync::Arc;

use cubed_dsp::patch_edit::PatchDoc;
use cubed_tracker::native::edit::{NativeDoc, NewSong, SongEdit};
use cubed_tracker::native::{
    read_cmod, to_json, Chain, EffectWhat, Meter, NativeSong, Note, Output, Place, Recording,
    Returns, SongAudio, Strip, WriteMode,
};
use serde_json::{json, Value};

#[path = "native_fuzz/effects.rs"]
mod effects;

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

/// A song without what is not written: recordings that no clip has, and what stood in an old
/// key and was no value for it, which is written only as long as the key has no value.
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
    // What is no effect at all has no place for its number either.
    let studio = song.studio.iter_mut().map(Arc::make_mut);
    let chains = studio.flat_map(|s| s.chains.tracks.iter_mut().chain([&mut s.chains.song]));
    for chain in chains.flatten() {
        for e in &mut Arc::make_mut(chain).effects {
            if matches!(&e.what, EffectWhat::Kept(k) if !k.text().starts_with('{')) {
                e.id = 0;
            }
        }
    }
    if let Some(audio) = &song.audio {
        let recordings = audio.used().cloned().collect();
        let audio = SongAudio {
            recordings,
            ..(**audio).clone()
        };
        song.audio = (!audio.is_empty()).then(|| Arc::new(audio));
    }
    song
}

/// Two songs are the same; if not, the first place where they differ.
fn same(a: &NativeSong, b: &NativeSong, what: impl Fn() -> String) {
    if a == b {
        return;
    }
    let chains = |s: &NativeSong| s.studio.as_ref().map(|s| format!("{:?}", s.chains));
    if chains(a) != chains(b) {
        panic!("{}: chains\n{:?}\n{:?}", what(), chains(a), chains(b));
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
    for a in song.audio.iter() {
        out.push(a.rev);
        out.extend(a.clips.iter().map(|c| c.id as u64));
    }
    out.extend(song.tab.iter().flat_map(|t| &t.tracks).map(|t| t.rev));
    out
}

/// What the numbers of a content are for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Clip,
    Lanes,
    Audio,
    Tab,
}

/// A `rev` belongs to a content: whatever has one that was seen before holds what that had.
fn same_rev_same_content(song: &NativeSong, seen: &mut HashMap<(Part, u64), String>, what: &str) {
    let mut check = |part: Part, rev: u64, content: String| {
        let held = seen.entry((part, rev)).or_insert_with(|| content.clone());
        assert_eq!(*held, content, "{what}: rev {rev} was another content");
    };
    for t in song.patterns.iter().flat_map(|p| &p.tracks) {
        if let Some(c) = &t.clip {
            let notes = c.notes.iter().map(|n| (n, n.id));
            check(
                Part::Clip,
                c.rev,
                format!("{} {:?}", c.instrument, notes.collect::<Vec<_>>()),
            );
        }
        if let Some(l) = &t.lanes {
            check(Part::Lanes, l.rev, format!("{:?}", l.list));
        }
    }
    if let Some(a) = &song.audio {
        let ids: Vec<u32> = a.clips.iter().map(|c| c.id).collect();
        check(Part::Audio, a.rev, format!("{a:?} {ids:?}"));
    }
    for t in song.tab.iter().flat_map(|t| &t.tracks) {
        check(Part::Tab, t.rev, format!("{:?}", t.board));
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
    audio: Option<u64>,
    chains: Vec<Option<Arc<Chain>>>,
}

/// Every place a chain can have.
fn chain_places() -> impl Iterator<Item = Place> {
    (0..32).map(Place::Track).chain([Place::Song])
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
            audio: song.audio.as_ref().map(|a| a.rev),
            chains: chain_places().map(|p| song.chain(p).cloned()).collect(),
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
                SongEdit::Chain { place, chain } => {
                    let at = chain_places().position(|p| p == place).unwrap();
                    self.chains[at] = chain;
                }
                SongEdit::Returns(returns) => self.returns = returns,
                SongEdit::Output(output) => self.output = output,
                SongEdit::Meter(meter) => self.meter = meter,
                SongEdit::Audio(audio) => self.audio = audio.map(|a| a.rev),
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

/// No two notes of a pitch in a clip overlap, once it was edited, but on two strings.
fn no_overlaps(song: &NativeSong, pattern: usize, track: usize, what: &dyn Fn() -> String) {
    let mut held: Vec<Vec<Note>> = vec![Vec::new(); 128];
    let clip = song.patterns[pattern]
        .tracks
        .get(track)
        .and_then(|t| t.clip.as_ref());
    for n in clip.iter().flat_map(|c| &c.notes) {
        let held = &mut held[n.pitch as usize];
        held.retain(|o| o.end() > n.tick as u32);
        let over = held.iter().find(|o| !o.apart(n));
        assert!(over.is_none(), "{}: {n:?} starts within {over:?}", what());
        held.push(*n);
    }
}

/// Clips, lanes, points, studios, recorded clips and fretboards that are played or shown, and
/// those that are only kept.
type Readable = (
    usize,
    usize,
    usize,
    usize,
    bool,
    Option<usize>,
    Option<usize>,
);

fn readable(song: &NativeSong) -> Readable {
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
        (song.kept_audio().is_none()).then(|| song.audio.as_ref().map_or(0, |a| a.clips.len())),
        (song.kept_tab().is_none()).then(|| song.tab.as_ref().map_or(0, |t| t.tracks.len())),
    )
}

/// Three takes without a sound, as in a song that is only its text.
fn recordings() -> SongAudio {
    let r = |i: u64| {
        let mut r = Recording::missing(0, 48_000.0, 1, 1.0, 40_000 * i);
        r.id = format!("r{i}");
        Arc::new(r)
    };
    SongAudio {
        recordings: (1..4).map(r).collect(),
        ..SongAudio::default()
    }
}

/// A song of `tracks` tracks with two instruments (one a kit, one with `playing`), clips, lanes,
/// cells with effects, a studio, recorded clips, and a tab on one of the tracks.
fn base(tracks: usize) -> Value {
    let new = NativeDoc::new(&NewSong {
        tracks,
        ..NewSong::default()
    });
    let mut song = new.unwrap().song();
    song.audio = Some(Arc::new(recordings()));
    let mut d = NativeDoc::from_song(song).unwrap();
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
        json!({"op": "set_chain", "channel": 1, "input_db": -3, "effects": [
            {"kind": "equalizer", "params": {"mid1_gain": -3.5}}, {"kind": "compressor", "key": 0},
            {"kind": "delay", "off": true}]}),
        json!({"op": "add_effect", "channel": 0, "kind": "gate", "params": {"threshold_db": -30}}),
        json!({"op": "set_chain", "song": true, "effects": [{"kind": "limiter"}, {"kind": "compressor", "key": 1}]}),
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
    for t in [1, 3] {
        ops.push(json!({"op": "set_audio_track", "channel": t, "instrument": 1}));
    }
    ops.push(json!({"op": "edit_audio", "add": [
        {"channel": 3, "order": 0, "tick": 100, "recording": "r1"},
        {"channel": 3, "order": 0, "tick": 2000, "seconds": 1, "take": 1, "fade_out": 0.1,
            "takes": [{"recording": "r2", "from": 0.25}, {"recording": "r3", "from": 0.5}]},
        {"channel": 1, "order": 1, "tick": 0, "recording": "r3", "gain": 0.7, "name": "Solo"}]}));
    ops.push(json!({"op": "set_fretboard", "channel": 1, "capo": 1}));
    ops.push(json!({"op": "edit_notes", "pattern": 0, "channel": 1, "add": [
        {"tick": 2000, "len": 300, "pitch": 64, "play": {"string": 1, "bend": [[0, 0], [0.5, 2]], "vibrato": "wide"}},
        {"tick": 2000, "len": 300, "pitch": 64, "play": {"string": 2, "reach": "slide", "late": 30}},
        {"tick": 2400, "len": 100, "pitch": 57, "play": {"damp": "palm", "trill": [2, 60]}}]}));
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
        ["/clip", "/lanes", "/studio", "/meter", "/audio", "/tab"]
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
    let (tick, len, pitch) = (num(rng, ticks), 1 + rng.below(longest), 56 + rng.below(12));
    if rng.one(2) {
        return json!({"tick": tick, "len": len, "pitch": pitch, "play": a_play(rng)});
    }
    json!([tick, len, pitch, 1 + rng.below(127), rng.below(2)])
}

/// How a note is played: mostly right, and sometimes with a value that is none.
fn a_play(rng: &mut Rng) -> Value {
    let mut play = json!({});
    for _ in 0..rng.below(4) {
        let (key, value) = match rng.below(12) {
            0..=3 => ("string", json!(1 + rng.below(7))),
            4 => ("reach", json!(rng.of(&["hammer", "slide", "shift"]))),
            5 => {
                let mut places: Vec<usize> = (0..1 + rng.below(8)).map(|_| rng.below(9)).collect();
                places.sort_unstable();
                let cents = |rng: &mut Rng| rng.below(9) as f64 / 2.0 - 2.0;
                let places = places.iter().map(|p| json!([*p as f64 / 8.0, cents(rng)]));
                ("bend", places.collect())
            }
            6 => ("harmonic", json!(rng.of(&["natural", "pinch"]))),
            7 => (rng.of(&["partial", "over"]), num(rng, 25)),
            8 => ("slideOut", json!(rng.of(&["down", "up"]))),
            9 => (rng.of(&["ring", "staccato", "grace"]), json!(rng.one(2))),
            10 => ("trill", json!([num(rng, 13), num(rng, 961)])),
            _ => (
                rng.of(&["late", "tremolo", "vibrato", "damp"]),
                odd_value(rng),
            ),
        };
        play[key] = value;
    }
    play
}

/// Some tuning, and sometimes none.
fn a_tuning(rng: &mut Rng) -> Value {
    match rng.below(8) {
        0 => Value::Null,
        1 => odd_value(rng),
        2 => (0..rng.below(14)).map(|_| num(rng, 116)).collect(),
        3 => json!([43, 38, 33, 28]),
        4 => json!([67, 60, 64, 69]),
        _ => json!([64, 59, 55, 50, 45, 40 - rng.below(5)]),
    }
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

/// Seconds, of which some are at or past an edge.
fn seconds(rng: &mut Rng) -> Value {
    match rng.below(12) {
        0 => odd_value(rng),
        1 => json!(rng.of(&[0.0, 0.004, 0.005, 1800.0, 1800.1])),
        _ => json!(rng.below(2500) as f64 / 1000.0),
    }
}

fn an_audio_op(d: &NativeDoc, rng: &mut Rng) -> Value {
    let audio = d.audio().cloned().unwrap_or_default();
    let some = |rng: &mut Rng, most: usize| -> Vec<u32> {
        (0..rng.below(most))
            .filter_map(|_| audio.clips.get(rng.below(audio.clips.len().max(1))))
            .map(|c| c.id)
            .collect()
    };
    let song = d.model();
    let order = rng.below(song.sequence.len());
    let tick = num(rng, 24 * 240);
    let recording = |rng: &mut Rng| format!("r{}", rng.of(&[1, 1, 2, 2, 3, 3, 4]));
    let cut = rng.one(2);
    let fields = |rng: &mut Rng, clip: &mut Value| {
        for key in [
            "seconds", "fade_in", "fade_out", "from", "take", "gain", "mute",
        ] {
            if rng.one(4) {
                clip[key] = match key {
                    "take" => num(rng, 2),
                    "gain" => rng.of(&[json!(0), json!(0.5), json!(8), json!(8.1)]),
                    "mute" => json!(rng.one(2)),
                    _ => seconds(rng),
                };
            }
        }
    };
    match rng.below(12) {
        0..=2 => {
            let add = (0..rng.below(3)).map(|_| {
                let channel = rng.of(&[1, 1, 3, 3, 0]);
                let mut clip =
                    json!({"channel": channel, "order": order, "tick": num(rng, 24 * 240)});
                if rng.one(3) {
                    let (a, b) = (recording(rng), recording(rng));
                    clip["takes"] = json!([[a, seconds(rng)], {"recording": b}]);
                } else {
                    clip["recording"] = json!(recording(rng));
                }
                fields(rng, &mut clip);
                clip
            });
            let add: Vec<Value> = add.collect();
            json!({"op": "edit_audio", "add": add, "cut": cut})
        }
        3 | 4 => {
            let ids = some(rng, 4);
            let set = ids.into_iter().map(|id| {
                let mut clip = json!({"id": id});
                fields(rng, &mut clip);
                if rng.one(3) {
                    (clip["order"], clip["tick"]) = (json!(order), num(rng, 24 * 240));
                }
                clip
            });
            let set: Vec<Value> = set.collect();
            let remove = if rng.one(3) { some(rng, 2) } else { vec![] };
            json!({"op": "edit_audio", "set": set, "remove": remove, "cut": cut})
        }
        5 | 6 => {
            let by = rng.below(9000) as i64 - 4500;
            json!({"op": "move_audio", "ids": some(rng, 4), "ticks": by,
                "channels": rng.of(&[0, 0, 2, -2, 1]), "copy": rng.one(3), "cut": cut})
        }
        7 => {
            let id = some(rng, 9).first().copied();
            json!({"op": "trim_audio", "id": id, "edge": rng.of(&["start", "end"]), "order": order, "tick": tick})
        }
        8 | 9 => {
            json!({"op": "split_audio", "ids": some(rng, 5), "order": order, "tick": tick})
        }
        10 => json!({"op": "join_audio", "ids": some(rng, 4)}),
        _ => rng.of(&[
            json!({"op": "set_audio_track", "channel": 1, "instrument": 2}),
            json!({"op": "set_audio_track", "channel": 3, "instrument": 1}),
            json!({"op": "set_audio_track", "channel": 0, "instrument": null}),
            json!({"op": "drop_recordings"}),
            json!({"op": "rename_recording", "recording": "r1", "name": "Another"}),
            json!({"op": "move_order", "from": order, "to": 0}),
            json!({"op": "delete_order", "index": order}),
            json!({"op": "insert_order", "index": order, "pattern": 0}),
            json!({"op": "set_order", "index": order, "pattern": 0}),
            json!({"op": "move_track", "channel": 1, "to": 3}),
            json!({"op": "duplicate_track", "channel": 1}),
            json!({"op": "remove_track", "channel": 1, "force": true}),
        ]),
    }
}

/// Each recorded clip that an operation made is on a track that plays them, at a place of the
/// order list, and has its recordings. (A damaged file has others, which are silent.)
fn audio_holds(song: &NativeSong, was: &NativeSong, what: &str) {
    let Some(audio) = &song.audio else { return };
    let was = was.audio.as_ref().map_or(&[][..], |a| &a.clips);
    let mut ids = std::collections::HashSet::new();
    for c in &audio.clips {
        assert!(ids.insert(c.id) && c.id != 0, "{what}: the ids of {c:?}");
        if was.contains(c) {
            continue;
        }
        assert!(audio.slot_of(c.track as usize).is_some(), "{what}: {c:?}");
        let there = (c.order as usize) < song.sequence.len();
        assert!(
            there || was.iter().any(|w| w.order == c.order),
            "{what}: {c:?}"
        );
        assert!((0.005..=1800.0).contains(&c.seconds), "{what}: {c:?}");
        assert!(c.fade_in >= 0.0 && c.fade_out >= 0.0, "{what}: {c:?}");
        assert!(c.fade_in + c.fade_out <= c.seconds + 1e-9, "{what}: {c:?}");
        for t in &c.takes {
            let known = audio.recording(&t.recording).is_some();
            assert!(known && t.from >= 0.0, "{what}: {c:?}");
        }
    }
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
    let mut o = match rng.below(56) {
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
                    if rng.one(4) {
                        v["play"] = if rng.one(5) { Value::Null } else { a_play(rng) };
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
        34..=41 => return an_audio_op(d, rng),
        42 | 43 => {
            let mut o = json!({"op": "set_fretboard", "tuning": a_tuning(rng)});
            if rng.one(2) {
                o = json!({"op": "set_fretboard", "capo": num(rng, 8), "keep": rng.of(&["pitches", "frets"])});
            }
            o
        }
        44 | 45 => json!({"op": "suggest_strings", "all": rng.one(3)}),
        48.. => return effects::an_effect_op(d, rng),
        46 | 47 => {
            let mut o = json!({"op": "finger_note", "id": ids_of(d, p, t, rng).first().copied().unwrap_or(1)});
            o[rng.of(&["string", "fret"])] = num(rng, 13);
            o
        }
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
    if name == "set_fretboard" {
        o.as_object_mut().unwrap().remove("pattern");
    }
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
                if o["op"].as_str().is_some_and(|op| op.ends_with("_audio")) {
                    audio_holds(&now, &was, &what());
                }
                if matches!(
                    o["op"].as_str(),
                    Some("edit_notes" | "transform_notes" | "suggest_strings" | "finger_note")
                ) {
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
    d.audio_view();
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
