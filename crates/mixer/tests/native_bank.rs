//! The native song's voice bank: the DAW's song bank in Rust, driven by the
//! tracker's sequencer and held against the DAW itself.
//!
//! * the parity tests: the compatibility proof. The committed reduction of the DAW's
//!   own bank-level dumps (`tests/fixtures/native_bank/`, see its README) says, for 86
//!   songs, which voice each note took, which notes were stolen and pulsed, and the
//!   gate / frequency / gain / macro automation every voice's lanes hold. The bank
//!   is built from the same `.cmod`, driven by the tracker's sequencer the way the
//!   song player drives it, and what it schedules is compared with that.
//! * the pool tests: the voice pool replays the DAW's own pool states; which engines a
//!   song gets.
//! * the stress and real-song tests: the worst song for the lanes; the user's real
//!   songs (`CUBED_DAW_CMODS`).
//!
//! What is heard (pitch, the gate gap, pulses, macros, pan, volume, mute fades, sleep,
//! determinism) is `native_bank_audio.rs`; that the audio path allocates nothing is
//! `native_bank_alloc.rs` (it needs a global allocator of its own).

#![cfg(feature = "songs")]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cubed_mixer::songs::{
    slots_to_build, Ev, LaneKind, NativeBuild, NoteRecord, Pool, Seg, VoiceBank,
};
use cubed_tracker::native::{
    read_cmod, NativeCommand, NativeCtx, NativeObserver, NativePlayer, NativeProgram, NativeSong,
};
use serde_json::Value;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn bank_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("native_bank")
}

fn tracker_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("tracker")
        .join("tests")
        .join("fixtures")
        .join("native")
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A song of the fixtures: the bank's own (`b01..b10`) or the tracker's (`n01..n76`).
fn read_song(file: &str) -> NativeSong {
    let own = bank_fixtures().join(file);
    let path = if own.exists() {
        own
    } else {
        tracker_fixtures().join(file)
    };
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    read_cmod(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

// ============================================================================
// Driving a bank the way the song player does
// ============================================================================

/// The lanes of a voice, in the order `LANES` lists them.
const LANES: [LaneKind; 7] = [
    LaneKind::Gate,
    LaneKind::Pitch,
    LaneKind::Gain,
    LaneKind::Macro(0),
    LaneKind::Macro(1),
    LaneKind::Macro(2),
    LaneKind::Macro(3),
];
const LANE_NAMES: [&str; 7] = [
    "gate",
    "frequency",
    "gain",
    "macro0",
    "macro1",
    "macro2",
    "macro3",
];

#[derive(Clone, Debug)]
struct NoteObs {
    frame: u64,
    track: usize,
    slot: u8,
    retrigger: bool,
    record: NoteRecord,
}

#[derive(Clone, Debug)]
struct OffObs {
    frame: u64,
    track: usize,
    /// The `(slot, voice)` the key-off released, none when nobody owned a voice.
    released: Option<(u8, usize)>,
}

#[derive(Default)]
struct Run {
    /// `(slot, voice, lane index)` -> the events the lane played, in order.
    lanes: BTreeMap<(u8, usize, usize), Vec<Ev>>,
    master: Vec<Ev>,
    notes: Vec<NoteObs>,
    offs: Vec<OffObs>,
    overflows: u32,
    slot_volume: HashMap<u8, f32>,
}

/// Commands into the bank, noting what the pool did for each note.
struct Observe<'a> {
    bank: &'a mut VoiceBank,
    head: u64,
    run: &'a mut Run,
}

impl NativeObserver for Observe<'_> {
    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        let before = self.bank.notes_started();
        let owned = self.bank.owner_of(ctx.track);
        self.bank.command(self.head, ctx, command);
        match command {
            NativeCommand::NoteOn { .. } | NativeCommand::Retrigger { .. } => {
                if self.bank.notes_started() != before {
                    let record = self.bank.last_note().unwrap();
                    self.run.notes.push(NoteObs {
                        frame: record.frame,
                        track: ctx.track,
                        slot: record.slot,
                        retrigger: matches!(command, NativeCommand::Retrigger { .. }),
                        record,
                    });
                }
            }
            NativeCommand::NoteOff { .. } if ctx.instrument != 0 && ctx.track < 32 => {
                self.run.offs.push(OffObs {
                    frame: self.bank.frame_at(ctx.time).max(self.head),
                    track: ctx.track,
                    released: owned,
                });
            }
            _ => {}
        }
    }
    fn global_volume(&mut self, time: f64, volume: f64) {
        self.bank.global_volume(self.head, time, volume);
    }
    fn all_notes_off(&mut self, time: f64) {
        self.bank.all_notes_off(self.head, time);
    }
}

