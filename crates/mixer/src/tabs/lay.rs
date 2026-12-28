//! A part of a tab as a track: its notes cut to patterns, and what its levels and its whammy bar
//! do as a strip and lanes.

use cubed_tab::score::Change;
use cubed_tab::TabNote;
use cubed_tracker::native::{Lane, Note, Point, Strip, Target};

use super::music::{Music, Part};
use super::plan::Piece;
use crate::midi::MidiBank;
use crate::songs::midi_import::grid::{span_at, Span, MAX_ROWS};
use crate::songs::midi_import::read::{BankSound, TICKS_PER_ROW};

/// The longest note a clip can have.
const LONGEST: u64 = MAX_ROWS * TICKS_PER_ROW;
const MAX_CLIP_NOTES: usize = 4096;
const MAX_SONG_NOTES: usize = 262_144;
const MAX_LANE_POINTS: usize = 2048;
const MAX_SONG_POINTS: usize = 262_144;

/// What a song can still take.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    pub notes: usize,
    pub points: usize,
}

impl Room {
    /// Of a song with so many notes and points in it.
    pub fn beside((notes, points): (usize, usize)) -> Room {
        Room {
            notes: MAX_SONG_NOTES.saturating_sub(notes),
            points: MAX_SONG_POINTS.saturating_sub(points),
        }
    }
}

/// What a track has in one span.
pub(super) struct Cell {
    pub span: usize,
    pub sound: BankSound,
    pub notes: Vec<Note>,
    pub lanes: Vec<Lane>,
}

/// A track of the song to be.
pub(super) struct Laid {
    /// An index of [`Music::parts`].
    pub part: usize,
    pub strip: Strip,
    /// By span.
    pub cells: Vec<Cell>,
}

impl Laid {
    pub fn notes(&self) -> usize {
        self.cells.iter().map(|c| c.notes.len()).sum()
    }

    pub fn lanes(&self) -> impl Iterator<Item = &Lane> {
        self.cells.iter().flat_map(|c| &c.lanes)
    }

    /// The sounds it plays, each once, the first first.
    pub fn sounds(&self) -> Vec<BankSound> {
        let mut out = Vec::new();
        for cell in self.cells.iter().filter(|c| !c.notes.is_empty()) {
            if !out.contains(&cell.sound) {
                out.push(cell.sound);
            }
        }
        out
    }
}

/// What could not be as in the file.
#[derive(Clone, Debug, Default)]
pub(super) struct Counts {
    pub shortened: usize,
    pub dropped: usize,
    /// What, how often, and the bar it was first in.
    pub lost: Vec<(String, usize, usize)>,
}

impl Counts {
    pub fn lose(&mut self, what: &str, count: usize, bar: usize) {
        if count == 0 {
            return;
        }
        match self.lost.iter_mut().find(|l| l.0 == what) {
            Some(l) => (l.1, l.2) = (l.1 + count, l.2.min(bar)),
            None => self.lost.push((what.to_owned(), count, bar)),
        }
    }
}

/// A note where it lies in the song.
struct Placed {
    on: u64,
    end: u64,
    bar: usize,
    program: u8,
    of: TabNote,
}

/// The value of a line at a tick: `(tick, value)`, straight between, or steps.
fn value_at(line: &[(u32, f32)], tick: u32, steps: bool) -> f32 {
    let i = line.partition_point(|p| p.0 <= tick);
    let Some(before) = i.checked_sub(1).map(|i| line[i]) else {
        return if steps {
            line.first().map_or(0.0, |p| p.1)
        } else {
            0.0
        };
    };
    match line.get(i) {
        Some(next) if !steps => {
            let part = (tick - before.0) as f32 / (next.0 - before.0) as f32;
            before.1 + (next.1 - before.1) * part
        }
        _ => before.1,
    }
}

