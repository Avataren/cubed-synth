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
//! `end_group` (they nest) are undone together, and an edit may join the step
//! before it (a drag). A step has a label for a menu, and it holds one swap of
//! a clip or of a track's lanes however often the action moved them. The log is
//! bounded in steps and in bytes; the oldest steps are dropped first.
//!
//! A step also knows which **state** of the song it starts from and which it leads
//! to (a number, never used twice), so that a document can say whether it is as it
//! was when it was saved, after an undo back to there too.

use std::collections::VecDeque;
use std::mem::size_of;
use std::sync::Arc;

use super::changes::Changes;
use super::NativeDoc;
use crate::native::audio_file::KeptAudio;
use crate::native::chain::{self, Chain, Chains};
use crate::native::clip::KeptKeys;
use crate::native::{
    parse_instrument, AudioClip, Interpolation, Kept, Lanes, Meter, NativeEntry, NativePattern,
    NativeSlot, NativeSong, NativeTrack, Note, NoteClip, Number, Output, Point, Recording, Returns,
    SongAudio, SongTab, Strip, Studio, TabTrack, Take,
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

/// The song's studio without the editor's state, which no undo touches.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MixState {
    pub meter: Option<Meter>,
    pub tracks: Vec<Option<Strip>>,
    pub returns: Option<Returns>,
    pub output: Option<Output>,
    pub chains: Chains,
    /// The bytes of the chains that are here and not in the song (set when this was taken out of
    /// it): this keeps them.
    pub alone: usize,
    /// The file's studio when it cannot be read: an edit of the studio replaces it.
    pub kept: Option<Kept>,
    /// The file has a studio though there is nothing in it (`{}`). No edit makes one.
    pub empty: bool,
}

impl MixState {
    pub fn of(song: &NativeSong) -> MixState {
        let studio = song.studio.as_deref();
        MixState {
            meter: studio.and_then(|s| s.meter),
            tracks: studio.map_or_else(Vec::new, |s| s.tracks.clone()),
            returns: studio.and_then(|s| s.returns),
            output: studio.and_then(|s| s.output),
            chains: studio.map_or_else(Chains::default, |s| s.chains.clone()),
            alone: 0,
            kept: song.studio_kept.clone(),
            empty: studio.is_some_and(Studio::is_empty),
        }
    }

    /// Puts this into `song` and returns what was there.
    fn swap(self, song: &mut NativeSong) -> MixState {
        let mut old = MixState::of(song);
        old.alone = chains_only_in(&old.chains, &self.chains);
        let studio = Studio {
            meter: self.meter,
            tracks: self.tracks,
            returns: self.returns,
            output: self.output,
            chains: self.chains,
            ui: song
                .studio
                .as_ref()
                .map_or_else(Default::default, |s| s.ui.clone()),
            extras: song
                .studio
                .as_ref()
                .map_or_else(Default::default, |s| s.extras.clone()),
        };
        song.studio = (self.empty || !studio.is_empty()).then(|| Arc::new(studio));
        song.studio_kept = self.kept;
        old
    }

