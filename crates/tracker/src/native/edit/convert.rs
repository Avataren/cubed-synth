//! Cells to clip notes and lanes, and clip notes to cells.
//!
//! **To notes** the track is played: the real sequencer runs over the pattern's one track and
//! what it tells the voice is written down, so that a note starts, ends and swells in the
//! clip as it was heard, with the format's odd rules (a macro alone on a row strikes the last
//! note again) and all. The song's own effects (`B D E0 E6 EE F G H`) stay in the cells. What
//! a clip cannot say is counted in the report.
//!
//! **To cells** a start goes to the row it is on, with `EDx` where it is a whole tick late
//! and an effect column is free, else to the nearest row. Of how a note is played on a string a
//! cell can say that it is hammered or slid to from the note before it (`3xx`) and that it is
//! shaken (`4xy`, in every row); the rest is counted in the report.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};

use super::doc::has_content;
use super::fields;
use super::history::Change;
use super::notes::{edited, NotesEdit};
use super::view::{note_text, CellUpdate, NOTE_MIDI0, NOTE_OFF};
use super::{Changes, NativeDoc};
use crate::edit::json::{opt_str, Res};
use crate::native::clip::{
    note_order, Counters, Note, MAX_CLIP_NOTES, MAX_LANES, MAX_LANE_POINTS, MAX_SONG_POINTS,
};
use crate::native::tab::{
    Damp, Harmonic, Mark, Play, Reach, Shake, SlideIn, SlideOut, Strike, Stroke,
};
use crate::native::{
    Lane, Lanes, MacroGlide, NativeCommand, NativeCtx, NativeEntry, NativeNote, NativeObserver,
    NativeOptions, NativePattern, NativePlayer, NativeProgram, NativeSong, NativeTrack, NoteClip,
    ParsedEffect, Point, RampKind, RowInfo, Target, VolumeEnd, TICKS_PER_ROW,
};
use crate::profile::{Effect, EffectType, ExtSub};

const TPR: f64 = TICKS_PER_ROW as f64;

/// Something a conversion cannot say in the other form.
#[derive(Clone, Debug, PartialEq)]
pub struct Lost {
    /// What it is, in a word or two (`arpeggio`, `chord note`).
    pub what: String,
    pub count: usize,
    /// Where it is first.
    pub pattern: usize,
    pub row: usize,
}

/// What [`NativeDoc::convert_track`] did, or would do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConvertReport {
    pub to_cells: bool,
    /// The patterns that had something to convert.
    pub patterns: usize,
    pub notes: usize,
    /// Lanes made of volume and macro cells.
    pub lanes: usize,
    /// The instruments of the clips made, or of the cells.
    pub instruments: Vec<u8>,
    pub lost: Vec<Lost>,
    /// To cells: the notes whose start moved, and the farthest one moved, in ticks.
    pub moved: usize,
    pub max_move: u32,
    /// To cells: notes that found no place.
    pub dropped: usize,
    /// To cells: how many more empty tracks to the right would have held them all.
    pub tracks_needed: usize,
    /// To cells: notes ended within their row by `ECx`.
    pub cut: usize,
}

impl ConvertReport {
    fn lose(&mut self, what: &str, count: usize, pattern: usize, row: usize) {
        if count == 0 {
            return;
        }
        match self.lost.iter_mut().find(|l| l.what == what) {
            Some(l) => l.count += count,
            None => self.lost.push(Lost {
                what: what.to_owned(),
                count,
                pattern,
                row,
            }),
        }
    }

    pub fn to_json(&self) -> Value {
        let lost: Vec<Value> = self
            .lost
            .iter()
            .map(|l| json!({"what": l.what, "count": l.count, "pattern": l.pattern, "row": l.row}))
            .collect();
        let mut v = json!({
            "to": if self.to_cells { "cells" } else { "notes" },
            "patterns": self.patterns,
            "notes": self.notes,
            "instruments": self.instruments,
            "lost": lost,
        });
        if self.to_cells {
            v["moved"] = json!(self.moved);
            v["max_move"] = json!(self.max_move);
            v["dropped"] = json!(self.dropped);
            v["tracks_needed"] = json!(self.tracks_needed);
            v["cut"] = json!(self.cut);
        } else {
            v["lanes"] = json!(self.lanes);
        }
        v
    }
}

/// What to do with notes that sound together when a track of cells holds one at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Chords {
    /// The empty tracks to the right take them.
    #[default]
    Tracks,
    /// The highest stays.
    Top,
}

// -------------------------------------------------------------------- how a note is played

/// What of a note's [`Play`] no cell says, as the report calls it. (`reach` and `vibrato` are
/// tried first: see `notes_as_cells`.)
fn unsaid(play: &Play) -> Vec<&'static str> {
    let slides = play.slide_in != SlideIn::None || play.slide_out != SlideOut::None;
    let drawn = play.mark != Mark::None || play.stroke != Stroke::None || play.grace;
    let mut out = Vec::new();
    for (is, what) in [
        (play.string != 0, "string number"),
        (!play.bend.is_none(), "bend"),
        (slides, "slide"),
        (play.damp == Damp::Palm, "palm mute"),
        (play.damp == Damp::Dead, "dead note"),
        (play.harmonic != Harmonic::None, "harmonic"),
        (play.strike == Strike::Tap, "tap"),
        (play.strike == Strike::Slap, "slap"),
        (play.strike == Strike::Pop, "pop"),
        (play.ring, "let ring"),
        (play.late > 0, "strum"),
        (play.tremolo > 0, "tremolo"),
        (play.trill != 0, "trill"),
        (drawn, "written mark"),
    ] {
        if is {
            out.push(what);
        }
    }
    out
}

/// The parameter of `4xy` that shakes a note as a finger does, about 5.5 times a second (the
/// wave has 64 steps, and goes `x` of them each tick), by sixteenths of a semitone.
fn shake(kind: Shake, bpm: f64) -> u32 {
    let ticks = (bpm * 0.4).max(1.0);
    let speed = (64.0 * 5.5 / ticks).round().clamp(1.0, 15.0) as u32;
    speed * 16 + if kind == Shake::Wide { 6 } else { 2 }
}

// -------------------------------------------------------------------- the song's own effects

/// Whether an effect belongs to the song, not to the track's notes.
fn is_songs(e: &Effect) -> bool {
    use EffectType::*;
    match e.kind {
        PosJump | PatBreak | SetGlobalVol | GlobalVolSlide | PatDelay => true,
        ExtEffect => matches!(
            e.sub,
            Some(ExtSub::FilterToggle | ExtSub::PatLoop | ExtSub::PatDelay)
        ),
        _ => false,
    }
}

/// What an effect is called when it is lost; `None` for one whose doing the notes or the lanes
/// have, or that does nothing by itself.
fn loss_of(e: &Effect) -> Option<&'static str> {
    use EffectType::*;
    Some(match e.kind {
        Arpeggio => "arpeggio",
        PortaUp | PortaDown | FinePortaUp | FinePortaDown | ExtraFinePorta => "pitch slide",
        TonePorta | TonePortaVol => "tone portamento",
        Vibrato | VibratoVol | FineVibrato => "vibrato",
        Tremolo => "tremolo",
        Tremor => "tremor",
        SampleOffset => "sample offset",
        PanSlide => "pan slide",
        SetEnvelopePos => "envelope position",
        ExtEffect => match e.sub {
            Some(ExtSub::FinePortaUp | ExtSub::FinePortaDown) => "pitch slide",
            Some(ExtSub::SetFinetune) => "fine tune",
            _ => return None,
        },
        _ => return None,
    })
}