/// A line of the tab where its bars lie in the song.
fn placed(music: &Music, pieces: &[Piece], line: &[(u32, f32)], steps: bool) -> Vec<(u64, f32)> {
    let mut out: Vec<(u64, f32)> = Vec::new();
    let mut put = |at: (u64, f32)| {
        // What lies on the way from the one before to this one says nothing.
        while let [.., a, b] = out[..] {
            let way = match steps {
                true => a.1,
                false => a.1 + (at.1 - a.1) * ((b.0 - a.0) as f32 / (at.0 - a.0).max(1) as f32),
            };
            let flat = !steps || b.1 == a.1;
            if !flat || (b.1 - way).abs() > 1e-3 {
                break;
            }
            out.pop();
        }
        match out.last_mut() {
            Some(last) if last.0 == at.0 => last.1 = at.1,
            _ => out.push(at),
        }
    };
    for piece in pieces {
        let (start, end) = (music.starts[piece.bar], music.starts[piece.bar + 1]);
        put((piece.start, value_at(line, start, steps)));
        let inside = line.partition_point(|p| p.0 <= start)..line.partition_point(|p| p.0 < end);
        for (tick, value) in &line[inside.start..inside.end.max(inside.start)] {
            put((piece.start + (tick - start) as u64, *value));
        }
        if !steps && end > start + 1 {
            let last = end - 1;
            put((
                piece.start + (last - start) as u64,
                value_at(line, last, steps),
            ));
        }
    }
    out
}

/// The part of a line in one span, if anything in it is not the base.
fn lane(target: Target, line: &[(u64, f32)], span: &Span, base: f32, steps: bool) -> Option<Lane> {
    let (start, end) = span.ticks();
    let near = |v: f32| (v - base).abs() < 1e-3;
    let first = line.partition_point(|p| p.0 <= start);
    let last = line.partition_point(|p| p.0 < end).max(first);
    let before = line[..first].last().copied().unwrap_or((start, base));
    let after = line.get(last);
    let between = |a: (u64, f32), b: (u64, f32), at: u64| {
        a.1 + (b.1 - a.1) * ((at - a.0) as f32 / (b.0 - a.0).max(1) as f32)
    };
    let next = line.get(first).filter(|_| !steps);
    let value = next.map_or(before.1, |next| between(before, *next, start));
    let mut points = vec![(start, value)];
    points.extend(&line[first..last]);
    if let Some(after) = after.filter(|_| !steps) {
        let from = points[points.len() - 1];
        if from.0 < end - 1 && after.1 != from.1 {
            points.push((end - 1, between(from, *after, end - 1)));
        }
    }
    if points.iter().all(|p| near(p.1)) {
        return None;
    }
    let (min, max, _) = target.range().unwrap_or((-1.0, 1.0, 0.0));
    let count = points.len();
    let points = points.iter().enumerate().map(|(i, (tick, value))| Point {
        tick: (tick - start) as u16,
        hold: steps || i + 1 == count,
        // (A song's numbers have five places.)
        value: ((*value as f64 * 1e5).round() / 1e5).clamp(min as f64, max as f64) as f32,
        ..Point::default()
    });
    Some(Lane {
        points: points.collect(),
        ..Lane::new(target)
    })
}

/// How loud a volume is: MIDI's curve, as its import has it.
fn gain(volume: f32) -> f32 {
    volume.clamp(0.0, 1.0).powi(2)
}

