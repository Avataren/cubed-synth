//! Undo and redo as an inverse-change log.
//!
//! Every edit records, before it changes anything, the [`Change`] that puts
//! back what it is about to overwrite: one entry of a track (the cell's
//! content, at the place it holds in the file), a track's interpolation
//! ranges, a pattern's length, the order list, the header, a slot with its
//! patch. Applying a change returns its own inverse, so undoing a step
//! produces the redo step and the other way round. Only what an edit touches
//! is ever copied: typing a note stores one entry, a patch is an `Arc` held
//! by whichever side of a swap it is on (a 2 MB patch is never copied), and
//! because an edit puts every entry back at its position, an edit followed by
//! its undo leaves the song byte for byte as it was.
//!
//! One user action is one step: edits made between `begin_group` and
//! `end_group` (they nest) are undone together. The log is bounded in steps
//! and in bytes; the oldest steps are dropped first.

use std::collections::VecDeque;
use std::mem::size_of;
use std::sync::Arc;

use super::changes::Changes;
use super::NativeDoc;
use crate::native::{
    parse_instrument, Interpolation, NativeEntry, NativePattern, NativeSlot, NativeSong, Number,
};

/// The song-wide fields.
#[derive(Clone, Debug)]
pub(crate) struct HeaderState {
    pub title: String,
    pub author: String,
    pub bpm: Number,
    pub initial_speed: u32,
}

impl HeaderState {
    pub fn of(song: &NativeSong) -> HeaderState {
        HeaderState {
            title: song.title.clone(),
            author: song.author.clone(),
            bpm: song.bpm.clone(),
            initial_speed: song.initial_speed,
        }
    }
}

/// The order list with the pattern the editor shows.
#[derive(Clone, Debug)]
pub(crate) struct SequenceState {
    pub sequence: Vec<String>,
    pub current: Option<String>,
}

/// A recorded change: applying it to the document puts back what it holds and
/// returns the change that undoes that.
#[derive(Clone, Debug)]
pub(crate) enum Change {
    /// The entry at `pos` of a track, swapped for another. `other_row` and
    /// `other_inst` are the row and the instrument of the entry the change put
    /// in place (set by `apply`, so that the changed cells and the slots whose
    /// uses changed can be named without looking at positions that later
    /// changes moved).
    EntrySet {
        pattern: usize,
        track: usize,
        pos: usize,
        entry: Box<NativeEntry>,
        other_row: Option<u32>,
        other_inst: Option<u16>,
    },
    EntryInsert {
        pattern: usize,
        track: usize,
        pos: usize,
        entry: Box<NativeEntry>,
    },
    /// `row` and `inst` are the row and the instrument of the entry that is
    /// gone (set by `apply` of an insert).
    EntryRemove {
        pattern: usize,
        track: usize,
        pos: usize,
        row: Option<u32>,
        inst: Option<u16>,
    },
    /// A track's ranges (`None`: the file has no list).
    Interps {
        pattern: usize,
        track: usize,
        list: Option<Vec<Interpolation>>,
    },
    PatternRows {
        index: usize,
        rows: u32,
    },
    PatternName {
        index: usize,
        name: String,
    },
    /// Track names and colours: (pattern, track, name, color).
    TrackMeta {
        items: Vec<(usize, usize, String, Option<String>)>,
    },
    /// A whole pattern, swapped in place (an `Arc`: the old one is kept as is).
    Pattern {
        index: usize,
        pattern: Arc<NativePattern>,
    },
    PatternInsert {
        index: usize,
        pattern: Arc<NativePattern>,
    },
    PatternRemove {
        index: usize,
    },
    Sequence(SequenceState),
    Header(Box<HeaderState>),
    /// Slot `index` (its position in the slot list) and the text of its
    /// patch: `text` is `(position in songPatches, text)` for the slot's
    /// `patchId`, to put there when it is not there already or differs.
    Slot {
        index: usize,
        slot: Box<NativeSlot>,
        text: Option<(usize, Arc<str>)>,
    },
}