/// The effect a cell plays: column 1's, else column 2's.
fn effect_of(columns: &[Option<ParsedEffect>; 2]) -> Option<Effect> {
    columns.iter().find_map(|c| match c {
        Some(ParsedEffect::Effect(e)) => Some(*e),
        _ => None,
    })
}

/// What stays of a cell when its notes go into a clip: the song's effects.
fn songs_part(e: &NativeEntry) -> Option<NativeEntry> {
    let columns = e.cell().columns;
    // An effect in column 2 behind one in column 1 is not played, and must not start to.
    let first_plays = matches!(columns[0], Some(ParsedEffect::Effect(_)));
    let stays = |i: usize| match &columns[i] {
        Some(ParsedEffect::Speed(_) | ParsedEffect::Tempo(_)) => true,
        Some(ParsedEffect::Effect(e)) => is_songs(e) && !(i == 1 && first_plays),
        _ => false,
    };
    let mut left = e.clone();
    left.note = None;
    left.instrument = None;
    left.volume = None;
    if !stays(0) {
        left.macro_ = None;
        left.extras.remove("effectCommand");
        left.extras.remove("effectParam");
    }
    if !stays(1) {
        left.macro2 = None;
    }
    has_content(&left).then_some(left)
}

/// Whether a track's cells hold nothing but what is the song's (or nothing).
pub(super) fn empty_of_cells(track: &NativeTrack) -> bool {
    !track.entries.iter().any(plays_track) && track.interpolations.iter().flatten().next().is_none()
}

/// Whether a cell says something to the track.
fn plays_track(e: &NativeEntry) -> bool {
    let cell = e.cell();
    let own = |c: &Option<ParsedEffect>| match c {
        Some(ParsedEffect::Macro { .. }) => true,
        Some(ParsedEffect::Effect(e)) => !is_songs(e),
        _ => false,
    };
    cell.note != NativeNote::None
        || cell.instrument.is_some()
        || cell.volume.is_some()
        || cell.columns.iter().any(own)
}

// -------------------------------------------------------------------- curves

/// Points as a value is set and slid.
#[derive(Default)]
struct Line {
    points: Vec<Point>,
}

/// Points of one value closer than this are one value.
const SAME: f32 = 1e-4;

impl Line {
    /// The value at a tick (`rest` before the first point).
    fn at(&self, tick: u16, rest: f32) -> f32 {
        if self.points.first().is_none_or(|p| p.tick > tick) {
            return rest;
        }
        let lane = Lane {
            points: self.points.clone(),
            ..Lane::new(Target::Volume)
        };
        lane.value_at(tick as f64, |v| v, |v| v).unwrap_or(rest)
    }

    /// Whether the value is `value` at `tick` and stays there: nothing to add.
    fn rests(&self, tick: u16, value: f32, rest: f32) -> bool {
        self.points.last().is_none_or(|p| p.tick <= tick)
            && (self.points.last().map_or(rest, |p| p.value) - value).abs() < SAME
    }

    fn put(&mut self, tick: u16, value: f32, hold: bool, curve: f32) {
        self.points.push(Point {
            tick,
            hold,
            curve,
            value,
            id: 0,
        });
    }

    /// The value is `value` from `tick` on.
    fn set(&mut self, tick: u16, value: f32, rest: f32) {
        if self.rests(tick, value, rest) {
            return;
        }
        // (What was still on its way at `tick` runs up to it and ends.)
        self.points.retain(|p| p.tick < tick);
        self.put(tick, value, true, 0.0);
    }

    /// The value goes from what it is at `from` to `value` at `to`.
    fn slide(&mut self, (from, to): (u16, u16), value: f32, curve: f32, rest: f32) {
        if to <= from {
            return self.set(from, value, rest);
        }
        if self.rests(from, value, rest) {
            return;
        }
        let now = match self.points.last() {
            Some(p) if p.tick <= from => p.value,
            _ => self.at(from, rest),
        };
        self.points.retain(|p| p.tick < from);
        self.put(from, now, false, curve);
        self.put(to, value, true, 0.0);
    }

    /// Takes out the points in the middle of a straight line.
    fn straighten(&mut self) {
        let mut out: Vec<Point> = Vec::with_capacity(self.points.len());
        for (i, p) in self.points.iter().enumerate() {
            let between = out
                .last()
                .zip(self.points.get(i + 1))
                .is_some_and(|(a, b)| {
                    let u = (p.tick - a.tick) as f32 / (b.tick - a.tick).max(1) as f32;
                    let line = a.value + (b.value - a.value) * u;
                    !a.hold
                        && !p.hold
                        && a.curve == 0.0
                        && p.curve == 0.0
                        && (line - p.value).abs() < 0.004
                });
            if !between {
                out.push(*p);
            }
        }
        self.points = out;
    }

    /// The lane, if the value ever leaves `rest`.
    fn lane(mut self, target: Target, rest: f32) -> Option<Lane> {
        if self.points.iter().all(|p| (p.value - rest).abs() < SAME) {
            return None;
        }
        self.straighten();
        if self.points[0].tick > 0 {
            // Before its first point a lane has the first point's value.
            self.points.insert(
                0,
                Point {
                    hold: true,
                    value: rest,
                    ..Point::default()
                },
            );
        }
        Some(Lane {
            points: self.points,
            ..Lane::new(target)
        })
    }
}

/// The curve of a lane that runs from `a` to `b` as the format's exponential ramp does.
fn exponential(a: f32, b: f32) -> f32 {
    if a <= 0.0 || b <= 0.0 {
        return if b > a { 1.0 } else { -1.0 };
    }
    ((b / a).ln() / 6.0).clamp(-1.0, 1.0)
}

// -------------------------------------------------------------------- cells to notes

/// What the sequencer said while it played the track.
#[derive(Default)]
struct Listener {
    /// Of the pattern's rows, in order: when each started and how long it is.
    rows: Vec<(f64, f64)>,
    commands: Vec<(NativeCtx, NativeCommand)>,
}

/// The order the pattern itself is at in the little song made for it.
const HERE: usize = 1;

impl NativeObserver for Listener {
    fn row(&mut self, info: &RowInfo) {
        if info.order == HERE {
            self.rows.push((info.time, info.sec_per_row));
        }
    }

    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        if ctx.order == HERE && ctx.track == 0 {
            self.commands.push((*ctx, *command));
        }
    }
}

impl Listener {
    /// The tick a time falls on.
    fn tick(&self, time: f64) -> u32 {
        // (A ramp's end lies a hundredth of a millisecond before its row.)
        let row = self
            .rows
            .partition_point(|(start, _)| *start <= time + 1e-9)
            .saturating_sub(1);
        self.rows.get(row).map_or(0, |(start, length)| {
            ((row as f64 + (time - start) / length) * TPR)
                .round()
                .max(0.0) as u32
        })
    }
}