    fn strip(&self, track: usize) -> Strip {
        self.tracks
            .get(track)
            .copied()
            .flatten()
            .unwrap_or_default()
    }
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
    /// A track's clip, and the file's text in its place when that cannot be read.
    Clip {
        pattern: usize,
        track: usize,
        clip: Option<Arc<NoteClip>>,
        kept: Option<Kept>,
    },
    /// A track's lanes, likewise.
    Lanes {
        pattern: usize,
        track: usize,
        lanes: Option<Arc<Lanes>>,
        kept: Option<Kept>,
    },
    PatternRows {
        index: usize,
        rows: u32,
    },
    PatternMeter {
        index: usize,
        meter: Option<Meter>,
        kept: Option<Kept>,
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
    /// The track at `from` goes to the place `to`, in every pattern that has all the tracks
    /// from the one to the other.
    TrackMove {
        from: usize,
        to: usize,
    },
    /// A track more at `at`: what each pattern gets there.
    TrackInsert {
        at: usize,
        tracks: Vec<Option<Box<NativeTrack>>>,
    },
    TrackRemove {
        at: usize,
    },
    Sequence(SequenceState),
    Header(Box<HeaderState>),
    Mix(Box<MixState>),
    /// Everything recorded in the song, and the file's text and sounds in its place when that
    /// cannot be read. `alone` is the sound, in bytes, of the recordings that
    /// are here and not in the song (set by `apply`): this keeps them.
    Audio {
        audio: Option<Arc<SongAudio>>,
        kept: Option<KeptAudio>,
        alone: usize,
    },
    /// The fretboards of all tracks, and the file's text in their place when that cannot be read.
    Tab {
        tab: Option<Arc<SongTab>>,
        kept: Option<Kept>,
    },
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

fn clip_bytes(clip: &Option<Arc<NoteClip>>, kept: Option<&Kept>) -> usize {
    clip.as_ref()
        .map_or(0, |c| 64 + c.notes.len() * size_of::<Note>())
        + kept.map_or(0, |k| k.text().len())
}

fn lanes_bytes(lanes: &Option<Arc<Lanes>>, kept: Option<&Kept>) -> usize {
    lanes.as_ref().map_or(0, |l| {
        l.list.len() * 96
            + l.points() * size_of::<Point>()
            + l.kept.iter().map(|(_, k)| k.text().len()).sum::<usize>()
    }) + kept.map_or(0, |k| k.text().len())
}

fn audio_bytes(a: &SongAudio) -> usize {
    let takes: usize = a.clips.iter().map(|c| c.takes.len()).sum();
    a.clips.len() * size_of::<AudioClip>()
        + takes * (size_of::<Take>() + 8)
        + a.recordings.len() * 8
}

/// The bytes of the recordings of `a` that are not in `b`.
fn sound_only_in(a: Option<&SongAudio>, b: Option<&SongAudio>) -> usize {
    let there = |r: &Recording| {
        let same = b.and_then(|b| b.recording(&r.id));
        same.is_some_and(|s| Arc::ptr_eq(&s.samples, &r.samples))
    };
    let alone = a.iter().flat_map(|a| &a.recordings).filter(|r| !there(r));
    alone.map(|r| 2 * r.samples.len()).sum()
}

/// The bytes of the chains of `a` that `b` does not share.
fn chains_only_in(a: &Chains, b: &Chains) -> usize {
    let shared = |c: &Arc<Chain>| b.iter().any(|(_, o)| Arc::ptr_eq(c, o));
    let alone = a.iter().filter(|(_, c)| !shared(c)).map(|(_, c)| c.bytes());
    let kept = a.kept.iter().chain(&a.whole).map(|k| k.text().len());
    alone.sum::<usize>()
        + if a.kept == b.kept && a.whole == b.whole {
            0
        } else {
            kept.sum()
        }
}

/// The places whose chains differ.
fn chains_between(a: &Chains, b: &Chains) -> Vec<chain::Place> {
    let tracks = (0..a.tracks.len().max(b.tracks.len())).map(|t| chain::Place::Track(t as u8));
    let same = |x: Option<&Arc<Chain>>, y: Option<&Arc<Chain>>| match (x, y) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y) || x == y,
        (x, y) => x.is_none() && y.is_none(),
    };
    let places = tracks.chain([chain::Place::Song]);
    places.filter(|p| !same(a.get(*p), b.get(*p))).collect()
}

fn track_bytes(t: &NativeTrack) -> usize {
    t.entries.len() * (size_of::<NativeEntry>() + 16)
        + t.interpolations.as_ref().map_or(0, Vec::len) * size_of::<Interpolation>()
        + clip_bytes(&t.clip, t.kept_clip())
        + lanes_bytes(&t.lanes, t.kept_lanes())
}

fn pattern_bytes(p: &NativePattern) -> usize {
    p.name.len() + p.tracks.iter().map(track_bytes).sum::<usize>()
}