fn entry_bytes(e: &NativeEntry) -> usize {
    size_of::<NativeEntry>()
        + [&e.note, &e.instrument, &e.volume, &e.macro_, &e.macro2]
            .iter()
            .map(|c| c.as_ref().map_or(0, String::len))
            .sum::<usize>()
        + e.extras.len() * 64
}

fn pattern_bytes(p: &NativePattern) -> usize {
    p.name.len()
        + p.tracks
            .iter()
            .map(|t| {
                t.entries.len() * (size_of::<NativeEntry>() + 16)
                    + t.interpolations.as_ref().map_or(0, Vec::len) * size_of::<Interpolation>()
            })
            .sum::<usize>()
}

/// The slot (1-130) an entry's instrument column names.
fn slot_named(e: &NativeEntry) -> Option<u16> {
    e.instrument
        .as_deref()
        .and_then(parse_instrument)
        .filter(|&n| n >= 1)
}

/// Whether `c` swaps slot `index` (and, when `with_text`, carries a patch's text).
fn swaps_slot(c: &Change, index: usize, with_text: bool) -> bool {
    matches!(c, Change::Slot { index: i, text, .. } if *i == index && (!with_text || text.is_some()))
}

fn filled_id(slot: &NativeSlot) -> Option<&str> {
    slot.patch_id.as_deref().filter(|id| !id.is_empty())
}