/// A track of cells as notes and lanes.
#[derive(Debug, Default)]
pub(super) struct Heard {
    /// The instrument most of the notes play; without a note, the one the track holds.
    pub instrument: Option<u8>,
    /// The notes of that instrument, without ids.
    pub notes: Vec<Note>,
    /// `volume` and macros, without ids.
    pub lanes: Vec<Lane>,
    pub report: ConvertReport,
}

/// What a pattern is entered with.
#[derive(Clone, Copy, Debug)]
struct Entering {
    /// What the track plays a note without an instrument with.
    instrument: Option<u8>,
    /// The volume (0-255) of a note that names neither an instrument nor a volume.
    volume: u8,
    /// Ticks a row.
    speed: u32,
}

impl Entering {
    /// What holds after a pattern.
    fn after(&mut self, hands: &Hands, channel: usize) {
        self.speed = hands.speed.map_or(self.speed, u32::from);
        if let Some((instrument, volume)) = hands.tracks.get(channel) {
            self.instrument = instrument.or(self.instrument);
            self.volume = volume.unwrap_or(self.volume);
        }
    }
}

/// Plays the cells of `track` (`rows` rows long, with the speeds the other tracks set on
/// them) and writes down what is heard. `only`: the notes of this instrument, else of the
/// one most of them play. `any`: of every instrument.
fn hear(
    track: &NativeTrack,
    pattern: usize,
    speeds: &[Option<u8>],
    entering: Entering,
    only: Option<u8>,
    any: bool,
    rest: impl Fn(Option<u8>) -> [f32; 4],
) -> Heard {
    let rows = speeds.len() as u32;
    let ticks = rows * TICKS_PER_ROW;
    let mut heard = Heard::default();

    // The little song: a row that hands the track its instrument, then the track beside one
    // that sets the speeds. Jumps, loops and delays are taken out of it (a harmless effect in
    // their place keeps the rules that ask whether a row has one).
    let mut own = NativeTrack::new(0);
    own.interpolations = track.interpolations.clone();
    let winners = by_row(track, rows);
    for (&row, e) in &winners {
        let mut e = (*e).clone();
        let columns = e.cell().columns;
        if effect_of(&columns).is_some_and(|x| is_songs(&x)) {
            let flow = |c: &Option<ParsedEffect>| matches!(c, Some(ParsedEffect::Effect(_)));
            let quiet = || Some("G40".to_owned());
            if flow(&columns[0]) {
                e.macro_ = quiet();
                e.extras.remove("effectCommand");
                e.extras.remove("effectParam");
            } else {
                e.macro2 = quiet();
            }
        }
        e.row = Some(row.into());
        own.entries.push(e);
    }
    let mut pace = NativeTrack::new(1);
    for (row, speed) in speeds.iter().enumerate() {
        if let Some(speed) = speed {
            let mut e = NativeEntry::new(row as u32);
            e.macro_ = Some(format!("F{speed:02X}"));
            pace.entries.push(e);
        }
    }
    let mut lead = NativeTrack::new(0);
    if let Some(n) = entering.instrument {
        let mut e = NativeEntry::new(0);
        e.instrument = Some(format!("{n:02}"));
        e.volume = Some(format!("{:02X}", entering.volume));
        lead.entries.push(e);
    }
    let plain = |id: &str, rows: u32, tracks: Vec<NativeTrack>| {
        let mut p = NativePattern::new(id, id, rows, 0);
        p.tracks = tracks;
        Arc::new(p)
    };
    let mut song = NativeSong::empty();
    song.initial_speed = entering.speed.clamp(1, 31);
    song.patterns = vec![
        plain("lead", 1, vec![lead]),
        plain("here", rows, vec![own, pace]),
    ];
    song.sequence = vec!["lead".into(), "here".into()];
    let Ok(program) = NativeProgram::build(&song) else {
        return heard;
    };
    let steps: Vec<_> = (0..rows as usize)
        .map(|r| program.step(HERE, r, 0).copied())
        .collect();
    let options = NativeOptions {
        looped: false,
        daw_pitch: false,
    };
    let mut player = NativePlayer::new(program, 48_000.0, options);
    let mut said = Listener::default();
    player.play(0);
    player.advance_to(u64::MAX, &mut said);

    // Which instrument: the one most notes play, the first of those that play as many.
    let mut played: Vec<(u8, usize)> = Vec::new();
    for (ctx, command) in &said.commands {
        if matches!(
            command,
            NativeCommand::NoteOn { .. } | NativeCommand::Retrigger { .. }
        ) && (1..=130).contains(&ctx.instrument)
        {
            match played.iter_mut().find(|(n, _)| *n == ctx.instrument) {
                Some((_, count)) => *count += 1,
                None => played.push((ctx.instrument, 1)),
            }
        }
    }
    let most = played.iter().map(|(_, c)| *c).max();
    let chosen = only
        .or_else(|| {
            played
                .iter()
                .find(|(_, c)| Some(*c) == most)
                .map(|(n, _)| *n)
        })
        .or(entering.instrument.filter(|n| (1..=130).contains(n)));
    heard.instrument = chosen;
    let ours = |n: u8| any || Some(n) == chosen;
    let rest_macros = rest(chosen);

    let report = &mut heard.report;
    let mut volume = Line::default();
    let mut macros: [Line; 4] = Default::default();
    // The note that sounds.
    let mut open: Option<Note> = None;
    let notes = &mut heard.notes;
    let close = |open: &mut Option<Note>, tick: u32, notes: &mut Vec<Note>| {
        if let Some(mut n) = open.take() {
            let len = tick.saturating_sub(n.tick as u32);
            if len > 0 {
                n.len = len as u16;
                notes.push(n);
            }
        }
    };
    let mut commands = said.commands.iter().peekable();
    for (row, step) in steps.iter().enumerate() {
        let mut started = false;
        let effect = step.as_ref().and_then(|s| s.effect);
        while let Some((ctx, command)) = commands.next_if(|(ctx, _)| ctx.row == row) {
            let tick = said.tick(ctx.time).min(ticks - 1);
            let at = tick as u16;
            match *command {
                NativeCommand::NoteOn { midi, velocity, .. }
                | NativeCommand::Retrigger { midi, velocity, .. } => {
                    close(&mut open, tick, notes);
                    started = true;
                    if !ours(ctx.instrument) {
                        report.lose("other instrument", 1, pattern, row);
                        continue;
                    }
                    if !(0.0..=127.0).contains(&midi) {
                        report.lose("note above the keys", 1, pattern, row);
                        continue;
                    }
                    open = Some(Note {
                        tick: at,
                        len: 1,
                        pitch: midi as u8,
                        // Struck silent and swelling later: the lane begins at 0.
                        vel: if velocity == 0 {
                            127
                        } else {
                            velocity.min(127)
                        },
                        mute: false,
                        id: 0,
                        play: crate::native::tab::Play::default(),
                    });
                    volume.set(at, if velocity == 0 { 0.0 } else { 1.0 }, 1.0);
                }
                NativeCommand::NoteOff { .. } => close(&mut open, tick, notes),
                NativeCommand::Volume { volume: v, end } => {
                    let Some(n) = &open else { continue };
                    let cuts = effect.is_some_and(|e| {
                        e.kind == EffectType::NoteCut || e.sub == Some(ExtSub::NoteCut)
                    });
                    if cuts && v == 0.0 {
                        close(&mut open, tick, notes);
                        continue;
                    }
                    if effect
                        .and_then(|e| loss_of(&e))
                        .is_some_and(|what| matches!(what, "tremolo" | "tremor"))
                    {
                        continue;
                    }
                    // Of the note's own level, which has the velocity in it already.
                    let of = (v * 127.0 / n.vel as f64) as f32;
                    // (A volume says a velocity in 255 steps, a note in 127.)
                    let of = if (of - 1.0).abs() < 0.006 { 1.0 } else { of };
                    let to = of.clamp(0.0, 2.0);
                    match end {
                        VolumeEnd::Step => volume.set(at, to, 1.0),
                        VolumeEnd::FromPrevious if at == 0 => volume.set(at, to, 1.0),
                        VolumeEnd::FromPrevious => {
                            // From the tick before: the format's own steps are that short.
                            let step = (ctx.tick_seconds / said.rows[row].1 * TPR) as u16;
                            volume.slide((at.saturating_sub(step.max(1)), at), to, 0.0, 1.0);
                        }
                        VolumeEnd::Linear { until } => {
                            let until = said.tick(until).min(ticks - 1) as u16;
                            volume.slide((at, until), to, 0.0, 1.0);
                        }
                    }
                }
                // The synth has no place of its own: a pan is its first macro.
                NativeCommand::Pan { pan } => {
                    let v = ((pan + 1.0) / 2.0).clamp(0.0, 1.0) as f32;
                    if ours(ctx.instrument) {
                        macros[0].set(at, v, rest_macros[0]);
                    }
                }
                NativeCommand::Macro { index, value, ramp } => {
                    let i = index as usize & 3;
                    if !ours(ctx.instrument) {
                        report.lose("macro of another instrument", 1, pattern, row);
                        continue;
                    }
                    let value = value.clamp(0.0, 1.0) as f32;
                    macros[i].set(at, value, rest_macros[i]);
                    if let Some(MacroGlide {
                        target,
                        until,
                        kind,
                    }) = ramp
                    {
                        let target = target.clamp(0.0, 1.0) as f32;
                        let curve = match kind {
                            RampKind::Linear => 0.0,
                            RampKind::Exponential => exponential(value, target),
                        };
                        let until = said.tick(until).min(ticks - 1) as u16;
                        macros[i].slide((at, until), target, curve, rest_macros[i]);
                    }
                }
                NativeCommand::Pitch { .. } | NativeCommand::EnvelopePosition { .. } => {}
            }
        }
        let Some(step) = step else { continue };
        if let Some(what) = effect.and_then(|e| loss_of(&e)) {
            report.lose(what, 1, pattern, row);
        }
        let Some(midi) = step.midi.filter(|_| !step.note_off && !started) else {
            continue;
        };
        let glides = matches!(
            effect.map(|e| e.kind),
            Some(EffectType::TonePorta | EffectType::TonePortaVol)
        );
        let own_note = winners
            .get(&(row as u32))
            .is_some_and(|e| matches!(e.cell().note, NativeNote::On(_)));
        if !own_note {
            continue;
        }
        if glides {
            // A note that was slid to is struck: a clip has no slide, and the tune stays.
            let tick = row as u32 * TICKS_PER_ROW;
            let Some(was) = open else { continue };
            close(&mut open, tick, notes);
            if (0..=127).contains(&midi) {
                open = Some(Note {
                    tick: tick as u16,
                    pitch: midi as u8,
                    vel: step.velocity.map_or(was.vel, |v| {
                        ((v as f64 * 127.0 / 255.0).round() as u8).max(1)
                    }),
                    ..was
                });
            }
        } else if step.instrument.or(entering.instrument).is_none() {
            report.lose("note without an instrument", 1, pattern, row);
        }
    }
    close(&mut open, ticks, notes);
    heard.notes.sort_unstable_by(note_order);
    for (i, line) in macros.into_iter().enumerate() {
        let lane = line.lane(Target::Macro(i as u8), rest_macros[i]);
        heard.lanes.extend(lane);
    }
    heard.lanes.extend(volume.lane(Target::Volume, 1.0));
    for lane in &mut heard.lanes {
        // (A slide or a retrigger on every tick of a long pattern of a high speed.)
        if lane.points.len() > MAX_LANE_POINTS {
            let more = lane.points.len() - MAX_LANE_POINTS;
            heard.report.lose("point", more, pattern, 0);
            lane.points.truncate(MAX_LANE_POINTS);
        }
    }
    heard.lanes.sort_by(|a, b| a.target.cmp(&b.target));
    heard.report.notes = heard.notes.len();
    heard.report.lanes = heard.lanes.len();
    heard
}