/// Plays `song` into a bank for `seconds` (and a second more) and records every
/// event the lanes play, as the song player would drive it: the sequencer runs
/// `lead` ahead of each block of 128 frames.
fn run_bank(
    song: &NativeSong,
    build: &NativeBuild,
    looped: bool,
    start: (usize, usize),
    seconds: f64,
) -> Run {
    let program = NativeProgram::build(song).unwrap();
    let slots = slots_to_build(song, &program, build);
    let mut bank = VoiceBank::build(&slots, RATE, build).unwrap();
    let mut player = NativePlayer::new(program, RATE, build.player_options(looped));
    player.seek(start.0, start.1, 0);
    player.play(0);
    let mut run = Run::default();
    for slot in bank.slots().collect::<Vec<_>>() {
        run.slot_volume
            .insert(slot, bank.slot_volume(slot).unwrap());
    }
    let lead = bank.lead_frames();
    let end = ((seconds + 1.0) * RATE as f64).ceil() as u64;
    let mut head = 0u64;
    while head < end {
        {
            let mut observe = Observe {
                bank: &mut bank,
                head,
                run: &mut run,
            };
            player.advance_to(head + BLOCK as u64 + lead, &mut observe);
        }
        // Everything that falls in this block is final: the next commands are all
        // at least `lead` frames on.
        let upto = head + BLOCK as u64;
        for slot in bank.slots().collect::<Vec<_>>() {
            for voice in 0..=bank.voice_count(slot).unwrap() {
                for (i, kind) in LANES.iter().enumerate() {
                    let pending = bank.voice_events(slot, voice, *kind);
                    let played = pending.iter().take_while(|e| e.frame < upto).copied();
                    run.lanes
                        .entry((slot, voice, i))
                        .or_default()
                        .extend(played);
                }
            }
        }
        run.master
            .extend(bank.master_events().iter().take_while(|e| e.frame < upto));
        bank.skip_block(head);
        head = upto;
    }
    run.overflows = bank.lane_overflows();
    run
}

// ============================================================================
// The DAW's side
// ============================================================================

fn seg_char(seg: Seg) -> char {
    match seg {
        Seg::Set => 's',
        Seg::Linear => 'l',
        Seg::Exp => 'e',
    }
}

/// An event of the DAW's lane (`[t, kind, value]`) as `(t, kind, value)`.
fn daw_events(lane: &Value, seconds: f64) -> Vec<(f64, char, f64)> {
    lane.as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e[0].as_f64().unwrap(),
                e[1].as_str().unwrap().chars().next().unwrap(),
                e[2].as_f64().unwrap(),
            )
        })
        .filter(|e| e.0 < seconds)
        .collect()
}

/// The DAW's `frame_at`: how the sequencer turns a time into a frame.
fn frame_at(t: f64) -> u64 {
    (t * RATE as f64 - 1e-6).ceil().max(0.0) as u64
}

/// The inst id text of a slot as the DAW writes it.
fn slot_of(inst: &str) -> u8 {
    inst.parse().unwrap()
}

/// What differs between a song's DAW record and a bank run, as readable lines.
struct Compare<'a> {
    daw: &'a Value,
    run: &'a Run,
    /// What differs, one entry a lane or note, starting with what it concerns.
    out: Vec<String>,
    /// Events and notes compared, and the largest distance in frames between an
    /// event of the DAW and the bank's (the DAW's times are doubles, the bank's frames).
    events: usize,
    notes_compared: usize,
    /// Per lane label, the largest such distance.
    devs: Vec<(String, f64)>,
}

