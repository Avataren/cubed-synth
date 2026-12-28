//! A native song as a standard MIDI file: what its clips, cells and lanes play, once through.
//!
//! The sequencer goes through the song, so jumps, breaks, repeats and held rows are in the
//! file as they are heard. A row is 240 ticks there as in a clip; the tempo says how long it
//! lasts.

use std::collections::{BTreeMap, HashMap, HashSet};

use cubed_midi::message::cc;
use cubed_midi::{file::TrackEvent, gm};
use cubed_midi::{EventKind, Message, Meta, MidiFile, TextKind, Track, DRUM_CHANNEL};
use cubed_tracker::native::{
    clip::{Note, NoteClip},
    EffectType, ExtSub, Lane, Meter, NStep, NativeCommand, NativeCtx, NativeObserver,
    NativeOptions, NativePlayer, NativeProgram, NativeSong, Number, PatchInfo, RowInfo, Strip,
    Target, VolumeEnd,
};
use serde_json::{json, Value};

use super::midi_import::{rows_per_quarter, Lost};

mod fingered;
use fingered::Fingered;

/// What of a song is written, and how.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportOptions {
    /// One pattern, by its index; else the whole song.
    pub pattern: Option<usize>,
    /// One track; else all.
    pub channel: Option<usize>,
    /// The lanes of the macros of other sounds than General MIDI's too, as controllers 16
    /// to 19.
    pub macros: bool,
    /// The program of an instrument that says none, by its slot.
    pub programs: BTreeMap<u8, u8>,
    /// Tracks that are not heard, a bit each: they are left out.
    pub muted: u32,
    /// Rows of a quarter note: else what an import wrote down, else the song's rows of a beat.
    pub rows_per_quarter: Option<u8>,
    /// Each string of a tab on a track and a channel of its own, while there are any, as a
    /// guitar with a MIDI pickup plays: then each can be bent alone.
    pub strings: bool,
}