/// What a pattern hands to the ones after it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Hands {
    speed: Option<u8>,
    /// By track, the instrument it holds and its volume (0-255; what slides do to it is not
    /// known here).
    tracks: Vec<(Option<u8>, Option<u8>)>,
}

/// The cells of a track by row: the last entry of a row, inside the pattern.
fn by_row(track: &NativeTrack, rows: u32) -> BTreeMap<u32, &NativeEntry> {
    let mut cells = BTreeMap::new();
    for e in &track.entries {
        if let Some(row) = e.row_index().filter(|r| *r < rows) {
            cells.insert(row, e);
        }
    }
    cells
}

fn hands_of(p: &NativePattern) -> Hands {
    let mut speed: Option<(u32, usize, u8)> = None;
    let tracks = p
        .tracks
        .iter()
        .enumerate()
        .map(|(t, track)| {
            let (mut instrument, mut volume) = (None, None);
            for (row, e) in by_row(track, p.rows) {
                if let Some(s) = speed_of(e) {
                    if speed.is_none_or(|(r, at, _)| (r, at) <= (row, t)) {
                        speed = Some((row, t, s));
                    }
                }
                let cell = e.cell();
                let named = cell.instrument.and_then(|n| u8::try_from(n).ok());
                // (A row with an instrument alone is no step, and the track does not take it.)
                let step = cell.note != NativeNote::None
                    || cell.volume.is_some()
                    || cell.columns.iter().any(Option::is_some);
                instrument = named.filter(|n| *n > 0 && step).or(instrument);
                let note = matches!(cell.note, NativeNote::On(_));
                volume = match effect_of(&cell.columns) {
                    Some(x) if x.kind == EffectType::SetVolume => {
                        Some((x.param().min(64) as u32 * 255 / 64) as u8)
                    }
                    _ => cell.volume,
                }
                .or((note && cell.instrument.is_some()).then_some(255))
                .or(volume);
            }
            (instrument, volume)
        })
        .collect();
    Hands {
        speed: speed.map(|(_, _, s)| s),
        tracks,
    }
}

/// The speed a cell sets (`F00` is 1), if it does.
fn speed_of(e: &NativeEntry) -> Option<u8> {
    let speaks = |c: &Option<String>| {
        c.as_deref()
            .is_some_and(|s| s.trim().starts_with(['F', 'f']))
    };
    if !speaks(&e.macro_) && !speaks(&e.macro2) && e.extras.is_empty() {
        return None;
    }
    e.cell().columns.iter().find_map(|c| match c {
        Some(ParsedEffect::Speed(s)) => Some((*s).max(1)),
        _ => None,
    })
}

