//! The native sequencer (`NativePlayer`).
//!
//! Two kinds of proof:
//! * parity with the another_synth DAW: every fixture song of
//!   `tests/fixtures/native` is played and what the sequencer says (rows,
//!   commands, global volume, loop wraps, the end) must equal the event stream the DAW's own
//!   engine produced, in both pitch modes (`daw_pitch: true` against the
//!   pre-fix DAW's `<name>.events.json` and its golden tuples, `false` against
//!   the fixed DAW's `<name>.ratio.events.json`, else the plain stream);
//! * the transport, on small synthetic songs: jumps, breaks, pattern loops and
//!   delays, speed and tempo, loops, seeks that prime the state, wraps,
//!   endings, stop and play from the audible row, live cell edits, and that
//!   none of it allocates.
#![cfg(feature = "native")]

use cubed_tracker::native::*;
use cubed_tracker::{Command, Loop, PitchSource, Ramp};
use serde_json::{json, Map, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

// ------------------------------------------------------------ counting allocator

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

/// Counts the allocations of the thread that switched counting on.
struct Counting;

fn count_one() {
    if COUNTING.with(Cell::get) {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_one();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_one();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The allocations `f` makes on this thread.
fn allocations_in<R>(f: impl FnOnce() -> R) -> (R, u64) {
    ALLOCATIONS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let result = f();
    COUNTING.with(|c| c.set(false));
    (result, ALLOCATIONS.with(Cell::get))
}

const RATE: f32 = 48_000.0;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("native")
}

// =================================================================================
// What the sequencer says, as the DAW's event stream says it
// =================================================================================

/// The instrument as the fixtures spell it: a slot's two-digit id, or `?` for
/// every id no slot has (`0A`, `00`, `131`, `1.5`: the sequencer names them all 0).
fn inst_text(instrument: u8) -> String {
    if instrument == 0 {
        "?".to_owned()
    } else {
        format!("{instrument:02}")
    }
}

/// The same for the DAW's own text.
fn dawn_inst(text: &str) -> String {
    match text.parse::<u16>() {
        Ok(n) if (1..=130).contains(&n) && format!("{n:02}") == text => text.to_owned(),
        _ => "?".to_owned(),
    }
}

/// An observer that writes the DAW's event objects (the shape of
/// `<name>.events.json`, minus `seq`) in the order it is told them.
struct Recorder {
    /// Pattern ids by program index.
    pattern_ids: Vec<String>,
    events: Vec<Value>,
    rows: Vec<Value>,
    /// Gxx / E0x of a row's first pass: they are told before the row, and the
    /// DAW's events carry the row they belong to.
    awaiting_row: Vec<usize>,
    /// The next global volume is the one a restart makes (no row).
    restarting: bool,
}

impl Recorder {
    fn new(song: &NativeSong) -> Recorder {
        Recorder {
            pattern_ids: song.patterns.iter().map(|p| p.id.clone()).collect(),
            events: Vec::new(),
            rows: Vec::new(),
            awaiting_row: Vec::new(),
            restarting: false,
        }
    }

    fn push(&mut self, ctx: &NativeCtx, mut event: Map<String, Value>) {
        event.insert("order".into(), json!(ctx.order));
        event.insert("row".into(), json!(ctx.row));
        event.insert("pat".into(), json!(self.pattern_ids[ctx.pattern]));
        self.events.push(Value::Object(event));
    }
}

fn obj(pairs: Vec<(&str, Value)>) -> Map<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn optional<T: serde::Serialize>(v: Option<T>) -> Value {
    v.map_or(Value::Null, |v| json!(v))
}

impl NativeObserver for Recorder {
    fn row(&mut self, info: &RowInfo) {
        let mut row = obj(vec![
            ("t", json!(info.time)),
            ("order", json!(info.order)),
            ("row", json!(info.row)),
            ("speed", json!(info.speed)),
            ("bpm", json!(info.bpm)),
            ("rowSec", json!(info.sec_per_row)),
            ("tickSec", json!(info.sec_per_tick)),
        ]);
        if info.repeat {
            row.insert("repeat".into(), json!(true));
        }
        self.rows.push(Value::Object(row));
        for i in self.awaiting_row.drain(..) {
            let e = self.events[i].as_object_mut().unwrap();
            e.insert("order".into(), json!(info.order));
            e.insert("row".into(), json!(info.row));
            e.insert("pat".into(), json!(self.pattern_ids[info.pattern]));
        }
    }

    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        let inst = json!(inst_text(ctx.instrument));
        let track = json!(ctx.track);
        let event = match *command {
            NativeCommand::NoteOn {
                midi,
                velocity,
                frequency,
                pan,
                offset,
            } => obj(vec![
                ("k", json!("noteOn")),
                ("t", json!(ctx.time)),
                ("track", track),
                ("inst", inst),
                ("midi", json!(midi)),
                ("vel", json!(velocity)),
                ("freq", json!(frequency)),
                ("pan", optional(pan)),
                ("offset", optional(offset)),
                ("tick", json!(ctx.tick_seconds)),
            ]),
            NativeCommand::NoteOff { midi } => obj(vec![
                ("k", json!("noteOff")),
                ("t", json!(ctx.time)),
                ("track", track),
                ("inst", inst),
                ("midi", optional(midi)),
            ]),
            NativeCommand::Retrigger {
                midi,
                velocity,
                frequency,
            } => obj(vec![
                ("k", json!("retrigger")),
                ("t", json!(ctx.time)),
                ("track", track),
                ("inst", inst),
                ("midi", json!(midi)),
                ("vel", json!(velocity)),
                ("freq", json!(frequency)),
            ]),
            NativeCommand::Pitch {
                frequency,
                source,
                end,
            } => {
                // The DAW's ramp is an event at the END of the glide.
                let (t, ramp) = match end {
                    PitchEnd::Step => (ctx.time, Value::Null),
                    PitchEnd::Exponential { until } => (until, json!("exponential")),
                };
                obj(vec![
                    ("k", json!("pitch")),
                    ("t", json!(t)),
                    ("track", track),
                    ("inst", inst),
                    ("voice", json!(-1)),
                    ("freq", json!(frequency)),
                    ("ramp", ramp),
                    (
                        "src",
                        match source {
                            Some(PitchSource::Table) => json!("table"),
                            Some(PitchSource::Target) => json!("target"),
                            None => Value::Null,
                        },
                    ),
                ])
            }
            NativeCommand::Volume { volume, end } => {
                let (t, ramp) = match end {
                    VolumeEnd::FromPrevious => (ctx.time, Value::Null),
                    VolumeEnd::Step => (ctx.time, json!("step")),
                    VolumeEnd::Linear { until } => (until, json!("linear")),
                };
                obj(vec![
                    ("k", json!("volume")),
                    ("t", json!(t)),
                    ("track", track),
                    ("inst", inst),
                    ("voice", json!(-1)),
                    ("vol", json!(volume)),
                    ("ramp", ramp),
                ])
            }
            NativeCommand::Pan { pan } => obj(vec![
                ("k", json!("pan")),
                ("t", json!(ctx.time)),
                ("track", track),
                ("inst", inst),
                ("voice", json!(-1)),
                ("pan", json!(((pan + 1.0) / 2.0).clamp(0.0, 1.0))),
            ]),
            NativeCommand::EnvelopePosition { tick } => obj(vec![
                ("k", json!("envPos")),
                ("t", json!(ctx.time)),
                ("track", track),
                ("inst", inst),
                ("voice", json!(-1)),
                ("tick", json!(tick)),
            ]),
            NativeCommand::Macro { index, value, ramp } => obj(vec![
                ("k", json!("macro")),
                ("t", json!(ctx.time)),
                ("inst", inst),
                ("idx", json!(index)),
                ("val", json!(value)),
                (
                    "ramp",
                    ramp.map_or(Value::Null, |r| {
                        json!({
                            "to": r.target,
                            "at": r.until,
                            "interp": match r.kind {
                                InterpKind::Linear => "linear",
                                InterpKind::Exponential => "exponential",
                            },
                        })
                    }),
                ),
            ]),
        };
        self.push(ctx, event);
    }

    fn global_volume(&mut self, time: f64, volume: f64) {
        let event = Value::Object(obj(vec![
            ("k", json!("global")),
            ("t", json!(time)),
            ("gain", json!(volume)),
        ]));
        if std::mem::take(&mut self.restarting) {
            self.events.push(event);
        } else {
            self.awaiting_row.push(self.events.len());
            self.events.push(event);
        }
    }

    fn filter(&mut self, time: f64, on: bool) {
        self.awaiting_row.push(self.events.len());
        self.events.push(Value::Object(obj(vec![
            ("k", json!("filter")),
            ("t", json!(time)),
            ("active", json!(on)),
        ])));
    }

    fn all_notes_off(&mut self, time: f64) {
        self.restarting = true;
        self.events.push(Value::Object(obj(vec![
            ("k", json!("allOff")),
            ("t", json!(time)),
        ])));
    }
}

struct Played {
    events: Vec<Value>,
    rows: Vec<Value>,
    finished: bool,
    end_time: Option<f64>,
    finish_time: Option<f64>,
}

/// Plays `song` the way the harness played it: from `start`, looped or not,
/// for `seconds` of song time (and a second more, which is dropped).
fn play_song(
    song: &NativeSong,
    looped: bool,
    daw_pitch: bool,
    seconds: f64,
    start: (usize, usize),
    rate: f32,
) -> Played {
    let program = NativeProgram::build(song).unwrap();
    let mut player = NativePlayer::new(program, rate, NativeOptions { looped, daw_pitch });
    let mut rec = Recorder::new(song);
    player.seek(start.0, start.1, 0);
    player.play(0);
    player.advance_to(((seconds + 1.0) * rate as f64).ceil() as u64, &mut rec);
    let t_of = |v: &Value| v["t"].as_f64().unwrap();
    rec.events.retain(|e| t_of(e) < seconds);
    rec.rows.retain(|r| t_of(r) < seconds);
    Played {
        events: rec.events,
        rows: rec.rows,
        finished: player.finished(),
        end_time: player.end_time(),
        finish_time: player.finish_time(),
    }
}

// =================================================================================
// Canonical order and a tolerant comparison (README, "Comparison rules")
// =================================================================================

/// `(time to 1 ns, group class, track, instrument text)`: filter, global and
/// allOff share one group that sorts first; a track's events are one group; a
/// macro is a group of its own, by instrument text.
fn event_key(e: &Value) -> (i64, u8, i64, String) {
    let ns = (e["t"].as_f64().unwrap() * 1e9).round() as i64;
    match e["k"].as_str().unwrap() {
        "filter" | "global" | "allOff" => (ns, 0, 0, String::new()),
        "macro" => (ns, 2, 0, e["inst"].as_str().unwrap().to_owned()),
        _ => (ns, 1, e["track"].as_i64().unwrap(), String::new()),
    }
}

/// Stable: ties inside one group keep their order.
fn canonical(mut events: Vec<Value>) -> Vec<Value> {
    events.sort_by_cached_key(event_key);
    events
}

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()) + 1e-12
}