/// A song as a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Exported {
    pub bytes: Vec<u8>,
    pub report: ExportReport,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportReport {
    /// Tracks of the file with notes.
    pub tracks: usize,
    pub notes: usize,
    pub seconds: f64,
    /// Instruments whose program nothing says.
    pub guessed: Vec<Guessed>,
    /// Instruments that share a channel with another sound, for want of a sixteenth.
    pub shared: Vec<Shared>,
    pub lost: Vec<Lost>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Guessed {
    pub instrument: u8,
    pub name: String,
    pub program: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub instrument: u8,
    pub name: String,
    /// 1 to 16.
    pub channel: u8,
}

/// Writes a song, a pattern or a track of it as a MIDI file. The error is for a person.
///
/// Muted notes are left out, and so is what a MIDI file has no word for; the report counts it.
pub fn export_midi(song: &NativeSong, options: &ExportOptions) -> Result<Exported, String> {
    let quarter = match options.rows_per_quarter {
        Some(n) if !(1..=32).contains(&n) => {
            return Err(format!("a quarter note has 1 to 32 rows, not {n}"));
        }
        Some(n) => n,
        None => rows_per_quarter(song),
    } as u64;
    if let Some(t) = options.channel.filter(|t| *t >= song.track_count()) {
        return Err(format!(
            "track {t} does not exist (the song has {}; tracks count from 0)",
            song.track_count()
        ));
    }
    if let Some((slot, program)) = options.programs.iter().find(|(_, p)| **p > 127) {
        return Err(format!(
            "instrument {slot}: a program is 0 to 127, not {program}"
        ));
    }
    let only;
    let song = match options.pattern {
        None => song,
        Some(p) => {
            only = one_pattern(song, p)?;
            &only
        }
    };
    let mut writer = Writer::new(song, options, quarter);
    walk(song, &mut writer)?;
    Ok(writer.finish())
}

/// The song as if it were this pattern alone, at the tempo it has there.
fn one_pattern(song: &NativeSong, pattern: usize) -> Result<NativeSong, String> {
    /// Goes on until the pattern begins.
    struct Until {
        pattern: usize,
        found: Option<(f64, u32)>,
        rows: Pass,
    }
    impl Heard for Until {
        fn is_over(&self) -> bool {
            self.found.is_some() || self.rows.over
        }
    }
    impl NativeObserver for Until {
        fn row(&mut self, info: &RowInfo) {
            self.rows.row(info);
            if !self.is_over() && info.pattern == self.pattern {
                self.found = Some((info.bpm, info.speed));
            }
        }
    }
    let count = song.patterns.len();
    let id = match song.patterns.get(pattern) {
        Some(p) => p.id.clone(),
        None => {
            return Err(format!(
                "pattern {pattern} does not exist (the song has {count}; patterns count from 0)"
            ));
        }
    };
    let mut until = Until {
        pattern,
        found: None,
        rows: Pass::new(song),
    };
    walk(song, &mut until)?;
    let mut only = song.clone();
    only.sequence = vec![id];
    if let Some((bpm, speed)) = until.found {
        only.bpm = Number::from_f64(bpm).unwrap_or(only.bpm);
        only.initial_speed = speed;
    }
    Ok(only)
}

// ----- once through the song --------------------------------------------------------------

/// An observer that may have heard enough.
trait Heard: NativeObserver {
    fn is_over(&self) -> bool;
}

/// Plays a song without sound, from its start to its end or to where it goes round.
fn walk(song: &NativeSong, heard: &mut impl Heard) -> Result<(), String> {
    const RATE: f32 = 48_000.0;
    let program = NativeProgram::build(song)?;
    let once = NativeOptions {
        looped: false,
        ..NativeOptions::default()
    };
    let mut player = NativePlayer::new(program, RATE, once);
    player.play(0);
    let mut frame = 0;
    while !player.finished() && !heard.is_over() {
        frame += 1 << 16;
        player.advance_to(frame, heard);
    }
    Ok(())
}

/// Knows when a song has been through once: a `Bxx` led to a row that has been played.
struct Pass {
    /// By pattern and row: a `Bxx` is on it.
    jumps: HashSet<(usize, usize)>,
    played: HashSet<(usize, usize)>,
    jumped: bool,
    rows: usize,
    over: bool,
}

impl Pass {
    /// Rows until a song is taken to go on for ever.
    const MOST: usize = 2_000_000;

    fn new(song: &NativeSong) -> Pass {
        let mut jumps = HashSet::new();
        if let Ok(program) = NativeProgram::build(song) {
            for (p, pattern) in song.patterns.iter().enumerate() {
                for (t, track) in pattern.tracks.iter().enumerate() {
                    for row in track.entries.iter().filter_map(|e| e.row_index()) {
                        let step = program.step(p, row as usize, t);
                        if step
                            .and_then(|s| s.effect)
                            .is_some_and(|e| e.kind == EffectType::PosJump)
                        {
                            jumps.insert((p, row as usize));
                        }
                    }
                }
            }
        }
        Pass {
            jumps,
            played: HashSet::new(),
            jumped: false,
            rows: 0,
            over: false,
        }
    }

    fn row(&mut self, info: &RowInfo) {
        let place = (info.order, info.row);
        self.rows += 1;
        if (self.jumped && self.played.contains(&place)) || self.rows > Pass::MOST {
            self.over = true;
        }
        self.played.insert(place);
        self.jumped = self.jumps.contains(&(info.pattern, info.row));
    }
}

/// What an instrument is in a MIDI file.
#[derive(Clone, Debug)]
struct Sound {
    name: String,
    kit: bool,
    program: u8,
    bank: (u8, u8),
    /// The song says it is a General MIDI program, so its macros are its controllers.
    gm: bool,
    guessed: bool,
    /// The slot's volume.
    volume: f32,
    transpose: i32,
    /// The macros in the patch.
    macros: [f32; 4],
}

impl Sound {
    fn of(song: &NativeSong, slot: u8, options: &ExportOptions) -> Option<Sound> {
        let index = song.slot_index(slot as u32)?;
        let info = PatchInfo::parse(song.slot_patch(slot as u32)?).ok()?;
        let name = song.slots[index].display_name().to_owned();
        let playing = info.how_it_plays();
        let named = || {
            let same = |p: &u8| gm::program_name(*p).eq_ignore_ascii_case(name.trim());
            (0..128u8).find(same)
        };
        let (mut program, mut bank, mut guessed) = (0, (0, 0), false);
        if let Some(kit) = &info.kit {
            program = kit.program;
        } else if let Some(gm) = &playing.gm {
            (program, bank) = (gm.program, gm.bank);
        } else if let Some(p) = options.programs.get(&slot) {
            program = *p;
        } else {
            guessed = true;
            program = named().unwrap_or(program);
        }
        let gm = playing.gm.is_some() && info.kit.is_none();
        let transpose = if gm || info.kit.is_some() {
            // (The program itself plays an octave off, on a module too.)
            0
        } else {
            playing.transpose.round() as i32
        };
        Some(Sound {
            name,
            kit: info.kit.is_some(),
            program,
            bank,
            gm,
            guessed,
            volume: song.slots[index].volume_f64() as f32,
            transpose,
            macros: info.macro_values,
        })
    }
}

/// A note, its end in ticks of the file or in clip time that is still to come.
#[derive(Clone, Copy, Debug)]
struct Written {
    on: u64,
    off: u64,
    key: u8,
    vel: u8,
}

/// What one instrument plays on one track of the song.
#[derive(Default)]
struct Part {
    notes: Vec<Written>,
    /// Of its clips: `(note, clip time it ends at)`.
    ends: Vec<(usize, u64)>,
    /// Of clips that say how their notes are played.
    fingered: Vec<Fingered>,
    /// Where they take the wheel.
    wheel: Vec<(u64, f32)>,
}

/// Whose a part is: the track, the instrument, and the string if those have parts of their own
/// (else 0).
type Whose = (usize, u8, u8);

/// The lanes a file can have, each on a controller or on the wheel.
const TARGETS: [Target; 9] = [
    Target::Volume,
    Target::Pan,
    Target::Reverb,
    Target::Chorus,
    Target::Pitch,
    Target::Macro(0),
    Target::Macro(1),
    Target::Macro(2),
    Target::Macro(3),
];

/// How a track's lanes move, `(tick, value)` where it has other than its strip's.
type Moves = [Vec<(u64, f32)>; TARGETS.len()];

struct Writer<'a> {
    song: &'a NativeSong,
    options: &'a ExportOptions,
    quarter: u64,
    pass: Pass,
    program: Option<NativeProgram>,
    /// `(tick, clip time)` of each row that moves the clips on.
    rows: Vec<(u64, u64)>,
    /// The row playing, and the tick and the clip time after it.
    row: RowInfo,
    tick: u64,
    clock: u64,
    seconds: f64,
    tempos: Vec<(u64, u32)>,
    meters: Vec<(u64, Meter)>,
    marks: Vec<(u64, String)>,
    sounds: HashMap<u8, Option<Sound>>,
    parts: BTreeMap<Whose, Part>,
    moves: Vec<Moves>,
    /// The note a track's cells play: its part and its place there.
    cells: Vec<Option<(u8, usize)>>,
    lost: BTreeMap<&'static str, (usize, (usize, usize))>,
}