impl NativeDoc {
    /// What a pattern hands on, read once for each state it has been in.
    fn hands(&self, pattern: usize) -> Arc<Hands> {
        let rev = self.pattern_revs[pattern];
        let mut held = self.hands.borrow_mut();
        if let Some(h) = held.get(&rev) {
            return h.clone();
        }
        if held.len() > 2 * self.song.patterns.len() + 64 {
            held.clear();
        }
        let h = Arc::new(hands_of(&self.song.patterns[pattern]));
        held.insert(rev, h.clone());
        h
    }

    /// What a track is entered with where the song starts.
    fn at_the_start(&self) -> Entering {
        Entering {
            instrument: None,
            volume: 255,
            speed: self.song.initial_speed.clamp(1, 31),
        }
    }

    /// What a track is entered with where the song first plays each pattern (one it never
    /// plays: as at the start).
    fn entering(&self, channel: usize) -> Vec<Entering> {
        let mut now = self.at_the_start();
        let mut all = vec![None; self.song.patterns.len()];
        for p in self.orders() {
            all[p].get_or_insert(now);
            now.after(&self.hands(p), channel);
        }
        all.into_iter()
            .map(|e| e.unwrap_or(self.at_the_start()))
            .collect()
    }

    /// After cells or a clip of a track were converted it may hold another instrument or
    /// volume when a later pattern is entered than `before`: the first note there that relied
    /// on them names them.
    fn keep_what_was_held(&mut self, channel: usize, before: &[Entering]) {
        let mut now = self.at_the_start();
        let mut seen = vec![false; before.len()];
        for p in self.orders() {
            let (was, is) = (before[p], now);
            let new = !std::mem::replace(&mut seen[p], true);
            if new && (was.instrument, was.volume) != (is.instrument, is.volume) {
                self.name_what_was_held(p, channel, was);
            }
            now.after(&self.hands(p), channel);
        }
    }

    fn name_what_was_held(&mut self, pattern: usize, channel: usize, was: Entering) {
        let p = &self.song.patterns[pattern];
        let Some(track) = p.tracks.get(channel) else {
            return;
        };
        let first = by_row(track, p.rows).into_iter().find_map(|(row, e)| {
            let cell = e.cell();
            let speaks = matches!(cell.note, NativeNote::On(_))
                || (cell.instrument.is_some() && plays_track(e));
            speaks.then(|| (row, e.clone(), cell))
        });
        let Some((row, mut e, cell)) = first.filter(|(_, _, c)| c.instrument.is_none()) else {
            return;
        };
        let Some(n) = was.instrument else { return };
        e.instrument = Some(format!("{n:02}"));
        // With an instrument a note is as loud as it can be; without one it had this.
        if cell.volume.is_none() && was.volume < 255 {
            e.volume = Some(format!("{:02X}", was.volume));
        }
        self.put_cell(pattern, channel, row, Some(e));
    }

    /// The speed each row of a pattern sets, of all its tracks (the last one's counts).
    fn row_speeds(&self, pattern: usize) -> Vec<Option<u8>> {
        let p = &self.song.patterns[pattern];
        let mut speeds = vec![None; p.rows as usize];
        for track in &p.tracks {
            for (row, e) in by_row(track, p.rows) {
                if let Some(speed) = speed_of(e) {
                    speeds[row as usize] = Some(speed);
                }
            }
        }
        speeds
    }

    /// The four macros as an instrument's patch has them.
    fn macros_at_rest(&self, instrument: Option<u8>) -> [f32; 4] {
        instrument
            .and_then(|n| self.with_patch(n as usize, |doc| doc.macro_values()).ok())
            .unwrap_or_default()
    }

    /// The cells of a track as notes and lanes: what [`convert_track`](Self::convert_track)
    /// writes and what [`track_notes`](Self::track_notes) shows.
    fn heard_cells(
        &self,
        pattern: usize,
        channel: usize,
        entering: Entering,
        only: Option<u8>,
    ) -> Heard {
        let p = &self.song.patterns[pattern];
        match p.tracks.get(channel) {
            Some(track) if !empty_of_cells(track) => hear(
                track,
                pattern,
                &self.row_speeds(pattern),
                entering,
                only,
                false,
                |n| self.macros_at_rest(n),
            ),
            _ => Heard::default(),
        }
    }

    /// The cells of a track as notes, for a look at them.
    pub(super) fn heard_track(&self, pattern: usize, channel: usize) -> Heard {
        self.heard_cells(pattern, channel, self.entering(channel)[pattern], None)
    }

    /// Cells that are not in the song (a pasted block, its rows counting from 0) as notes,
    /// whatever instrument they name, with what stays cells. They are played at the speeds
    /// of the rows from `row` on.
    pub(super) fn heard_block(
        &self,
        pattern: usize,
        row: usize,
        rows: usize,
        entries: Vec<NativeEntry>,
    ) -> (Heard, Vec<NativeEntry>) {
        let mut track = NativeTrack::new(0);
        let stay = entries.iter().filter_map(songs_part).collect();
        track.entries = entries;
        let mut speeds = self.row_speeds(pattern).split_off(row);
        speeds.resize(rows, None);
        let entering = Entering {
            // A row without an instrument plays too: the clip has one.
            instrument: Some(1),
            volume: 255,
            speed: self.speeds(pattern, self.entering(0)[pattern].speed)[row],
        };
        let heard = hear(&track, pattern, &speeds, entering, None, true, |_| [0.0; 4]);
        (heard, stay)
    }

    /// Turns a track's cells into a clip and lanes, or its clip into cells, in one pattern or
    /// in all. With `dry` nothing changes and the report says what would.
    pub fn convert_track(
        &mut self,
        pattern: Option<usize>,
        channel: usize,
        to_cells: bool,
        chords: Chords,
        dry: bool,
    ) -> Res<(ConvertReport, Changes)> {
        let patterns = match pattern {
            Some(p) => p..p + 1,
            None => 0..self.song.patterns.len(),
        };
        self.check_track(patterns.start, channel)?;
        let mut report = ConvertReport {
            to_cells,
            ..ConvertReport::default()
        };
        // What the patterns are entered with now, before one of them changes what it hands on.
        let entering = self.entering(channel);
        if dry {
            let mut counters = self.counters;
            for p in patterns {
                if to_cells {
                    self.cells_plan(p, channel, chords, entering[p], &mut report);
                } else {
                    self.notes_plan(p, channel, entering[p], &mut counters, &mut report)?;
                }
            }
            return Ok((report, Changes::default()));
        }
        let ((), changes) = self.edit(|d| {
            if to_cells {
                for p in patterns {
                    if let Some(plan) = d.cells_plan(p, channel, chords, entering[p], &mut report) {
                        d.write_cells(p, plan)?;
                        d.put_clip(p, channel, None);
                    }
                }
                d.keep_what_was_held(channel, &entering);
                return Ok(());
            }
            let mut plans = Vec::new();
            let mut counters = d.counters;
            for p in patterns {
                let plan = d.notes_plan(p, channel, entering[p], &mut counters, &mut report)?;
                plans.extend(plan.map(|plan| (p, plan)));
            }
            d.counters = counters;
            let points: usize = plans
                .iter()
                .flat_map(|(_, plan)| &plan.lanes)
                .map(|l| l.points.len())
                .sum();
            if points > 0 && d.song.note_and_point_count().1 + points > MAX_SONG_POINTS {
                return Err(format!("a song holds {MAX_SONG_POINTS} points in lanes"));
            }
            for (p, plan) in plans {
                d.write_notes(p, channel, plan);
            }
            d.keep_what_was_held(channel, &entering);
            Ok(())
        })?;
        Ok((report, changes))
    }

