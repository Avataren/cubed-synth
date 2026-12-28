//! The rules of a clip's notes, on the list alone: adding, changing and removing with the
//! overlap rule, and the commands of `transform_notes`.
//!
//! **Two notes of one pitch never overlap after an edit**, unless each has a string and they are
//! two ([`Note::apart`]). The notes an edit names win: an
//! older note that runs into one ends at its start, an older note that starts under one is
//! gone. Among the named the later one in time wins, and on one tick the one named last.

use std::collections::{HashMap, HashSet};

use super::fields::{NoteSet, PlaySet};
use super::fingering::refit;
use crate::edit::json::Res;
use crate::native::clip::{note_order, Counters, Note, MAX_CLIP_NOTES, MAX_NOTE_LEN};
use crate::native::tab::{Bend, Fretboard, Play, Reach, SlideIn, SlideOut, MAX_STRINGS};

/// What an edit of a clip's notes asks for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotesEdit {
    /// The instrument of a clip that is made; the one of a clip that is there.
    pub instrument: Option<u8>,
    /// New notes; their ids are given.
    pub add: Vec<Note>,
    pub set: Vec<NoteSet>,
    pub remove: Vec<u32>,
}

/// The notes after an edit.
#[derive(Debug)]
pub(super) struct Edited {
    pub notes: Vec<Note>,
    /// The ids of the notes added, in their order: 0 for one that another named note took
    /// the place of.
    pub ids: Vec<u32>,
    pub trimmed: usize,
    pub removed: usize,
}

/// Whether a note's length, pitch, velocity and play are ones a file can hold.
fn is_note(n: &Note) -> bool {
    (1..=MAX_NOTE_LEN).contains(&(n.len as u32))
        && n.pitch < 128
        && (1..128).contains(&n.vel)
        && n.play.is_right()
}