const TICKS_PER_ROW: u64 = 240;

impl Heard for Writer<'_> {
    fn is_over(&self) -> bool {
        self.pass.over
    }
}

impl<'a> Writer<'a> {
    fn new(song: &'a NativeSong, options: &'a ExportOptions, quarter: u64) -> Writer<'a> {
        let tracks = song.track_count();
        Writer {
            song,
            options,
            quarter,
            pass: Pass::new(song),
            program: NativeProgram::build(song).ok(),
            rows: Vec::new(),
            row: RowInfo {
                time: 0.0,
                order: usize::MAX,
                pattern: 0,
                row: 0,
                speed: 6,
                bpm: 120.0,
                repeat: false,
                wrap: false,
                sec_per_row: 0.125,
                sec_per_tick: 0.125 / 6.0,
                ticks: 0,
            },
            tick: 0,
            clock: 0,
            seconds: 0.0,
            tempos: Vec::new(),
            meters: Vec::new(),
            marks: Vec::new(),
            sounds: HashMap::new(),
            parts: BTreeMap::new(),
            moves: (0..tracks).map(|_| Moves::default()).collect(),
            cells: vec![None; tracks],
            lost: BTreeMap::new(),
        }
    }

    fn is_written(&self, track: usize) -> bool {
        self.options.channel.is_none_or(|only| only == track)
            && self.options.muted.checked_shr(track as u32).unwrap_or(0) & 1 == 0
    }

    fn lose(&mut self, what: &'static str) {
        self.lose_many(what, 1);
    }

    fn lose_many(&mut self, what: &'static str, count: usize) {
        let at = (self.row.order, self.row.row);
        self.lost.entry(what).or_insert((0, at)).0 += count;
    }

    fn sound(&mut self, slot: u8) -> Option<&Sound> {
        let (song, options) = (self.song, self.options);
        self.sounds
            .entry(slot)
            .or_insert_with(|| Sound::of(song, slot, options))
            .as_ref()
    }

    /// Adds a note to a part; its place there.
    fn note(&mut self, track: usize, slot: u8, pitch: i32, vel: u8, on: u64) -> Option<usize> {
        let transpose = self.sound(slot)?.transpose;
        let Some(key) = u8::try_from(pitch + transpose).ok().filter(|k| *k < 128) else {
            self.lose("notes past the keys");
            return None;
        };
        let notes = &mut self.parts.entry((track, slot, 0)).or_default().notes;
        notes.push(Written {
            on,
            off: u64::MAX,
            key,
            vel: vel.clamp(1, 127),
        });
        Some(notes.len() - 1)
    }

    /// Ends the note a track's cells play.
    fn end_cell(&mut self, track: usize, tick: u64) {
        if let Some((slot, note)) = self.cells[track].take() {
            if let Some(part) = self.parts.get_mut(&(track, slot, 0)) {
                part.notes[note].off = tick.max(part.notes[note].on + 1);
            }
        }
    }

    fn start_cell(&mut self, track: usize, slot: u8, midi: f64, vel: u8, tick: u64) {
        self.end_cell(track, tick);
        let note = self.note(track, slot, midi.round() as i32, vel, tick);
        self.cells[track] = note.map(|n| (slot, n));
    }

    /// Where in the file a time in the row playing is.
    fn tick_at(&self, time: f64) -> u64 {
        let into = (time - self.row.time) / self.row.sec_per_row * TICKS_PER_ROW as f64;
        self.tick - TICKS_PER_ROW + (into.max(0.0) + 1e-6) as u64
    }

    /// What the clips and the lanes have on the row that starts.
    fn clips(&mut self, info: &RowInfo, tick: u64, clock: u64) {
        let song = self.song;
        let pattern = &song.patterns[info.pattern];
        let from = info.row as u32 * TICKS_PER_ROW as u32;
        let to = from + TICKS_PER_ROW as u32;
        for (t, track) in pattern.tracks.iter().enumerate() {
            if t >= self.cells.len() || !self.is_written(t) {
                continue;
            }
            if let Some(clip) = &track.clip {
                let first = clip.notes.partition_point(|n| (n.tick as u32) < from);
                let here = clip.notes[first..].iter();
                let here = here.take_while(|n| (n.tick as u32) < to);
                let tab = here.clone().next().is_some() && self.is_tab(clip);
                for n in here.filter(|n| !n.mute) {
                    let into = (n.tick as u32 - from) as u64;
                    if tab {
                        self.finger(t, clip.instrument, n, clock + into, info);
                        continue;
                    }
                    let note = self.note(t, clip.instrument, n.pitch as i32, n.vel, tick + into);
                    if let Some(note) = note {
                        let end = clock + into + n.len as u64;
                        let part = self.parts.entry((t, clip.instrument, 0)).or_default();
                        part.ends.push((note, end));
                    }
                }
            }
            for (i, target) in TARGETS.iter().enumerate() {
                let lane = track.lanes.as_ref().and_then(|l| l.lane(target));
                match lane.filter(|l| !l.off && !l.points.is_empty()) {
                    Some(lane) => sample(lane, target, from, tick, &mut self.moves[t][i]),
                    // (One value outside every lane: the strip's, or the patch's.)
                    None => still(&mut self.moves[t][i], tick, f32::NAN),
                }
            }
            if info.row == 0 {
                let lanes = track.lanes.iter().flat_map(|l| &l.list);
                let others = lanes.filter(|l| matches!(l.target, Target::Param { .. }) && !l.off);
                match others.count() {
                    0 => {}
                    n => self.lose_many("automation of a sound's own settings", n),
                }
            }
        }
    }

    /// Whether a clip says how its notes are played, on an instrument that has fingers.
    fn is_tab(&mut self, clip: &NoteClip) -> bool {
        self.sound(clip.instrument).is_some_and(|s| !s.kit)
            && clip.notes.iter().any(|n| !n.play.is_plain())
    }

    /// Keeps a note of such a clip until its strings are known.
    fn finger(&mut self, track: usize, slot: u8, note: &Note, place: u64, info: &RowInfo) {
        let Some(transpose) = self.sound(slot).map(|s| s.transpose) else {
            return;
        };
        let string = if self.options.strings {
            note.play.string
        } else {
            0
        };
        let bar = self.song.meter(info.pattern).rows_per_bar as u32;
        let part = self.parts.entry((track, slot, string)).or_default();
        part.fingered.push(Fingered {
            note: *note,
            place,
            rings: 2 * bar * TICKS_PER_ROW as u32,
            tick_seconds: (info.sec_per_row / TICKS_PER_ROW as f64) as f32,
            transpose,
        });
    }

    /// Counts what the cells of a row do that a MIDI file does not say.
    fn effects(&mut self, info: &RowInfo) {
        for t in 0..self.cells.len() {
            if !self.is_written(t) {
                continue;
            }
            let step = self.program.as_ref();
            let Some(step) = step
                .and_then(|p| p.step(info.pattern, info.row, t))
                .copied()
            else {
                continue;
            };
            if step.macro_cmd.is_some() {
                self.lose("macros in cells");
            }
            if let Some(what) = effect_lost(&step) {
                self.lose(what);
            }
        }
    }
}