    /// What a pattern's cells become: the clip, the lanes and the cells that stay.
    fn notes_plan(
        &self,
        pattern: usize,
        channel: usize,
        entering: Entering,
        counters: &mut Counters,
        report: &mut ConvertReport,
    ) -> Res<Option<NotesPlan>> {
        let Some(track) = self.song.patterns[pattern].tracks.get(channel) else {
            return Ok(None);
        };
        if empty_of_cells(track) {
            return Ok(None);
        }
        let cells = by_row(track, self.song.patterns[pattern].rows)
            .into_iter()
            .map(|(row, e)| (row, songs_part(e)))
            .collect();
        let clip = track.clip.clone();
        let only = clip.as_ref().map(|c| c.instrument);
        let heard = self.heard_cells(pattern, channel, entering, only);
        let ticks = self.pattern_ticks(pattern)?;
        for l in &heard.report.lost {
            report.lose(&l.what, l.count, l.pattern, l.row);
        }
        // Cells that no instrument plays stay what they are.
        let Some(instrument) = heard.instrument else {
            return Ok(None);
        };
        report.patterns += 1;
        // What the clip there has stays as it is: the cells' notes give way to it.
        let mut notes = heard.notes;
        for n in &mut notes {
            n.id = counters.id();
        }
        let had = clip.as_ref().map_or(&[][..], |c| &c.notes);
        let within: Vec<Note> = had
            .iter()
            .filter(|n| (n.tick as u32) < ticks)
            .copied()
            .collect();
        if !within.is_empty() {
            let edit = NotesEdit {
                add: within.clone(),
                ..NotesEdit::default()
            };
            let merged = edited(&notes, &edit, None, ticks, counters)?;
            notes = merged.notes;
            for (new, old) in merged.ids.iter().zip(&within) {
                if let Some(n) = notes.iter_mut().find(|n| n.id == *new) {
                    n.id = old.id;
                }
            }
            notes.extend(had.iter().filter(|n| n.tick as u32 >= ticks));
        }
        if notes.len() > MAX_CLIP_NOTES {
            return Err(format!(
                "a clip holds {MAX_CLIP_NOTES} notes, pattern {pattern} would make {}",
                notes.len()
            ));
        }
        report.notes += notes.len().saturating_sub(had.len());
        self.room_for_notes(report.notes)?;
        if !report.instruments.contains(&instrument) {
            report.instruments.push(instrument);
            report.instruments.sort_unstable();
        }
        // A lane that is there rules already: macro cells did nothing under it, a volume did.
        let held = self.lanes_ref(pattern, channel).cloned();
        let mut lanes = Vec::new();
        for lane in heard.lanes {
            if held
                .as_ref()
                .is_some_and(|l| l.lane(&lane.target).is_some())
            {
                if lane.target == Target::Volume {
                    report.lose("volume", 1, pattern, 0);
                }
                continue;
            }
            lanes.push(lane);
        }
        let room = MAX_LANES.saturating_sub(held.as_ref().map_or(0, |l| l.len()));
        if lanes.len() > room {
            report.lose("lane", lanes.len() - room, pattern, 0);
            lanes.truncate(room);
        }
        report.lanes += lanes.len();
        for p in lanes.iter_mut().flat_map(|l| &mut l.points) {
            p.id = counters.id();
        }
        Ok(Some(NotesPlan {
            // A clip that is there keeps its touch, whatever the cells beside it were told.
            clip: NoteClip {
                notes,
                ..clip.map_or_else(
                    || NoteClip {
                        touch: self.cells_tell_velocity(instrument) as u8 as f32,
                        ..NoteClip::new(instrument)
                    },
                    |clip| (*clip).clone(),
                )
            },
            lanes,
            cells,
        }))
    }

    fn write_notes(&mut self, pattern: usize, channel: usize, plan: NotesPlan) {
        for (row, entry) in plan.cells {
            self.put_cell(pattern, channel, row, entry);
        }
        let ranges = &self.song.patterns[pattern].tracks[channel].interpolations;
        if ranges.as_ref().is_some_and(|l| !l.is_empty()) {
            self.change(Change::Interps {
                pattern,
                track: channel,
                list: Some(Vec::new()),
            });
        }
        self.put_clip(pattern, channel, Some(plan.clip));
        if !plan.lanes.is_empty() {
            let mut lanes: Lanes = self
                .lanes_ref(pattern, channel)
                .map(|l| (**l).clone())
                .unwrap_or_default();
            lanes.list.extend(plan.lanes);
            self.put_lanes(pattern, channel, lanes);
        }
    }

    // ----- notes to cells ----------------------------------------------------------------------

    /// How many ticks each row of a pattern has that is entered with `speed`.
    fn speeds(&self, pattern: usize, mut speed: u32) -> Vec<u32> {
        self.row_speeds(pattern)
            .into_iter()
            .map(|s| {
                speed = s.map_or(speed, u32::from);
                speed.max(1)
            })
            .collect()
    }

    fn cells_plan(
        &self,
        pattern: usize,
        channel: usize,
        chords: Chords,
        entering: Entering,
        report: &mut ConvertReport,
    ) -> Option<Vec<CellPlan>> {
        let clip = self.clip_ref(pattern, channel)?;
        report.patterns += 1;
        if !report.instruments.contains(&clip.instrument) {
            report.instruments.push(clip.instrument);
            report.instruments.sort_unstable();
        }
        let mut tracks = vec![channel];
        if chords == Chords::Tracks {
            // (A lane that waits on an empty track would move the notes put there.)
            let takes = |t: &usize| {
                self.track_is_empty(pattern, *t) && self.lanes_ref(pattern, *t).is_none()
            };
            tracks.extend((channel + 1..self.tracks()).filter(takes));
        }
        let speeds = self.speeds(pattern, entering.speed);
        let plan = self.notes_as_cells(
            (pattern, &speeds),
            &tracks,
            clip.instrument,
            &clip.notes,
            report,
        );
        // A chord's other notes leave the lanes of their track behind.
        if self
            .lanes_ref(pattern, channel)
            .is_some_and(|l| l.points() > 0)
        {
            let mut away: Vec<usize> = plan.iter().map(|c| c.track).collect();
            away.sort_unstable();
            away.dedup();
            let away = away.iter().filter(|t| **t != channel).count();
            report.lose("automation of a further track", away, pattern, 0);
        }
        Some(plan)
    }