impl Compare<'_> {
    fn note(&mut self, what: &str, msg: String) {
        self.out.push(format!("{what}: {msg}"));
    }

    fn lanes(&mut self) {
        let seconds = self.daw["seconds"].as_f64().unwrap();
        let limit = (seconds * RATE as f64).ceil() as u64;
        for v in self.daw["voices"].as_array().unwrap() {
            let inst = v["inst"].as_str().unwrap();
            let slot = slot_of(inst);
            let voice = v["voice"].as_u64().unwrap() as usize;
            let volume = self.run.slot_volume.get(&slot).copied().unwrap_or(1.0);
            let expected: [Vec<(f64, char, f64)>; 7] = [
                daw_events(&v["gate"], seconds),
                daw_events(&v["frequency"], seconds),
                daw_events(&v["gain"], seconds),
                daw_events(&v["macro"][0], seconds),
                daw_events(&v["macro"][1], seconds),
                daw_events(&v["macro"][2], seconds),
                daw_events(&v["macro"][3], seconds),
            ];
            for (i, exp) in expected.iter().enumerate() {
                let got: Vec<Ev> = self
                    .run
                    .lanes
                    .get(&(slot, voice, i))
                    .map(|l| l.iter().copied().filter(|e| e.frame < limit).collect())
                    .unwrap_or_default();
                let label = format!("inst {inst} voice {voice} {}", LANE_NAMES[i]);
                self.compare_lane(&label, i, exp, &got, volume);
            }
        }
    }

    fn compare_lane(
        &mut self,
        label: &str,
        lane: usize,
        exp: &[(f64, char, f64)],
        got: &[Ev],
        volume: f32,
    ) {
        let show = |items: &mut dyn Iterator<Item = String>| items.collect::<Vec<_>>().join(" ");
        let daw_text = show(
            &mut exp
                .iter()
                .map(|e| format!("{}{}@{:.4}", e.1, fmt(e.2), e.0)),
        );
        let rust_text = show(&mut got.iter().map(|e| {
            format!(
                "{}{}@{:.4}",
                seg_char(e.seg),
                fmt(self.value(lane, e.value, volume) as f64),
                e.frame as f64 / RATE as f64
            )
        }));
        self.events += exp.len();
        if exp.len() != got.len() {
            self.note(
                label,
                format!(
                    "{} events in the DAW, {} here\n    DAW:  {daw_text}\n    here: {rust_text}",
                    exp.len(),
                    got.len()
                ),
            );
            return;
        }
        for (k, (e, g)) in exp.iter().zip(got).enumerate() {
            let value = self.value(lane, g.value, volume) as f64;
            let want = daw_value(lane, e.2);
            let dev = (g.frame as f64 - e.0 * RATE as f64).abs();
            match self.devs.iter_mut().find(|d| d.0 == label) {
                Some(d) => d.1 = d.1.max(dev),
                None => self.devs.push((label.to_string(), dev)),
            }
            let frame_ok = dev < 1.0 + 1e-6;
            let kind_ok = seg_char(g.seg) == e.1;
            let value_ok = (value - want).abs() <= 1e-6 * want.abs().max(1.0);
            if !(frame_ok && kind_ok && value_ok) {
                self.note(
                    label,
                    format!(
                        "event {k}: DAW {}{}@{:.5} but here {}{}@{:.5}\n    DAW:  {daw_text}\n    here: {rust_text}",
                        e.1,
                        fmt(want),
                        e.0,
                        seg_char(g.seg),
                        fmt(value),
                        g.frame as f64 / RATE as f64
                    ),
                );
                return;
            }
        }
    }

    /// A lane value as the DAW's own would be: the gain times the slot volume.
    fn value(&self, lane: usize, value: f32, volume: f32) -> f32 {
        if lane == 2 {
            (value * volume).min(1.0)
        } else {
            value
        }
    }

    fn notes(&mut self) {
        let seconds = self.daw["seconds"].as_f64().unwrap();
        // The DAW's notes by (frame, track, kind): the bank may take them in
        // another order within a row (it runs the rows by time, the DAW by track).
        let mut rust: HashMap<(u64, usize, bool), VecDeque<&NoteObs>> = HashMap::new();
        for n in &self.run.notes {
            rust.entry((n.frame, n.track, n.retrigger))
                .or_default()
                .push_back(n);
        }
        let mut daw_note_ons = 0;
        for n in self.daw["notes"].as_array().unwrap() {
            let t = n["t"].as_f64().unwrap();
            if t >= seconds {
                continue;
            }
            let kind = n["kind"].as_str().unwrap();
            let track = n["track"].as_u64().unwrap() as usize;
            let frame = frame_at(t);
            match kind {
                "on" | "retrigger" => {
                    if n["dropped"].as_bool().unwrap_or(false) {
                        continue;
                    }
                    daw_note_ons += 1;
                    self.notes_compared += 1;
                    let key = (frame, track, kind == "retrigger");
                    let Some(r) = rust.get_mut(&key).and_then(|q| q.pop_front()) else {
                        self.note(
                            "notes",
                            format!("{kind} track {track} at {t}: the bank started no such note"),
                        );
                        continue;
                    };
                    let voice = n["voice"].as_u64().unwrap() as u8;
                    let stolen = !n["stolenNote"].is_null();
                    let pulse = n["pulse"].as_bool().unwrap_or(false);
                    let inst = n["inst"].as_str().unwrap();
                    if r.record.voice != voice
                        || r.record.stolen_held != stolen
                        || r.record.pulse != pulse
                        || r.slot != slot_of(inst)
                    {
                        self.note(
                            "notes",
                            format!(
                                "{kind} track {track} inst {inst} at {t}: DAW voice {voice} stolen {stolen} pulse {pulse}, here voice {} stolen {} pulse {}",
                                r.record.voice, r.record.stolen_held, r.record.pulse
                            ),
                        );
                    }
                }
                _ => {
                    let how = n["how"].as_str().unwrap_or("");
                    let Some(o) = self
                        .run
                        .offs
                        .iter()
                        .find(|o| o.frame == frame && o.track == track)
                    else {
                        continue;
                    };
                    if how == "gateOffVoice" {
                        let voice = n["voice"].as_u64().unwrap() as usize;
                        let owner = slot_of(n["owner"].as_str().unwrap());
                        if o.released != Some((owner, voice)) {
                            self.note(
                                "notes",
                                format!(
                                    "off track {track} at {t}: DAW released inst {owner} voice {voice}, here {:?}",
                                    o.released
                                ),
                            );
                        }
                    } else if o.released.is_some() {
                        self.note(
                            "notes",
                            format!(
                                "off track {track} at {t} ({how}): the bank released {:?}",
                                o.released
                            ),
                        );
                    }
                }
            }
        }
        let started = self
            .run
            .notes
            .iter()
            .filter(|n| (n.frame as f64) < seconds * RATE as f64)
            .count();
        if started != daw_note_ons {
            self.note(
                "notes",
                format!("{daw_note_ons} note-ons in the DAW, {started} here"),
            );
        }
    }

    fn master(&mut self) {
        let seconds = self.daw["seconds"].as_f64().unwrap();
        let limit = (seconds * RATE as f64).ceil() as u64;
        let exp = daw_events(&self.daw["master"], seconds);
        let got: Vec<Ev> = self
            .run
            .master
            .iter()
            .copied()
            .filter(|e| e.frame < limit)
            .collect();
        self.compare_lane("master", 99, &exp, &got, 1.0);
    }
}