/// What an effect does that a file does not have.
fn effect_lost(step: &NStep) -> Option<&'static str> {
    use EffectType::*;
    const PITCH: &str = "pitch slides";
    const VOLUME: &str = "volume slides";
    let effect = step.effect?;
    Some(match effect.kind {
        Arpeggio if effect.param() != 0 => "arpeggios",
        PortaUp | PortaDown | FinePortaUp | FinePortaDown | ExtraFinePorta => PITCH,
        TonePorta | TonePortaVol => "glides",
        Vibrato | FineVibrato | VibratoVol => "vibrato",
        Tremolo | Tremor => "tremolo",
        SetPan | PanSlide => "panning in cells",
        SampleOffset | SetEnvelopePos => "starts inside a sound",
        VolSlide => VOLUME,
        SetVolume if step.midi.is_none() => "volumes without a note",
        SetGlobalVol | GlobalVolSlide => "the song's volume in cells",
        ExtEffect => match effect.sub? {
            ExtSub::FinePortaUp | ExtSub::FinePortaDown => PITCH,
            ExtSub::FineVolUp | ExtSub::FineVolDown => VOLUME,
            ExtSub::SetPan => "panning in cells",
            _ => return None,
        },
        _ => return None,
    })
}

impl NativeObserver for Writer<'_> {
    fn row(&mut self, info: &RowInfo) {
        self.pass.row(info);
        if self.pass.over {
            return;
        }
        let (tick, clock) = (self.tick, self.clock);
        let begins = info.order != self.row.order || info.row < self.row.row;
        self.row = *info;
        self.tick += TICKS_PER_ROW;
        self.seconds = info.time + info.sec_per_row;
        let us = (info.sec_per_row * self.quarter as f64 * 1e6).round();
        let us = us.clamp(1.0, 0xFF_FFFF as f64) as u32;
        if self.tempos.last().is_none_or(|t| t.1 != us) {
            self.tempos.push((tick, us));
        }
        if begins {
            // (Into the middle of a pattern it has jumped: its bars go on from their start.)
            let meter = self.song.meter(info.pattern);
            let into = (info.row as u64 * TICKS_PER_ROW) as i64;
            self.meter(tick as i64 - into, tick, meter);
            let name = self.song.patterns[info.pattern].name.trim();
            if !name.is_empty() && info.row == 0 {
                self.marks.push((tick, name.to_owned()));
            }
        }
        if info.repeat {
            return;
        }
        self.clock += TICKS_PER_ROW;
        self.rows.push((tick, clock));
        self.effects(info);
        self.clips(info, tick, clock);
    }

    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        if self.pass.over || !self.is_written(ctx.track) {
            return;
        }
        let (track, tick) = (ctx.track, self.tick_at(ctx.time));
        match command {
            NativeCommand::NoteOn { midi, velocity, .. }
            | NativeCommand::Retrigger { midi, velocity, .. } => {
                self.start_cell(track, ctx.instrument, *midi, *velocity, tick);
            }
            NativeCommand::NoteOff { .. } => self.end_cell(track, tick),
            // A note cut, or a volume of nothing.
            NativeCommand::Volume { volume, end } if *volume <= 0.0 => {
                let tick = match end {
                    VolumeEnd::Linear { until } => self.tick_at(*until),
                    _ => tick,
                };
                self.end_cell(track, tick);
            }
            // A glide to a note is that note: a tune goes on, if not its glides.
            NativeCommand::Pitch { .. } if ctx.time == self.row.time => {
                let step = self.program.as_ref();
                let step = step.and_then(|p| p.step(ctx.pattern, ctx.row, track));
                let Some(step) = step.copied() else { return };
                let glides = matches!(
                    step.effect.map(|e| e.kind),
                    Some(EffectType::TonePorta | EffectType::TonePortaVol)
                );
                if let (true, false, Some(midi)) = (glides, step.note_off, step.midi) {
                    let Some((slot, note)) = self.cells[track] else {
                        return;
                    };
                    let vel = self.parts[&(track, slot, 0)].notes[note].vel;
                    self.start_cell(track, slot, midi as f64, vel, tick);
                }
            }
            _ => {}
        }
    }

    fn all_notes_off(&mut self, _time: f64) {
        for t in 0..self.cells.len() {
            self.end_cell(t, self.tick);
        }
    }
}