    /// The cells that say `notes`, on the first of `tracks` where it has room, else on the
    /// others. Cells that are there with a note are not touched. `speeds`: the ticks of each
    /// row of the pattern.
    fn notes_as_cells(
        &self,
        (pattern, speeds): (usize, &[u32]),
        tracks: &[usize],
        instrument: u8,
        notes: &[Note],
        report: &mut ConvertReport,
    ) -> Vec<CellPlan> {
        let rows = self.song.patterns[pattern].rows;
        // Where each note starts: its row, the ticks of the row's speed it is late, and how
        // far it moved.
        struct Start<'a> {
            note: &'a Note,
            row: u32,
            delay: u32,
        }
        let mut starts: Vec<Start> = Vec::with_capacity(notes.len());
        for note in notes {
            let (row, off) = (
                note.tick as u32 / TICKS_PER_ROW,
                note.tick as u32 % TICKS_PER_ROW,
            );
            if row >= rows {
                report.lose("note past the end", 1, pattern, rows as usize - 1);
                continue;
            }
            if note.mute {
                report.lose("muted note", 1, pattern, row as usize);
                continue;
            }
            let speed = speeds[row as usize];
            let delay = off * speed / TICKS_PER_ROW;
            let whole = (off * speed).is_multiple_of(TICKS_PER_ROW) && delay <= 15;
            starts.push(if off == 0 || whole {
                Start { note, row, delay }
            } else {
                Start {
                    note,
                    row: nearest_row(note.tick as u32).min(rows - 1),
                    delay: 0,
                }
            });
        }
        // A row from its highest note down: the first track has the tune.
        starts.sort_by_key(|s| (s.row, std::cmp::Reverse(s.note.pitch)));

        struct Voice {
            /// Of the note that sounds: where it is in `out`, and its end in ticks.
            sounding: Option<(usize, u32)>,
            /// The string of its last note, and when that started.
            last: Option<(u8, u32)>,
            taken: Vec<bool>,
        }
        // Until when a note sounds.
        let end_of = |n: &Note| match n.play.staccato {
            true => n.tick as u32 + (n.len as u32 / 2).max(1),
            false => n.end(),
        };
        // The notes that are shaken: where they are in `out`.
        let mut shaken: Vec<(usize, Shake)> = Vec::new();
        let taken = |t: usize| -> Vec<bool> {
            let mut taken = vec![false; rows as usize];
            let track = self.song.patterns[pattern].tracks.get(t);
            for e in track.iter().flat_map(|t| &t.entries) {
                if let Some(row) = e.row_index().filter(|r| *r < rows) {
                    taken[row as usize] = e.cell().note != NativeNote::None;
                }
            }
            taken
        };
        let mut voices: Vec<Voice> = tracks
            .iter()
            .map(|t| Voice {
                sounding: None,
                last: None,
                taken: taken(*t),
            })
            .collect();
        // How many tracks it would take: the voices past the ones there are only count.
        let mut beyond: Vec<u32> = Vec::new();
        let mut out: Vec<CellPlan> = Vec::new();
        for s in &starts {
            let at = s.row * TICKS_PER_ROW;
            let here = at + s.delay * TICKS_PER_ROW / speeds[s.row as usize];
            let row = s.row as usize;
            let free = |v: &Voice| !v.taken[row];
            // Over by the row, or by the time a late note starts and ends it.
            let over = |end: u32, t: usize| {
                nearest_row(end) <= s.row
                    || (end <= here && self.free_column(pattern, tracks[t], s.row).is_some())
            };
            let quiet = |t: usize, v: &Voice| v.sounding.is_none_or(|(_, end)| over(end, t));
            // A note that is reached from another one is on the track of that, right after it.
            let play = &s.note.play;
            let from = voices.iter().enumerate().filter(|(_, v)| {
                let held = v.sounding.is_some_and(|(_, end)| nearest_row(end) >= s.row);
                held && free(v) && v.last.is_some_and(|l| l.0 == play.string)
            });
            let from = from.max_by_key(|(_, v)| v.last).map(|(t, _)| t);
            let from = from.filter(|_| matches!(play.reach, Reach::Hammer | Reach::Slide));
            let mut all = voices.iter().enumerate();
            let place = from.or_else(|| all.position(|(t, v)| free(v) && quiet(t, v)));
            let place = place.or_else(|| {
                // No track is silent: the one whose note would end first gives way.
                let over = |end: &&mut u32| nearest_row(**end) <= s.row || **end <= here;
                match beyond.iter_mut().find(over) {
                    Some(end) => *end = end_of(s.note),
                    None => beyond.push(end_of(s.note)),
                }
                voices
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| free(v))
                    .min_by_key(|(_, v)| v.sounding.map_or(0, |(_, end)| end))
                    .map(|(i, _)| i)
            });
            let Some(place) = place else {
                report.dropped += 1;
                report.lose("chord note", 1, pattern, row);
                continue;
            };
            let voice = &mut voices[place];
            let before_it = match voice.sounding.map(|(held, _)| out[held].says) {
                Some(Says::Note(pitch, ..)) => pitch,
                _ => s.note.pitch,
            };
            if let Some((held, end)) = voice.sounding.take() {
                // (What is hammered on goes on with the note before: that has no end of its own.)
                if nearest_row(end) > s.row || from.is_some() {
                    out[held].cut_by_next = true;
                    if !over(end, place) && from.is_none() {
                        report.lose("rest of a held note", 1, pattern, row);
                    }
                }
            }
            voice.taken[row] = true;
            // `EDx`, if an effect column is there for it.
            let track = tracks[place];
            let column = self.free_column(pattern, track, s.row);
            let mut plan = CellPlan {
                track,
                row: s.row,
                says: Says::Note(s.note.pitch, s.note.vel, instrument),
                effect: None,
                end: end_of(s.note),
                cut_by_next: false,
            };
            let mut heard_at = here;
            if s.delay > 0 {
                match column {
                    Some(c) => plan.effect = Some((c, 0xE, 0xD0 + s.delay)),
                    None => heard_at = at,
                }
            }
            if play.reach != Reach::Struck {
                match (from, column.filter(|_| plan.effect.is_none())) {
                    (Some(_), Some(c)) => {
                        // At once, or in about half a row (by sixteenths of a semitone a tick).
                        let far = before_it.abs_diff(s.note.pitch) as u32 * 16;
                        let ticks = (speeds[row] / 2).max(1);
                        let param = match play.reach {
                            Reach::Hammer => 0xFF,
                            _ => far.div_ceil(ticks).clamp(1, 0xFF),
                        };
                        plan.effect = Some((c, 3, param));
                    }
                    _ => {
                        let what = match play.reach {
                            Reach::Hammer => "hammer-on",
                            _ => "slide",
                        };
                        report.lose(what, 1, pattern, row);
                    }
                }
            }
            for what in unsaid(play) {
                report.lose(what, 1, pattern, row);
            }
            if play.vibrato != Shake::None {
                shaken.push((out.len(), play.vibrato));
            }
            let moved = heard_at.abs_diff(s.note.tick as u32);
            if moved > 0 {
                report.moved += 1;
                report.max_move = report.max_move.max(moved);
            }
            // `ECx` for one that ends inside its row.
            let speed = speeds[row];
            if plan.end < at + TICKS_PER_ROW && plan.effect.is_none() {
                let ticks =
                    ((plan.end.saturating_sub(at)) * speed + TICKS_PER_ROW / 2) / TICKS_PER_ROW;
                if let Some(c) = column.filter(|_| (1..speed).contains(&ticks) && ticks <= 15) {
                    plan.effect = Some((c, 0xE, 0xC0 + ticks));
                    plan.cut_by_next = true;
                    report.cut += 1;
                }
            }
            voice.sounding = Some((out.len(), plan.end));
            voice.last = Some((play.string, s.note.tick as u32));
            out.push(plan);
            report.notes += 1;
        }
        report.tracks_needed = report.tracks_needed.max(beyond.len());

        // Key offs, where no next note ends the one before.
        let mut offs = Vec::new();
        for plan in out.iter().filter(|p| !p.cut_by_next) {
            let row = nearest_row(plan.end).max(plan.row + 1);
            let place = tracks.iter().position(|t| *t == plan.track).unwrap_or(0);
            let next = voices[place].taken[plan.row as usize + 1..]
                .iter()
                .position(|t| *t)
                .map(|i| plan.row + 1 + i as u32);
            if row < rows && next.is_none_or(|n| n > row) {
                offs.push(CellPlan {
                    row,
                    says: Says::Off,
                    effect: None,
                    ..*plan
                });
            }
        }
        // A shaken note is so in all its rows but the first: it starts still.
        let bpm = self.song.bpm.as_f64().unwrap_or(120.0);
        for (i, kind) in shaken {
            let plan = out[i];
            let place = tracks.iter().position(|t| *t == plan.track).unwrap_or(0);
            let end = nearest_row(plan.end).clamp(plan.row + 1, rows);
            let still = |r: &u32| !voices[place].taken[*r as usize];
            let after = (plan.row + 1..end).take_while(still);
            let mut wrote = false;
            for row in after {
                if let Some(c) = self.free_column(pattern, plan.track, row) {
                    offs.push(CellPlan {
                        row,
                        says: Says::Nothing,
                        effect: Some((c, 4, shake(kind, bpm))),
                        ..plan
                    });
                    wrote = true;
                }
            }
            let own = self.free_column(pattern, plan.track, plan.row);
            if let Some(c) = own.filter(|_| !wrote && plan.effect.is_none()) {
                out[i].effect = Some((c, 4, shake(kind, bpm)));
                wrote = true;
            }
            if !wrote {
                report.lose("vibrato", 1, pattern, plan.row as usize);
            }
        }
        out.extend(offs);
        out
    }

    /// Writes notes into the cells of one track, one at a time: the highest of a row.
    pub(super) fn put_notes_in_cells(
        &mut self,
        pattern: usize,
        channel: usize,
        instrument: u8,
        notes: &[Note],
    ) -> Res<ConvertReport> {
        let mut report = ConvertReport::default();
        let speeds = self.speeds(pattern, self.entering(channel)[pattern].speed);
        let plan = self.notes_as_cells(
            (pattern, &speeds),
            &[channel],
            instrument,
            notes,
            &mut report,
        );
        self.write_cells(pattern, plan)?;
        Ok(report)
    }

    /// The effect column (1 or 2) of a cell where an effect would be played, if one is free.
    fn free_column(&self, pattern: usize, track: usize, row: u32) -> Option<u8> {
        let Some(e) = self.entry_ref(pattern, track, row) else {
            return Some(1);
        };
        let columns = e.cell().columns;
        if columns
            .iter()
            .any(|c| matches!(c, Some(ParsedEffect::Effect(_))))
        {
            return None;
        }
        let blank = |c: &Option<String>| c.as_deref().is_none_or(|s| s.trim().is_empty());
        if blank(&e.macro_) && columns[0].is_none() {
            Some(1)
        } else {
            blank(&e.macro2).then_some(2)
        }
    }

    fn write_cells(&mut self, pattern: usize, plan: Vec<CellPlan>) -> Res<()> {
        for c in plan {
            let mut u = CellUpdate::default();
            match c.says {
                Says::Nothing => {}
                Says::Off => u.note = Some(NOTE_OFF),
                Says::Note(pitch, vel, instrument) => {
                    u.note = Some(if pitch == 0 { NOTE_MIDI0 } else { pitch as u32 });
                    u.instrument = Some(instrument as u32);
                    // Full is what an instrument column means by itself.
                    u.volume = Some(match vel {
                        127 => 0,
                        v => (v as f64 * 255.0 / 127.0).round() as u32,
                    });
                }
            }
            match c.effect {
                Some((1, letter, param)) => (u.effect, u.param) = (Some(letter), Some(param)),
                Some((_, letter, param)) => (u.effect2, u.param2) = (Some(letter), Some(param)),
                None => {}
            }
            let entry = self.updated_entry(self.entry_ref(pattern, c.track, c.row), c.row, &u)?;
            debug_assert!(entry.is_some());
            self.put_cell(pattern, c.track, c.row, entry);
        }
        Ok(())
    }

    pub(super) fn op_convert_track(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["pattern", "all", "channel", "to", "dry", "chords"])?;
        let all = fields::opt_switch(op, "all")?.unwrap_or(false);
        let pattern = match fields::opt_index(op, "pattern")? {
            Some(_) if all => return Err("either 'pattern' or 'all', not both".to_owned()),
            None if !all => return Err("'pattern' is needed, or 'all'".to_owned()),
            p => p,
        };
        let to_cells = match opt_str(op, "to")? {
            Some("cells") => true,
            Some("notes") => false,
            Some(other) => return Err(format!("'to' is notes or cells, not '{other}'")),
            None => return Err("'to' is needed (notes or cells)".to_owned()),
        };
        let chords = match opt_str(op, "chords")? {
            None | Some("tracks") => Chords::Tracks,
            Some("top") => Chords::Top,
            Some(other) => return Err(format!("'chords' is tracks or top, not '{other}'")),
        };
        let dry = fields::opt_switch(op, "dry")?.unwrap_or(false);
        let channel = fields::index(op, "channel")?;
        let (report, changes) = self.convert_track(pattern, channel, to_cells, chords, dry)?;
        let mut v = report.to_json();
        if !dry {
            v["changed"] = changes.to_json();
        }
        Ok(v)
    }
}