/// Applies `edit` to `old` in a pattern of `ticks`. A note whose pitch changes stays on its string
/// if that has the pitch on `board`, else it gets another one or none.
pub(super) fn edited(
    old: &[Note],
    edit: &NotesEdit,
    board: Option<&Fretboard>,
    ticks: u32,
    counters: &mut Counters,
) -> Res<Edited> {
    let past = |what: String, tick: u16| {
        Err(format!(
            "{what}: tick {tick} is past the end of the pattern ({ticks} ticks)"
        ))
    };
    for (i, n) in edit.add.iter().enumerate() {
        if n.tick as u32 >= ticks {
            return past(format!("note {i} of 'add'"), n.tick);
        }
        if !is_note(n) {
            return Err(format!("note {i} of 'add' is no note"));
        }
    }
    let places: HashMap<u32, usize> = if edit.set.is_empty() && edit.remove.is_empty() {
        HashMap::new()
    } else {
        old.iter().enumerate().map(|(i, n)| (n.id, i)).collect()
    };
    let unknown = |id: u32| format!("the clip has no note {id}");

    // What becomes of the old ones: those named are taken out.
    #[derive(Clone, Copy, PartialEq)]
    enum Fate {
        Stays,
        Set(usize),
        Gone,
    }
    let mut fate = vec![Fate::Stays; old.len()];
    for id in &edit.remove {
        fate[*places.get(id).ok_or_else(|| unknown(*id))?] = Fate::Gone;
    }
    // The named notes, each with its place among them (the later named wins on a tick).
    let mut named: Vec<(Note, usize)> = Vec::with_capacity(edit.set.len() + edit.add.len());
    // The places of those whose pitch changes, and of whose string nothing is said.
    let mut moved = HashSet::new();
    for set in &edit.set {
        let at = *places.get(&set.id).ok_or_else(|| unknown(set.id))?;
        if let Some(tick) = set.tick.filter(|t| *t as u32 >= ticks) {
            return past(format!("note {}", set.id), tick);
        }
        let place = match fate[at] {
            Fate::Gone => {
                return Err(format!("note {} is both changed and removed", set.id));
            }
            // Named twice: the later one goes on from the first.
            Fate::Set(place) => place,
            Fate::Stays => {
                named.push((old[at], named.len()));
                named.len() - 1
            }
        };
        fate[at] = Fate::Set(place);
        let n = &mut named[place].0;
        if set.pitch.is_some_and(|p| p != n.pitch) {
            moved.insert(place);
        }
        if set.play.as_ref().is_some_and(|p| p.names_string()) {
            moved.remove(&place);
        }
        n.tick = set.tick.unwrap_or(n.tick);
        n.len = set.len.unwrap_or(n.len);
        n.pitch = set.pitch.unwrap_or(n.pitch);
        n.vel = set.vel.unwrap_or(n.vel);
        n.mute = set.mute.unwrap_or(n.mute);
        if let Some(play) = &set.play {
            play.put(&mut n.play)
                .map_err(|e| format!("note {}: {e}", set.id))?;
            n.play.settle();
        }
        if !is_note(n) {
            return Err(format!("note {} would be no note", set.id));
        }
    }
    let mut ids = Vec::with_capacity(edit.add.len());
    for n in &edit.add {
        let id = counters.id();
        ids.push(id);
        let mut n = Note { id, ..*n };
        n.play.settle();
        named.push((n, named.len()));
    }

    if let Some(board) = board.filter(|_| !moved.is_empty()) {
        // (With those that stay: they have strings too.)
        let stays = old.iter().zip(&fate).filter(|(_, f)| **f == Fate::Stays);
        let mut all: Vec<Note> = named.iter().map(|(n, _)| *n).collect();
        all.extend(stays.map(|(n, _)| *n));
        refit(board, &mut all, |i| moved.contains(&i));
        for ((n, _), after) in named.iter_mut().zip(all) {
            n.play.string = after.play.string;
        }
    }

    let (mut trimmed, mut removed) = (0, 0);
    let mut lost = HashSet::new();
    named.sort_unstable_by_key(|(n, place)| (n.pitch, n.tick, *place));
    let named: Vec<Note> = named.into_iter().map(|(n, _)| n).collect();
    let winners = without_overlaps(named, |n, cut| {
        if cut {
            trimmed += 1;
        } else {
            removed += 1;
            lost.insert(n.id);
        }
    });
    for id in &mut ids {
        if lost.contains(id) {
            *id = 0;
        }
    }

    // The old ones give way to them.
    let rows = Rows::of(&winners);
    let mut out = Vec::with_capacity(old.len() + edit.add.len());
    for (n, fate) in old.iter().zip(&fate) {
        if *fate != Fate::Stays {
            continue;
        }
        if rows.over(n) {
            removed += 1;
            continue;
        }
        let mut n = *n;
        if let Some(tick) = rows.after(&n).filter(|tick| (*tick as u32) < n.end()) {
            n.len = tick - n.tick;
            trimmed += 1;
        }
        out.push(n);
    }
    // Two old ones that overlap (a file may have such a pair) are parted now too.
    let mut out = without_overlaps(self::by_pitch(out), |_, cut| {
        *if cut { &mut trimmed } else { &mut removed } += 1;
    });
    out.extend(winners);
    out.sort_unstable_by(note_order);
    if out.len() > MAX_CLIP_NOTES && out.len() > old.len() {
        return Err(format!(
            "a clip holds {MAX_CLIP_NOTES} notes, this would make {}",
            out.len()
        ));
    }
    Ok(Edited {
        notes: out,
        ids,
        trimmed,
        removed,
    })
}

/// The strings a note can name, and none.
const STRINGS: usize = MAX_STRINGS + 1;

/// Notes without overlaps by pitch and string, to look up what is about a place.
struct Rows<'a> {
    notes: Vec<&'a Note>,
    /// Whether some have strings: else there is one row a pitch.
    strings: bool,
}