/// Lays a part over the spans.
pub(super) fn lay(
    music: &Music,
    part: usize,
    pieces: &[Piece],
    spans: &[Span],
    bank: &MidiBank,
    room: &mut Room,
    counts: &mut Counts,
) -> Laid {
    let of = &music.parts[part];
    let mut notes = place(music, of, pieces, spans, room, counts);
    if notes.len() > room.notes {
        let out = notes.split_off(room.notes);
        counts.dropped += out.len();
        counts.lose("notes past what a song can hold", out.len(), out[0].bar);
    }
    room.notes -= notes.len();
    let mut cells = cut(of, notes, spans, bank, counts);

    let mut strip = Strip {
        reverb: of.reverb.clamp(0.0, 1.0),
        chorus: of.chorus.clamp(0.0, 1.0),
        ..Strip::default()
    };
    let mut lines: Vec<(Target, Vec<(u64, f32)>, f32, bool)> = Vec::new();
    for (target, first) in [
        (Target::Volume, gain(of.volume)),
        (Target::Pan, of.pan.clamp(-1.0, 1.0)),
    ] {
        let mut line = vec![(0, first)];
        for (tick, change) in &of.changes {
            let value = match (change, &target) {
                (Change::Volume(v), Target::Volume) => gain(*v),
                (Change::Pan(v), Target::Pan) => v.clamp(-1.0, 1.0),
                _ => continue,
            };
            line.push((*tick, value));
        }
        let line = placed(music, pieces, &line, true);
        let base = longest(&line, spans);
        match target {
            Target::Volume => strip.volume = base,
            _ => strip.pan = base,
        }
        lines.push((target, line, base, true));
    }
    if of.mute {
        strip.volume = 0.0;
        lines.remove(0);
    }
    if !of.whammy.is_empty() {
        let line = placed(music, pieces, &of.whammy, false);
        lines.push((Target::Pitch, line, 0.0, false));
    }
    for (target, line, base, steps) in lines {
        if line.iter().all(|p| (p.1 - base).abs() < 1e-3) {
            continue;
        }
        for (at, span) in spans.iter().enumerate() {
            let Some(lane) = lane(target.clone(), &line, span, base, steps) else {
                continue;
            };
            if lane.points.len() > MAX_LANE_POINTS.min(room.points) {
                let bar = pieces.iter().rfind(|p| p.start <= span.ticks().0);
                let bar = bar.map_or(0, |p| p.bar);
                counts.lose("automation past what a song can hold", 1, bar);
                continue;
            }
            room.points -= lane.points.len();
            let i = cells.partition_point(|c| c.span < at);
            if cells.get(i).is_none_or(|c| c.span != at) {
                // (It has no clip there, so its sound is nobody's.)
                let sound = of.sound(bank, of.program).unwrap_or(BankSound::Program(0));
                let (notes, lanes) = (Vec::new(), Vec::new());
                cells.insert(
                    i,
                    Cell {
                        span: at,
                        sound,
                        notes,
                        lanes,
                    },
                );
            }
            cells[i].lanes.push(lane);
        }
    }
    Laid { part, strip, cells }
}

/// The value that holds for the longest.
fn longest(line: &[(u64, f32)], spans: &[Span]) -> f32 {
    let end = spans.last().map_or(0, |s| s.ticks().1);
    let mut times: Vec<(f32, u64)> = Vec::new();
    for (i, (tick, value)) in line.iter().enumerate() {
        let time = line.get(i + 1).map_or(end, |n| n.0).saturating_sub(*tick);
        // (The volumes of a file are a few; of a strange one the first will do.)
        let room = times.len() < 256;
        match times.iter_mut().find(|t| t.0 == *value) {
            Some(t) => t.1 += time,
            None if room => times.push((*value, time)),
            None => {}
        }
    }
    // The first of several.
    let most = times.iter().rev().max_by_key(|t| t.1);
    most.map_or(0.0, |t| t.0)
}