/// What a change that swaps something whole swaps: a later swap of the same thing in the same
/// step adds nothing, since undo puts back what the first one found.
#[derive(PartialEq)]
enum Place {
    Clip(usize, usize),
    Lanes(usize, usize),
    Interps(usize, usize),
    Rows(usize),
    Meter(usize),
    Sequence,
    Header,
    Mix,
    Audio,
    Tab,
}

impl Change {
    fn place(&self) -> Option<Place> {
        Some(match self {
            Change::Clip { pattern, track, .. } => Place::Clip(*pattern, *track),
            Change::Lanes { pattern, track, .. } => Place::Lanes(*pattern, *track),
            Change::Interps { pattern, track, .. } => Place::Interps(*pattern, *track),
            Change::PatternRows { index, .. } => Place::Rows(*index),
            Change::PatternMeter { index, .. } => Place::Meter(*index),
            Change::Sequence(_) => Place::Sequence,
            Change::Header(_) => Place::Header,
            Change::Mix(_) => Place::Mix,
            Change::Audio { .. } => Place::Audio,
            Change::Tab { .. } => Place::Tab,
            _ => return None,
        })
    }

    /// Whether the numbers of the patterns or tracks after it name other ones than before it.
    fn renumbers(&self) -> bool {
        matches!(
            self,
            Change::PatternInsert { .. }
                | Change::PatternRemove { .. }
                | Change::TrackMove { .. }
                | Change::TrackInsert { .. }
                | Change::TrackRemove { .. }
        )
    }
}

/// Whether undoing `held` (the changes of a step, in the order made) puts back what a further
/// change `c` would.
fn covered(held: &[Change], c: &Change) -> bool {
    let Some(place) = c.place() else {
        return false;
    };
    // (The recorded sound and the fretboards are the song's: each is the same block whatever
    // tracks are numbered.)
    let anywhere = matches!(place, Place::Audio | Place::Tab);
    held.iter()
        .rev()
        .take_while(|k| anywhere || !k.renumbers())
        .any(|k| k.place().as_ref() == Some(&place))
}

/// The changes of a step without those the earlier ones cover.
fn squeezed(changes: Vec<Change>) -> Vec<Change> {
    if changes.iter().filter(|c| c.place().is_some()).count() < 2 {
        return changes;
    }
    let mut out: Vec<Change> = Vec::with_capacity(changes.len());
    for c in changes {
        if !covered(&out, &c) {
            out.push(c);
        }
    }
    out
}