/// A DAW value in the range the engine hears: a frequency is held to the param's
/// 20..20000 Hz.
fn daw_value(lane: usize, v: f64) -> f64 {
    if lane == 1 {
        v.clamp(20.0, 20_000.0)
    } else {
        v
    }
}

fn fmt(v: f64) -> String {
    format!("{v:.6}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

/// What one song in one pitch mode came to.
struct Report {
    diffs: Vec<String>,
    events: usize,
    notes: usize,
    /// Per lane, the largest distance in frames between an event of the DAW and the bank's.
    devs: Vec<(String, f64)>,
}

/// One song in one pitch mode: `daw_pitch` against the pre-fix DAW's record
/// (`<name>.json`), the default against the fixed DAW's (`<name>.ratio.json`
/// where it differs, else the same file).
fn check_song(entry: &Value, daw_pitch: bool) -> Report {
    let name = entry["name"].as_str().unwrap();
    let dir = bank_fixtures();
    let ratio = dir.join(format!("{name}.ratio.json"));
    let file = if !daw_pitch && ratio.exists() {
        ratio
    } else {
        dir.join(format!("{name}.json"))
    };
    let daw = read_json(&file);
    let song = read_song(entry["source"].as_str().unwrap());
    let build = NativeBuild {
        daw_pitch,
        ..NativeBuild::default()
    };
    let seconds = daw["seconds"].as_f64().unwrap();
    let run = run_bank(
        &song,
        &build,
        daw["loop"].as_bool().unwrap(),
        (
            daw["startSequence"].as_u64().unwrap() as usize,
            daw["startRow"].as_u64().unwrap() as usize,
        ),
        seconds,
    );
    let mut cmp = Compare {
        daw: &daw,
        run: &run,
        out: Vec::new(),
        events: 0,
        notes_compared: 0,
        devs: Vec::new(),
    };
    cmp.lanes();
    cmp.notes();
    cmp.master();
    let mut diffs = cmp.out;
    if run.overflows > 0 {
        diffs.push(format!(
            "lanes: {} events arrived at a full lane",
            run.overflows
        ));
    }
    Report {
        diffs,
        events: cmp.events,
        notes: cmp.notes_compared,
        devs: cmp.devs,
    }
}

fn entries() -> Vec<Value> {
    read_json(&bank_fixtures().join("index.json"))["songs"]
        .as_array()
        .unwrap()
        .clone()
}

// ============================================================================
// The compatibility proof: the bank against the DAW's own bank
// ============================================================================

/// The lanes that differ from the DAW's on purpose, per song (see the fixtures'
/// README, "Known differences"). All three songs reach the one thing the bank does
/// not copy: a key-off nobody owns. The DAW releases "voice number = track number"
/// of the instrument (b08: onto the pool neighbour's voice when that is out of
/// range; n64), and a second key-off in a row (b10) erases everything the
/// instrument has scheduled, all tracks, the whole 500 ms look-ahead; the bank
/// ignores both.
fn known_differences(name: &str) -> Vec<String> {
    let lane = |voice: usize, kinds: &[&str]| -> Vec<String> {
        kinds
            .iter()
            .map(|k| format!("inst 01 voice {voice} {k}"))
            .collect()
    };
    match name {
        "b08_stray_noteoff" => vec![
            "inst 02 voice 2 gate".to_string(),
            "inst 03 voice 0 gate".to_string(),
        ],
        "n64_cell_notes" => vec!["inst 01 voice 0 gate".to_string()],
        "b10_double_keyoff" => {
            let mut all = Vec::new();
            for voice in 0..8 {
                let kinds: &[&str] = match voice {
                    0 | 1 | 4 | 5 => &["gate", "frequency", "gain"],
                    _ => &["gate", "gain"],
                };
                all.extend(lane(voice, kinds));
            }
            all
        }
        _ => Vec::new(),
    }
}

/// Every song in `mode`: no difference but the known ones; returns the totals.
fn parity(daw_pitch: bool) -> (usize, usize, usize, f64) {
    let (mut songs, mut events, mut notes, mut max_dev) = (0, 0, 0, 0.0f64);
    let mut failures = Vec::new();
    for entry in entries() {
        let name = entry["name"].as_str().unwrap();
        let report = check_song(&entry, daw_pitch);
        songs += 1;
        events += report.events;
        notes += report.notes;
        let want_diff = known_differences(name);
        for (label, dev) in &report.devs {
            if !want_diff.contains(label) {
                max_dev = max_dev.max(*dev);
            }
        }
        let mut got: Vec<String> = report
            .diffs
            .iter()
            .map(|d| d.split(':').next().unwrap().to_string())
            .collect();
        got.sort();
        let mut want = want_diff;
        want.sort();
        if got != want {
            failures.push(format!(
                "{name} (daw_pitch {daw_pitch}): differs in {got:?}, expected {want:?}\n  {}",
                report.diffs.join("\n  ")
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    println!(
        "daw_pitch {daw_pitch}: {songs} songs, {events} lane events and {notes} notes equal the DAW's \
         (the largest time difference {max_dev:.3} frames)"
    );
    (songs, events, notes, max_dev)
}

#[test]
fn the_bank_is_the_daws_bank_in_pre_fix_pitch() {
    let (songs, events, notes, max_dev) = parity(true);
    assert_eq!(songs, 86);
    assert!(events > 4_500 && notes > 1_000, "{events} {notes}");
    assert!(max_dev <= 1.0, "{max_dev}");
}

#[test]
fn the_bank_is_the_daws_bank_in_equal_temperament() {
    let (songs, events, notes, max_dev) = parity(false);
    assert_eq!(songs, 86);
    assert!(events > 4_500 && notes > 1_000, "{events} {notes}");
    assert!(max_dev <= 1.0, "{max_dev}");
}

#[test]
fn the_reduction_covers_what_the_dump_does() {
    // A guard against a reduction that lost its events: the songs have steals
    // with pulses, retriggers, slides, macros, a master volume and drops.
    let mut steals = 0;
    let mut pulses = 0;
    let mut retriggers = 0;
    let mut ramps = 0;
    let mut macro_events = 0;
    let mut master_events = 0;
    let mut dropped = 0;
    for entry in entries() {
        let daw =
            read_json(&bank_fixtures().join(format!("{}.json", entry["name"].as_str().unwrap())));
        for n in daw["notes"].as_array().unwrap() {
            steals += n["stolenNote"].is_number() as usize;
            pulses += n["pulse"].as_bool().unwrap_or(false) as usize;
            retriggers += (n["kind"] == "retrigger") as usize;
        }
        for v in daw["voices"].as_array().unwrap() {
            for lane in ["gate", "frequency", "gain"] {
                ramps += v[lane]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|e| e[1] != "s")
                    .count();
            }
            for m in v["macro"].as_array().unwrap() {
                macro_events += m.as_array().unwrap().len();
            }
        }
        master_events += daw["master"].as_array().unwrap().len();
        dropped += daw["dropped"].as_array().unwrap().len();
    }
    assert!(steals >= 25 && pulses >= 25, "{steals} {pulses}");
    assert!(retriggers >= 50, "{retriggers}");
    assert!(ramps >= 150, "{ramps}");
    assert!(macro_events >= 30, "{macro_events}");
    assert!(master_events >= 10, "{master_events}");
    assert!(dropped >= 100, "{dropped}");
}

// ============================================================================
// The pool, replaying the DAW's own pool states
// ============================================================================

#[test]
fn the_pool_chooses_the_voice_the_daws_pool_chose_from_the_state_it_chose_from() {
    let (mut allocations, mut steals, mut free) = (0, 0, 0);
    for entry in entries() {
        let name = entry["name"].as_str().unwrap();
        for file in [format!("{name}.json"), format!("{name}.ratio.json")] {
            let path = bank_fixtures().join(&file);
            if !path.exists() {
                continue;
            }
            let daw = read_json(&path);
            let max_release = |inst: &str| -> u64 {
                let ms = daw["instruments"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["id"] == inst)
                    .unwrap()["maxReleaseMs"]
                    .as_f64()
                    .unwrap();
                (RATE as f64 * ms / 1000.0).ceil() as u64
            };
            let frames = |v: &Value| -> u64 { (v.as_f64().unwrap() * RATE as f64).round() as u64 };
            for a in daw["allocs"].as_array().unwrap() {
                let held = a["held"].as_array().unwrap();
                let (last_used, released) = (
                    a["lastUsed"].as_array().unwrap(),
                    a["released"].as_array().unwrap(),
                );
                let voices: Vec<(bool, u64, u64)> = (0..held.len())
                    .map(|i| {
                        (
                            held[i].as_bool().unwrap(),
                            frames(&last_used[i]),
                            frames(&released[i]),
                        )
                    })
                    .collect();
                let mut pool = Pool::with_state(
                    max_release(a["inst"].as_str().unwrap()),
                    a["rr"].as_u64().unwrap() as usize,
                    &voices,
                );
                let t = a["t"].as_f64().unwrap();
                let got = pool.allocate(frame_at(t));
                let voice = a["voice"].as_u64().unwrap() as usize;
                let stolen = a["stolen"].as_bool().unwrap();
                assert_eq!(
                    (got.voice, got.stolen_held),
                    (voice, stolen),
                    "{file}: the note at {t} on inst {} from {a}",
                    a["inst"]
                );
                allocations += 1;
                steals += stolen as usize;
                free += (!held.iter().all(|h| h.as_bool().unwrap()) && !stolen) as usize;
            }
        }
    }
    println!("{allocations} allocations replayed: {steals} steals of held voices, {free} onto free voices");
    assert!(allocations > 1_000 && steals >= 25 && free > 500);
}

#[test]
fn a_pool_hands_out_voices_round_robin_and_steals_the_oldest() {
    // Four voices, a patch that releases for 500 ms (+ 100): the DAW's rules.
    let release = (0.6 * RATE as f64) as u64;
    let mut pool = Pool::new(4, release);
    let mut order = Vec::new();
    for i in 0..4 {
        let a = pool.allocate(i * 1_000);
        pool.mark_active(a.voice, i * 1_000);
        assert!(!a.stolen_held);
        order.push(a.voice);
    }
    assert_eq!(order, [0, 1, 2, 3]);
    // All held: the oldest (voice 0, used at 0) is taken, and was held.
    let a = pool.allocate(5_000);
    assert_eq!((a.voice, a.stolen_held), (0, true));
    // The voice is released as it is taken (the DAW's `releaseVoice`), and the
    // note then marks it active again.
    assert!(!pool.is_held(0));
    assert_eq!(pool.released_at(0), 5_000);
    pool.mark_active(0, 5_000);
    assert!(pool.is_held(0));
    assert_eq!((pool.released_at(0), pool.last_used(0)), (0, 5_000));
    // The next oldest is voice 1.
    let a = pool.allocate(6_000);
    assert_eq!((a.voice, a.stolen_held), (1, true));
    pool.mark_active(1, 6_000);
    // Release voice 2 at 7_000: it is not free until 0.6 s later; voice 3 (held,
    // used at 3_000) is the oldest and gets taken.
    pool.release(2, 7_000);
    let a = pool.allocate(8_000);
    assert_eq!(
        (a.voice, a.stolen_held),
        (2, false),
        "2 was released and is the oldest: taken, but not held"
    );
    // (it is the oldest by last use: 2_000 < 3_000)
    pool.mark_active(2, 8_000);
    // A voice released long enough ago is free: the round robin finds it first.
    pool.release(3, 9_000);
    let late = 9_000 + release;
    let a = pool.allocate(late);
    assert_eq!((a.voice, a.stolen_held), (3, false));
}

#[test]
fn a_release_at_frame_zero_reads_as_never_released() {
    // The DAW's `releaseStartTime === 0` means never: a voice released at time 0
    // is free at once, whatever the release time.
    let mut pool = Pool::new(2, 100_000);
    let a = pool.allocate(0);
    pool.mark_active(a.voice, 0);
    pool.release(a.voice, 0);
    let b = pool.allocate(1);
    pool.mark_active(b.voice, 1);
    let c = pool.allocate(2);
    assert_eq!(c.voice, 0, "voice 0 was released at 0 and is free");
    assert!(!c.stolen_held);
}

#[test]
fn a_voice_that_is_not_held_keeps_the_release_time_it_has() {
    let mut pool = Pool::new(2, 1_000);
    let a = pool.allocate(10);
    pool.mark_active(a.voice, 10);
    pool.release(a.voice, 500);
    pool.release(a.voice, 900);
    assert_eq!(
        pool.released_at(a.voice),
        500,
        "a second release changes nothing"
    );
    pool.mark_active(a.voice, 2_000);
    assert_eq!(pool.released_at(a.voice), 0, "a new note clears it");
}

// ============================================================================
// Which engines a song gets
// ============================================================================

fn saw_bass() -> Arc<str> {
    let song = read_song("n32_polyphony.cmod");
    song.patches[0].1.clone()
}

#[test]
fn the_slot_that_has_the_number_last_is_the_instrument() {
    // n76: slot 3 twice (SawBass1 first, E. Piano 1 second, numbered 3 by hand),
    // a slot naming a patch the song lacks, empty slots. The DAW plays E. Piano.
    let song = read_song("n76_norm_slots.cmod");
    let program = NativeProgram::build(&song).unwrap();
    let slots = slots_to_build(&song, &program, &NativeBuild::default());
    let numbers: Vec<u8> = slots.iter().map(|s| s.slot).collect();
    assert_eq!(numbers, [1, 3], "slot 4 has no patch, 2, 5 and 6 are empty");
    let info = cubed_tracker::native::PatchInfo::parse(&slots[1].patch).unwrap();
    assert_eq!(info.daw_voices, 8, "E. Piano 1, the later of the two");
    assert_eq!(
        cubed_tracker::native::PatchInfo::parse(&slots[0].patch)
            .unwrap()
            .daw_voices,
        1
    );
}

#[test]
fn engines_are_built_for_the_slots_a_song_plays_and_the_ones_asked_for() {
    use cubed_tracker::native::{NativeEntry, Number};
    let mut song = NativeSong::empty();
    let patch = saw_bass();
    for (i, id) in ["p1", "p2", "p3"].into_iter().enumerate() {
        song.patches.push((id.to_string(), patch.clone()));
        song.slots[i].patch_id = Some(id.to_string());
    }
    song.slots[2].volume = Some(Number::from_f64(0.5).unwrap());
    // The only cell names instrument 01.
    let pattern = Arc::make_mut(&mut song.patterns[0]);
    let mut entry = NativeEntry::new(0);
    entry.note = Some("C-4".to_string());
    entry.instrument = Some("01".to_string());
    pattern.tracks[0].entries.push(entry);
    let program = NativeProgram::build(&song).unwrap();

    let slots_of = |build: &NativeBuild| -> Vec<(u8, f32)> {
        slots_to_build(&song, &program, build)
            .iter()
            .map(|s| (s.slot, s.volume))
            .collect()
    };
    assert_eq!(slots_of(&NativeBuild::default()), [(1, 1.0)]);
    let extra = NativeBuild {
        extra_slots: vec![3, 9, 200],
        ..NativeBuild::default()
    };
    assert_eq!(
        slots_of(&extra),
        [(1, 1.0), (3, 0.5)],
        "9 is empty, 200 is not a slot"
    );
    let all = NativeBuild {
        build_unused_slots: true,
        ..NativeBuild::default()
    };
    assert_eq!(slots_of(&all), [(1, 1.0), (2, 1.0), (3, 0.5)]);
    assert_eq!(cubed_mixer::songs::used_slots(&program), [1]);
    assert_eq!(
        NativeBuild::default().player_options(true),
        cubed_tracker::native::NativeOptions {
            looped: true,
            daw_pitch: false
        }
    );
    assert!(
        NativeBuild {
            daw_pitch: true,
            ..NativeBuild::default()
        }
        .player_options(false)
        .daw_pitch
    );
}

// ============================================================================
// The worst song for the lanes
// ============================================================================

/// A pattern of 32 tracks, 64 rows, at `speed` and 255 bpm: every track plays a
/// note on every `every`th row on instrument `1 + track % instruments`, with an
/// effect on every row (vibrato, tremolo, arpeggio or a slide, by track).
fn stress_song(speed: u32, instruments: usize, every: u32) -> NativeSong {
    use cubed_tracker::native::{NativeEntry, NativePattern, Number};
    let mut song = NativeSong::empty();
    let patch = saw_bass();
    for i in 0..instruments {
        song.patches.push((format!("p{i}"), patch.clone()));
        song.slots[i].patch_id = Some(format!("p{i}"));
    }
    song.bpm = Number::from(255);
    song.initial_speed = speed;
    let mut pattern = NativePattern::new("pattern-1", "Pattern 1", 64, 32);
    let notes = ["C-3", "E-3", "G-3", "A#3", "D-3", "F#3", "B-2", "C-4"];
    let effects = ["4A8", "7A8", "047", "1F0", "2F0", "A0F", "4FF", "70F"];
    for (t, track) in pattern.tracks.iter_mut().enumerate() {
        for row in 0..64u32 {
            let mut entry = NativeEntry::new(row);
            if row % every == (t as u32) % every {
                entry.note =
                    Some(notes[(row as usize / every as usize + t) % notes.len()].to_string());
                entry.instrument = Some(format!("{:02}", 1 + t % instruments));
            }
            entry.macro_ = Some(effects[(t + row as usize) % effects.len()].to_string());
            track.entries.push(entry);
        }
    }
    song.patterns = vec![Arc::new(pattern)];
    song
}

/// Plays `song` for `seconds` into a bank without running the engines (the lanes
/// are advanced as a render does): counts what must be zero.
fn stress(song: &NativeSong, seconds: f64) -> (u32, u32, u64, usize) {
    struct Late<'a> {
        bank: &'a mut VoiceBank,
        head: u64,
        late: u32,
        commands: u64,
    }
    impl NativeObserver for Late<'_> {
        fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
            if self.bank.frame_at(ctx.time) < self.head {
                self.late += 1;
            }
            self.commands += 1;
            self.bank.command(self.head, ctx, command);
        }
        fn global_volume(&mut self, time: f64, volume: f64) {
            self.bank.global_volume(self.head, time, volume);
        }
        fn all_notes_off(&mut self, time: f64) {
            self.bank.all_notes_off(self.head, time);
        }
    }
    let build = NativeBuild::default();
    let program = NativeProgram::build(song).unwrap();
    let slots = slots_to_build(song, &program, &build);
    let mut bank = VoiceBank::build(&slots, RATE, &build).unwrap();
    let mut player = NativePlayer::new(program, RATE, build.player_options(true));
    player.play(0);
    let lead = bank.lead_frames();
    let mut sink = Late {
        bank: &mut bank,
        head: 0,
        late: 0,
        commands: 0,
    };
    let blocks = (seconds * RATE as f64) as u64 / BLOCK as u64;
    for b in 0..blocks {
        sink.head = b * BLOCK as u64;
        player.advance_to(sink.head + BLOCK as u64 + lead, &mut sink);
        sink.bank.skip_block(sink.head);
    }
    let (late, commands) = (sink.late, sink.commands);
    (bank.lane_overflows(), late, commands, slots.len())
}

#[test]
fn the_worst_song_never_overflows_a_lane_or_arrives_late() {
    // Speed 1 at 255 bpm: a row is 9.8 ms, three of them in the 27 ms a lane
    // waits. 32 tracks share ONE one-voice instrument: every note steals the voice.
    let (overflows, late, commands, engines) = stress(&stress_song(1, 1, 1), 8.0);
    println!("speed 1, one voice for 32 tracks: {commands} commands, {engines} engine");
    assert_eq!((overflows, late), (0, 0));
    assert!(commands > 10_000);

    // Speed 3: a tick is 3.3 ms: vibrato, tremolo, arpeggio and slides on 32
    // tracks, each with a one-voice instrument of its own.
    let (overflows, late, commands, engines) = stress(&stress_song(3, 32, 2), 8.0);
    println!("speed 3, 32 one-voice instruments: {commands} commands, {engines} engines");
    assert_eq!((overflows, late), (0, 0));
    assert!(commands > 20_000 && engines == 32);

    // Speed 2 with the tracks sharing four instruments.
    let (overflows, late, ..) = stress(&stress_song(2, 4, 1), 8.0);
    assert_eq!((overflows, late), (0, 0));
}

// ============================================================================
// The user's real songs (CUBED_DAW_CMODS=<directory>, searched recursively)
// ============================================================================

/// Every `.cmod` under `dir`, sorted.
fn cmods_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|x| x.to_str()) == Some("cmod") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

#[test]
fn real_songs_play_to_the_end_of_twenty_seconds() {
    let Some(dir) = std::env::var_os("CUBED_DAW_CMODS") else {
        eprintln!("(CUBED_DAW_CMODS is not set: the real songs are skipped)");
        return;
    };
    struct Count<'a> {
        bank: &'a mut VoiceBank,
        head: u64,
        late: u32,
    }
    impl NativeObserver for Count<'_> {
        fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
            if self.bank.frame_at(ctx.time) < self.head {
                self.late += 1;
            }
            self.bank.command(self.head, ctx, command);
        }
        fn global_volume(&mut self, time: f64, volume: f64) {
            self.bank.global_volume(self.head, time, volume);
        }
        fn all_notes_off(&mut self, time: f64) {
            self.bank.all_notes_off(self.head, time);
        }
    }
    let (mut played, mut shares) = (0, Vec::new());
    let mut build_ms_total = 0.0;
    for path in cmods_under(Path::new(&dir)) {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Ok(song) = read_cmod(&std::fs::read(&path).unwrap()) else {
            println!("{name}: not a native song, skipped");
            continue;
        };
        let build = NativeBuild::default();
        let program = NativeProgram::build(&song).unwrap();
        let tracks = program.tracks();
        let slots = slots_to_build(&song, &program, &build);
        let started = std::time::Instant::now();
        let mut bank =
            VoiceBank::build(&slots, RATE, &build).unwrap_or_else(|e| panic!("{name}: {e}"));
        let build_ms = started.elapsed().as_secs_f64() * 1e3;
        build_ms_total += build_ms;
        let mut player = NativePlayer::new(program, RATE, build.player_options(true));
        player.play(0);
        let lead = bank.lead_frames();
        let seconds = 20.0;
        let blocks = (seconds * RATE as f64) as u64 / BLOCK as u64;
        let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let (mut loudest, mut finite) = (0.0f32, true);
        let mut late = 0;
        let started = std::time::Instant::now();
        for b in 0..blocks {
            let head = b * BLOCK as u64;
            let mut sink = Count {
                bank: &mut bank,
                head,
                late: 0,
            };
            player.advance_to(head + BLOCK as u64 + lead, &mut sink);
            late += sink.late;
            bank.render_block(head, &mut l, &mut r);
            for i in 0..BLOCK {
                finite &= l[i].is_finite() && r[i].is_finite();
                loudest = loudest.max(l[i].abs()).max(r[i].abs());
            }
        }
        let share = started.elapsed().as_secs_f64() / seconds;
        shares.push(share);
        played += 1;
        println!(
            "{name}: {tracks} tracks, {} engines, build {build_ms:.0} ms, 20 s rendered in {:.1}% of real time, \
             peak {loudest:.3}, {} notes, overflows {}, late {late}",
            slots.len(),
            share * 100.0,
            bank.notes_started(),
            bank.lane_overflows()
        );
        assert!(finite, "{name}: every sample is finite");
        // (A song with no note in its first 20 seconds, or none at all, is silent.)
        if bank.notes_started() > 0 {
            assert!(loudest > 1e-3, "{name}: the song is heard ({loudest})");
        }
        assert_eq!(bank.lane_overflows(), 0, "{name}");
        assert_eq!(late, 0, "{name}: no command arrives late");
    }
    if played > 0 {
        let mean = shares.iter().sum::<f64>() / shares.len() as f64;
        let worst = shares.iter().cloned().fold(0.0, f64::max);
        println!(
            "{played} songs: build {:.0} ms each on average, rendering takes {:.1}% of real time on average, {:.1}% at worst",
            build_ms_total / played as f64,
            mean * 100.0,
            worst * 100.0
        );
    }
}
