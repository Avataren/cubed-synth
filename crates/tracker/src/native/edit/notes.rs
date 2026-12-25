//! The rules of a clip's notes, on the list alone: adding, changing and removing with the
//! overlap rule, and the commands of `transform_notes`.
//!
//! **Two notes of one pitch never overlap after an edit.** The notes an edit names win: an
//! older note that runs into one ends at its start, an older note that starts under one is
//! gone. Among the named the later one in time wins, and on one tick the one named last.

use std::collections::{HashMap, HashSet};

use super::fields::NoteSet;
use crate::edit::json::Res;
use crate::native::clip::{note_order, Counters, Note, MAX_CLIP_NOTES, MAX_NOTE_LEN};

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

/// Whether a note's length, pitch and velocity are ones a file can hold.
fn is_note(n: &Note) -> bool {
    (1..=MAX_NOTE_LEN).contains(&(n.len as u32)) && n.pitch < 128 && (1..128).contains(&n.vel)
}

/// Applies `edit` to `old` in a pattern of `ticks`.
pub(super) fn edited(
    old: &[Note],
    edit: &NotesEdit,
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
        n.tick = set.tick.unwrap_or(n.tick);
        n.len = set.len.unwrap_or(n.len);
        n.pitch = set.pitch.unwrap_or(n.pitch);
        n.vel = set.vel.unwrap_or(n.vel);
        n.mute = set.mute.unwrap_or(n.mute);
        if !is_note(n) {
            return Err(format!("note {} would be no note", set.id));
        }
    }
    let mut ids = Vec::with_capacity(edit.add.len());
    for n in &edit.add {
        let id = counters.id();
        ids.push(id);
        named.push((Note { id, ..*n }, named.len()));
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

    // The old ones give way to them. `by_pitch[p]` is where the winners of pitch `p` start.
    let mut by_pitch = [0usize; 129];
    for p in 0..=128 {
        by_pitch[p] = winners.partition_point(|n| (n.pitch as usize) < p);
    }
    let mut out = Vec::with_capacity(old.len() + edit.add.len());
    for (n, fate) in old.iter().zip(&fate) {
        if *fate != Fate::Stays {
            continue;
        }
        let row = &winners[by_pitch[n.pitch as usize]..by_pitch[n.pitch as usize + 1]];
        let next = row.partition_point(|w| w.tick <= n.tick);
        if next > 0 && row[next - 1].end() > n.tick as u32 {
            removed += 1;
            continue;
        }
        let mut n = *n;
        if let Some(w) = row.get(next).filter(|w| (w.tick as u32) < n.end()) {
            n.len = w.tick - n.tick;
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

/// Notes sorted by pitch and tick (the one that wins a tick last), without overlaps: `hit`
/// is told of each that is shortened (true) or taken away.
pub(super) fn without_overlaps(notes: Vec<Note>, mut hit: impl FnMut(&Note, bool)) -> Vec<Note> {
    let mut out: Vec<Note> = Vec::with_capacity(notes.len());
    for n in notes {
        if let Some(last) = out.last_mut().filter(|l| l.pitch == n.pitch) {
            if last.tick == n.tick {
                hit(last, false);
                *last = n;
                continue;
            }
            if last.end() > n.tick as u32 {
                last.len = n.tick - last.tick;
                hit(last, true);
            }
        }
        out.push(n);
    }
    out
}

/// Notes in the order [`without_overlaps`] wants, those on one tick as they came.
pub(super) fn by_pitch(mut notes: Vec<Note>) -> Vec<Note> {
    notes.sort_by_key(|n| (n.pitch, n.tick));
    notes
}

/// Whether two notes of one pitch overlap.
pub(super) fn overlaps(notes: &[Note]) -> bool {
    let mut ends = [0u32; 128];
    // (By tick: what ends last so far is enough.)
    notes.iter().any(|n| {
        let end = &mut ends[n.pitch as usize & 127];
        let over = *end > n.tick as u32;
        *end = (*end).max(n.end());
        over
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
            Transform::Split { tick } => {
                for n in chosen {
                    if (n.tick as u32) < tick && tick < n.end() {
                        edit.set.push(NoteSet {
                            len: Some((tick - n.tick as u32) as u16),
                            ..set_of(n.id)
                        });
                        edit.add.push(Note {
                            tick: tick as u16,
                            len: (n.end() - tick) as u16,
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
                    let mut row = chosen.iter().filter(|n| n.pitch == p);
                    let Some(head) = row.next() else { continue };
                    let mut end = head.end();
                    let rest = edit.remove.len();
                    for n in row {
                        end = end.max(n.end());
                        edit.remove.push(n.id);
                    }
                    if edit.remove.len() > rest {
                        edit.set.push(NoteSet {
                            len: Some(held_len((end - head.tick as u32) as f64)),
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