/// Two studios' strips that differ, by track.
fn strips_between<'a>(a: &'a MixState, b: &'a MixState) -> impl Iterator<Item = usize> + use<'a> {
    (0..a.tracks.len().max(b.tracks.len())).filter(|&t| a.strip(t) != b.strip(t))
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
            Change::Clip {
                pattern,
                track,
                mut clip,
                mut kept,
            } => {
                let t = doc.track_mut(pattern, track);
                std::mem::swap(&mut t.clip, &mut clip);
                let keys = t.kept.get_or_insert_default();
                std::mem::swap(&mut keys.clip, &mut kept);
                if **keys == KeptKeys::default() {
                    t.kept = None;
                }
                Change::Clip {
                    pattern,
                    track,
                    clip,
                    kept,
                }
            }
            Change::Lanes {
                pattern,
                track,
                mut lanes,
                mut kept,
            } => {
                let t = doc.track_mut(pattern, track);
                std::mem::swap(&mut t.lanes, &mut lanes);
                let keys = t.kept.get_or_insert_default();
                std::mem::swap(&mut keys.lanes, &mut kept);
                if **keys == KeptKeys::default() {
                    t.kept = None;
                }
                Change::Lanes {
                    pattern,
                    track,
                    lanes,
                    kept,
                }
            }
            Change::PatternMeter {
                index,
                mut meter,
                mut kept,
            } => {
                let p = doc.pattern_mut(index);
                std::mem::swap(&mut p.meter, &mut meter);
                std::mem::swap(&mut p.meter_kept, &mut kept);
                Change::PatternMeter { index, meter, kept }
            }
            Change::Mix(state) => Change::Mix(Box::new(state.swap(&mut doc.song))),
            Change::Audio {
                mut audio,
                mut kept,
                ..
            } => {
                std::mem::swap(&mut doc.song.audio, &mut audio);
                std::mem::swap(&mut doc.song.audio_kept, &mut kept);
                let alone = sound_only_in(audio.as_deref(), doc.song.audio.as_deref());
                Change::Audio { audio, kept, alone }
            }
            Change::Tab { mut tab, mut kept } => {
                std::mem::swap(&mut doc.song.tab, &mut tab);
                std::mem::swap(&mut doc.song.tab_kept, &mut kept);
                Change::Tab { tab, kept }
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
                doc.pattern_revs[index] = doc.counters.rev();
                Change::Pattern {
                    index,
                    pattern: old,
                }
            }
            Change::PatternInsert { index, pattern } => {
                doc.song.patterns.insert(index, pattern);
                doc.pattern_revs.insert(index, doc.counters.rev());
                Change::PatternRemove { index }
            }
            Change::PatternRemove { index } => {
                let pattern = doc.song.patterns.remove(index);
                doc.pattern_revs.remove(index);
                Change::PatternInsert { index, pattern }
            }
            Change::TrackMove { from, to } => {
                for index in 0..doc.song.patterns.len() {
                    if doc.song.patterns[index].tracks.len() > from.max(to) {
                        let tracks = &mut doc.pattern_mut(index).tracks;
                        let track = tracks.remove(from);
                        tracks.insert(to, track);
                    }
                }
                Change::TrackMove { from: to, to: from }
            }
            Change::TrackInsert { at, tracks } => {
                for (index, track) in tracks.into_iter().enumerate() {
                    if let Some(track) = track {
                        doc.pattern_mut(index).tracks.insert(at, *track);
                    }
                }
                Change::TrackRemove { at }
            }
            Change::TrackRemove { at } => {
                let mut taken = Vec::with_capacity(doc.song.patterns.len());
                for index in 0..doc.song.patterns.len() {
                    let there = doc.song.patterns[index].tracks.len() > at;
                    taken.push(there.then(|| Box::new(doc.pattern_mut(index).tracks.remove(at))));
                }
                Change::TrackInsert { at, tracks: taken }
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
                            // Its place too: a step that put other patches here in between
                            // holds only the first swap, and that knows where it was.
                            let (_, old) = song.patches.remove(p);
                            let at = if gone.is_none() { pos } else { p };
                            let at = at.min(song.patches.len());
                            song.patches.insert(at, (id.clone(), held));
                            replaced = Some((p, old));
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
            Change::EntryRemove { .. }
            | Change::PatternRemove { .. }
            | Change::TrackMove { .. }
            | Change::TrackRemove { .. } => BASE,
            Change::TrackInsert { tracks, .. } => {
                let there = tracks.iter().flatten();
                BASE + tracks.len() * 8
                    + there
                        .map(|t| size_of::<NativeTrack>() + track_bytes(t))
                        .sum::<usize>()
            }
            Change::Interps { list, .. } => {
                BASE + list.as_ref().map_or(0, Vec::len) * size_of::<Interpolation>()
            }
            Change::Clip { clip, kept, .. } => BASE + clip_bytes(clip, kept.as_ref()),
            Change::Lanes { lanes, kept, .. } => BASE + lanes_bytes(lanes, kept.as_ref()),
            Change::PatternRows { .. } => BASE,
            Change::PatternMeter { kept, .. } => BASE + kept.as_ref().map_or(0, |k| k.text().len()),
            Change::Mix(m) => {
                BASE + m.tracks.len() * size_of::<Option<Strip>>()
                    + m.chains.tracks.len() * size_of::<Option<Arc<Chain>>>()
                    + m.alone
                    + m.kept.as_ref().map_or(0, |k| k.text().len())
            }
            Change::Audio { audio, alone, .. } => {
                BASE + alone + audio.as_ref().map_or(0, |a| audio_bytes(a))
            }
            Change::Tab { tab, kept } => {
                let tracks = tab.as_ref().map_or(0, |t| t.tracks.len());
                BASE + tracks * (size_of::<TabTrack>() + 16)
                    + kept.as_ref().map_or(0, |k| k.text().len())
            }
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
            Change::Clip {
                pattern,
                track,
                clip,
                ..
            } => {
                let now = song
                    .patterns
                    .get(*pattern)
                    .and_then(|p| p.tracks.get(*track))
                    .and_then(|t| t.clip.as_ref());
                out.clip(*pattern, *track, now.map_or(0, |c| c.rev));
                let slot = |c: Option<&Arc<NoteClip>>| c.map(|c| c.instrument as u16);
                if slot(clip.as_ref()) != slot(now) {
                    out.uses(slot(clip.as_ref()));
                    out.uses(slot(now));
                }
            }
            Change::Lanes { pattern, track, .. } => {
                let now = song
                    .patterns
                    .get(*pattern)
                    .and_then(|p| p.tracks.get(*track))
                    .and_then(|t| t.lanes.as_ref());
                out.lane(*pattern, *track, now.map_or(0, |l| l.rev));
            }
            // A pattern's own meter comes with the build of a song.
            Change::PatternMeter { .. } => {
                out.layout = true;
                out.mix = true;
            }
            Change::Mix(was) => {
                let now = MixState::of(song);
                for track in strips_between(was, &now) {
                    out.strip(track);
                }
                for place in chains_between(&was.chains, &now.chains) {
                    out.chain(place);
                }
                out.mix |= was.meter != now.meter
                    || was.output != now.output
                    || was.returns != now.returns;
            }
            Change::Audio { audio: was, .. } => {
                let now = song.audio.as_ref();
                let rev = |a: Option<&Arc<SongAudio>>| a.map(|a| a.rev);
                out.audio |= rev(was.as_ref()) != rev(now);
                let tracks = |a: Option<&Arc<SongAudio>>| a.map_or(vec![], |a| a.tracks.clone());
                let (was, now) = (tracks(was.as_ref()), tracks(now));
                for t in was.iter().filter(|t| !now.contains(t)) {
                    out.uses(Some(t.slot as u16));
                }
                for t in now.iter().filter(|t| !was.contains(t)) {
                    out.uses(Some(t.slot as u16));
                }
            }
            Change::Tab { .. } => out.tab = true,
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
            // (The edit did the opposite of what these do.)
            Change::TrackMove { from: to, to: from } => {
                out.all_tracks(song);
                out.rearrange(|t| {
                    Some(match t {
                        t if t == *to => *from,
                        t if (*from..*to).contains(&t) => t + 1,
                        t if (*to..=*from).contains(&t) => t - 1,
                        t => t,
                    })
                });
            }
            Change::TrackRemove { at } => {
                out.all_tracks(song);
                out.rearrange(|t| match t {
                    t if t == *at => None,
                    t => Some(t - usize::from(t > *at)),
                });
            }
            Change::TrackInsert { at, .. } => {
                out.all_tracks(song);
                out.rearrange(|t| Some(t + usize::from(t >= *at)));
            }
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
    /// What a menu calls it.
    pub label: Option<String>,
    /// The states of the song it lies between.
    pub before: u64,
    pub after: u64,
}

impl Step {
    fn new(changes: Vec<Change>, label: Option<String>, before: u64, after: u64) -> Step {
        let bytes = changes.iter().map(Change::bytes).sum();
        Step {
            changes,
            bytes,
            label,
            before,
            after,
        }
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
    /// The label of the step being recorded, and whether its caller named it (a name made
    /// from an operation gives way to one that was given).
    label: Option<(String, bool)>,
    /// The state the song is in, and the last number given to one.
    state: u64,
    states: u64,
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
            label: None,
            state: 0,
            states: 0,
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

    /// The state the song is in: equal numbers are equal songs. (While a step is being
    /// recorded it is on its way to another.)
    pub fn state(&self) -> Option<u64> {
        self.open.is_empty().then_some(self.state)
    }

    fn new_state(&mut self) -> u64 {
        self.states += 1;
        self.state = self.states;
        self.state
    }

    /// Names the step being recorded, or the next one: `given` by the caller, or made up.
    pub fn name_step(&mut self, label: String, given: bool) {
        if !self.label.as_ref().is_some_and(|(_, g)| *g || !given) {
            self.label = Some((label, given));
        }
    }

    /// Forgets a name that no step took.
    pub fn unname(&mut self) {
        if self.depth == 0 {
            self.label = None;
        }
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back()?.label.as_deref()
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last()?.label.as_deref()
    }

    /// Forgets the changes at the end of the open group, from `mark` on, that earlier ones of
    /// it cover.
    pub fn drop_covered(&mut self, mark: usize) {
        while self.open.len() > mark {
            let Some((last, held)) = self.open.split_last() else {
                return;
            };
            if !covered(held, last) {
                return;
            }
            self.open.pop();
        }
    }

    /// The label being kept for the step in the making, to put it back.
    pub fn held_label(&self) -> Option<(String, bool)> {
        self.label.clone()
    }

    pub fn put_label(&mut self, label: Option<(String, bool)>) {
        self.label = label;
    }

    /// Closes the open group as an undo step (a new edit ends the redo line).
    pub fn commit(&mut self) {
        self.step += 1;
        let label = self.label.take().map(|(text, _)| text);
        if self.open.is_empty() {
            return;
        }
        self.redo.clear();
        let changes = squeezed(std::mem::take(&mut self.open));
        let before = self.state;
        let step = Step::new(changes, label, before, self.new_state());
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
    /// carries text is kept after it, and a text-less one is not. What else is
    /// swapped whole (a clip, a track's lanes, the strips) is held once too.
    /// The step keeps its label unless the edit that joins it was given one. The
    /// caller has checked that there is a step to join
    /// ([`can_undo`](Self::can_undo)); it has changed the song, whether or not
    /// it recorded anything.
    pub fn join_newest(&mut self, changes: Vec<Change>) {
        // The places in `open` that an edit took note of are none any more.
        self.step += 1;
        let label = self.label.take().filter(|(_, given)| *given);
        let after = self.new_state();
        let Some(top) = self.undo.back_mut() else {
            debug_assert!(false, "an edit joined a step that is not there");
            return;
        };
        top.after = after;
        if let Some((text, _)) = label {
            top.label = Some(text);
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
            if covered(&top.changes, &c) {
                continue;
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

    /// Takes the newest step off: the song goes back to the state before it.
    pub fn pop_undo(&mut self) -> Option<Step> {
        let step = self.undo.pop_back()?;
        self.bytes -= step.bytes;
        self.state = step.before;
        Some(step)
    }

    pub fn pop_redo(&mut self) -> Option<Step> {
        let step = self.redo.pop()?;
        self.state = step.after;
        Some(step)
    }

    /// The step that takes back what undoing one did.
    pub fn push_redo(&mut self, changes: Vec<Change>, of: (Option<String>, u64, u64)) {
        self.redo.push(Step::new(changes, of.0, of.1, of.2));
    }

    pub fn push_undo_keep_redo(&mut self, changes: Vec<Change>, of: (Option<String>, u64, u64)) {
        let step = Step::new(changes, of.0, of.1, of.2);
        self.bytes += step.bytes;
        self.undo.push_back(step);
        self.trim();
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        // (An open group that is forgotten did change the song.)
        if !std::mem::take(&mut self.open).is_empty() {
            self.new_state();
        }
        self.label = None;
        self.step += 1;
        self.depth = 0;
        self.bytes = 0;
    }
}