impl Change {
    /// Puts this change's state into `doc`; returns the change that restores
    /// what was there.
    pub(crate) fn apply(self, doc: &mut NativeDoc) -> Change {
        match self {
            Change::EntrySet {
                pattern,
                track,
                pos,
                entry,
                ..
            } => {
                let put_row = entry.row_index();
                let put_inst = slot_named(&entry);
                let t = doc.track_mut(pattern, track);
                let old = std::mem::replace(&mut t.entries[pos], *entry);
                Change::EntrySet {
                    pattern,
                    track,
                    pos,
                    entry: Box::new(old),
                    other_row: put_row,
                    other_inst: put_inst,
                }
            }
            Change::EntryInsert {
                pattern,
                track,
                pos,
                entry,
            } => {
                let row = entry.row_index();
                let inst = slot_named(&entry);
                doc.track_mut(pattern, track).entries.insert(pos, *entry);
                Change::EntryRemove {
                    pattern,
                    track,
                    pos,
                    row,
                    inst,
                }
            }
            Change::EntryRemove {
                pattern,
                track,
                pos,
                ..
            } => {
                let entry = doc.track_mut(pattern, track).entries.remove(pos);
                Change::EntryInsert {
                    pattern,
                    track,
                    pos,
                    entry: Box::new(entry),
                }
            }
            Change::Interps {
                pattern,
                track,
                mut list,
            } => {
                std::mem::swap(&mut doc.track_mut(pattern, track).interpolations, &mut list);
                Change::Interps {
                    pattern,
                    track,
                    list,
                }
            }
            Change::PatternRows { index, mut rows } => {
                std::mem::swap(&mut doc.pattern_mut(index).rows, &mut rows);
                Change::PatternRows { index, rows }
            }
            Change::PatternName { index, mut name } => {
                std::mem::swap(&mut doc.pattern_mut(index).name, &mut name);
                Change::PatternName { index, name }
            }
            Change::TrackMeta { mut items } => {
                for (p, t, name, color) in &mut items {
                    let track = doc.track_mut(*p, *t);
                    std::mem::swap(&mut track.name, name);
                    std::mem::swap(&mut track.color, color);
                }
                Change::TrackMeta { items }
            }
            Change::Pattern { index, pattern } => {
                let old = std::mem::replace(&mut doc.song.patterns[index], pattern);
                Change::Pattern {
                    index,
                    pattern: old,
                }
            }
            Change::PatternInsert { index, pattern } => {
                doc.song.patterns.insert(index, pattern);
                Change::PatternRemove { index }
            }
            Change::PatternRemove { index } => {
                let pattern = doc.song.patterns.remove(index);
                Change::PatternInsert { index, pattern }
            }
            Change::Sequence(mut s) => {
                std::mem::swap(&mut doc.song.sequence, &mut s.sequence);
                std::mem::swap(&mut doc.song.current_pattern_id, &mut s.current);
                Change::Sequence(s)
            }
            Change::Header(mut h) => {
                std::mem::swap(&mut doc.song.title, &mut h.title);
                std::mem::swap(&mut doc.song.author, &mut h.author);
                std::mem::swap(&mut doc.song.bpm, &mut h.bpm);
                std::mem::swap(&mut doc.song.initial_speed, &mut h.initial_speed);
                Change::Header(h)
            }
            Change::Slot { index, slot, text } => {
                // The working copy of the slot's patch is the newest text there
                // is: it goes into the song first, then it is dropped (the swap
                // below makes it stale).
                doc.freeze_slot(index);
                doc.work.get_mut().remove(&index);
                let song = &mut doc.song;
                let old_slot = std::mem::replace(&mut song.slots[index], *slot);
                let new_id = filled_id(&song.slots[index]).map(str::to_owned);
                let old_id = filled_id(&old_slot).map(str::to_owned);
                // The old patch goes when this slot no longer names it and no
                // other slot does.
                let mut gone = None;
                if let Some(old) = &old_id {
                    let named = new_id.as_ref() == Some(old)
                        || song
                            .slots
                            .iter()
                            .any(|s| s.patch_id.as_deref() == Some(old.as_str()));
                    if !named {
                        if let Some(pos) = song.patches.iter().position(|(k, _)| k == old) {
                            let (_, held) = song.patches.remove(pos);
                            gone = Some((pos, held));
                        }
                    }
                }
                // The new patch's text goes in at its place, or replaces the one
                // that is there.
                let mut replaced = None;
                if let (Some(id), Some((pos, held))) = (&new_id, text) {
                    match song.patches.iter().position(|(k, _)| k == id) {
                        Some(p) => {
                            replaced = Some((p, std::mem::replace(&mut song.patches[p].1, held)))
                        }
                        None => {
                            let at = pos.min(song.patches.len());
                            song.patches.insert(at, (id.clone(), held));
                        }
                    }
                }
                debug_assert!(gone.is_none() || replaced.is_none());
                Change::Slot {
                    index,
                    slot: Box::new(old_slot),
                    text: gone.or(replaced),
                }
            }
        }
    }

    /// Roughly what this change costs to keep, in bytes (a patch counts at its
    /// full size: the step holds on to it).
    pub(crate) fn bytes(&self) -> usize {
        const BASE: usize = 64;
        match self {
            Change::EntrySet { entry, .. } | Change::EntryInsert { entry, .. } => {
                BASE + entry_bytes(entry)
            }
            Change::EntryRemove { .. } | Change::PatternRemove { .. } => BASE,
            Change::Interps { list, .. } => {
                BASE + list.as_ref().map_or(0, Vec::len) * size_of::<Interpolation>()
            }
            Change::PatternRows { .. } => BASE,
            Change::PatternName { name, .. } => BASE + name.len(),
            Change::TrackMeta { items } => BASE + items.len() * 64,
            Change::Pattern { pattern, .. } | Change::PatternInsert { pattern, .. } => {
                BASE + pattern_bytes(pattern)
            }
            Change::Sequence(s) => BASE + s.sequence.iter().map(|id| id.len() + 24).sum::<usize>(),
            Change::Header(h) => BASE + h.title.len() + h.author.len(),
            Change::Slot { slot, text, .. } => {
                BASE + 256 + slot.instrument_name.len() + text.as_ref().map_or(0, |(_, t)| t.len())
            }
        }
    }