/// Puts a value into moves where it differs from the one before. `NaN` is the value at rest.
fn still(moves: &mut Vec<(u64, f32)>, tick: u64, value: f32) {
    let before = moves.last().map_or(f32::NAN, |m| m.1);
    if before != value && !(before.is_nan() && value.is_nan()) {
        moves.push((tick, value));
    }
}

/// A lane's values over one row: its points, and the lines between them in small steps.
fn sample(lane: &Lane, target: &Target, from: u32, tick: u64, moves: &mut Vec<(u64, f32)>) {
    const STEP: u32 = 6;
    let to = from + TICKS_PER_ROW as u32;
    let (min, max, _) = target.range().unwrap_or((0.0, 1.0, 0.0));
    let mut at = from;
    while at < to {
        let value = lane.value_at(at as f64, |v| v, |v| v).unwrap_or(0.0);
        still(moves, tick + (at - from) as u64, value.clamp(min, max));
        let next = lane.points.partition_point(|p| p.tick as u32 <= at);
        let point = lane.points.get(next).map_or(u32::MAX, |p| p.tick as u32);
        // Nothing moves before the first point and after one that holds.
        let moving = next > 0 && !lane.points[next - 1].hold && next < lane.points.len();
        at = if moving {
            (at + STEP).min(point)
        } else {
            point
        };
    }
}