/// The notes where they lie in the song, by start, then key, then string; one at a time on each
/// key, but for those of two strings.
fn place(
    music: &Music,
    of: &Part,
    pieces: &[Piece],
    spans: &[Span],
    room: &Room,
    counts: &mut Counts,
) -> Vec<Placed> {
    let programs = of.programs();
    let song_end = spans.last().map_or(0, |s| s.ticks().1);
    let mut all: Vec<Placed> = Vec::new();
    for piece in pieces {
        let (start, end) = (music.starts[piece.bar], music.starts[piece.bar + 1]);
        let from = of.notes.partition_point(|n| n.tick < start);
        let to = of.notes.partition_point(|n| n.tick < end);
        let notes = &of.notes[from..to.max(from)];
        if all.len() > room.notes + MAX_CLIP_NOTES {
            // (Far more than there is room for.)
            counts.dropped += notes.len();
            counts.lose("notes past what a song can hold", notes.len(), piece.bar);
            continue;
        }
        for n in notes {
            let on = piece.start + (n.tick - start) as u64;
            let long = n.len.max(1) as u64;
            if long > LONGEST {
                counts.shortened += 1;
            }
            let program = programs.partition_point(|p| p.0 <= n.tick).max(1) - 1;
            all.push(Placed {
                on,
                // (A note rings to the end of the song at most.)
                end: (on + long.min(LONGEST)).min(song_end.max(on + 1)),
                bar: piece.bar,
                program: programs[program].1,
                of: *n,
            });
        }
    }
    all.sort_by_key(|n| (n.on, n.of.pitch, n.of.play.string));
    let apart = |a: &TabNote, b: &TabNote| {
        let (a, b) = (a.play.string, b.play.string);
        a != b && a != 0 && b != 0
    };
    let mut kept: Vec<Placed> = Vec::with_capacity(all.len());
    let mut sounding: Vec<Vec<usize>> = vec![Vec::new(); 128];
    'notes: for n in all {
        let list = &mut sounding[n.of.pitch as usize & 127];
        list.retain(|i| kept[*i].end > n.on);
        for i in list.iter() {
            let before = &mut kept[*i];
            if apart(&before.of, &n.of) {
                continue;
            }
            if before.on == n.on {
                // Two voices that meet on a note are one note.
                before.end = before.end.max(n.end);
                before.of.vel = before.of.vel.max(n.of.vel);
                counts.dropped += 1;
                counts.lose("notes struck twice at once", 1, n.bar);
                continue 'notes;
            }
            before.end = n.on;
            counts.shortened += 1;
        }
        list.push(kept.len());
        kept.push(n);
    }
    kept
}

/// Cuts the notes to the spans.
fn cut(
    of: &Part,
    notes: Vec<Placed>,
    spans: &[Span],
    bank: &MidiBank,
    counts: &mut Counts,
) -> Vec<Cell> {
    let mut cells: Vec<Cell> = Vec::new();
    // How many notes of a span want which program.
    let mut wanted: Vec<(u8, usize, usize)> = Vec::new();
    let song_end = spans.last().map_or(0, |s| s.ticks().1);
    let mut settle = |cell: Option<&mut Cell>, wanted: &mut Vec<(u8, usize, usize)>| {
        if let Some(cell) = cell {
            let most = wanted.iter().rev().max_by_key(|w| w.1).copied();
            let (program, ..) = most.unwrap_or((of.program, 0, 0));
            cell.sound = of.sound(bank, program).unwrap_or(cell.sound);
            for (other, count, bar) in wanted.iter().filter(|w| w.0 != program) {
                if of.sound(bank, *other) != Some(cell.sound) {
                    counts.lose("notes with another sound in the same bar", *count, *bar);
                }
            }
        }
        wanted.clear();
    };
    let mut full = Vec::new();
    for n in notes {
        if n.on >= song_end {
            full.push(("notes past the longest song", n.bar));
            continue;
        }
        let at = span_at(spans, n.on);
        if cells.last().is_none_or(|c| c.span != at) {
            settle(cells.last_mut(), &mut wanted);
            cells.push(Cell {
                span: at,
                sound: BankSound::Program(0),
                notes: Vec::new(),
                lanes: Vec::new(),
            });
        }
        let Some(cell) = cells.last_mut() else {
            continue;
        };
        if cell.notes.len() >= MAX_CLIP_NOTES {
            full.push(("notes past what a song can hold", n.bar));
            continue;
        }
        match wanted.iter_mut().find(|w| w.0 == n.program) {
            Some(w) => w.1 += 1,
            None => wanted.push((n.program, 1, n.bar)),
        }
        cell.notes.push(Note {
            tick: (n.on - spans[at].ticks().0) as u16,
            len: (n.end - n.on) as u16,
            pitch: n.of.pitch,
            vel: n.of.vel.clamp(1, 127),
            mute: n.of.mute,
            play: n.of.play,
            ..Note::default()
        });
    }
    settle(cells.last_mut(), &mut wanted);
    counts.dropped += full.len();
    for (what, bar) in full {
        counts.lose(what, 1, bar);
    }
    cells
}