fn nearest_row(tick: u32) -> u32 {
    (tick + TICKS_PER_ROW / 2) / TICKS_PER_ROW
}

/// What a pattern's cells become.
pub(super) struct NotesPlan {
    clip: NoteClip,
    lanes: Vec<Lane>,
    /// The cells that change, with what stays of them.
    cells: Vec<(u32, Option<NativeEntry>)>,
}

/// What a cell that is written says in its note column.
#[derive(Clone, Copy, Debug)]
enum Says {
    /// Pitch, velocity and instrument.
    Note(u8, u8, u8),
    Off,
    /// It has only an effect.
    Nothing,
}

/// A cell a note is written into.
#[derive(Clone, Copy, Debug)]
pub(super) struct CellPlan {
    pub track: usize,
    pub row: u32,
    says: Says,
    /// The column (1, 2), the letter's number and the parameter of an effect.
    effect: Option<(u8, u32, u32)>,
    /// Where the note ends, in ticks.
    end: u32,
    /// Something in the cells ends it: the next note, or its own `ECx`.
    cut_by_next: bool,
}

/// A note's name for a message (`C-4`).
pub(super) fn pitch_name(pitch: u8) -> String {
    note_text(if pitch == 0 { NOTE_MIDI0 } else { pitch as u32 }).unwrap_or_default()
}

/// An `f32` of a lane as JSON.
pub(super) fn lane_number(v: f32) -> Value {
    Value::Number(crate::native::clip::number(v))
}