/// Equal, numbers to 1e-9 relative.
fn same(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Number(a), Value::Number(b)) => close(a.as_f64().unwrap(), b.as_f64().unwrap()),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
        }
        _ => expected == actual,
    }
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn read_song(path: &Path) -> NativeSong {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    read_cmod(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The DAW's events as the comparison wants them: no `seq`, the instrument
/// text folded, a pattern id that names none of the song's replaced by the song's only pattern.
fn expected_events(raw: &Value, song: &NativeSong, seconds: f64) -> Vec<Value> {
    raw["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["t"].as_f64().unwrap() < seconds)
        .map(|e| {
            let mut e = e.as_object().unwrap().clone();
            e.remove("seq");
            if let Some(i) = e.get("inst").and_then(Value::as_str) {
                let i = dawn_inst(i);
                e.insert("inst".into(), json!(i));
            }
            if let Some(p) = e.get("pat").and_then(Value::as_str) {
                if song.pattern_index(p).is_none() && song.patterns.len() == 1 {
                    let id = song.patterns[0].id.clone();
                    e.insert("pat".into(), json!(id));
                }
            }
            Value::Object(e)
        })
        .collect()
}

fn expected_rows(raw: &Value, seconds: f64) -> Vec<Value> {
    raw["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["t"].as_f64().unwrap() < seconds)
        .map(|r| {
            let mut r = r.as_object().unwrap().clone();
            r.remove("ev");
            Value::Object(r)
        })
        .collect()
}

fn show(v: &[Value], at: usize) -> String {
    let lo = at.saturating_sub(2);
    (lo..(at + 3).min(v.len()))
        .map(|i| format!("{}{} {}", if i == at { ">" } else { " " }, i, v[i]))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Compares two lists, naming the first difference.
fn compare_lists(what: &str, expected: &[Value], actual: &[Value]) -> Result<(), String> {
    for (i, (e, a)) in expected.iter().zip(actual).enumerate() {
        if !same(e, a) {
            return Err(format!(
                "{what}: item {i} differs\nDAW:\n{}\nRust:\n{}",
                show(expected, i),
                show(actual, i)
            ));
        }
    }
    if expected.len() != actual.len() {
        let at = expected.len().min(actual.len());
        return Err(format!(
            "{what}: the DAW has {} items and Rust {}; first extra:\n{}",
            expected.len(),
            actual.len(),
            if expected.len() > actual.len() {
                show(expected, at)
            } else {
                show(actual, at)
            }
        ));
    }
    Ok(())
}

// ---- the DAW's golden tuples ---------------------------------------------------

fn ramp_code(ramp: &Value) -> i64 {
    match ramp.as_str() {
        Some("linear") => 1,
        Some("exponential") => 2,
        Some("step") => 3,
        _ => 0,
    }
}

fn or_minus_one(v: &Value) -> Value {
    if v.is_null() {
        json!(-1)
    } else {
        v.clone()
    }
}

/// `goldenTuples` of the DAW harness, for one event.
fn golden_tuple(e: &Value) -> Value {
    let k = e["k"].as_str().unwrap();
    let inst = e["inst"].clone();
    match k {
        "noteOn" | "noteOff" => json!([
            0,
            if k == "noteOn" { 0 } else { 1 },
            inst,
            e["track"],
            e["t"],
            or_minus_one(&e["midi"]),
            or_minus_one(e.get("vel").unwrap_or(&Value::Null)),
            or_minus_one(e.get("freq").unwrap_or(&Value::Null)),
            or_minus_one(e.get("pan").unwrap_or(&Value::Null)),
            or_minus_one(e.get("offset").unwrap_or(&Value::Null)),
            or_minus_one(e.get("tick").unwrap_or(&Value::Null)),
        ]),
        "pitch" => json!([
            1,
            inst,
            e["voice"],
            e["track"],
            e["t"],
            e["freq"],
            ramp_code(&e["ramp"])
        ]),
        "volume" => json!([
            2,
            inst,
            e["voice"],
            e["track"],
            e["t"],
            e["vol"],
            ramp_code(&e["ramp"])
        ]),
        "pan" => json!([3, inst, e["voice"], e["track"], e["t"], e["pan"]]),
        "macro" => {
            let ramp = &e["ramp"];
            json!([
                4,
                inst,
                e["t"],
                e["idx"],
                e["val"],
                if ramp.is_null() {
                    json!(-1)
                } else {
                    ramp["to"].clone()
                },
                if ramp.is_null() {
                    json!(-1)
                } else {
                    ramp["at"].clone()
                },
                match ramp["interp"].as_str() {
                    Some("linear") => 1,
                    Some("exponential") => 2,
                    _ => 0,
                }
            ])
        }
        "envPos" => json!([5, inst, e["voice"], e["track"], e["t"], e["tick"]]),
        "sampleOffset" => json!([6, inst, e["voice"], e["track"], e["t"], e["offset"]]),
        "retrigger" => json!([
            7,
            inst,
            e["track"],
            e["t"],
            e["midi"],
            e["vel"],
            or_minus_one(e.get("freq").unwrap_or(&Value::Null))
        ]),
        "global" => json!([8, e["t"], e["gain"]]),
        "filter" => json!([9, e["t"], if e["active"] == json!(true) { 1 } else { 0 }]),
        "allOff" => json!([10, e["t"]]),
        other => panic!("unknown event kind {other}"),
    }
}

/// The canonical key of a golden tuple (the same as [`event_key`]).
fn tuple_key(t: &Value) -> (i64, u8, i64, String) {
    let a = t.as_array().unwrap();
    let ns = |i: usize| (a[i].as_f64().unwrap() * 1e9).round() as i64;
    let track = |i: usize| a[i].as_i64().unwrap();
    match a[0].as_i64().unwrap() {
        0 => (ns(4), 1, track(3), String::new()),
        1..=3 | 5 | 6 => (ns(4), 1, track(3), String::new()),
        4 => (ns(2), 2, 0, a[1].as_str().unwrap().to_owned()),
        7 => (ns(3), 1, track(2), String::new()),
        8..=10 => (ns(1), 0, 0, String::new()),
        other => panic!("unknown golden tuple {other}"),
    }
}

/// The DAW's golden tuples with the instrument text folded, in canonical order.
fn golden_tuples(raw: &Value, seconds: f64) -> Vec<Value> {
    let mut tuples: Vec<Value> = raw["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            let mut t = t.clone();
            let a = t.as_array_mut().unwrap();
            // The instrument is a string at index 2 of a note, at 1 of the rest.
            let at = if a[0] == json!(0) { 2 } else { 1 };
            if let Some(text) = a[at].as_str() {
                let i = dawn_inst(text);
                a[at] = json!(i);
            }
            t
        })
        .collect();
    let time = |t: &Value| match t[0].as_i64().unwrap() {
        0 | 1 | 2 | 3 | 5 | 6 => t[4].as_f64().unwrap(),
        4 => t[2].as_f64().unwrap(),
        7 => t[3].as_f64().unwrap(),
        _ => t[1].as_f64().unwrap(),
    };
    tuples.retain(|t| time(t) < seconds);
    tuples.sort_by_cached_key(tuple_key);
    tuples
}

// ---- one fixture song ----------------------------------------------------------

struct Entry {
    name: String,
    seconds: f64,
    looped: bool,
    start: (usize, usize),
}

fn index() -> Vec<Entry> {
    read_json(&fixtures().join("index.json"))["songs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| Entry {
            name: s["name"].as_str().unwrap().to_owned(),
            seconds: s["seconds"].as_f64().unwrap(),
            looped: s["loop"].as_bool().unwrap(),
            start: (
                s["startSequence"].as_u64().unwrap() as usize,
                s["startRow"].as_u64().unwrap() as usize,
            ),
        })
        .collect()
}

/// The stream file the mode is held against: the fixed DAW's `.ratio.events.json`
/// when there is one, else the plain stream (identical in both modes).
fn events_file(dir: &Path, stem: &str, daw_pitch: bool) -> PathBuf {
    let ratio = dir.join(format!("{stem}.ratio.events.json"));
    if !daw_pitch && ratio.exists() {
        ratio
    } else {
        dir.join(format!("{stem}.events.json"))
    }
}

/// Everything the DAW's stream says about a song, against what the sequencer
/// does: rows, events (canonical order), the end.
#[allow(clippy::too_many_arguments)]
fn check_stream(
    label: &str,
    song: &NativeSong,
    expected_file: &Path,
    looped: bool,
    daw_pitch: bool,
    seconds: f64,
    start: (usize, usize),
    rate: f32,
) -> Result<(), String> {
    let raw = read_json(expected_file);
    let played = play_song(song, looped, daw_pitch, seconds, start, rate);
    let fail = |e: String| format!("{label} (daw_pitch={daw_pitch}, {rate} Hz): {e}");

    let (exp_rows, exp_events) = (
        expected_rows(&raw, seconds),
        canonical(expected_events(&raw, song, seconds)),
    );
    let act_events = canonical(played.events.clone());
    compare_lists("rows", &exp_rows, &played.rows).map_err(fail)?;
    compare_lists("events", &exp_events, &act_events).map_err(fail)?;
    // The times are the DAW's to the last bit: the same sums in the same order.
    for (what, exp, act) in [
        ("rows", &exp_rows, &played.rows),
        ("events", &exp_events, &act_events),
    ] {
        for (i, (e, a)) in exp.iter().zip(act).enumerate() {
            if e["t"].as_f64() != a["t"].as_f64() {
                return Err(fail(format!(
                    "{what}: item {i}: the time is {} in the DAW and {} here\n{e}\n{a}",
                    e["t"], a["t"]
                )));
            }
        }
    }

    // The end: `endTime` is the exact time the song ends at; a song still
    // playing at the end of the window has none we know of.
    let end = &raw["songEnd"];
    let exp_end = end["endTime"].as_f64();
    match (exp_end, played.end_time) {
        (Some(e), Some(a)) if close(e, a) => {}
        (Some(e), a) => {
            return Err(fail(format!(
                "song end: the DAW ends at {e}, Rust at {a:?}"
            )));
        }
        (None, Some(a)) if a <= seconds => {
            return Err(fail(format!("song end: the DAW does not end, Rust at {a}")));
        }
        (None, _) => {}
    }
    let ended = end["ended"].as_bool().unwrap();
    let rust_ended = played.end_time.is_some_and(|t| t <= seconds);
    if ended != rust_ended {
        return Err(fail(format!(
            "songEnd fired: DAW {ended}, Rust end time {:?}",
            played.end_time
        )));
    }
    // 'stopped' is reached at the end time, or when a jump past the order list
    // stops it (the DAW does that as it schedules, up to its look-ahead early).
    let stopped = end["finalState"].as_str() == Some("stopped");
    let rust_stopped = played.finished && played.finish_time.is_some_and(|t| t <= seconds + 0.5);
    if stopped != rust_stopped {
        return Err(fail(format!(
            "final state: DAW {}, Rust finished {} at {:?}",
            end["finalState"], played.finished, played.finish_time
        )));
    }
    Ok(())
}

/// A fixture song in one pitch mode: the events file, and (for `daw_pitch`) the golden tuples.
fn check_fixture(entry: &Entry, daw_pitch: bool, rate: f32) -> Result<(), String> {
    let dir = fixtures();
    let song = read_song(&dir.join(format!("{}.cmod", entry.name)));
    check_stream(
        &entry.name,
        &song,
        &events_file(&dir, &entry.name, daw_pitch),
        entry.looped,
        daw_pitch,
        entry.seconds,
        entry.start,
        rate,
    )?;
    if daw_pitch {
        let golden = read_json(&dir.join(format!("{}.golden.json", entry.name)));
        let played = play_song(&song, entry.looped, true, entry.seconds, entry.start, rate);
        let mut tuples: Vec<Value> = played.events.iter().map(golden_tuple).collect();
        tuples.sort_by_cached_key(tuple_key);
        compare_lists(
            "golden tuples",
            &golden_tuples(&golden, entry.seconds),
            &tuples,
        )
        .map_err(|e| format!("{} (daw_pitch=true): {e}", entry.name))?;
    }
    Ok(())
}

/// Runs `check` over the named songs and fails with every difference.
fn check_all(names: &[&str], daw_pitch: bool) {
    let entries = index();
    let mut failures = Vec::new();
    for name in names {
        let entry = entries
            .iter()
            .find(|e| e.name.starts_with(name))
            .unwrap_or_else(|| panic!("no fixture {name}"));
        if let Err(e) = check_fixture(entry, daw_pitch, RATE) {
            failures.push(e);
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

// ---------------------------------------------------------------------------------
// Parity with the DAW
// ---------------------------------------------------------------------------------

mod parity {
    use super::*;

    /// All 76 songs against the pre-fix DAW: the events file and its golden tuples.
    #[test]
    fn every_fixture_matches_the_pre_fix_daw_with_daw_pitch() {
        let entries = index();
        assert_eq!(entries.len(), 76, "the fixture set changed");
        let failures: Vec<String> = entries
            .iter()
            .filter_map(|e| check_fixture(e, true, RATE).err())
            .collect();
        assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
    }

    /// All 76 songs against the fixed DAW (its ratio stream where it differs).
    #[test]
    fn every_fixture_matches_the_fixed_daw_without_daw_pitch() {
        let entries = index();
        let failures: Vec<String> = entries
            .iter()
            .filter_map(|e| check_fixture(e, false, RATE).err())
            .collect();
        assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
    }

    /// Times are song seconds: the sample rate moves nothing but the frame
    /// the sequencer is told to stop at.
    #[test]
    fn the_stream_does_not_depend_on_the_sample_rate() {
        let entries = index();
        for name in ["n09", "n18", "n25", "n31", "n54", "n59"] {
            let entry = entries.iter().find(|e| e.name.starts_with(name)).unwrap();
            for rate in [44_100.0, 96_000.0] {
                check_fixture(entry, false, rate).unwrap_or_else(|e| panic!("{e}"));
            }
        }
    }

    /// The three songs the DAW loads with a default pattern: the loader gives
    /// the player the same song.
    #[test]
    fn the_files_the_daw_repairs_play_as_it_plays_them() {
        let dir = fixtures().join("negative");
        let follow = read_json(&fixtures().join("index.json"))["followDaw"].clone();
        let mut failures = Vec::new();
        for (file, info) in follow.as_object().unwrap() {
            let stem = file.trim_end_matches(".cmod");
            let song = read_song(&dir.join(file));
            let seconds = info["seconds"].as_f64().unwrap();
            if let Err(e) = check_stream(
                stem,
                &song,
                &dir.join(format!("{stem}.events.json")),
                false,
                false,
                seconds,
                (0, 0),
                RATE,
            ) {
                failures.push(e);
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
    }

    /// n29, n30, n31, n39, n53, n68: a row with an instrument and nothing but a
    /// macro revives the track's last note (a ghost MIDI 60 on a fresh track),
    /// unless an effect (EF0) is on the row; speed, volume and effect rows do not.
    #[test]
    fn the_retrigger_rules() {
        for daw_pitch in [true, false] {
            check_all(&["n29", "n30", "n31", "n39", "n53", "n68"], daw_pitch);
        }
    }

    /// n37: a tempo on one track governs the whole row, the ticks of the tracks before it included.
    #[test]
    fn a_tempo_governs_the_whole_row() {
        for daw_pitch in [true, false] {
            check_all(
                &["n37", "n18", "n34", "n57", "n58", "n59", "n60"],
                daw_pitch,
            );
        }
    }

    /// n44-n50 (and n20-n26, n61, n62): Dxx and Bxx at the end of the song, looped and not.
    #[test]
    fn the_end_of_the_sequence() {
        for daw_pitch in [true, false] {
            check_all(
                &[
                    "n20", "n21", "n22", "n23", "n24", "n25", "n26", "n44", "n45", "n46", "n47",
                    "n48", "n49", "n50", "n61", "n62",
                ],
                daw_pitch,
            );
        }
    }

    /// n16: one E6x counter for every E6x row.  n15: EEx.  n13: ECx, EDx, Kxx.
    #[test]
    fn pattern_loops_delays_and_note_delays() {
        for daw_pitch in [true, false] {
            check_all(&["n13", "n15", "n16", "n63"], daw_pitch);
        }
    }

    /// n51, n52: a start in the middle primes speed, tempo and each track's instrument.
    #[test]
    fn songs_started_in_the_middle() {
        for daw_pitch in [true, false] {
            check_all(&["n51", "n52"], daw_pitch);
        }
    }

    /// The DAW's own fixture streams: the rows really are the cumulative sum
    /// (row 7 of n29 is at 0.7999999999999999, not 0.8).
    #[test]
    fn row_times_are_the_daws_cumulative_sum() {
        let song = read_song(&fixtures().join("n29_macro_only_retrigger.cmod"));
        let played = play_song(&song, false, false, 5.0, (0, 0), RATE);
        let t: Vec<f64> = played
            .rows
            .iter()
            .map(|r| r["t"].as_f64().unwrap())
            .collect();
        assert_eq!(t[7], 0.7999999999999999, "{t:?}");
        assert_eq!(t[9], 0.9999999999999999);
        assert_eq!(played.end_time, Some(1.7000000000000004));
    }

    /// With `daw_pitch` a note from MIDI 59 up plays at 245.22 Hz, as the pre-fix
    /// DAW played it; without, at its own pitch.
    #[test]
    fn daw_pitch_clamps_high_notes_and_the_default_does_not() {
        let song = read_song(&fixtures().join("n40_clamp_hi_notes.cmod"));
        let notes = |daw_pitch: bool| -> Vec<(f64, f64)> {
            play_song(&song, false, daw_pitch, 4.0, (0, 0), RATE)
                .events
                .iter()
                .filter(|e| e["k"] == "noteOn")
                .map(|e| (e["midi"].as_f64().unwrap(), e["freq"].as_f64().unwrap()))
                .filter(|n| n.0 >= 59.0)
                .collect()
        };
        let (clamped, exact) = (notes(true), notes(false));
        assert!(!clamped.is_empty() && clamped.len() == exact.len());
        for (c, e) in clamped.iter().zip(&exact) {
            assert!((c.1 - 245.2223).abs() < 0.01, "daw_pitch {c:?}");
            let want = 440.0 * ((e.0 - 69.0) / 12.0).exp2();
            assert!((e.1 - want).abs() < 1e-9 * want, "exact {e:?} vs {want}");
        }
    }
}

// ---------------------------------------------------------------------------------
// Songs of your own, dumped from the DAW
// ---------------------------------------------------------------------------------

mod external {
    use super::*;

    /// `CUBED_DAW_STREAMS=<dir>`: for every `<name>.cmod` in the directory with a
    /// `<name>.events.json` (the DAW harness's `dump_events.sh --pitch daw`) and,
    /// if the pitch mode matters, a `<name>.ratio.events.json` (`--pitch ratio`),
    /// the sequencer's stream must equal the DAW's, over the window, loop switch and start
    /// position the dump says it used (`options` in the file). Skipped when unset. This is
    /// how real songs (and any song a rule needs a check for) are held against the
    /// DAW without committing them.
    #[test]
    fn songs_dumped_from_the_daw_play_as_it_plays_them() {
        let Some(dir) = std::env::var_os("CUBED_DAW_STREAMS") else {
            return;
        };
        let dir = PathBuf::from(dir);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| {
                let path = e.ok()?.path();
                (path.extension()? == "cmod")
                    .then(|| path.file_stem()?.to_str().map(str::to_owned))?
            })
            .collect();
        names.sort();
        let mut failures = Vec::new();
        let mut checked = 0;
        for name in &names {
            let plain = dir.join(format!("{name}.events.json"));
            if !plain.exists() {
                continue;
            }
            let options = read_json(&plain)["options"].clone();
            let seconds = options["seconds"].as_f64().unwrap();
            let looped = options["loop"].as_bool().unwrap();
            let start = (
                options["startSequence"].as_u64().unwrap() as usize,
                options["startRow"].as_u64().unwrap() as usize,
            );
            let song = read_song(&dir.join(format!("{name}.cmod")));
            for daw_pitch in [true, false] {
                let file = events_file(&dir, name, daw_pitch);
                if let Err(e) =
                    check_stream(name, &song, &file, looped, daw_pitch, seconds, start, RATE)
                {
                    failures.push(e);
                }
            }
            checked += 1;
        }
        eprintln!("checked {checked} songs from {}", dir.display());
        assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
    }
}

// ---------------------------------------------------------------------------------
// Small synthetic songs
// ---------------------------------------------------------------------------------

/// A pattern of `rows` rows and `tracks` empty tracks.
fn pattern(id: &str, rows: u32, tracks: usize) -> NativePattern {
    NativePattern::new(id, id, rows, tracks)
}

/// Puts a cell (a blank string is a blank column): note, instrument, volume,
/// effect column 1, effect column 2.
fn put(p: &mut NativePattern, track: usize, row: u32, cols: [&str; 5]) {
    let text = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    let mut e = NativeEntry::new(row);
    e.note = text(cols[0]);
    e.instrument = text(cols[1]);
    e.volume = text(cols[2]);
    e.macro_ = text(cols[3]);
    e.macro2 = text(cols[4]);
    p.tracks[track].entries.push(e);
}

fn song_of(patterns: Vec<NativePattern>, order: &[usize]) -> NativeSong {
    let mut song = NativeSong::empty();
    song.patterns = patterns.into_iter().map(Arc::new).collect();
    song.sequence = order.iter().map(|&i| song.patterns[i].id.clone()).collect();
    song.current_pattern_id = Some(song.patterns[0].id.clone());
    song
}

/// What the sequencer told, in order.
#[derive(Default)]
struct Log {
    rows: Vec<RowInfo>,
    commands: Vec<(NativeCtx, NativeCommand)>,
    all_off: Vec<f64>,
    globals: Vec<(f64, f64)>,
    filters: Vec<(f64, bool)>,
}

impl NativeObserver for Log {
    fn row(&mut self, info: &RowInfo) {
        self.rows.push(*info);
    }
    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        self.commands.push((*ctx, *command));
    }
    fn global_volume(&mut self, time: f64, volume: f64) {
        self.globals.push((time, volume));
    }
    fn filter(&mut self, time: f64, on: bool) {
        self.filters.push((time, on));
    }
    fn all_notes_off(&mut self, time: f64) {
        self.all_off.push(time);
    }
}

impl Log {
    fn positions(&self) -> Vec<(usize, usize)> {
        self.rows.iter().map(|r| (r.order, r.row)).collect()
    }
    fn note_ons(&self) -> Vec<(f64, usize, f64)> {
        self.commands
            .iter()
            .filter_map(|(c, n)| match n {
                NativeCommand::NoteOn { midi, .. } => Some((c.time, c.track, *midi)),
                _ => None,
            })
            .collect()
    }
}

fn player_for(song: &NativeSong, looped: bool) -> NativePlayer {
    NativePlayer::new(
        NativeProgram::build(song).unwrap(),
        RATE,
        NativeOptions {
            looped,
            daw_pitch: false,
        },
    )
}

/// Plays `seconds` from the top.
fn run(song: &NativeSong, looped: bool, seconds: f64) -> (NativePlayer, Log) {
    let mut p = player_for(song, looped);
    let mut log = Log::default();
    p.play(0);
    p.advance_to((seconds * RATE as f64) as u64, &mut log);
    (p, log)
}

/// The commands told for row `row` the `round`-th time it starts (a song of one
/// pattern).
fn commands_in_row(log: &Log, round: usize, row: usize) -> Vec<NativeCommand> {
    let starts: Vec<f64> = log
        .rows
        .iter()
        .filter(|r| r.row == row)
        .map(|r| r.time)
        .collect();
    let (from, to) = (starts[round], starts[round] + log.rows[0].sec_per_row);
    log.commands
        .iter()
        .filter(|(c, _)| c.time >= from - 1e-12 && c.time < to - 1e-12)
        .map(|(_, n)| *n)
        .collect()
}

fn sec_per_row(bpm: f64, speed: u32) -> f64 {
    (60_000.0 / bpm) / 4.0 * (speed as f64 / 6.0) / 1000.0
}

mod transport {
    use super::*;

    #[test]
    fn a_new_player_is_stopped_at_the_top_and_play_starts_the_first_row_at_the_frame() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        let song = song_of(vec![a], &[0]);
        let mut p = player_for(&song, true);
        let s = p.status();
        assert_eq!(
            (s.playing, s.finished, s.order, s.row, s.speed),
            (false, false, 0, 0, 6)
        );
        assert_eq!(s.bpm, 120.0);
        // Not playing: nothing runs.
        let mut log = Log::default();
        p.advance_to(100_000, &mut log);
        assert!(log.rows.is_empty());
        // Play at frame 48000: the first row starts at second 1.
        p.play(48_000);
        assert!(p.playing() && p.status().playing);
        p.advance_to(300_000, &mut log);
        assert_eq!(log.rows[0].time, 1.0);
        assert_eq!(p.frame_at(log.rows[0].time), 48_000);
        assert_eq!(log.commands[0].0.time, 1.0);
        // A second play while it plays does nothing.
        p.play(0);
        assert_eq!(p.status().frame, 300_000);
    }

    #[test]
    fn frame_at_is_the_first_frame_at_or_after_the_time_with_the_daws_tolerance() {
        let p = player_for(&song_of(vec![pattern("a", 4, 1)], &[0]), false);
        assert_eq!(p.frame_at(0.0), 0);
        assert_eq!(p.frame_at(1.0), 48_000);
        assert_eq!(p.frame_at(1.0 / 48_000.0), 1);
        assert_eq!(p.frame_at(1.5 / 48_000.0), 2);
        // A hair above a frame is that frame (a row time is a running sum).
        assert_eq!(p.frame_at(1.0 + 1e-12), 48_000);
        assert_eq!(p.frame_at(-1.0), 0);
    }

    #[test]
    fn rows_run_in_order_and_the_song_ends_after_its_last_row() {
        let a = pattern("a", 4, 1);
        let b = pattern("b", 3, 1);
        let song = song_of(vec![a, b], &[0, 1, 0]);
        let (p, log) = run(&song, false, 10.0);
        assert_eq!(
            log.positions(),
            vec![
                (0, 0),
                (0, 1),
                (0, 2),
                (0, 3),
                (1, 0),
                (1, 1),
                (1, 2),
                (2, 0),
                (2, 1),
                (2, 2),
                (2, 3),
            ]
        );
        assert!(p.finished());
        let end = p.end_time().unwrap();
        // 11 rows of 0.125 s (120 bpm, speed 6), summed row by row.
        let mut t = 0.0;
        for _ in 0..11 {
            t += sec_per_row(120.0, 6);
        }
        assert_eq!(end, t);
        assert_eq!(p.finish_time(), Some(end));
        assert!(!p.status().playing);
        assert!(p.status().finished);
        assert_eq!(p.wrapped_at(), None, "not looped: no wrap");
    }

    #[test]
    fn the_song_is_not_finished_until_the_end_time_is_reached() {
        let song = song_of(vec![pattern("a", 4, 1)], &[0]);
        let mut p = player_for(&song, false);
        let mut log = Log::default();
        p.play(0);
        // The last row (3) starts at 0.375 and the song ends at 0.5.
        p.advance_to(p.frame_at(0.4), &mut log);
        assert_eq!(log.rows.len(), 4);
        assert!(!p.finished());
        assert_eq!(
            p.end_time(),
            None,
            "the end is found when the row after the last is reached"
        );
        p.advance_to(p.frame_at(0.5), &mut log);
        assert!(
            !p.finished(),
            "up to but not including the frame of the end"
        );
        p.advance_to(p.frame_at(0.5) + 1, &mut log);
        assert!(p.finished());
        assert_eq!(p.end_time(), Some(0.5));
        // After the end it stays finished and tells nothing more.
        let n = log.rows.len();
        p.advance_to(1_000_000, &mut log);
        assert_eq!(log.rows.len(), n);
    }

    #[test]
    fn play_after_the_end_starts_from_the_top() {
        let mut a = pattern("a", 2, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        let song = song_of(vec![a], &[0]);
        let (mut p, log) = {
            let (p, l) = run(&song, false, 5.0);
            (p, l)
        };
        assert!(p.finished());
        assert_eq!(log.note_ons().len(), 1);
        let mut log2 = Log::default();
        p.play(480_000);
        assert!(!p.finished() && p.playing());
        p.advance_to(600_000, &mut log2);
        assert_eq!(log2.positions(), vec![(0, 0), (0, 1)]);
        assert_eq!(log2.rows[0].time, 10.0);
        assert_eq!(log2.note_ons().len(), 1);
    }

    #[test]
    fn bxx_jumps_to_an_order_and_beats_dxx_on_its_row() {
        let mut a = pattern("a", 8, 2);
        put(&mut a, 0, 2, ["", "", "", "B02", ""]);
        put(&mut a, 1, 2, ["", "", "", "D05", ""]);
        let b = pattern("b", 8, 1);
        let c = pattern("c", 8, 1);
        let song = song_of(vec![a, b, c], &[0, 1, 2]);
        let (_, log) = run(&song, false, 10.0);
        let rows = log.positions();
        assert_eq!(&rows[..4], &[(0, 0), (0, 1), (0, 2), (2, 0)]);
        assert!(rows.iter().all(|r| r.0 != 1), "order 1 is skipped");
        // The other way round (Dxx on track 0): the Bxx still wins.
        let mut a = pattern("a", 8, 2);
        put(&mut a, 0, 2, ["", "", "", "D05", ""]);
        put(&mut a, 1, 2, ["", "", "", "B02", ""]);
        let song = song_of(vec![a, pattern("b", 8, 1), pattern("c", 8, 1)], &[0, 1, 2]);
        let (_, log) = run(&song, false, 10.0);
        assert_eq!(log.positions()[3], (2, 0));
    }

    #[test]
    fn dxx_is_decimal_goes_to_the_next_pattern_and_clamps() {
        let mut a = pattern("a", 8, 1);
        put(&mut a, 0, 1, ["", "", "", "D16", ""]);
        let b = pattern("b", 32, 1);
        let song = song_of(vec![a, b], &[0, 1]);
        let (_, log) = run(&song, false, 20.0);
        assert_eq!(&log.positions()[..4], &[(0, 0), (0, 1), (1, 16), (1, 17)]);
        // Past the length of the pattern it lands in: its last row.
        let mut a = pattern("a", 8, 1);
        put(&mut a, 0, 1, ["", "", "", "D99", ""]);
        let song = song_of(vec![a, pattern("b", 8, 1)], &[0, 1]);
        let (_, log) = run(&song, false, 20.0);
        assert_eq!(
            log.positions(),
            vec![(0, 0), (0, 1), (1, 7)],
            "row 7 is the last of the song"
        );
    }

    #[test]
    fn dxx_after_a_pattern_delay_on_the_row_lands_one_row_later() {
        let mut a = pattern("a", 8, 2);
        put(&mut a, 0, 1, ["", "", "", "EE1", ""]);
        put(&mut a, 1, 1, ["", "", "", "D02", ""]);
        let song = song_of(vec![a, pattern("b", 8, 1)], &[0, 1]);
        let (_, log) = run(&song, false, 20.0);
        let rows = log.positions();
        assert_eq!(&rows[..5], &[(0, 0), (0, 1), (0, 1), (1, 3), (1, 4)]);
        assert!(!log.rows[1].repeat && log.rows[2].repeat);
        // The delay on a later track does not move the target.
        let mut a = pattern("a", 8, 2);
        put(&mut a, 0, 1, ["", "", "", "D02", ""]);
        put(&mut a, 1, 1, ["", "", "", "EE1", ""]);
        let song = song_of(vec![a, pattern("b", 8, 1)], &[0, 1]);
        let (_, log) = run(&song, false, 20.0);
        assert_eq!(
            &log.positions()[..5],
            &[(0, 0), (0, 1), (0, 1), (1, 2), (1, 3)]
        );
    }

    #[test]
    fn a_jump_waits_for_a_pattern_delay_to_play_out() {
        let mut a = pattern("a", 8, 2);
        put(&mut a, 0, 1, ["", "", "", "EE2", ""]);
        put(&mut a, 1, 1, ["", "", "", "B01", ""]);
        let song = song_of(vec![a, pattern("b", 8, 1)], &[0, 1]);
        let (_, log) = run(&song, false, 20.0);
        // The row plays three times before the jump is taken.
        assert_eq!(
            &log.positions()[..5],
            &[(0, 0), (0, 1), (0, 1), (0, 1), (1, 0)]
        );
    }

    #[test]
    fn e6x_loops_a_row_range_with_one_counter() {
        let mut a = pattern("a", 6, 1);
        put(&mut a, 0, 1, ["", "", "", "E60", ""]);
        put(&mut a, 0, 3, ["", "", "", "E62", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 20.0);
        // E62 loads 2 on the first visit, counts down on the later ones: the
        // rows 1-3 play three times in all.
        assert_eq!(
            log.positions().iter().map(|r| r.1).collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 1, 2, 3, 1, 2, 3, 4, 5]
        );
        // The loop start is forgotten when the next pattern starts.
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 2, ["", "", "", "E60", ""]);
        let mut b = pattern("b", 4, 1);
        put(&mut b, 0, 1, ["", "", "", "E61", ""]);
        let song = song_of(vec![a, b], &[0, 1]);
        let (_, log) = run(&song, false, 20.0);
        let rows = log.positions();
        // In b the E61 jumps to the start of b (row 0), not to a's row 2.
        assert_eq!(&rows[4..9], &[(1, 0), (1, 1), (1, 0), (1, 1), (1, 2)]);
    }

    #[test]
    fn eex_plays_a_row_x_plus_one_times_and_holds_its_notes() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 1, ["C-4", "01", "", "EE2", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 20.0);
        let rows: Vec<(usize, bool)> = log.rows.iter().map(|r| (r.row, r.repeat)).collect();
        assert_eq!(
            rows,
            vec![
                (0, false),
                (1, false),
                (1, true),
                (1, true),
                (2, false),
                (3, false)
            ]
        );
        // Each play is a row long, and the next row follows the last.
        let spr = sec_per_row(120.0, 6);
        assert_eq!(log.rows[2].time, log.rows[1].time + spr);
        assert_eq!(log.rows[4].time, log.rows[3].time + spr);
        // The note is struck once.
        assert_eq!(log.note_ons().len(), 1);
    }

    #[test]
    fn a_pattern_delay_repeat_runs_tick_effects_again_from_tick_zero() {
        let mut a = pattern("a", 3, 2);
        // Vibrato under a delay (a cell has one effect, so the delay is on the
        // other track): every play steps the wave through its ticks.
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["", "", "", "4A8", ""]);
        put(&mut a, 1, 1, ["", "", "", "EE1", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 20.0);
        let pitches_at = |row_time: f64| -> usize {
            log.commands
                .iter()
                .filter(|(c, n)| {
                    matches!(n, NativeCommand::Pitch { .. })
                        && c.time >= row_time - 1e-9
                        && c.time < row_time + sec_per_row(120.0, 6) - 1e-9
                })
                .count()
        };
        let spr = sec_per_row(120.0, 6);
        // First play of row 1: tick 0 restates the pitch, ticks 1-5 vibrate. The
        // repeat has no tick 0 of its own but ticks 0..5 of the effect.
        assert_eq!(pitches_at(spr), 6);
        assert_eq!(pitches_at(2.0 * spr), 6);
        assert_eq!(pitches_at(3.0 * spr), 0, "row 2 has no cell");
        assert!(log.rows[2].repeat && log.rows[2].row == 1);
    }

    /// The DAW's own answer for tick effects under a pattern delay: row 1 a vibrato, 2 an arpeggio, 3 a `1xx`
    /// slide and 4 an `Axy` slide on track 0, each beside an `EE1` on track 1 (so each row plays twice),
    /// dumped from the DAW harness (`dump_events.sh`, 120 bpm, speed 6) in both pitch modes: track 0's
    /// pitch and volume events, `[kind, time, value, ramp]`. The fixtures hold no delay beside a tick
    /// effect (a cell has one effect, so the delay has to be on another track).
    #[test]
    fn a_pattern_delay_beside_tick_effects_is_as_the_daw_plays_it() {
        let mut a = pattern("a", 6, 2);
        put(&mut a, 0, 0, ["C-2", "01", "", "", ""]);
        for (row, effect) in [(1, "4A8"), (2, "047"), (3, "104"), (4, "A02")] {
            put(&mut a, 0, row, ["", "", "", effect, ""]);
            put(&mut a, 1, row, ["", "", "", "EE1", ""]);
        }
        let song = song_of(vec![a], &[0]);
        for (daw_pitch, expected) in [(false, RATIO), (true, DAW)] {
            let expected: Value = serde_json::from_str(expected).unwrap();
            let played = play_song(&song, false, daw_pitch, 3.0, (0, 0), RATE);
            let actual: Vec<Value> = canonical(played.events)
                .iter()
                .filter(|e| e["track"] == json!(0) && (e["k"] == "pitch" || e["k"] == "volume"))
                .map(|e| {
                    let (value, ramp) = if e["k"] == "pitch" {
                        (&e["freq"], &e["ramp"])
                    } else {
                        (&e["vol"], &e["ramp"])
                    };
                    json!([
                        e["k"].as_str().unwrap()[..1],
                        e["t"],
                        value,
                        if ramp.is_null() {
                            json!("-")
                        } else {
                            ramp.clone()
                        }
                    ])
                })
                .collect();
            compare_lists("track 0", expected.as_array().unwrap(), &actual)
                .unwrap_or_else(|e| panic!("daw_pitch {daw_pitch}: {e}"));
            let repeats = played
                .rows
                .iter()
                .filter(|r| r["repeat"] == json!(true))
                .count();
            assert_eq!(repeats, 4, "rows 1 to 4 play twice");
        }
    }

    #[test]
    fn fxx_speed_and_tempo_govern_their_own_row() {
        let mut a = pattern("a", 6, 2);
        put(&mut a, 0, 1, ["", "", "", "F03", ""]);
        put(&mut a, 1, 3, ["", "", "", "F90", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 20.0);
        let r = &log.rows;
        assert_eq!((r[0].speed, r[0].bpm), (6, 120.0));
        // F03 on row 1: speed 3 from that row, and its own duration with it.
        assert_eq!((r[1].speed, r[1].bpm), (3, 120.0));
        assert_eq!(r[2].time, r[1].time + sec_per_row(120.0, 3));
        assert_eq!(r[1].sec_per_row, sec_per_row(120.0, 3));
        assert_eq!(r[1].sec_per_tick, sec_per_row(120.0, 3) / 3.0);
        // F90 = 144 bpm on row 3: that row is already timed by it.
        assert_eq!((r[3].speed, r[3].bpm), (3, 144.0));
        assert_eq!(r[4].time, r[3].time + sec_per_row(144.0, 3));
        // F00 is speed 1; F20 is 32 bpm; FFF 255; F1F speed 31; F21 33 bpm.
        let mut a = pattern("a", 8, 1);
        for (row, f) in ["F00", "F20", "FFF", "F1F", "F21", "F07", "F30"]
            .iter()
            .enumerate()
        {
            put(&mut a, 0, row as u32, ["", "", "", f, ""]);
        }
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 600.0);
        let st: Vec<(u32, f64)> = log.rows.iter().map(|r| (r.speed, r.bpm)).collect();
        assert_eq!(
            &st[..7],
            &[
                (1, 120.0),
                (1, 32.0),
                (1, 255.0),
                (31, 255.0),
                (31, 33.0),
                (7, 33.0),
                (7, 48.0)
            ]
        );
    }

    #[test]
    fn the_first_speed_and_the_first_tempo_of_a_row_win() {
        let mut a = pattern("a", 3, 3);
        put(&mut a, 0, 1, ["", "", "", "F04", ""]);
        put(&mut a, 1, 1, ["", "", "", "F08", "F80"]);
        put(&mut a, 2, 1, ["", "", "", "F70", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 20.0);
        // Tracks apply in order, so the later track's command is the last one run.
        assert_eq!((log.rows[1].speed, log.rows[1].bpm), (8, 112.0));
    }

    #[test]
    fn gxx_and_hxy_are_told_with_the_row_and_a_loop_restart_resets_the_volume() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 1, ["", "", "", "G20", ""]);
        put(&mut a, 0, 2, ["", "", "", "H04", ""]);
        put(&mut a, 0, 3, ["", "", "", "E01", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, true, 0.9);
        let spr = sec_per_row(120.0, 6);
        assert_eq!(log.globals[0], (spr, 0.5));
        assert_eq!(log.globals[1], (2.0 * spr, 0.5 - 4.0 / 64.0));
        assert_eq!(
            log.filters[0],
            (3.0 * spr, false),
            "E01 switches the filter off"
        );
        // The loop restart at the end of the song: all notes off, volume 1.0.
        let mut end = 0.0;
        for _ in 0..4 {
            end += spr;
        }
        assert_eq!(log.all_off[0], end);
        assert_eq!(log.globals[2], (end, 1.0));
        // ... and the next round starts from it: G20 again from 1.0.
        assert_eq!(log.globals[3].1, 0.5);
    }

    #[test]
    fn a_wrap_cuts_every_note_resets_the_tracks_and_notes_the_frame_once() {
        let mut a = pattern("a", 4, 1);
        // Row 0 has no instrument of its own: it plays only if the track still
        // holds the one a previous round latched, which a wrap must clear.
        put(&mut a, 0, 0, ["", "", "40", "", ""]);
        put(&mut a, 0, 1, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 2, ["", "", "", "4F8", ""]);
        put(&mut a, 0, 3, ["", "", "", "G10", ""]);
        let song = song_of(vec![a], &[0]);
        let (p, log) = run(&song, true, 2.2);
        let spr = sec_per_row(120.0, 6);
        let mut end = 0.0;
        for _ in 0..4 {
            end += spr;
        }
        assert_eq!(
            log.all_off.len(),
            4,
            "a wrap every 0.5 s: {:?}",
            log.all_off
        );
        assert_eq!(log.all_off[0], end);
        assert_eq!(p.wrapped_at(), Some(p.frame_at(end)), "the first wrap only");
        assert!(!p.finished());
        // The second round repeats the first exactly, so nothing carried over:
        // same vibrato, same volumes, same note.
        let round = |n: usize| -> Vec<NativeCommand> {
            let (lo, hi) = (n as f64 * end - 1e-9, (n + 1) as f64 * end - 1e-9);
            log.commands
                .iter()
                .filter(|(c, _)| c.time >= lo && c.time < hi)
                .map(|(_, c)| *c)
                .collect()
        };
        let (r0, r1) = (round(0), round(1));
        assert!(r0.len() >= 10 && r0.len() == r1.len(), "{r0:?}\n{r1:?}");
        assert!(
            commands_in_row(&log, 0, 0).is_empty() && commands_in_row(&log, 1, 0).is_empty(),
            "no instrument latched after a wrap"
        );
        for (a, b) in r0.iter().zip(&r1) {
            match (a, b) {
                (
                    NativeCommand::Pitch { frequency: f, .. },
                    NativeCommand::Pitch { frequency: g, .. },
                ) => assert!(close(*f, *g), "{f} vs {g}"),
                (
                    NativeCommand::Volume { volume: v, .. },
                    NativeCommand::Volume { volume: w, .. },
                ) => {
                    assert!(close(*v, *w))
                }
                _ => assert_eq!(a, b),
            }
        }
        // Played again from the top: the first wrap is forgotten.
        let mut p = p;
        p.seek(0, 0, 100);
        assert_eq!(p.wrapped_at(), None);
    }

    #[test]
    fn a_dxx_out_of_the_last_pattern_wraps_a_looped_song_and_ends_one_that_is_not() {
        let mut a = pattern("a", 8, 1);
        put(&mut a, 0, 2, ["", "", "", "D05", ""]);
        let song = song_of(vec![a], &[0]);
        // Looped: out of the last pattern is a restart (every note cut), at the end
        // of the Dxx row, and the song goes on at row 5 of the first pattern.
        let (p, log) = run(&song, true, 1.5);
        let rows = log.positions();
        assert_eq!(&rows[..5], &[(0, 0), (0, 1), (0, 2), (0, 5), (0, 6)]);
        let end_of_row_2 = 3.0 * sec_per_row(120.0, 6);
        assert_eq!(log.all_off[0], end_of_row_2);
        assert_eq!(log.globals[0], (end_of_row_2, 1.0));
        assert_eq!(p.wrapped_at(), Some(p.frame_at(end_of_row_2)));
        // Not looped: the song ends at the end of the Dxx row.
        let (p, log) = run(&song, false, 5.0);
        assert_eq!(log.positions(), vec![(0, 0), (0, 1), (0, 2)]);
        assert!(p.finished());
        let mut t = 0.0;
        for _ in 0..3 {
            t += sec_per_row(120.0, 6);
        }
        assert_eq!(p.end_time(), Some(t));
        assert!(log.all_off.is_empty());
    }

    #[test]
    fn a_jump_out_of_the_last_pattern_to_itself_loops_forever_when_looped_and_ends_when_not() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 3, ["", "", "", "B00", ""]);
        let song = song_of(vec![a], &[0]);
        // Looped: a plain jump, no restart (no all-notes-off, no wrap).
        let (p, log) = run(&song, true, 3.0);
        assert!(log.rows.len() > 20);
        assert!(log.all_off.is_empty());
        assert_eq!(p.wrapped_at(), None);
        // Not looped: the song ends where the next row would have started.
        let (p, log) = run(&song, false, 3.0);
        assert_eq!(log.rows.len(), 4);
        assert!(p.finished());
        assert!(p.end_time().is_some());
    }

    #[test]
    fn bxx_past_the_order_list_stops_the_song_without_ending_it() {
        for looped in [true, false] {
            let mut a = pattern("a", 4, 1);
            put(&mut a, 0, 1, ["", "", "", "B09", ""]);
            let song = song_of(vec![a, pattern("b", 4, 1)], &[0, 1]);
            let (p, log) = run(&song, looped, 3.0);
            assert_eq!(log.positions(), vec![(0, 0), (0, 1)]);
            assert!(p.finished(), "looped {looped}");
            assert_eq!(p.end_time(), None, "no songEnd");
            let end = {
                let mut t = 0.0;
                for _ in 0..2 {
                    t += sec_per_row(120.0, 6);
                }
                t
            };
            assert_eq!(p.finish_time(), Some(end));
            assert!(!p.status().playing && p.status().finished);
            assert!(log.all_off.is_empty());
            // A finished song plays from the top again.
            let mut p = p;
            let mut log = Log::default();
            p.play(0);
            p.advance_to(100_000, &mut log);
            assert_eq!(log.positions(), vec![(0, 0), (0, 1)]);
        }
    }

    #[test]
    fn seek_clamps_and_primes_speed_tempo_and_instruments() {
        // Pattern 0 sets speed 5 and 144 bpm, and names instrument 2 on track 0.
        let mut a = pattern("a", 4, 2);
        put(&mut a, 0, 1, ["C-4", "02", "", "F05", ""]);
        put(&mut a, 1, 2, ["E-4", "03", "", "F90", ""]);
        // Pattern 1: a note-less step on both tracks (no instrument of its own).
        let mut b = pattern("b", 4, 2);
        put(&mut b, 0, 1, ["", "", "40", "", ""]);
        put(&mut b, 1, 1, ["", "", "20", "", ""]);
        put(&mut b, 0, 3, ["", "", "", "F04", ""]);
        let song = song_of(vec![a, b], &[0, 1]);
        let mut p = player_for(&song, false);
        p.seek(1, 1, 0);
        let s = p.status();
        assert_eq!(
            (s.order, s.pattern, s.row, s.speed, s.bpm),
            (1, 1, 1, 5, 144.0)
        );
        let mut log = Log::default();
        p.play(0);
        p.advance_to(100_000, &mut log);
        // The first row is the one sought; the speed and tempo are the primed ones;
        // the volume-only steps are played by the instruments the tracks hold.
        assert_eq!((log.rows[0].order, log.rows[0].row), (1, 1));
        assert_eq!((log.rows[0].speed, log.rows[0].bpm), (5, 144.0));
        let inst: Vec<(usize, u8)> = log
            .commands
            .iter()
            .map(|(c, _)| (c.track, c.instrument))
            .collect();
        assert!(inst.contains(&(0, 2)) && inst.contains(&(1, 3)), "{inst:?}");
        // Without the priming the steps would have no instrument and play nothing:
        // seeking to the start has none latched.
        let mut p = player_for(&song, false);
        p.seek(1, 1, 0);
        p.seek(0, 0, 0);
        assert_eq!((p.status().speed, p.status().bpm), (6, 120.0));
        // Out of range clamps to the last order and row.
        p.seek(99, 999, 0);
        let s = p.status();
        assert_eq!((s.order, s.pattern, s.row), (1, 1, 3));
        // The start row's own Fxx is played by the row, not primed: seeking to row 3 of b is speed 5.
        assert_eq!(s.speed, 5);
        // The rows before the start row of the start pattern count (b's F04 on row 3 does not).
        p.seek(1, 4, 0);
        assert_eq!(p.status().row, 3);
        assert_eq!(p.status().speed, 5);
    }

    #[test]
    fn the_primed_instrument_is_the_latest_the_track_named() {
        // Track 0 names instrument 2 and then 3 before the row sought to, and
        // has no step after it: the next pattern's step with no instrument of
        // its own plays on the latest, 3.
        let mut a = pattern("a", 6, 1);
        put(&mut a, 0, 0, ["C-4", "02", "", "", ""]);
        put(&mut a, 0, 1, ["D-4", "03", "", "", ""]);
        let mut b = pattern("b", 4, 1);
        put(&mut b, 0, 0, ["", "", "40", "", ""]);
        let song = song_of(vec![a, b], &[0, 1]);
        let mut p = player_for(&song, false);
        p.seek(0, 3, 0);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(2 * RATE as u64, &mut log);
        let first = log.commands.first().expect("the step of pattern b plays");
        assert_eq!((first.0.order, first.0.instrument), (1, 3));
        // Sought into the pattern whose rows named neither (before them): the one before.
        let mut p = player_for(&song, false);
        p.seek(0, 1, 0);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(2 * RATE as u64, &mut log);
        let last = log.commands.last().unwrap();
        assert_eq!(
            (last.0.order, last.0.instrument),
            (1, 3),
            "row 1 itself names 3"
        );
        let mut p = player_for(&song, false);
        p.seek(0, 1, 0);
        p.seek(0, 1, 0);
        // Seeking twice does not stack anything: the latch is filled only when unset.
        assert_eq!(p.status().row, 1);
    }

    #[test]
    fn seeking_in_a_pattern_primes_from_its_earlier_rows_only() {
        let mut a = pattern("a", 8, 1);
        put(&mut a, 0, 2, ["", "", "", "F03", ""]);
        put(&mut a, 0, 5, ["", "", "", "F08", ""]);
        put(&mut a, 0, 6, ["", "", "", "F80", ""]);
        let song = song_of(vec![a], &[0]);
        let mut p = player_for(&song, false);
        for (row, speed, bpm) in [
            (0, 6, 120.0),
            (2, 6, 120.0),
            (3, 3, 120.0),
            (5, 3, 120.0),
            (6, 8, 120.0),
            (7, 8, 128.0),
        ] {
            p.seek(0, row, 0);
            let s = p.status();
            assert_eq!((s.speed, s.bpm), (speed, bpm), "row {row}");
        }
    }

    #[test]
    fn a_seek_resets_the_tracks() {
        let mut a = pattern("a", 6, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["", "", "", "4F8", ""]);
        put(&mut a, 0, 3, ["", "", "", "4F8", ""]);
        let song = song_of(vec![a], &[0]);
        let play_from_3 = |warm: bool| -> Vec<NativeCommand> {
            let mut p = player_for(&song, false);
            let mut log = Log::default();
            p.play(0);
            if warm {
                p.advance_to((0.4 * RATE as f64) as u64, &mut log);
            }
            let at = p.status().frame;
            p.stop_at(0, 3, at);
            let mut log = Log::default();
            p.play(at);
            p.advance_to(at + 100_000, &mut log);
            log.commands.iter().map(|(_, c)| *c).collect()
        };
        // The vibrato of row 1 left no memory: row 3 is the same either way.
        assert_eq!(play_from_3(true), play_from_3(false));
    }

    #[test]
    fn stop_at_rewinds_to_the_audible_row_and_play_resumes_there() {
        // A song of single notes, one a row: 40 rows, a note per row.
        let mut a = pattern("a", 40, 1);
        for r in 0..40 {
            put(
                &mut a,
                0,
                r,
                [&format!("C-{}", 1 + r % 4), "01", "", "", ""],
            );
        }
        let song = song_of(vec![a], &[0]);
        let mut p = player_for(&song, true);
        let mut log = Log::default();
        p.play(0);
        // The host's output is at 1.0 s; the sequencer runs 20 ms ahead.
        let head = RATE as u64;
        let lead = (0.02 * RATE as f64).ceil() as u64;
        p.advance_to(head + lead, &mut log);
        let ahead = p.status();
        // The audible row is the newest whose frame is at or before the head.
        let audible = log
            .rows
            .iter()
            .rev()
            .find(|r| p.frame_at(r.time) <= head)
            .copied()
            .unwrap();
        assert_eq!(
            (audible.order, audible.row),
            (0, 8),
            "rows are 0.125 s: row 8 starts at 1.0 s"
        );
        // The sequencer has already started row 8 only if its time is before head + lead.
        assert!(ahead.row >= 8);
        // Stop at the audible row.
        p.stop_at(audible.order, audible.row, head);
        assert!(!p.playing() && !p.status().playing);
        assert_eq!((p.status().order, p.status().row), (0, 8));
        let mut resumed = Log::default();
        p.advance_to(head + 100_000, &mut resumed);
        assert!(resumed.rows.is_empty(), "stopped: nothing runs");
        // Play resumes at that row, at the frame the host says.
        p.play(head + 24_000);
        p.advance_to(head + 24_000 + 50_000, &mut resumed);
        assert_eq!((resumed.rows[0].order, resumed.rows[0].row), (0, 8));
        assert_eq!(resumed.rows[0].time, (head + 24_000) as f64 / RATE as f64);
        // The note of that row sounds again (it was not played before the stop
        // at head: its time is exactly the head, so the sequencer had it).
        assert_eq!(resumed.note_ons()[0].1, 0);
        assert_eq!(resumed.note_ons()[0].0, resumed.rows[0].time);
    }

    #[test]
    fn stop_keeps_the_row_the_sequencer_had_started_and_play_continues_from_it() {
        let mut a = pattern("a", 16, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        let song = song_of(vec![a], &[0]);
        let mut p = player_for(&song, false);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(30_000, &mut log);
        let at = p.status();
        p.stop();
        assert!(!p.playing());
        assert_eq!((p.status().order, p.status().row), (at.order, at.row));
        p.advance_to(90_000, &mut log);
        assert_eq!(
            log.rows.len() as u32,
            at.rows_started,
            "a stopped song starts no rows"
        );
        let mut log2 = Log::default();
        p.play(90_000);
        p.advance_to(120_000, &mut log2);
        assert_eq!(
            (log2.rows[0].order, log2.rows[0].row),
            (at.order as usize, at.row as usize)
        );
    }

    #[test]
    fn a_loop_repeats_a_pattern_and_ignores_jumps_and_breaks() {
        let mut a = pattern("a", 8, 1);
        put(&mut a, 0, 6, ["", "", "", "B01", ""]);
        let b = pattern("b", 8, 1);
        let song = song_of(vec![a, b], &[0, 1]);
        let mut p = player_for(&song, false);
        p.set_loop(Loop::Pattern(0));
        assert_eq!(p.loop_region(), Loop::Pattern(0));
        let mut log = Log::default();
        p.play(0);
        p.advance_to(4 * RATE as u64, &mut log);
        let rows = log.positions();
        assert!(rows.iter().all(|r| r.0 == 0), "never leaves the pattern");
        let at6 = rows.iter().position(|r| r.1 == 6).unwrap();
        assert_eq!(rows[at6 + 1], (0, 7), "the jump is ignored");
        assert_eq!(rows[at6 + 2], (0, 0), "and the loop wraps");
        // The jump set when the loop is lifted is taken again.
        p.set_loop(Loop::None);
        let mut log = Log::default();
        p.advance_to(8 * RATE as u64, &mut log);
        assert!(log.positions().iter().any(|r| r.0 == 1));
        // A break in a looped pattern goes to its row in the pattern.
        let mut a = pattern("a", 8, 1);
        put(&mut a, 0, 6, ["", "", "", "D02", ""]);
        let song = song_of(vec![a, pattern("b", 8, 1)], &[0, 1]);
        let mut p = player_for(&song, false);
        p.set_loop(Loop::Pattern(0));
        let mut log = Log::default();
        p.play(0);
        p.advance_to(2 * RATE as u64, &mut log);
        let rows = log.positions();
        let at6 = rows.iter().position(|r| r.1 == 6).unwrap();
        assert_eq!(rows[at6 + 1], (0, 2));
    }

    #[test]
    fn a_range_loop_wraps_inside_its_rows_and_a_row_sought_beyond_plays_once() {
        let song = song_of(vec![pattern("a", 16, 1)], &[0]);
        let mut p = player_for(&song, false);
        p.set_loop(Loop::Range {
            order: 0,
            row0: 4,
            row1: 9,
        });
        p.seek(0, 4, 0);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(5 * RATE as u64, &mut log);
        let rows = log.positions();
        assert!(rows.len() > 18);
        assert!(rows.iter().all(|r| r.0 == 0 && (4..=9).contains(&r.1)));
        for w in rows.windows(2) {
            assert_eq!(w[1].1, if w[0].1 == 9 { 4 } else { w[0].1 + 1 });
        }
        // Beyond the loop: the row plays once, then the loop.
        let mut p = player_for(&song, false);
        p.set_loop(Loop::Range {
            order: 0,
            row0: 4,
            row1: 9,
        });
        p.seek(0, 12, 0);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(RATE as u64, &mut log);
        assert_eq!(&log.positions()[..3], &[(0, 12), (0, 4), (0, 5)]);
        // A range past the pattern's rows stops at its last row.
        let mut p = player_for(&song, false);
        p.set_loop(Loop::Range {
            order: 0,
            row0: 13,
            row1: 200,
        });
        p.seek(0, 13, 0);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(2 * RATE as u64, &mut log);
        let tail: Vec<usize> = log.positions().iter().map(|r| r.1).take(6).collect();
        assert_eq!(tail, vec![13, 14, 15, 13, 14, 15]);
    }

    #[test]
    fn set_timing_governs_the_rows_after_the_one_timed() {
        let song = song_of(vec![pattern("a", 16, 1)], &[0]);
        let mut p = player_for(&song, false);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(100, &mut log);
        assert_eq!(log.rows.len(), 1);
        p.set_timing(240.0, 3);
        p.advance_to(RATE as u64, &mut log);
        assert_eq!(p.status().speed, 3);
        assert_eq!(p.status().bpm, 240.0);
        // Row 0 was timed before the call, and row 1 starts when it ends; row 1
        // is the first row timed by the new tempo and speed, its own length too.
        assert_eq!(log.rows[1].time, sec_per_row(120.0, 6));
        assert_eq!((log.rows[1].speed, log.rows[1].bpm), (3, 240.0));
        assert_eq!(log.rows[2].time, log.rows[1].time + sec_per_row(240.0, 3));
        assert_eq!(log.rows[3].time, log.rows[2].time + sec_per_row(240.0, 3));
        // Clamped.
        p.set_timing(1.0, 0);
        assert_eq!(p.timing(), (32.0, 1));
        p.set_timing(1000.0, 1000);
        assert_eq!(p.timing(), (255.0, 255));
        // The status is the row playing's.
        assert_eq!((p.status().bpm, p.status().speed), (240.0, 3));
    }

    #[test]
    fn the_status_follows_the_row_the_tick_and_the_tempo() {
        let song = song_of(vec![pattern("a", 16, 1)], &[0]);
        let mut p = player_for(&song, true);
        let mut log = Log::default();
        p.play(0);
        let mut seen_ticks = std::collections::BTreeSet::new();
        let mut last_rows = 0;
        for k in 1..=(2 * RATE as u64 / 64) {
            p.advance_to(k * 64, &mut log);
            let s = p.status();
            assert!(s.tick < s.speed, "tick {} of {}", s.tick, s.speed);
            assert!(s.rows_started >= last_rows);
            last_rows = s.rows_started;
            seen_ticks.insert(s.tick);
            assert_eq!(s.frame, k * 64);
            assert!((32.0..=255.0).contains(&s.bpm));
        }
        assert_eq!(
            seen_ticks.len(),
            6,
            "every tick of a row of 6: {seen_ticks:?}"
        );
        assert!(last_rows >= 15);
    }

    #[test]
    fn a_live_cell_edit_is_played_the_next_time_it_is_reached() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        let song = song_of(vec![a], &[0]);
        let mut p = player_for(&song, true);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(RATE as u64, &mut log);
        let before = log.note_ons();
        assert_eq!(
            before.iter().filter(|n| n.2 == 60.0).count(),
            2,
            "{before:?}"
        );
        // Row 2 gets a note, row 0 loses its own.
        let note = NativeCell::from_text(Some("E-4"), Some("01"), None, None, None);
        assert!(p.program_mut().set_cell(0, 0, 2, note));
        assert!(p.program_mut().set_cell(0, 0, 0, NativeCell::default()));
        assert!(!p.program_mut().set_cell(0, 0, 9, note), "no row 9");
        assert!(!p.program_mut().set_cell(0, 3, 0, note), "no track 3");
        assert!(!p.program_mut().set_cell(7, 0, 0, note), "no pattern 7");
        let mut log = Log::default();
        p.advance_to(3 * RATE as u64, &mut log);
        let after: Vec<f64> = log.note_ons().iter().map(|n| n.2).collect();
        assert!(
            !after.is_empty() && after.iter().all(|&m| m == 64.0),
            "{after:?}"
        );
    }

    #[test]
    fn the_stream_into_commands_matches_the_processors_commands() {
        // From<Command>: pitch is a step, an unqualified or linear volume is "from the previous".
        assert_eq!(
            NativeCommand::from(Command::Pitch {
                frequency: 440.0,
                source: Some(PitchSource::Table)
            }),
            NativeCommand::Pitch {
                frequency: 440.0,
                source: Some(PitchSource::Table),
                end: PitchEnd::Step
            }
        );
        for (ramp, end) in [
            (Ramp::Default, VolumeEnd::FromPrevious),
            (Ramp::Linear, VolumeEnd::FromPrevious),
            (Ramp::Step, VolumeEnd::Step),
        ] {
            assert_eq!(
                NativeCommand::from(Command::Volume { volume: 0.5, ramp }),
                NativeCommand::Volume { volume: 0.5, end }
            );
        }
        assert_eq!(
            NativeCommand::from(Command::NoteOff),
            NativeCommand::NoteOff { midi: None }
        );
        assert_eq!(
            NativeCommand::from(Command::Pan { pan: -1.0 }),
            NativeCommand::Pan { pan: -1.0 }
        );
        assert_eq!(
            NativeCommand::from(Command::EnvelopePosition { tick: 3 }),
            NativeCommand::EnvelopePosition { tick: 3 }
        );
        assert_eq!(
            NativeCommand::from(Command::Retrigger {
                midi: 60.0,
                velocity: 100,
                frequency: 261.0
            }),
            NativeCommand::Retrigger {
                midi: 60.0,
                velocity: 100,
                frequency: 261.0
            }
        );
    }
}

// ---------------------------------------------------------------------------------
// The native second pass
// ---------------------------------------------------------------------------------

mod second_pass {
    use super::*;

    fn commands_at(log: &Log, track: usize, from: f64, to: f64) -> Vec<NativeCommand> {
        log.commands
            .iter()
            .filter(|(c, _)| c.track == track && c.time >= from - 1e-12 && c.time < to - 1e-12)
            .map(|(_, n)| *n)
            .collect()
    }

    #[test]
    fn a_row_of_slides_is_one_ramp_and_other_effects_step_each_tick() {
        // Row 1: 1xx slides up, row 2: Axy slides the volume, row 3: 4xy vibrato.
        let mut a = pattern("a", 5, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["", "", "", "104", ""]);
        put(&mut a, 0, 2, ["", "", "", "A02", ""]);
        put(&mut a, 0, 3, ["", "", "", "4F8", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let spr = sec_per_row(120.0, 6);
        let spt = spr / 6.0;
        let row = |r: usize| log.rows[r].time;

        let r1 = commands_at(&log, 0, row(1), row(2));
        // Tick 0 restates the pitch (a step), then ONE ramp to the last tick.
        let pitches: Vec<NativeCommand> = r1
            .iter()
            .filter(|c| matches!(c, NativeCommand::Pitch { .. }))
            .copied()
            .collect();
        assert_eq!(pitches.len(), 2, "{r1:?}");
        assert!(matches!(
            pitches[0],
            NativeCommand::Pitch {
                end: PitchEnd::Step,
                ..
            }
        ));
        let NativeCommand::Pitch {
            frequency,
            end: PitchEnd::Exponential { until },
            source,
        } = pitches[1]
        else {
            panic!("{:?}", pitches[1]);
        };
        assert_eq!(until, row(1) + 5.0 * spt);
        assert_eq!(source, None);
        assert!(frequency > 261.0, "slid up from middle C: {frequency}");
        assert!(r1.iter().all(|c| !matches!(
            c,
            NativeCommand::Volume {
                end: VolumeEnd::Linear { .. },
                ..
            }
        )));

        // Axy: tick 0 restates, and the slide is one linear volume ramp.
        let r2 = commands_at(&log, 0, row(2), row(3));
        let ramps: Vec<NativeCommand> = r2
            .iter()
            .filter(|c| {
                matches!(
                    c,
                    NativeCommand::Volume {
                        end: VolumeEnd::Linear { .. },
                        ..
                    }
                )
            })
            .copied()
            .collect();
        assert_eq!(ramps.len(), 1, "{r2:?}");
        let NativeCommand::Volume {
            volume,
            end: VolumeEnd::Linear { until },
        } = ramps[0]
        else {
            unreachable!()
        };
        assert_eq!(until, row(2) + 5.0 * spt);
        assert!(volume < 1.0, "slid down: {volume}");
        assert!(r2.iter().all(|c| !matches!(
            c,
            NativeCommand::Pitch {
                end: PitchEnd::Exponential { .. },
                ..
            }
        )));

        // Vibrato: a step per tick, at the tick's time.
        let r3 = commands_at(&log, 0, row(3), row(4));
        let pitches: Vec<f64> = r3
            .iter()
            .filter_map(|c| match c {
                NativeCommand::Pitch {
                    end: PitchEnd::Step,
                    ..
                } => Some(0.0),
                _ => None,
            })
            .collect();
        assert_eq!(pitches.len(), 6, "tick 0 and ticks 1-5: {r3:?}");
        let times: Vec<f64> = log
            .commands
            .iter()
            .filter(|(c, n)| {
                c.time >= row(3) && c.time < row(4) && matches!(n, NativeCommand::Pitch { .. })
            })
            .map(|(c, _)| c.time)
            .collect();
        for (k, t) in times.iter().enumerate() {
            assert_eq!(*t, row(3) + k as f64 * spt);
        }
    }

    #[test]
    fn the_collapsed_slide_leaves_the_track_where_the_last_tick_put_it() {
        // 1xx then a note-less row: the restate at its tick 0 is the slid pitch.
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["", "", "", "104", ""]);
        put(&mut a, 0, 2, ["", "", "40", "", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let ramp_to = log.commands.iter().find_map(|(_, n)| match n {
            NativeCommand::Pitch {
                frequency,
                end: PitchEnd::Exponential { .. },
                ..
            } => Some(*frequency),
            _ => None,
        });
        let restate = log.commands.iter().find_map(|(c, n)| match n {
            NativeCommand::Pitch {
                frequency,
                end: PitchEnd::Step,
                ..
            } if c.time == log.rows[2].time => Some(*frequency),
            _ => None,
        });
        assert!(ramp_to.is_some() && restate.is_some());
        assert!(
            close(ramp_to.unwrap(), restate.unwrap()),
            "{ramp_to:?} {restate:?}"
        );
    }

    #[test]
    fn a_slide_on_a_one_tick_row_has_no_ramp() {
        let mut a = pattern("a", 3, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["", "", "", "F01", "104"]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        assert!(log.commands.iter().all(|(_, n)| !matches!(
            n,
            NativeCommand::Pitch {
                end: PitchEnd::Exponential { .. },
                ..
            }
        )));
    }

    #[test]
    fn a_macro_ramp_ends_a_hair_before_the_target_row() {
        let mut a = pattern("a", 8, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 2, ["", "", "", "M20", ""]);
        a.tracks[0].interpolations = Some(vec![Interpolation::new(
            2,
            6,
            2,
            0.0,
            1.0,
            InterpKind::Exponential,
        )]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let spr = sec_per_row(120.0, 6);
        let macros: Vec<(NativeCtx, NativeCommand)> = log
            .commands
            .iter()
            .filter(|(_, n)| matches!(n, NativeCommand::Macro { .. }))
            .copied()
            .collect();
        // The start row (explicit M20 = macro 2 value 0 + the range's own ramp) and the end row.
        assert_eq!(macros.len(), 2, "{macros:?}");
        let (ctx, NativeCommand::Macro { index, value, ramp }) = macros[0] else {
            panic!()
        };
        assert_eq!((index, value, ctx.instrument, ctx.track), (2, 0.0, 1, 0));
        let ramp = ramp.expect("a ramp to row 6");
        assert_eq!(ramp.target, 1.0);
        assert_eq!(ramp.kind, InterpKind::Exponential);
        let ideal = log.rows[2].time + 4.0 * spr;
        assert_eq!(ramp.until, ideal - 1e-5);
        let (_, NativeCommand::Macro { index, value, ramp }) = macros[1] else {
            panic!()
        };
        assert_eq!((index, value, ramp), (2, 1.0, None));
    }

    #[test]
    fn a_macro_on_a_pattern_delay_repeat_is_not_told_again() {
        let mut a = pattern("a", 3, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["", "", "", "M80", "EE1"]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let macros = log
            .commands
            .iter()
            .filter(|(_, n)| matches!(n, NativeCommand::Macro { .. }))
            .count();
        assert_eq!(macros, 1, "the repeat does not restate it");
    }

    #[test]
    fn a_macro_only_row_revives_the_last_note_unless_an_effect_guards_it() {
        let mut a = pattern("a", 8, 1);
        put(&mut a, 0, 0, ["C-4", "01", "80", "", ""]);
        // Row 2: an instrument and a macro, nothing else: the note again.
        put(&mut a, 0, 2, ["", "01", "", "M40", ""]);
        // Row 4: the same with EF0 beside it: no retrigger.
        put(&mut a, 0, 4, ["", "01", "", "EF0", "M40"]);
        // Row 6: a macro with no instrument in the pattern's sticky... it has one (sticky): a retrigger too.
        put(&mut a, 0, 6, ["", "", "", "M40", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let ons = log.note_ons();
        let times: Vec<f64> = ons.iter().map(|n| n.0).collect();
        assert_eq!(ons.len(), 3, "rows 0, 2 and 6: {times:?}");
        assert_eq!(times[1], log.rows[2].time);
        assert_eq!(times[2], log.rows[6].time);
        assert!(ons.iter().all(|n| n.2 == 60.0));
        // The revived note plays at the volume the last one did: 0x80 of 255, as velocity 64 / 127.
        let vel: Vec<u8> = log
            .commands
            .iter()
            .filter_map(|(_, n)| match n {
                NativeCommand::NoteOn { velocity, .. } => Some(*velocity),
                _ => None,
            })
            .collect();
        assert_eq!(vel, vec![64, 64, 64]);
        // A note-off in between does not clear it (the DAW revives after '###').
        let mut a = pattern("a", 6, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["###", "", "", "", ""]);
        put(&mut a, 0, 2, ["", "01", "", "M40", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        assert_eq!(log.note_ons().len(), 2);
    }

    #[test]
    fn the_revived_note_keeps_the_volume_of_the_note_to_the_last_unit() {
        // 0xC8 = 200 of 255 is velocity round(200 / 255 * 127) = 100 of 127, which the
        // track remembers as round(100 / 127 * 255) = 201 of 255 (the DAW's `Math.round`).
        let mut a = pattern("a", 6, 1);
        put(&mut a, 0, 0, ["C-4", "01", "C8", "", ""]);
        put(&mut a, 0, 2, ["", "01", "", "M40", ""]);
        // A volume slide row restates the volume the revival left on the track
        // (at its tick 0, before the slide).
        put(&mut a, 0, 3, ["", "", "", "A02", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let revived: Vec<u8> = log
            .commands
            .iter()
            .filter_map(|(_, n)| match n {
                NativeCommand::NoteOn { velocity, .. } => Some(*velocity),
                _ => None,
            })
            .collect();
        assert_eq!(revived, vec![100, 100]);
        let restate = commands_at(&log, 0, log.rows[3].time, log.rows[4].time)
            .into_iter()
            .find_map(|n| match n {
                NativeCommand::Volume {
                    volume,
                    end: VolumeEnd::FromPrevious,
                } => Some(volume),
                _ => None,
            })
            .expect("the slide row restates the volume at tick 0");
        assert!(
            close(restate, 201.0 / 255.0),
            "{restate} vs {}",
            201.0 / 255.0
        );
    }

    #[test]
    fn a_fresh_track_revives_middle_c_at_full_volume() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 1, ["", "01", "", "M40", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let on = log
            .commands
            .iter()
            .find_map(|(_, n)| match n {
                NativeCommand::NoteOn {
                    midi,
                    velocity,
                    frequency,
                    ..
                } => Some((*midi, *velocity, *frequency)),
                _ => None,
            })
            .unwrap();
        assert_eq!((on.0, on.1), (60.0, 127));
        assert!(close(on.2, 440.0 * (-9.0f64 / 12.0).exp2()), "{}", on.2);
    }

    #[test]
    fn a_retrigger_is_not_a_note_the_next_revival_remembers() {
        // E9x retriggers do not update the track's last note; a note-on does.
        let mut a = pattern("a", 6, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["E-4", "01", "40", "", ""]);
        put(&mut a, 0, 3, ["", "01", "", "M40", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let ons = log.note_ons();
        assert_eq!(ons.len(), 3);
        assert_eq!(ons[2].2, 64.0, "the revival is of the last note-on (E-4)");
        // ... at the volume of that note: 0x40 = 64 of 255 -> 32 of 127, and back.
        let vols: Vec<u8> = log
            .commands
            .iter()
            .filter_map(|(_, n)| match n {
                NativeCommand::NoteOn { velocity, .. } => Some(*velocity),
                _ => None,
            })
            .collect();
        assert_eq!(vols[2], vols[1]);
    }

    #[test]
    fn a_row_with_a_volume_cell_and_an_instrument_states_the_volume_as_a_step() {
        let mut a = pattern("a", 3, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["", "", "20", "", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let steps: Vec<(f64, f64)> = log
            .commands
            .iter()
            .filter_map(|(c, n)| match n {
                NativeCommand::Volume {
                    volume,
                    end: VolumeEnd::Step,
                } => Some((c.time, *volume)),
                _ => None,
            })
            .collect();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0], (0.0, 1.0));
        assert_eq!(steps[1].0, log.rows[1].time);
        assert!(close(steps[1].1, 32.0 / 255.0));
    }

    #[test]
    fn a_note_off_releases_with_the_note_it_names_and_runs_nothing_else() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 0, ["D-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["###", "", "", "A02", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let r1 = commands_at(&log, 0, log.rows[1].time, log.rows[2].time);
        assert_eq!(r1, vec![NativeCommand::NoteOff { midi: Some(62.0) }]);
        // A track that never played has nothing to release: a note-off with no note.
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 1, ["###", "01", "", "", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        assert_eq!(
            log.commands.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
            vec![NativeCommand::NoteOff { midi: None }]
        );
    }

    #[test]
    fn a_step_with_no_instrument_anywhere_plays_nothing_but_its_flow_commands_run() {
        let mut a = pattern("a", 4, 1);
        // No instrument has been named on the track: the volume-only step has none to play.
        put(&mut a, 0, 1, ["", "", "40", "F03", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        assert!(log.commands.is_empty());
        assert_eq!(log.rows[1].speed, 3, "the speed still took effect");
    }

    #[test]
    fn an_instrument_no_slot_has_is_told_as_zero() {
        let mut a = pattern("a", 3, 1);
        put(&mut a, 0, 0, ["C-4", "0A", "", "", ""]);
        put(&mut a, 0, 1, ["D-4", "131", "", "", ""]);
        put(&mut a, 0, 2, ["E-4", "130", "", "", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        let inst: Vec<u8> = log
            .commands
            .iter()
            .filter(|(_, n)| matches!(n, NativeCommand::NoteOn { .. }))
            .map(|(c, _)| c.instrument)
            .collect();
        assert_eq!(inst, vec![0, 0, 130]);
    }

    #[test]
    fn tone_porta_aims_at_the_carried_target_and_a_new_note_does_not_restart_it() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["E-4", "", "", "3FF", ""]);
        put(&mut a, 0, 2, ["", "", "", "3FF", ""]);
        let song = song_of(vec![a], &[0]);
        let (_, log) = run(&song, false, 5.0);
        // One note-on for the two tone portamento rows' target: none (it is a slide).
        assert_eq!(log.note_ons().len(), 1);
        let targets = log
            .commands
            .iter()
            .filter(|(_, n)| {
                matches!(
                    n,
                    NativeCommand::Pitch {
                        source: Some(PitchSource::Target),
                        ..
                    }
                )
            })
            .count();
        assert!(targets >= 1, "arrives at the target once");
    }

    #[test]
    fn the_first_pass_runs_for_a_track_with_no_instrument_and_the_second_does_not() {
        let mut a = pattern("a", 4, 2);
        put(&mut a, 1, 1, ["", "", "", "D00", ""]);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        let song = song_of(vec![a, pattern("b", 4, 1)], &[0, 1]);
        let (_, log) = run(&song, false, 5.0);
        assert_eq!(&log.positions()[..3], &[(0, 0), (0, 1), (1, 0)]);
    }
}

// ---------------------------------------------------------------------------------
// Whatever a song says and whatever a host does
// ---------------------------------------------------------------------------------

mod fuzz {
    use super::*;

    /// splitmix64: the same stream on every platform.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
            items[self.below(items.len())]
        }
    }

    const NOTES: &[&str] = &[
        "", "", "", "C-4", "E-3", "G#2", "A-5", "C--1", "B-9", "###", "c-3",
    ];
    const INSTRUMENTS: &[&str] = &["", "", "", "01", "02", "03", "0A", "00", "130", "131"];
    const VOLUMES: &[&str] = &["", "", "", "00", "40", "FF", "80", "1FF"];
    const LETTERS: &[u8] = b"0123456789ABCDEFGHKLMNOPRTUXabz";

    fn effect(rng: &mut Rng) -> String {
        if rng.below(3) != 0 {
            return String::new();
        }
        let letter = LETTERS[rng.below(LETTERS.len())] as char;
        format!("{letter}{:02X}", rng.below(256))
    }

    fn song(rng: &mut Rng) -> NativeSong {
        let patterns = 1 + rng.below(4);
        let mut list = Vec::new();
        for p in 0..patterns {
            let rows = 1 + rng.below(24) as u32;
            let tracks = 1 + rng.below(6);
            let mut pat = pattern(&format!("p{p}"), rows, tracks);
            for t in 0..tracks {
                for r in 0..rows {
                    if rng.below(2) == 0 {
                        continue;
                    }
                    let (n, i, v) = (rng.pick(NOTES), rng.pick(INSTRUMENTS), rng.pick(VOLUMES));
                    let (e1, e2) = (effect(rng), effect(rng));
                    put(&mut pat, t, r, [n, i, v, &e1, &e2]);
                }
                if rng.below(3) == 0 {
                    let (a, b) = (
                        rng.below(rows as usize) as u32,
                        rng.below(rows as usize) as u32,
                    );
                    let kind = if rng.below(2) == 0 {
                        InterpKind::Linear
                    } else {
                        InterpKind::Exponential
                    };
                    pat.tracks[t].interpolations = Some(vec![Interpolation::new(
                        a.min(b),
                        a.max(b),
                        rng.below(4) as u8,
                        0.0,
                        1.0,
                        kind,
                    )]);
                }
            }
            list.push(pat);
        }
        let order: Vec<usize> = (0..1 + rng.below(6)).map(|_| rng.below(patterns)).collect();
        let mut song = song_of(list, &order);
        song.initial_speed = 1 + rng.below(12) as u32;
        song.bpm = Number::from(32 + rng.below(224));
        song
    }

    /// Random songs, random controls: nothing panics, nothing hangs, every time
    /// is finite, rows start in order between seeks, the status stays in range.
    #[test]
    fn random_songs_and_random_controls_never_break_the_sequencer() {
        let mut total_rows = 0usize;
        for seed in 0..400u64 {
            let mut rng = Rng(seed * 7919 + 1);
            let song = song(&mut rng);
            let daw_pitch = rng.below(2) == 0;
            let mut p = NativePlayer::new(
                NativeProgram::build(&song).unwrap(),
                RATE,
                NativeOptions {
                    looped: rng.below(2) == 0,
                    daw_pitch,
                },
            );
            let mut log = Log::default();
            let mut frame = 0u64;
            p.play(frame);
            let mut last_row_time = f64::NEG_INFINITY;
            let mut seen_rows = 0usize;
            for _ in 0..30 {
                match rng.below(12) {
                    0 => {
                        p.seek(rng.below(9), rng.below(40), frame);
                        last_row_time = f64::NEG_INFINITY;
                    }
                    1 => {
                        let (o, r) = (rng.below(9), rng.below(40));
                        p.stop_at(o, r, frame);
                        last_row_time = f64::NEG_INFINITY;
                    }
                    2 => {
                        p.play(frame);
                        last_row_time = f64::NEG_INFINITY;
                    }
                    3 => p.set_loop(match rng.below(3) {
                        0 => Loop::None,
                        1 => Loop::Pattern(rng.below(6)),
                        _ => Loop::Range {
                            order: rng.below(6),
                            row0: rng.below(30),
                            row1: rng.below(30),
                        },
                    }),
                    4 => p.set_looped(rng.below(2) == 0),
                    5 => p.set_timing(rng.below(400) as f64, rng.below(300) as u32),
                    6 => {
                        let cell = NativeCell::from_text(
                            Some(rng.pick(NOTES)),
                            Some(rng.pick(INSTRUMENTS)),
                            Some(rng.pick(VOLUMES)),
                            Some(&effect(&mut rng)),
                            Some(&effect(&mut rng)),
                        );
                        let _ = p.program_mut().set_cell(
                            rng.below(5),
                            rng.below(7),
                            rng.below(30),
                            cell,
                        );
                    }
                    _ => {
                        frame += 1 + rng.below(30_000) as u64;
                        let before = log.rows.len();
                        p.advance_to(frame, &mut log);
                        for r in &log.rows[before..] {
                            assert!(r.time.is_finite() && r.time >= 0.0, "seed {seed}: {r:?}");
                            assert!(
                                r.time >= last_row_time - 1e-9,
                                "seed {seed}: row time went back: {r:?}"
                            );
                            assert!(
                                r.sec_per_tick > 0.0
                                    && r.sec_per_row > 0.0
                                    && (1..=255).contains(&r.speed)
                            );
                            assert!((32.0..=255.0).contains(&r.bpm));
                            last_row_time = r.time;
                        }
                        seen_rows += log.rows.len() - before;
                    }
                }
                let s = p.status();
                assert!(
                    s.tick < s.speed.max(1),
                    "seed {seed}: tick {} of {}",
                    s.tick,
                    s.speed
                );
                assert!(!(s.playing && s.finished), "seed {seed}");
                assert!(p.position().row < 256, "seed {seed}");
            }
            for (c, n) in &log.commands {
                assert!(
                    c.time.is_finite() && c.time >= 0.0,
                    "seed {seed}: {c:?} {n:?}"
                );
                assert!(
                    c.instrument <= 130 && c.track < 6 && c.tick_seconds > 0.0,
                    "seed {seed}: {c:?}"
                );
                match *n {
                    NativeCommand::NoteOn {
                        frequency,
                        velocity,
                        ..
                    } => {
                        assert!(
                            frequency.is_finite() && velocity <= 127,
                            "seed {seed}: {n:?}"
                        )
                    }
                    NativeCommand::Pitch { frequency, end, .. } => {
                        assert!(frequency.is_finite(), "seed {seed}: {n:?}");
                        if let PitchEnd::Exponential { until } = end {
                            assert!(until >= c.time, "seed {seed}: {n:?}");
                        }
                    }
                    NativeCommand::Volume { volume, end } => {
                        assert!(
                            volume.is_finite() && (0.0..=1.0).contains(&volume),
                            "seed {seed}: {n:?}"
                        );
                        if let VolumeEnd::Linear { until } = end {
                            assert!(until >= c.time, "seed {seed}: {n:?}");
                        }
                    }
                    NativeCommand::Macro { value, ramp, .. } => {
                        assert!((0.0..=1.0).contains(&value), "seed {seed}: {n:?}");
                        if let Some(r) = ramp {
                            assert!(r.until > c.time, "seed {seed}: {n:?}");
                        }
                    }
                    _ => {}
                }
            }
            total_rows += seen_rows;
        }
        assert!(total_rows > 4_000, "the runs exercised {total_rows} rows");
    }

    /// The worst case for the voice bank: speed 1 at 255 bpm (a row every 9.8 ms),
    /// 32 tracks of vibrato, tremolo, arpeggio and retriggers: the sequencer keeps up
    /// and tells commands in time order within a row's span.
    #[test]
    fn thirty_two_tracks_at_the_fastest_tempo() {
        let mut a = pattern("a", 16, 32);
        for t in 0..32 {
            put(&mut a, t, 0, ["C-4", "01", "", "4FF", ""]);
            for r in 1..16u32 {
                let e =
                    ["4FF", "7FF", "047", "E91", "R12", "3FF", "A0F", "104"][(t + r as usize) % 8];
                put(&mut a, t, r, ["", "", "", e, ""]);
            }
        }
        put(&mut a, 0, 0, ["C-4", "01", "", "F01", ""]);
        put(&mut a, 1, 0, ["C-4", "01", "", "FFF", ""]);
        let mut song = song_of(vec![a], &[0]);
        song.initial_speed = 1;
        let (p, log) = run(&song, true, 5.0);
        assert!(!p.finished());
        assert!(log.rows.len() > 400);
        assert_eq!(log.rows[0].speed, 1);
        assert!((log.rows[1].time - log.rows[0].time - sec_per_row(255.0, 1)).abs() < 1e-12);
        // With one tick to a row there is nothing after tick 0: every command is at its row's time.
        for (c, _) in &log.commands {
            assert!(
                log.rows.iter().any(|r| r.time == c.time) || c.time == 0.0,
                "{c:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------
// It all happens without allocating
// ---------------------------------------------------------------------------------

mod real_time {
    use super::*;

    /// The sequencer moves to the audio thread inside a source.
    #[test]
    fn the_player_is_send() {
        fn send<T: Send>() {}
        send::<NativePlayer>();
        send::<NativeProgram>();
    }

    struct Null;
    impl NativeObserver for Null {}

    /// A song that runs every kind of effect (n54), played for its length, with
    /// seeks, stops, plays, loops, timing changes and cell edits in between:
    /// nothing allocates after the player is built.
    #[test]
    fn playing_seeking_stopping_and_editing_allocate_nothing() {
        let song = read_song(&fixtures().join("n54_effect_letters.cmod"));
        let mut p = player_for(&song, true);
        let mut sink = Null;
        let note = NativeCell::from_text(Some("A-3"), Some("01"), Some("40"), Some("4A8"), None);
        let (_, n) = allocations_in(|| {
            p.play(0);
            let mut frame = 0u64;
            for _ in 0..3 {
                for _ in 0..400 {
                    frame += 128;
                    p.advance_to(frame, &mut sink);
                }
                p.stop_at(0, 5, frame);
                p.seek(1, 3, frame);
                p.set_loop(Loop::Range {
                    order: 1,
                    row0: 2,
                    row1: 6,
                });
                p.play(frame);
                for _ in 0..100 {
                    frame += 128;
                    p.advance_to(frame, &mut sink);
                }
                p.set_loop(Loop::None);
                p.set_timing(150.0, 5);
                let _ = p.program_mut().set_cell(0, 2, 3, note);
                p.stop();
                p.seek(0, 0, frame);
                p.play(frame);
            }
            p.status()
        });
        assert_eq!(n, 0, "allocations while playing and controlling");
        // And a run to the end of a short, non-looped song allocates nothing either.
        let song = read_song(&fixtures().join("n20_pattern_break.cmod"));
        let mut p = player_for(&song, false);
        let (_, n) = allocations_in(|| {
            p.play(0);
            p.advance_to(10 * RATE as u64, &mut sink);
            p.finished()
        });
        assert_eq!(n, 0);
        assert!(p.finished());
    }

    /// Time stays exact over a long run: the row times of a looped song are the
    /// running sum of the row length, a round after a round.
    #[test]
    fn a_long_looped_run_keeps_the_running_sum() {
        let song = song_of(vec![pattern("a", 16, 1)], &[0]);
        let mut p = player_for(&song, true);
        let mut log = Log::default();
        p.play(0);
        p.advance_to(600 * RATE as u64, &mut log);
        let mut t = 0.0f64;
        for (i, r) in log.rows.iter().enumerate() {
            assert_eq!(r.time, t, "row {i}");
            t += sec_per_row(120.0, 6);
        }
        assert!(log.rows.len() > 4_000);
        assert_eq!(
            log.all_off.len(),
            (log.rows.len() - 1) / 16,
            "a wrap before every round but the first"
        );
        assert!(p.wrapped_at().is_some());
    }
}

/// Track 0's pitch and volume of `a_pattern_delay_beside_tick_effects_is_as_the_daw_plays_it`, as the fixed DAW played it.
const RATIO: &str = r#"[
["v", 0, 1, "step"],
["p", 0, 65.40639132514966, "-"],
["p", 0.125, 65.40639132514966, "-"],
["p", 0.14583333333333334, 65.40639132514966, "-"],
["p", 0.16666666666666666, 63.85462400113951, "-"],
["p", 0.1875, 63.688501412975576, "-"],
["p", 0.20833333333333331, 65.04441033727254, "-"],
["p", 0.22916666666666666, 66.7534954468095, "-"],
["p", 0.25, 67.28483091207488, "-"],
["p", 0.2708333333333333, 66.12891779002143, "-"],
["p", 0.2916666666666667, 64.37017553160848, "-"],
["p", 0.3125, 63.54439832797501, "-"],
["p", 0.3333333333333333, 64.37017553160848, "-"],
["p", 0.35416666666666663, 66.12891779002143, "-"],
["p", 0.375, 65.40639132514966, "-"],
["p", 0.3958333333333333, 82.4068892282175, "-"],
["p", 0.4166666666666667, 97.99885899543733, "-"],
["p", 0.4375, 65.40639132514966, "-"],
["p", 0.4583333333333333, 82.4068892282175, "-"],
["p", 0.47916666666666663, 97.99885899543733, "-"],
["p", 0.5, 65.40639132514966, "-"],
["p", 0.5208333333333334, 82.4068892282175, "-"],
["p", 0.5416666666666666, 97.99885899543733, "-"],
["p", 0.5625, 65.40639132514966, "-"],
["p", 0.5833333333333334, 82.4068892282175, "-"],
["p", 0.6041666666666666, 97.99885899543733, "-"],
["p", 0.625, 65.40639132514966, "-"],
["p", 0.7291666666666666, 70.30358629582369, "exponential"],
["p", 0.75, 71.32617550580555, "-"],
["p", 0.8541666666666666, 76.666604489695, "exponential"],
["v", 0.875, 1, "-"],
["p", 0.875, 76.666604489695, "-"],
["v", 0.9791666666666666, 0.84375, "linear"],
["v", 1, 0.8125, "-"],
["v", 1.1041666666666667, 0.65625, "linear"]
]"#;

/// ... and as the pre-fix DAW played it (the Amiga period table).
const DAW: &str = r#"[
["v", 0, 1, "step"],
["p", 0, 65.40639132514966, "-"],
["p", 0.125, 65.40639132514966, "-"],
["p", 0.14583333333333334, 65.40639132514966, "-"],
["p", 0.16666666666666666, 63.459151517396165, "-"],
["p", 0.1875, 63.31415528564871, "-"],
["p", 0.20833333333333331, 64.94649619910032, "-"],
["p", 0.22916666666666666, 67.14988256091317, "-"],
["p", 0.25, 67.80715039635332, "-"],
["p", 0.2708333333333333, 66.346001762326, "-"],
["p", 0.2916666666666667, 64.19420977373743, "-"],
["p", 0.3125, 63.16982013994564, "-"],
["p", 0.3333333333333333, 64.19420977373743, "-"],
["p", 0.35416666666666663, 66.346001762326, "-"],
["p", 0.375, 65.40639132514966, "-"],
["p", 0.3958333333333333, 81.74075866519173, "-"],
["p", 0.4166666666666667, 97.22848135964912, "-"],
["p", 0.4375, 64.7432644567757, "-"],
["p", 0.4583333333333333, 81.74075866519173, "-"],
["p", 0.47916666666666663, 97.22848135964912, "-"],
["p", 0.5, 64.7432644567757, "-"],
["p", 0.5208333333333334, 81.74075866519173, "-"],
["p", 0.5416666666666666, 97.22848135964912, "-"],
["p", 0.5625, 64.7432644567757, "-"],
["p", 0.5833333333333334, 81.74075866519173, "-"],
["p", 0.6041666666666666, 97.22848135964912, "-"],
["p", 0.625, 65.40639132514966, "-"],
["p", 0.7291666666666666, 68.64705320686255, "exponential"],
["p", 0.75, 69.33410654100254, "-"],
["p", 0.8541666666666666, 72.98653132484107, "exponential"],
["v", 0.875, 1, "-"],
["p", 0.875, 72.98653132484107, "-"],
["v", 0.9791666666666666, 0.84375, "linear"],
["v", 1, 0.8125, "-"],
["v", 1.1041666666666667, 0.65625, "linear"]
]"#;