    /// Adds what this change touches to `out`. `self` is a change that was
    /// recorded (the state BEFORE an edit) or produced by applying one; `doc`
    /// holds the state AFTER it.
    pub(crate) fn touch(&self, doc: &NativeDoc, out: &mut Changes) {
        let song = &doc.song;
        let row_of = |e: &NativeEntry| e.row_index().map(|r| r as usize);
        match self {
            Change::EntrySet {
                pattern,
                track,
                entry,
                other_row,
                other_inst,
                ..
            } => {
                for row in [row_of(entry), other_row.map(|r| r as usize)]
                    .into_iter()
                    .flatten()
                {
                    out.pattern_rows(*pattern, row, row);
                    out.cell(*pattern, row, *track);
                }
                // The cell names another slot (or none) than it did: both change their uses.
                let named = slot_named(entry);
                if named != *other_inst {
                    out.uses(named);
                    out.uses(*other_inst);
                }
            }
            Change::EntryInsert {
                pattern,
                track,
                entry,
                ..
            } => {
                if let Some(row) = row_of(entry) {
                    out.pattern_rows(*pattern, row, row);
                    out.cell(*pattern, row, *track);
                }
                out.uses(slot_named(entry));
            }
            Change::EntryRemove {
                pattern,
                track,
                row,
                inst,
                ..
            } => {
                if let Some(row) = row.map(|r| r as usize) {
                    out.pattern_rows(*pattern, row, row);
                    out.cell(*pattern, row, *track);
                }
                out.uses(*inst);
            }
            Change::Interps { pattern, track, .. } => out.interpolation(*pattern, *track),
            Change::PatternRows { index, .. } => {
                out.layout = true;
                let rows = song.patterns.get(*index).map_or(1, |p| p.rows as usize);
                out.pattern_rows(*index, 0, rows.saturating_sub(1));
            }
            Change::PatternName { .. } => out.names = true,
            Change::TrackMeta { .. } => out.channels = true,
            Change::Pattern { index, .. } => {
                out.layout = true;
                out.channels = true;
                let rows = song.patterns.get(*index).map_or(1, |p| p.rows as usize);
                out.pattern_rows(*index, 0, rows.saturating_sub(1));
            }
            Change::PatternInsert { .. } | Change::PatternRemove { .. } => out.layout = true,
            Change::Sequence(_) => out.orders = true,
            Change::Header(h) => {
                if h.title != song.title || h.author != song.author {
                    out.header = true;
                }
                if h.bpm != song.bpm || h.initial_speed != song.initial_speed {
                    out.timing = true;
                }
            }
            Change::Slot { index, slot, text } => {
                let cur = &song.slots[*index];
                let number = cur.slot as usize;
                out.instrument(number);
                if slot.is_filled() != cur.is_filled() {
                    out.instrument_list = true;
                }
                if slot.volume_f64().to_bits() != cur.volume_f64().to_bits() {
                    out.volume(number);
                }
                let current = filled_id(cur).and_then(|id| song.patch(id));
                let differs = if slot.patch_id != cur.patch_id {
                    true
                } else {
                    match (text, current) {
                        (Some((_, was)), Some(now)) => !Arc::ptr_eq(was, now) && was != now,
                        (Some(_), None) => true,
                        (None, _) => false,
                    }
                };
                if differs {
                    out.patch(number);
                }
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct Step {
    pub changes: Vec<Change>,
    bytes: usize,
}

impl Step {
    fn new(changes: Vec<Change>) -> Step {
        let bytes = changes.iter().map(Change::bytes).sum();
        Step { changes, bytes }
    }
}

/// The undo and redo stacks and the group being recorded.
#[derive(Debug)]
pub(crate) struct History {
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    /// The inverse changes of the group being recorded, in the order made.
    pub open: Vec<Change>,
    /// Which step `open` is: it moves on whenever a step closes or the log is
    /// cleared, so a position in `open` is only meaningful with the step it was
    /// taken in (see `PatchWork::cover`).
    pub step: u64,
    pub depth: usize,
    bytes: usize,
    pub max_steps: usize,
    pub max_bytes: usize,
}

/// The default bound on the log: 1000 steps and 96 MiB.
pub const DEFAULT_MAX_STEPS: usize = 1000;
pub const DEFAULT_MAX_BYTES: usize = 96 << 20;

impl History {
    pub fn new() -> History {
        History {
            undo: VecDeque::new(),
            redo: Vec::new(),
            open: Vec::new(),
            step: 0,
            depth: 0,
            bytes: 0,
            max_steps: DEFAULT_MAX_STEPS,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }

    pub fn can_undo(&self) -> bool {
        self.depth == 0 && !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.depth == 0 && !self.redo.is_empty()
    }

    pub fn undo_steps(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_steps(&self) -> usize {
        self.redo.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes + self.open.iter().map(Change::bytes).sum::<usize>()
    }

    /// Closes the open group as an undo step (a new edit ends the redo line).
    pub fn commit(&mut self) {
        self.step += 1;
        if self.open.is_empty() {
            return;
        }
        self.redo.clear();
        let step = Step::new(std::mem::take(&mut self.open));
        self.bytes += step.bytes;
        self.undo.push_back(step);
        self.trim();
    }

    /// Adds what an edit that joins the step before it recorded (`changes`, in
    /// the order made) to the newest undo step: undo runs them first. The
    /// step is one drag, and undo of it has to bring back what the drag began
    /// with, nothing in between, so a swap of a slot is added only when the
    /// step does not already put that slot back as it was before the drag:
    /// one that carries a patch's text (an earlier swap that replaced or took
    /// the patch away) puts back the slot and the text, whatever came after,
    /// so no later swap of the slot is kept (a drag of many applies stays two
    /// patches big at most, not as many as it has applies); one without
    /// text (a volume, a name) leaves the patch as it is, so a swap that
    /// carries text is kept after it, and a text-less one is not. The caller
    /// has checked that there is a step to join ([`can_undo`](Self::can_undo)).
    pub fn join_newest(&mut self, changes: Vec<Change>) {
        let Some(top) = self.undo.back_mut() else {
            debug_assert!(false, "an edit joined a step that is not there");
            return;
        };
        if changes.is_empty() {
            return;
        }
        let mut added = 0;
        for c in changes {
            if let Change::Slot { index, text, .. } = &c {
                // A swap that carries text is covered by one that carries text, one
                // without by any swap of the slot.
                if top
                    .changes
                    .iter()
                    .any(|k| swaps_slot(k, *index, text.is_some()))
                {
                    continue;
                }
            }
            added += c.bytes();
            top.changes.push(c);
        }
        top.bytes += added;
        self.bytes += added;
        // An edit ends the redo line, whatever it adds to the step.
        self.redo.clear();
        self.trim();
    }

    pub(crate) fn trim(&mut self) {
        while self.undo.len() > 1
            && (self.undo.len() > self.max_steps || self.bytes > self.max_bytes)
        {
            if let Some(old) = self.undo.pop_front() {
                self.bytes -= old.bytes;
            }
        }
    }

    pub fn pop_undo(&mut self) -> Option<Step> {
        let step = self.undo.pop_back()?;
        self.bytes -= step.bytes;
        Some(step)
    }

    pub fn pop_redo(&mut self) -> Option<Step> {
        self.redo.pop()
    }

    pub fn push_redo(&mut self, changes: Vec<Change>) {
        self.redo.push(Step::new(changes));
    }

    pub fn push_undo_keep_redo(&mut self, changes: Vec<Change>) {
        let step = Step::new(changes);
        self.bytes += step.bytes;
        self.undo.push_back(step);
        self.trim();
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.open.clear();
        self.step += 1;
        self.depth = 0;
        self.bytes = 0;
    }
}