impl Writer<'_> {
    /// Says a time signature where it changes, or where a bar starts before the last has
    /// ended. `bar`: where the first bar of the pattern starts; it can be before `tick`.
    fn meter(&mut self, bar: i64, tick: u64, meter: Meter) {
        if let Some((start, last)) = self.meters.last() {
            let bar_ticks = meter.rows_per_bar.max(1) as i64 * TICKS_PER_ROW as i64;
            if *last == meter && (bar - *start as i64) % bar_ticks == 0 {
                return;
            }
        }
        self.meters.push((tick, meter));
    }

    fn finish(mut self) -> Exported {
        for t in 0..self.cells.len() {
            self.end_cell(t, self.tick);
        }
        // Clip time as file time: a row that is held ends the notes that end with it before
        // it is held.
        let rows = std::mem::take(&mut self.rows);
        let to_tick = |clock: u64| {
            let i = rows.partition_point(|r| r.1 < clock).max(1) - 1;
            rows.get(i).map_or(clock, |r| r.0 + (clock - r.1))
        };
        // (What starts with a row that is held starts with it.)
        let from_tick = |clock: u64| {
            let i = rows.partition_point(|r| r.1 <= clock).max(1) - 1;
            rows.get(i).map_or(clock, |r| r.0 + (clock - r.1))
        };
        let mut parts = std::mem::take(&mut self.parts);
        let (mut stiff, mut past) = (0, 0);
        for part in parts.values_mut() {
            for (note, end) in std::mem::take(&mut part.ends) {
                part.notes[note].off = to_tick(end);
            }
            let fingered = &mut part.fingered;
            let mut spread = fingered::spread(fingered, &part.notes, from_tick, to_tick);
            part.notes.append(&mut spread.notes);
            part.wheel = spread.wheel;
            stiff += spread.stiff;
            past += spread.past;
            one_of_each_key(&mut part.notes);
        }
        for (what, count) in [
            ("bends and slides under other notes of a track", stiff),
            ("notes past the keys", past),
        ] {
            if count > 0 {
                self.lost.entry(what).or_insert((0, (0, 0))).0 += count;
            }
        }
        parts.retain(|_, part| !part.notes.is_empty());

        let mut tracks = vec![self.first_track()];
        let mut report = ExportReport {
            tracks: parts.len(),
            notes: parts.values().map(|p| p.notes.len()).sum(),
            seconds: (self.seconds * 1e3).round() / 1e3,
            ..ExportReport::default()
        };
        let slots: Vec<(usize, u8)> = parts.keys().map(|k| (k.0, k.1)).collect();
        let mut known: Vec<u8> = Vec::new();
        for (_, slot) in &slots {
            let Some(sound) = self.sounds.get(slot).and_then(Option::as_ref) else {
                continue;
            };
            if sound.guessed && !known.contains(slot) {
                known.push(*slot);
                report.guessed.push(Guessed {
                    instrument: *slot,
                    name: sound.name.clone(),
                    program: sound.program,
                });
            }
        }
        let desks: Vec<Desk> = slots
            .iter()
            .zip(parts.values())
            .filter_map(|((track, slot), part)| {
                Some((*track, self.sounds.get(slot)?.as_ref()?, &part.wheel))
            })
            .map(|(track, sound, wheel)| self.desk(track, sound, wheel, &mut report))
            .collect();
        let channels = channels(&slots, &desks, &self.sounds, &mut report);

        // Where parts share a channel each says its program again when its turn comes.
        let mut turns: Vec<Vec<(u64, usize)>> = vec![Vec::new(); 16];
        for (i, part) in parts.values().enumerate() {
            let channel = channels[i].channel as usize;
            if channels
                .iter()
                .filter(|c| c.channel as usize == channel)
                .count()
                > 1
            {
                turns[channel].extend(part.notes.iter().map(|n| (n.on, i)));
            }
        }
        let mut programs: Vec<Vec<u64>> = vec![Vec::new(); parts.len()];
        for turns in &mut turns {
            turns.sort_unstable();
            let mut last = None;
            for (tick, i) in turns {
                if last != Some(*i) {
                    programs[*i].push(*tick);
                    last = Some(*i);
                }
            }
        }
        for (i, ((track, slot, string), part)) in parts.iter().enumerate() {
            let Some(Some(sound)) = self.sounds.get(slot) else {
                continue;
            };
            let others = parts.keys().filter(|k| k.0 == *track);
            let alone = others.filter(|k| k.1 != *slot).count() == 0;
            let name = self.song.patterns[0].tracks.get(*track);
            let name = name.map_or("", |t| t.name.trim());
            let name = match (alone, name.is_empty()) {
                (_, true) => sound.name.clone(),
                (true, _) => name.to_owned(),
                (false, _) => format!("{name} ({})", sound.name),
            };
            let name = match string {
                0 => name,
                string => format!("{name}, string {string}"),
            };
            tracks.push(write_part(
                &name,
                sound,
                &desks[i],
                channels[i],
                &part.notes,
                &programs[i],
                self.tick,
            ));
        }
        for (what, (count, at)) in &self.lost {
            report.lost.push(Lost {
                what: (*what).to_owned(),
                count: *count,
                at: Some(*at),
            });
        }
        let quarter = (TICKS_PER_ROW * self.quarter) as u16;
        Exported {
            bytes: MidiFile::parallel(quarter, tracks).write(),
            report,
        }
    }

    /// The track of the title, the tempo and the bars.
    fn first_track(&mut self) -> Track {
        let mut events: Vec<(u64, EventKind)> = Vec::new();
        let title = self.song.title.trim();
        if !title.is_empty() {
            events.push((0, Meta::text(TextKind::TrackName, title).into()));
        }
        for (tick, us) in &self.tempos {
            events.push((*tick, Meta::Tempo(*us).into()));
        }
        let mut strange = 0;
        for (tick, meter) in &self.meters {
            match signature(*meter, self.quarter) {
                Some((numerator, denominator_power, clicks)) => {
                    let signature = Meta::TimeSignature {
                        numerator,
                        denominator_power,
                        clocks_per_click: clicks,
                        thirty_seconds_per_quarter: 8,
                    };
                    events.push((*tick, signature.into()));
                }
                None => strange += 1,
            }
        }
        if strange > 0 {
            self.lost
                .insert("bars no time signature can say", (strange, (0, 0)));
        }
        for (tick, name) in &self.marks {
            events.push((*tick, Meta::text(TextKind::Marker, name).into()));
        }
        track_of(events, self.tick)
    }

    /// What a part's controllers say, from its strip and its lanes.
    fn desk(
        &self,
        track: usize,
        sound: &Sound,
        wheel: &[(u64, f32)],
        report: &mut ExportReport,
    ) -> Desk {
        let strip = self.song.strip(track);
        let Strip {
            volume,
            pan,
            reverb,
            chorus,
        } = strip;
        let mut moves: [&[(u64, f32)]; TARGETS.len()] =
            std::array::from_fn(|i| self.moves[track][i].as_slice());
        let bent;
        if !wheel.is_empty() {
            bent = fingered::both(moves[4], wheel);
            moves[4] = &bent;
        }
        let mut desk = Desk::default();
        let mut loud = 0;
        let round = |v: f32| (v * 127.0).round().clamp(0.0, 127.0) as u8;
        let bend = moves[4]
            .iter()
            .filter(|m| !m.1.is_nan())
            .fold(0.0f32, |most, m| most.max(m.1.abs()));
        desk.bend_range = if bend > 0.0 {
            (bend - 1e-4).ceil().clamp(2.0, 24.0) as u8
        } else {
            0
        };
        let mut lost_macros = 0;
        for (i, moves) in moves.iter().enumerate() {
            let rest = match i {
                0 => volume,
                1 => pan,
                2 => reverb,
                3 => chorus,
                4 => 0.0,
                n => sound.macros[n - 5],
            };
            let controller = match i {
                0 => cc::VOLUME,
                1 => cc::PAN,
                2 => cc::REVERB,
                3 => cc::CHORUS,
                4 => Desk::BEND,
                n if sound.gm || sound.kit => {
                    [cc::MODULATION, cc::CUTOFF, cc::RESONANCE, cc::BREATH][n - 5]
                }
                n if self.options.macros => 16 + (n - 5) as u8,
                _ => {
                    lost_macros += usize::from(!moves.is_empty());
                    continue;
                }
            };
            let mut value = |v: f32| -> i16 {
                let v = if v.is_nan() { rest } else { v };
                match i {
                    0 => {
                        let gain = v * sound.volume;
                        loud += usize::from(gain > 1.004);
                        round(gain.max(0.0).sqrt()) as i16
                    }
                    1 => 64 + (v * 63.0).round() as i16,
                    4 => {
                        let whole = v / desk.bend_range.max(1) as f32 * 8192.0;
                        whole.round().clamp(-8192.0, 8191.0) as i16
                    }
                    // Around the middle, as the import takes them.
                    6 | 7 if sound.gm || sound.kit => {
                        let v = v - 0.5;
                        let scale = if v >= 0.0 { 126.0 } else { 128.0 };
                        (64.0 + v * scale).round().clamp(0.0, 127.0) as i16
                    }
                    _ => round(v) as i16,
                }
            };
            let mut out: Vec<(u64, i16)> = Vec::new();
            // Everything a file may have set otherwise is said once at the start; the rest
            // only if it is ever other than a channel at rest.
            let at_rest = match i {
                4 | 5 | 8 => 0,
                6 | 7 if sound.gm || sound.kit => 64,
                _ => -1,
            };
            let first = moves.first().filter(|m| m.0 == 0);
            let mut last = value(first.map_or(f32::NAN, |m| m.1));
            if last != at_rest {
                out.push((0, last));
            }
            for (tick, v) in moves.iter().skip(usize::from(first.is_some())) {
                let v = value(*v);
                if v != last {
                    out.push((*tick, v));
                    last = v;
                }
            }
            desk.moves.push((controller, out));
        }
        for (what, count) in [
            ("volumes over what a file can say", loud),
            ("automation of macros", lost_macros),
        ] {
            if count == 0 {
                continue;
            }
            match report.lost.iter_mut().find(|l| l.what == what) {
                Some(l) => l.count += count,
                None => report.lost.push(Lost {
                    what: what.to_owned(),
                    count,
                    at: None,
                }),
            }
        }
        desk
    }
}