impl Rows<'_> {
    fn of(notes: &[Note]) -> Rows<'_> {
        let mut rows = Rows {
            strings: notes.iter().any(|n| n.play.string != 0),
            notes: notes.iter().collect(),
        };
        rows.notes
            .sort_unstable_by_key(|n| (n.pitch, n.play.string, n.tick));
        rows
    }

    /// For each row whose notes are not apart from `n`: its last note up to `n`'s tick, and its
    /// first one after it.
    fn about(&self, n: &Note) -> impl Iterator<Item = (Option<&Note>, Option<&Note>)> {
        let last = if self.strings { MAX_STRINGS as u8 } else { 0 };
        let own = n.play.string;
        let (pitch, tick) = (n.pitch, n.tick);
        let row = move |s: &u8| own == 0 || *s == 0 || *s == own;
        (0..=last).filter(row).map(move |s| {
            let next = self
                .notes
                .partition_point(|w| (w.pitch, w.play.string, w.tick) <= (pitch, s, tick));
            let of_row = |w: &&&Note| (w.pitch, w.play.string) == (pitch, s);
            let before = next.checked_sub(1).and_then(|i| self.notes.get(i));
            (
                before.filter(of_row).copied(),
                self.notes.get(next).filter(of_row).copied(),
            )
        })
    }

    /// Whether `n` starts under one of them.
    fn over(&self, n: &Note) -> bool {
        self.about(n)
            .any(|(before, _)| before.is_some_and(|w| w.end() > n.tick as u32))
    }

    /// The tick of the first one after the start of `n`.
    fn after(&self, n: &Note) -> Option<u16> {
        self.about(n)
            .filter_map(|(_, next)| next.map(|w| w.tick))
            .min()
    }
}

/// Notes sorted by pitch and tick (the one that wins a tick last), without overlaps: `hit`
/// is told of each that is shortened (true) or taken away.
pub(super) fn without_overlaps(notes: Vec<Note>, mut hit: impl FnMut(&Note, bool)) -> Vec<Note> {
    let mut out: Vec<Note> = Vec::with_capacity(notes.len());
    let mut gone = Vec::new();
    // Of the pitch at hand, the last note on each string and on none.
    let mut last: [Option<usize>; STRINGS] = [None; STRINGS];
    for n in notes {
        if out.last().is_some_and(|l| l.pitch != n.pitch) {
            last = [None; STRINGS];
        }
        for held in &mut last {
            let Some(i) = held.filter(|i| !out[*i].apart(&n)) else {
                continue;
            };
            let l = &mut out[i];
            if l.tick == n.tick {
                hit(l, false);
                gone.push(i);
                *held = None;
            } else if l.end() > n.tick as u32 {
                l.len = n.tick - l.tick;
                hit(l, true);
            }
        }
        last[n.play.string as usize % STRINGS] = Some(out.len());
        out.push(n);
    }
    if !gone.is_empty() {
        gone.sort_unstable();
        let mut i = 0;
        out.retain(|_| {
            i += 1;
            gone.binary_search(&(i - 1)).is_err()
        });
    }
    out
}

/// Notes in the order [`without_overlaps`] wants, those on one tick as they came.
pub(super) fn by_pitch(mut notes: Vec<Note>) -> Vec<Note> {
    notes.sort_by_key(|n| (n.pitch, n.tick));
    notes
}

/// How the two notes are played that a cut at a `part` of its length makes of one. The first is
/// let go into the second, which is struck, or reached as asked.
fn cut(play: &Play, part: f32, reach: Reach) -> (Play, Play) {
    if play.is_plain() && reach == Reach::Struck {
        return (*play, *play);
    }
    let (before, after) = play.bend.cut(part);
    (
        Play {
            bend: before,
            slide_out: SlideOut::None,
            ..*play
        },
        Play {
            bend: after,
            reach,
            slide_in: SlideIn::None,
            grace: false,
            late: 0,
            ..*play
        },
    )
}