/// The controllers of a part, each with its values: `(tick, value)`.
#[derive(Clone, Debug, Default, PartialEq)]
struct Desk {
    moves: Vec<(u8, Vec<(u64, i16)>)>,
    /// Semitones, 0 without bends.
    bend_range: u8,
}

impl Desk {
    /// Stands for the wheel among the controllers' numbers.
    const BEND: u8 = 255;
}

/// The channel of a part, and whether its controllers are that channel's.
#[derive(Clone, Copy, Debug)]
struct Place {
    channel: u8,
    leads: bool,
}

/// Gives each part a channel: kits the tenth, the others one of their own while there are
/// any, then that of a part with the same program, then the last.
fn channels(
    slots: &[(usize, u8)],
    desks: &[Desk],
    sounds: &HashMap<u8, Option<Sound>>,
    report: &mut ExportReport,
) -> Vec<Place> {
    let sound = |slot: u8| sounds.get(&slot).and_then(Option::as_ref);
    let mut free = (0..16u8).filter(|c| *c != DRUM_CHANNEL);
    let mut out: Vec<Place> = Vec::with_capacity(slots.len());
    for (i, (_, slot)) in slots.iter().enumerate() {
        let Some(s) = sound(*slot) else {
            out.push(Place {
                channel: 15,
                leads: false,
            });
            continue;
        };
        let own = if s.kit { None } else { free.next() };
        let same = |j: &usize| {
            sound(slots[*j].1).is_some_and(|o| {
                (o.kit, o.program, o.bank) == (s.kit, s.program, s.bank) && out[*j].leads
            })
        };
        let place = match own {
            Some(channel) => Place {
                channel,
                leads: true,
            },
            None if s.kit => Place {
                channel: DRUM_CHANNEL,
                leads: !out.iter().any(|p| p.channel == DRUM_CHANNEL),
            },
            None => Place {
                channel: (0..i).find(same).map_or(15, |j| out[j].channel),
                leads: false,
            },
        };
        // Sharing a channel with one that says the same takes nothing away.
        let leader = (0..i).find(|j| out[*j].channel == place.channel && out[*j].leads);
        let alike = leader.is_some_and(|j| {
            let o = sound(slots[j].1);
            o.is_some_and(|o| (o.program, o.bank) == (s.program, s.bank)) && desks[j] == desks[i]
        });
        if !place.leads && !alike {
            report.shared.push(Shared {
                instrument: *slot,
                name: s.name.clone(),
                channel: place.channel + 1,
            });
        }
        out.push(place);
    }
    out
}