/// Notes of one pitch by the strings they are joined on. One without a string goes to the note
/// before it.
fn by_string<'a>(notes: impl Iterator<Item = &'a Note>) -> Vec<Vec<&'a Note>> {
    let mut rows: Vec<(u8, Vec<&Note>)> = Vec::new();
    let mut last = 0;
    for n in notes {
        let s = n.play.string;
        let of = |string: u8| rows.iter().position(|r| r.0 == string);
        let place = match s {
            0 => (!rows.is_empty()).then_some(last),
            s => of(s).or_else(|| of(0)),
        };
        last = place.unwrap_or(rows.len());
        match rows.get_mut(last) {
            Some(row) => {
                row.0 = row.0.max(s);
                row.1.push(n);
            }
            None => rows.push((s, vec![n])),
        }
    }
    rows.into_iter().map(|r| r.1).collect()
}

/// How the note is played that several of one pitch become, `len` long: as the first of them, bent
/// as they were one after the other, and left as the last.
fn joined(row: &[&Note], len: u16) -> Play {
    let [head, .., tail] = row else {
        return Play::default();
    };
    let string = row.iter().map(|n| n.play.string).find(|s| *s != 0);
    let mut play = Play {
        string: string.unwrap_or(0),
        slide_out: tail.play.slide_out,
        ..head.play
    };
    if play.vibrato == Default::default() {
        play.vibrato = tail.play.vibrato;
    }
    if row.iter().any(|n| !n.play.bend.is_none()) {
        let start = head.tick as f32;
        play.bend = Bend::through(row.iter().flat_map(|n| {
            let bend = &n.play.bend;
            let at = move |part: f32| (n.tick as f32 + part * n.len as f32 - start) / len as f32;
            let points = bend.points().iter().map(move |p| {
                let part = p.at as f32 / crate::native::tab::BEND_PARTS as f32;
                (at(part), p.cents)
            });
            let level = move |part: f32| (at(part), (bend.at(part) * 100.0).round() as i16);
            [level(0.0)].into_iter().chain(points).chain([level(1.0)])
        }));
    }
    play
}

/// Whether two notes of one pitch overlap that are not [apart](Note::apart).
pub(super) fn overlaps(notes: &[Note]) -> bool {
    let mut ends = [[0u32; STRINGS]; 128];
    // (By tick: what ends last so far on each string is enough.)
    notes.iter().any(|n| {
        let ends = &mut ends[n.pitch as usize & 127];
        let string = n.play.string as usize % STRINGS;
        let end = match string {
            0 => ends.iter().copied().max().unwrap_or(0),
            s => ends[0].max(ends[s]),
        };
        ends[string] = ends[string].max(n.end());
        end > n.tick as u32
    })
}

/// A command on notes of a clip: what `transform_notes` does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Transform {
    Move {
        ticks: i64,
        pitch: i64,
    },
    Length(Amount),
    Velocity(Amount),
    /// From the first start to the last.
    VelocityRamp {
        from: f64,
        to: f64,
    },
    Quantise {
        grid: u32,
        strength: f64,
        swing: f64,
        start: bool,
        end: bool,
    },
    Legato,
    Duplicate {
        ticks: i64,
        copies: u32,
    },
    Stretch {
        factor: f64,
        origin: Option<i64>,
    },
    Split {
        tick: u32,
        /// How the second half is reached.
        reach: Reach,
    },
    Join,
    Mute {
        on: Option<bool>,
    },
}

/// How a length or a velocity changes: `set`, or `value * factor + add`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Amount {
    pub set: Option<f64>,
    pub factor: f64,
    pub add: f64,
}

impl Amount {
    fn of(&self, v: f64) -> f64 {
        round(self.set.unwrap_or(v * self.factor + self.add))
    }
}

/// `floor(x + 0.5)`: what the roll's preview does.
fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// A grid line: every other one lies late by up to a third of the grid (`swing` 1 is a
/// triplet's feel).
fn line(n: i64, grid: u32, swing: f64) -> f64 {
    let odd = n.rem_euclid(2) as f64;
    n as f64 * grid as f64 + odd * swing * grid as f64 / 3.0
}

/// The line nearest to `tick`, the earlier of two that are as near. `limit`: lines at or
/// past it do not count.
fn nearest_line(tick: f64, grid: u32, swing: f64, limit: Option<f64>) -> f64 {
    let around = (tick / grid as f64).floor() as i64;
    let mut best: Option<f64> = None;
    for n in (around - 1).max(0)..=around + 1 {
        let l = line(n, grid, swing);
        if limit.is_some_and(|limit| l >= limit) {
            continue;
        }
        if best.is_none_or(|b| (l - tick).abs() < (b - tick).abs()) {
            best = Some(l);
        }
    }
    best.unwrap_or(0.0)
}

/// The least length quantising an end leaves.
const MIN_QUANTISED: f64 = 30.0;

fn set_of(id: u32) -> NoteSet {
    NoteSet {
        id,
        ..NoteSet::default()
    }
}

impl Transform {
    /// The edit that does it to `chosen` (sorted as in the clip), in a pattern of `ticks`.
    pub fn edit(&self, chosen: &[Note], ticks: u32) -> Res<NotesEdit> {
        let mut edit = NotesEdit::default();
        let held_len = |len: f64| len.clamp(1.0, MAX_NOTE_LEN as f64) as u16;
        let first = chosen.iter().map(|n| n.tick).min().unwrap_or(0) as f64;
        let last = chosen.iter().map(|n| n.tick).max().unwrap_or(0) as f64;
        match *self {
            Transform::Move { ticks: by, pitch } => {
                for n in chosen {
                    let tick = n.tick as i64 + by;
                    let to = n.pitch as i64 + pitch;
                    if !(0..ticks as i64).contains(&tick) {
                        return Err(format!("note {} would leave the pattern", n.id));
                    }
                    if !(0..128).contains(&to) {
                        return Err(format!("note {} would leave the keys 0 to 127", n.id));
                    }
                    edit.set.push(NoteSet {
                        tick: Some(tick as u16),
                        pitch: Some(to as u8),
                        ..set_of(n.id)
                    });
                }
            }
            Transform::Length(amount) => {
                for n in chosen {
                    edit.set.push(NoteSet {
                        len: Some(held_len(amount.of(n.len as f64))),
                        ..set_of(n.id)
                    });
                }
            }
            Transform::Velocity(amount) => {
                for n in chosen {
                    edit.set.push(NoteSet {
                        vel: Some(amount.of(n.vel as f64).clamp(1.0, 127.0) as u8),
                        ..set_of(n.id)
                    });
                }
            }
            Transform::VelocityRamp { from, to } => {
                // (Two huge numbers have a difference that is none.)
                let [from, to] = [from, to].map(|v| v.clamp(-1e9, 1e9));
                for n in chosen {
                    let u = if last > first {
                        (n.tick as f64 - first) / (last - first)
                    } else {
                        0.0
                    };
                    let vel = round(from + (to - from) * u).clamp(1.0, 127.0);
                    edit.set.push(NoteSet {
                        vel: Some(vel as u8),
                        ..set_of(n.id)
                    });
                }
            }
            Transform::Quantise {
                grid,
                strength,
                swing,
                start,
                end,
            } => {
                // (What starts past the end has no line to go to.)
                for n in chosen.iter().filter(|n| (n.tick as u32) < ticks) {
                    let (mut tick, mut finish) = (n.tick as f64, n.end() as f64);
                    let towards = |old: f64, line: f64| old + round((line - old) * strength);
                    if start {
                        let to = nearest_line(tick, grid, swing, Some(ticks as f64));
                        // (A line between two ticks may be nearest to the end.)
                        let moved = towards(tick, to).clamp(0.0, ticks as f64 - 1.0);
                        finish += moved - tick;
                        tick = moved;
                    }
                    if end {
                        let at = n.end() as f64;
                        let to = towards(at, nearest_line(at, grid, swing, None));
                        // A short note stays as short as it was.
                        finish = to.max(tick + MIN_QUANTISED.min(n.len as f64));
                    }
                    edit.set.push(NoteSet {
                        tick: start.then_some(tick as u16),
                        len: Some(held_len(finish - tick)),
                        ..set_of(n.id)
                    });
                }
            }
            Transform::Legato => {
                for n in chosen {
                    let next = chosen.partition_point(|o| o.tick <= n.tick);
                    if let Some(next) = chosen.get(next) {
                        edit.set.push(NoteSet {
                            len: Some(next.tick - n.tick),
                            ..set_of(n.id)
                        });
                    }
                }
            }
            Transform::Duplicate { ticks: by, copies } => {
                if chosen.len().saturating_mul(copies as usize) > MAX_CLIP_NOTES {
                    return Err(format!("a clip holds {MAX_CLIP_NOTES} notes"));
                }
                for k in 1..=copies as i64 {
                    for n in chosen {
                        let tick = n.tick as i64 + by * k;
                        if !(0..ticks as i64).contains(&tick) {
                            return Err(format!(
                                "copy {k} of note {} would leave the pattern",
                                n.id
                            ));
                        }
                        edit.add.push(Note {
                            tick: tick as u16,
                            id: 0,
                            ..*n
                        });
                    }
                }
            }
            Transform::Stretch { factor, origin } => {
                let origin = origin.map_or(first, |o| o as f64);
                let at = |t: f64| round(origin + (t - origin) * factor);
                for n in chosen {
                    let tick = at(n.tick as f64);
                    let finish = at(n.end() as f64);
                    if !(0.0..ticks as f64).contains(&tick) {
                        return Err(format!("note {} would leave the pattern", n.id));
                    }
                    edit.set.push(NoteSet {
                        tick: Some(tick as u16),
                        len: Some(held_len(finish - tick)),
                        ..set_of(n.id)
                    });
                }
            }
            Transform::Split { tick, reach } => {
                for n in chosen {
                    if (n.tick as u32) < tick && tick < n.end() {
                        let len = tick - n.tick as u32;
                        let (first, second) = cut(&n.play, len as f32 / n.len as f32, reach);
                        edit.set.push(NoteSet {
                            len: Some(len as u16),
                            play: (first != n.play).then_some(PlaySet::To(first)),
                            ..set_of(n.id)
                        });
                        edit.add.push(Note {
                            tick: tick as u16,
                            len: (n.end() - tick) as u16,
                            play: second,
                            id: 0,
                            ..*n
                        });
                    }
                }
            }
            Transform::Join => {
                let mut pitches: Vec<u8> = chosen.iter().map(|n| n.pitch).collect();
                pitches.sort_unstable();
                pitches.dedup();
                for p in pitches {
                    for row in by_string(chosen.iter().filter(|n| n.pitch == p)) {
                        let [head, rest @ ..] = row.as_slice() else {
                            continue;
                        };
                        if rest.is_empty() {
                            continue;
                        }
                        let end = row.iter().map(|n| n.end()).max().unwrap_or(0);
                        edit.remove.extend(rest.iter().map(|n| n.id));
                        let len = held_len((end - head.tick as u32) as f64);
                        let play = joined(&row, len);
                        edit.set.push(NoteSet {
                            len: Some(len),
                            play: (play != head.play).then_some(PlaySet::To(play)),
                            ..set_of(head.id)
                        });
                    }
                }
            }
            Transform::Mute { on } => {
                let on = on.unwrap_or_else(|| chosen.iter().any(|n| !n.mute));
                for n in chosen {
                    edit.set.push(NoteSet {
                        mute: Some(on),
                        ..set_of(n.id)
                    });
                }
            }
        }
        Ok(edit)
    }
}