/// Ends a note where its key is struck again.
fn one_of_each_key(notes: &mut [Written]) {
    notes.sort_by_key(|n| (n.on, n.key));
    let mut next = [u64::MAX; 128];
    for n in notes.iter_mut().rev() {
        let next = &mut next[n.key as usize & 127];
        if *next > n.on {
            n.off = n.off.min(*next);
        }
        n.off = n.off.max(n.on + 1);
        *next = n.on;
    }
}

/// `(numerator, the denominator's power of two, clocks of a click)`.
fn signature(meter: Meter, quarter: u64) -> Option<(u8, u8, u8)> {
    let bar = meter.rows_per_bar as u64;
    let beat = meter.rows_per_beat.max(1) as u64;
    let clicks = (24 * beat / quarter).clamp(1, 255) as u8;
    // Beats of one and a half quarters are three eighths each.
    let compound = beat.is_multiple_of(3) && bar.is_multiple_of(beat);
    let compound = compound && (0..6).any(|p| beat * (1 << p) == 6 * quarter);
    let part = if compound { beat / 3 } else { beat };
    // The note a beat is, or the longest that fits into the bar.
    (0..=6u8)
        .find(|p| part << p == 4 * quarter && bar.is_multiple_of(part))
        .or_else(|| {
            (2..=6u8)
                .find(|p| (bar << p).is_multiple_of(4 * quarter) && (bar << p) / (4 * quarter) > 0)
        })
        .and_then(|p| Some((u8::try_from((bar << p) / (4 * quarter)).ok()?, p, clicks)))
}

fn track_of(mut events: Vec<(u64, EventKind)>, end: u64) -> Track {
    events.sort_by_key(|e| e.0);
    let last = events.last().map_or(0, |e| e.0);
    Track {
        events: events
            .into_iter()
            .map(|(tick, kind)| TrackEvent { tick, kind })
            .collect(),
        end: end.max(last),
    }
}

fn write_part(
    name: &str,
    sound: &Sound,
    desk: &Desk,
    place: Place,
    notes: &[Written],
    programs: &[u64],
    end: u64,
) -> Track {
    let channel = place.channel;
    let control = |controller: u8, value: u8| -> EventKind {
        Message::ControlChange {
            channel,
            controller,
            value,
        }
        .into()
    };
    // What comes first on a tick: the ends, then what sets, then the starts.
    let mut events: Vec<((u64, u8), EventKind)> = Vec::new();
    events.push(((0, 0), Meta::text(TextKind::TrackName, name).into()));
    let program = |events: &mut Vec<((u64, u8), EventKind)>, tick: u64| {
        if !sound.kit {
            events.push(((tick, 2), control(cc::BANK_MSB, sound.bank.0)));
            events.push(((tick, 2), control(cc::BANK_LSB, sound.bank.1)));
        }
        let change = Message::ProgramChange {
            channel,
            program: sound.program,
        };
        events.push(((tick, 2), change.into()));
    };
    program(&mut events, 0);
    for tick in programs.iter().filter(|t| **t > 0) {
        program(&mut events, *tick);
    }
    if place.leads {
        if desk.bend_range > 0 {
            for (controller, value) in [
                (cc::RPN_MSB, 0),
                (cc::RPN_LSB, 0),
                (cc::DATA_MSB, desk.bend_range),
                (cc::DATA_LSB, 0),
                (cc::RPN_MSB, 127),
                (cc::RPN_LSB, 127),
            ] {
                events.push(((0, 2), control(controller, value)));
            }
        }
        for (controller, moves) in &desk.moves {
            for (tick, value) in moves {
                let event = if *controller == Desk::BEND {
                    Message::PitchBend {
                        channel,
                        value: *value,
                    }
                    .into()
                } else {
                    control(*controller, *value as u8)
                };
                events.push(((*tick, 2), event));
            }
        }
    }
    for n in notes {
        let on = Message::NoteOn {
            channel,
            key: n.key,
            velocity: n.vel,
        };
        let off = Message::NoteOff {
            channel,
            key: n.key,
            velocity: cubed_midi::message::DEFAULT_RELEASE,
        };
        events.push(((n.on, 3), on.into()));
        events.push(((n.off, 1), off.into()));
    }
    events.sort_by_key(|e| e.0);
    track_of(
        events
            .into_iter()
            .map(|((tick, _), kind)| (tick, kind))
            .collect(),
        end,
    )
}

impl ExportReport {
    /// `{tracks, notes, seconds, guessed = {{instrument, name, program}}, shared =
    /// {{instrument, name, channel}}, lost}`.
    pub fn to_json(&self) -> Value {
        json!({
            "tracks": self.tracks,
            "notes": self.notes,
            "seconds": self.seconds,
            "guessed": self.guessed.iter().map(|g| json!({
                "instrument": g.instrument, "name": g.name, "program": g.program,
            })).collect::<Vec<_>>(),
            "shared": self.shared.iter().map(|s| json!({
                "instrument": s.instrument, "name": s.name, "channel": s.channel,
            })).collect::<Vec<_>>(),
            "lost": self.lost.iter().map(Lost::to_json).collect::<Vec<_>>(),
        })
    }
}
