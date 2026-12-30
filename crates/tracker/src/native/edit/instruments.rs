//! Instruments: the 130 slots, the patches behind them, and the edits of both.
//!
//! A slot is an instrument when it names a patch (`patchId`, a key of
//! `songPatches`). The patch is the synth's own JSON; it is kept as the TEXT
//! it was read as, shared by `Arc`, and only an edit makes it a decoded
//! [`PatchDoc`]: the first `patch_op` on a slot opens one and keeps it in
//! `work` while the patch is edited, so a knob drag does not parse (or
//! serialise) megabytes per move. The slot's truth is the working document
//! while it is dirty, the text otherwise; a snapshot ([`NativeDoc::song`])
//! writes each dirty document out once and caches it.
//!
//! The undo log sees an instrument edit as one [`Change::Slot`] (the slot and
//! the text of its patch, swapped): a patch is never copied, and undo puts back
//! the very text the edit replaced.

use std::sync::Arc;

use cubed_dsp::live::ParamEdit;
use cubed_dsp::patch_edit::PatchDoc;
use serde_json::{json, Value};

use super::fields::counted;
use super::history::Change;
use super::lanes::Remap;
use super::reads::Sound;
use super::{tempo_number, Changes, NativeDoc};
use crate::edit::json::Res;
use crate::native::{parse_instrument, NativeSlot, NativeSong, SLOT_COUNT, TICKS_PER_ROW};

/// A patch opened for reading or editing.
#[derive(Debug)]
pub(crate) struct PatchWork {
    pub doc: PatchDoc,
    /// The document is newer than the text in the song.
    pub dirty: bool,
    /// The document written out (valid until the next edit).
    pub frozen: Option<Arc<str>>,
    /// How it is played, once an edit of this document changed that.
    pub sound: Option<Arc<Sound>>,
    /// The change in the open step's log that puts the patch back to what it was
    /// before this document was changed, if one was recorded for it.
    pub cover: Option<Cover>,
}

/// A patch decoded for a read (`patch_query`): ONE at most, whatever was read, so that asking
/// several questions of a patch parses it once but reading every patch of a song of large
/// patches one after the other does not keep them all decoded. It is valid while the slot's
/// text is the very `Arc` it was decoded from (every edit, undo and redo of the patch puts
/// another text there).
#[derive(Debug)]
pub(crate) struct Queried {
    pub index: usize,
    pub text: Arc<str>,
    pub doc: PatchDoc,
}

/// A position in the log of the step being made (`History::open`), taken in
/// the step `step`: the change the patch edits made since the document was
/// opened are undone by (a slot swap that holds the patch's text, or that
/// removes the patch it made). A working document is dropped whenever any
/// change of its slot is applied, so a cover that is still there covers every
/// edit made since it was recorded.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cover {
    pub step: u64,
    pub pos: usize,
}

/// The last edit that carried a `group` and changed something, to join the next one to it.
#[derive(Clone, Debug)]
pub(crate) struct EditGroup {
    /// The slot, for a patch op or a `set_instrument`: those join only an edit of the same
    /// instrument.
    pub slot: Option<usize>,
    pub key: String,
    /// The document's revision after that edit: any other edit moves it.
    pub revision: u64,
}

/// What `instruments()` shows of a patch.
#[derive(Debug)]
pub(crate) struct Summary {
    voices: usize,
    gain: f64,
    macros: [f64; 4],
    routes: Vec<Value>,
    effect_routes: Vec<Value>,
    nodes: Vec<Value>,
    effects: Vec<String>,
    has_assets: bool,
}

fn summarize(doc: &PatchDoc) -> Summary {
    let nodes = doc.nodes();
    let name_of = |id: &str| {
        nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| {
                if n.name.is_empty() {
                    n.type_name.clone()
                } else {
                    n.name.clone()
                }
            })
            .unwrap_or_default()
    };
    let routes = doc.macro_routes().into_iter().map(|r| {
        json!({
            "macro": r.macro_index,
            "target": r.target_id,
            "target_name": name_of(&r.target_id),
            "port": r.target_port.name(),
            "amount": r.amount,
        })
    });
    let effect_routes = doc.macro_effects().into_iter().map(|r| {
        json!({
            "macro": r.macro_index,
            "target": r.target_id,
            "target_name": name_of(&r.target_id),
            "param": r.param,
            "from": short(r.ends[0]),
            "to": short(r.ends[1]),
        })
    });
    let (routes, effect_routes) = (routes.collect(), effect_routes.collect());
    let effects = doc
        .effects()
        .into_iter()
        .filter(|e| {
            doc.get_param(&e.id, "active")
                .map(|v| v.as_bool().unwrap_or(true))
                .unwrap_or(false)
        })
        .map(|e| {
            if e.name.is_empty() {
                e.type_name
            } else {
                e.name
            }
        })
        .collect();
    let m = doc.macro_values();
    Summary {
        voices: doc.voice_count(),
        gain: short(doc.instrument_gain()),
        macros: [short(m[0]), short(m[1]), short(m[2]), short(m[3])],
        routes,
        effect_routes,
        nodes: nodes
            .iter()
            .map(|n| json!({"id": n.id, "type": n.type_name, "name": n.name}))
            .collect(),
        effects,
        has_assets: doc.value()["audioAssets"]
            .as_object()
            .is_some_and(|a| !a.is_empty()),
    }
}

pub(super) fn filled_id(slot: &NativeSlot) -> Option<&str> {
    slot.patch_id.as_deref().filter(|id| !id.is_empty())
}

/// The `n` of a patch id `patch_studio_<n>`, the ids this layer makes. Other
/// ids (a patch brings its own: `patch_<32 hex digits>` ends in digits too)
/// do not count, so the ids made here are the same every time. A number of
/// more than 18 digits is not one this layer made (a file or a patch can say
/// anything, `patch_studio_18446744073709551615` too) and does not count:
/// the next number cannot overflow.
fn studio_number(id: &str) -> Option<u64> {
    id.strip_prefix(STUDIO_ID_PREFIX)
        .filter(|n| (1..=18).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
}

const STUDIO_ID_PREFIX: &str = "patch_studio_";

/// An f32 as the f64 with the digits it is written with: the patch holds its
/// gain and its macros as f32, and `0.7f32 as f64` is 0.699999988079071, which
/// is not what a file or a panel should say.
pub(crate) fn short(v: f32) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    format!("{v}").parse().unwrap_or(v as f64)
}

/// A patch's JSON with `metadata.id` replaced. Total: a patch from outside may
/// carry a `metadata` that is no object (`PatchDoc` accepts one, and indexing a
/// number or a string with a key panics), which gets the plain metadata
/// `PatchDoc` itself would make for a patch that has none.
fn with_id(doc: PatchDoc, id: &str) -> Res<PatchDoc> {
    let mut value = doc.into_value();
    match value.get_mut("metadata").and_then(Value::as_object_mut) {
        Some(meta) => {
            meta.insert("id".into(), json!(id));
        }
        None => value["metadata"] = json!({"id": id, "name": "Patch", "version": 1}),
    }
    PatchDoc::from_value(value)
}

/// What an instrument edit changes besides the patch.
#[derive(Default)]
struct Fill<'a> {
    name: Option<&'a str>,
    bank_name: Option<&'a str>,
    volume: Option<f64>,
    /// Give the patch an id of its own whatever `metadata.id` says.
    fresh: bool,
}

/// What `set_instrument` does.
#[derive(Clone, Debug, Default)]
pub struct InstrumentEdit {
    pub name: Option<String>,
    /// The slot's volume, 0-2 (clamped).
    pub volume: Option<f64>,
    /// A patch as JSON text: it fills the slot.
    pub patch_json: Option<String>,
    pub bank_name: Option<String>,
    /// Edits with the same `group` in a row join one undo step.
    pub group: Option<String>,
}

/// What an instrument edit did.
#[derive(Clone, Debug, PartialEq)]
pub struct InstrumentResult {
    pub instrument: usize,
    pub patch_id: Option<String>,
    /// What `PatchDoc::validate` says about a patch put into the slot.
    pub warnings: Vec<String>,
    pub volume: f64,
    /// What a new patch made of the lanes that move the instrument's parameters.
    pub lanes: Remap,
}

impl InstrumentResult {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "instrument": self.instrument,
            "patch_id": self.patch_id,
            "warnings": self.warnings,
            "volume": self.volume,
        });
        self.lanes.add_to(&mut v);
        v
    }
}

fn volume_value(v: f64) -> Res<f64> {
    if !v.is_finite() {
        return Err(format!("a slot volume is 0-2, not {v}"));
    }
    Ok(v.clamp(0.0, 2.0))
}

impl NativeDoc {
    // ----- addressing ---------------------------------------------------------------

    /// The position in the slot list of the slot a cell names `n`.
    pub(crate) fn slot_at(&self, n: usize) -> Res<usize> {
        if !(1..=SLOT_COUNT).contains(&n) {
            return Err(format!("instrument {n} does not exist (1-{SLOT_COUNT})"));
        }
        self.song
            .slot_index(n as u32)
            .ok_or_else(|| format!("instrument {n} does not exist"))
    }

    pub(super) fn filled_slot(&self, n: usize) -> Res<usize> {
        let index = self.slot_at(n)?;
        if !self.song.slots[index].is_filled() || self.slot_text(index).is_none() {
            return Err(format!(
                "instrument {n} has no patch (set_instrument or add_instrument gives it one)"
            ));
        }
        Ok(index)
    }

    /// The text of a slot's patch in the song (stale while it is being edited).
    pub(super) fn slot_text(&self, index: usize) -> Option<&Arc<str>> {
        self.song.patch(filled_id(&self.song.slots[index])?)
    }

    /// The lowest numbered slot that is empty (no patch, no name).
    fn lowest_empty(&self) -> Res<usize> {
        self.song
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                (1..=SLOT_COUNT as u32).contains(&s.slot)
                    && !s.is_filled()
                    && s.instrument_name.is_empty()
                    && s.patch_name.is_empty()
            })
            .min_by_key(|(_, s)| s.slot)
            .map(|(i, _)| i)
            .ok_or_else(|| format!("all {SLOT_COUNT} instrument slots are in use"))
    }

    // ----- the working patch ------------------------------------------------------------

    /// Opens the slot's patch as a document (kept in `work`).
    fn ensure_work(&self, index: usize) -> Res<()> {
        if self.work.borrow().contains_key(&index) {
            return Ok(());
        }
        let n = self.song.slots[index].slot;
        let text = self
            .slot_text(index)
            .ok_or_else(|| format!("instrument {n} has no patch"))?;
        let doc = PatchDoc::from_json(text).map_err(|e| format!("instrument {n}: {e}"))?;
        self.work.borrow_mut().insert(
            index,
            PatchWork {
                doc,
                dirty: false,
                frozen: None,
                sound: None,
                cover: None,
            },
        );
        // The working document answers reads of this slot from now on: the read copy of it
        // would only be a second decoded patch.
        let mut queried = self.queried.borrow_mut();
        if queried.as_ref().is_some_and(|q| q.index == index) {
            *queried = None;
        }
        Ok(())
    }

    /// Writes a dirty working patch into the song's patch list (it stays open).
    pub(crate) fn freeze_slot(&mut self, index: usize) {
        let Some(id) = filled_id(&self.song.slots[index]).map(str::to_owned) else {
            return;
        };
        let work = self.work.get_mut();
        let Some(w) = work.get_mut(&index).filter(|w| w.dirty) else {
            return;
        };
        let text = w
            .frozen
            .get_or_insert_with(|| Arc::from(w.doc.to_json()))
            .clone();
        w.dirty = false;
        if let Some(entry) = self.song.patches.iter_mut().find(|(k, _)| *k == id) {
            entry.1 = text;
        }
    }

    /// Puts the working patches' text into a copy of the song.
    pub(crate) fn overlay_frozen(&self, song: &mut NativeSong) {
        let mut work = self.work.borrow_mut();
        for (&index, w) in work.iter_mut().filter(|(_, w)| w.dirty) {
            let Some(id) = song.slots.get(index).and_then(filled_id).map(str::to_owned) else {
                continue;
            };
            let text = w
                .frozen
                .get_or_insert_with(|| Arc::from(w.doc.to_json()))
                .clone();
            if let Some(entry) = song.patches.iter_mut().find(|(k, _)| *k == id) {
                entry.1 = text;
            }
        }
    }

    /// The patch of instrument `n` as JSON text, as edited.
    pub fn patch_json(&self, n: usize) -> Res<Arc<str>> {
        let index = self.filled_slot(n)?;
        if let Some(w) = self.work.borrow_mut().get_mut(&index).filter(|w| w.dirty) {
            return Ok(w
                .frozen
                .get_or_insert_with(|| Arc::from(w.doc.to_json()))
                .clone());
        }
        self.slot_text(index)
            .cloned()
            .ok_or_else(|| format!("instrument {n} has no patch"))
    }

    /// A question about an instrument's patch (`PatchDoc::query`: sample
    /// peaks, wavetable previews, ...). Reads only: nothing is rebuilt.
    ///
    /// A patch that is being edited answers from its working document. Any other is decoded
    /// for the question and kept (one decoded copy at most, replaced by the next patch
    /// read), not opened as a working document: reading many large patches one
    /// after the other leaves at most one decoded behind.
    pub fn patch_query(&self, n: usize, question: &Value) -> Res<Value> {
        self.with_patch(n, |doc| doc.query(question))?
    }

    /// Reads instrument `n`'s patch, decoded as for [`patch_query`](Self::patch_query). `f` must
    /// ask nothing of the document.
    pub(super) fn with_patch<T>(&self, n: usize, f: impl FnOnce(&PatchDoc) -> T) -> Res<T> {
        let index = self.filled_slot(n)?;
        if let Some(w) = self.work.borrow().get(&index) {
            return Ok(f(&w.doc));
        }
        let text = self
            .slot_text(index)
            .ok_or_else(|| format!("instrument {n} has no patch"))?;
        let mut queried = self.queried.borrow_mut();
        if !queried
            .as_ref()
            .is_some_and(|q| q.index == index && Arc::ptr_eq(&q.text, text))
        {
            let doc = PatchDoc::from_json(text).map_err(|e| format!("instrument {n}: {e}"))?;
            *queried = Some(Queried {
                index,
                text: text.clone(),
                doc,
            });
        }
        queried.as_ref().map_or_else(
            || Err(format!("instrument {n} has no patch")),
            |q| Ok(f(&q.doc)),
        )
    }

    /// The voices the patch in slot `index` says it plays with.
    pub(super) fn voices_of(&self, index: usize) -> usize {
        self.summary(index).map_or(8, |s| s.voices)
    }

    /// A patch's text as a copy with an id of its own: (the id, the text).
    pub(super) fn own_copy(&self, text: &str) -> Res<(String, String)> {
        let fresh = self.fresh_patch_id();
        let doc = with_id(PatchDoc::from_json(text)?, &fresh)?;
        Ok((fresh, doc.to_json()))
    }

    /// How many patches are held decoded: the working documents (the patches being
    /// edited) and the one a read keeps.
    pub(crate) fn decoded_patches(&self) -> usize {
        self.work.borrow().len() + usize::from(self.queried.borrow().is_some())
    }

    /// Whether the patch in a slot has a node that plays recordings and the live input.
    pub(super) fn hears_input(&self, index: usize) -> bool {
        let is_input = |n: &Value| n["type"] == cubed_dsp::modules::HEARS;
        self.summary(index)
            .is_some_and(|s| s.nodes.iter().any(is_input))
    }

    /// The summary of a slot's patch, cached while its text is the same `Arc`.
    fn summary(&self, index: usize) -> Option<Arc<Summary>> {
        if let Some(w) = self.work.borrow().get(&index) {
            return Some(Arc::new(summarize(&w.doc)));
        }
        let text = self.slot_text(index)?;
        if let Some((held, s)) = self.summaries.borrow().get(&index) {
            if Arc::ptr_eq(held, text) {
                return Some(s.clone());
            }
        }
        let doc = PatchDoc::from_json(text).ok()?;
        let s = Arc::new(summarize(&doc));
        self.summaries
            .borrow_mut()
            .insert(index, (text.clone(), s.clone()));
        Some(s)
    }

    /// The size of the patch in slot `index` as the next snapshot writes it: a
    /// patch being edited is written out here (once: it is cached until the
    /// next edit), not measured as the stale text the song still holds.
    fn patch_len(&self, index: usize) -> Option<usize> {
        let stale = self.slot_text(index)?;
        Some(
            match self.work.borrow_mut().get_mut(&index).filter(|w| w.dirty) {
                Some(w) => w
                    .frozen
                    .get_or_insert_with(|| Arc::from(w.doc.to_json()))
                    .len(),
                None => stale.len(),
            },
        )
    }

    /// The size of all the song's patches as a snapshot writes them.
    pub(crate) fn patch_bytes(&self) -> usize {
        let dirty: Vec<usize> = self
            .work
            .borrow()
            .iter()
            .filter(|(_, w)| w.dirty)
            .map(|(&index, _)| index)
            .collect();
        let mut total: usize = self.song.patches.iter().map(|(_, t)| t.len()).sum();
        for index in dirty {
            if let (Some(stale), Some(now)) = (self.slot_text(index), self.patch_len(index)) {
                total = total.saturating_sub(stale.len()).saturating_add(now);
            }
        }
        total
    }

    // ----- reads ------------------------------------------------------------------------------

    /// How many cells name each slot, and how many clips and tracks of recordings play it (`[0]`
    /// unused).
    fn uses(&self) -> [usize; SLOT_COUNT + 1] {
        let mut uses = [0usize; SLOT_COUNT + 1];
        for t in self.audio().iter().flat_map(|a| &a.tracks) {
            uses[(t.slot as usize).min(SLOT_COUNT)] += 1;
        }
        for p in &self.song.patterns {
            for t in &p.tracks {
                if let Some(clip) = &t.clip {
                    uses[(clip.instrument as usize).min(SLOT_COUNT)] += 1;
                }
                for e in &t.entries {
                    if e.row_index().is_some_and(|r| r < p.rows) {
                        if let Some(n) = e.instrument.as_deref().and_then(parse_instrument) {
                            if (1..=SLOT_COUNT as u16).contains(&n) {
                                uses[n as usize] += 1;
                            }
                        }
                    }
                }
            }
        }
        uses
    }

    fn slot_json(&self, index: usize, uses: usize) -> Value {
        let slot = &self.song.slots[index];
        let name = if slot.instrument_name.is_empty() {
            &slot.patch_name
        } else {
            &slot.instrument_name
        };
        let mut v = json!({
            "n": slot.slot,
            "instrument": slot.slot,
            "name": name,
            "patch_name": slot.patch_name,
            "patch_id": slot.patch_id,
            "bank_name": slot.bank_name,
            "volume": slot.volume_f64(),
            "uses": uses,
            "instrument_type": slot.instrument_type,
            "instrument_format": slot.instrument_format,
            "source": slot.source,
        });
        let Some(text) = self.slot_text(index) else {
            v["empty"] = json!(!slot.is_filled());
            return v;
        };
        v["patch_bytes"] = json!(self.patch_len(index).unwrap_or(text.len()));
        if let Some(s) = self.summary(index) {
            v["gain"] = json!(s.gain);
            v["voices"] = json!(s.voices);
            v["has_assets"] = json!(s.has_assets);
            v["macros"] = json!(s.macros);
            v["routes"] = Value::Array(s.routes.clone());
            v["effect_routes"] = Value::Array(s.effect_routes.clone());
            v["nodes"] = Value::Array(s.nodes.clone());
            v["effects"] = json!(s.effects);
        }
        v
    }

    /// The instruments in use: `{"instruments": [{"n", "instrument", "name",
    /// "patch_name", "patch_id", "bank_name", "volume" (the slot's, 0-2),
    /// "gain" (the patch's instrumentGain, shown only: songs ignore it),
    /// "voices", "uses" (cells that name it, clips and tracks of recordings that play it), "patch_bytes", "has_assets",
    /// "instrument_type", "instrument_format", "source", "macros" [4 values],
    /// "routes" [{"macro", "target", "target_name", "port", "amount"}],
    /// "effect_routes" [{"macro", "target", "target_name", "param", "from", "to"}],
    /// "nodes" [{"id", "type", "name"}], "effects" [names of active effects]}]}`.
    /// Never the patch text (it is megabytes: [`patch_json`](Self::patch_json)).
    pub fn instruments(&self) -> Value {
        let uses = self.uses();
        let list: Vec<Value> = self
            .song
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_filled())
            .map(|(i, s)| self.slot_json(i, uses.get(s.slot as usize).copied().unwrap_or(0)))
            .collect();
        json!({ "instruments": list })
    }

    /// One instrument, as `instruments()` lists it (an empty slot has `"empty": true`).
    pub fn instrument(&self, n: usize) -> Res<Value> {
        let index = self.slot_at(n)?;
        Ok(self.slot_json(index, self.uses()[n]))
    }

    /// What is wrong with the song as a file and as a score (the first 20 of
    /// each kind). An empty list is a song that saves and plays what it says.
    pub fn validate(&self) -> Vec<String> {
        const MAX: usize = 20;
        let mut out: Vec<String> = Vec::new();
        let song = &self.song;
        let mut add = |kind: &mut usize, text: String| {
            if *kind < MAX {
                out.push(text);
            }
            *kind += 1;
        };
        let (mut patches, mut cells, mut texts, mut past, mut dups, mut shape) = (0, 0, 0, 0, 0, 0);
        let (mut kept, mut dead) = (0, 0);
        for (i, slot) in song.slots.iter().enumerate() {
            let n = slot.slot;
            if let Some(id) = filled_id(slot) {
                match song.patch(id) {
                    None => add(
                        &mut patches,
                        format!("instrument {n}: patchId '{id}' has no patch in songPatches"),
                    ),
                    Some(text) => {
                        let problems = match self.work.borrow().get(&i) {
                            Some(w) => w.doc.validate(),
                            None => match PatchDoc::from_json(text) {
                                Ok(doc) => doc.validate(),
                                Err(e) => vec![e],
                            },
                        };
                        let sound = self.sound(i);
                        let more = sound.iter().flat_map(|s| s.problems.iter().cloned());
                        for p in problems.into_iter().chain(more) {
                            add(&mut patches, format!("instrument {n}: {p}"));
                        }
                    }
                }
            }
        }
        for n in song.duplicate_slot_numbers() {
            add(
                &mut shape,
                format!("two slots are numbered {n}: only the first can be named by a cell"),
            );
        }
        for id in &song.sequence {
            if song.pattern_index(id).is_none() {
                add(
                    &mut shape,
                    format!("the order list names pattern '{id}', which does not exist"),
                );
            }
        }
        if song.track_count() > super::MAX_TRACKS {
            add(
                &mut shape,
                format!(
                    "{} tracks (at most {})",
                    song.track_count(),
                    super::MAX_TRACKS
                ),
            );
        }
        if song.patterns.len() > super::MAX_PATTERNS || song.sequence.len() > super::MAX_ORDERS {
            add(&mut shape, "too many patterns or order entries".to_owned());
        }
        if let Some(why) = song.kept_studio().and_then(|k| k.why()) {
            add(
                &mut kept,
                format!("the song's studio (faders, output) cannot be read ({why}) and is kept but not used"),
            );
        }
        if let Some(why) = song.kept_tab().and_then(|k| k.why()) {
            add(
                &mut kept,
                format!("the fretboards of the song's tracks cannot be read ({why}) and are kept but not used"),
            );
        }
        let mut effects = 0;
        for problem in self.effect_problems() {
            add(&mut effects, problem);
        }
        let mut audio = 0;
        for problem in self.audio_problems() {
            add(&mut audio, problem);
        }
        for (pi, p) in song.patterns.iter().enumerate() {
            if let Some(why) = p.meter_kept.as_ref().and_then(|k| k.why()) {
                add(
                    &mut kept,
                    format!(
                        "pattern {pi}: its meter cannot be read ({why}) and is kept but not used"
                    ),
                );
            }
            for (ti, t) in p.tracks.iter().enumerate() {
                let place = format!("pattern {pi}, track {ti}");
                if let Some(why) = t.kept_clip().and_then(|k| k.why()) {
                    add(
                        &mut kept,
                        format!(
                            "{place}: its clip cannot be read ({why}) and is kept but not played"
                        ),
                    );
                }
                if let Some(why) = t.kept_lanes().and_then(|k| k.why()) {
                    add(
                        &mut kept,
                        format!(
                            "{place}: its lanes cannot be read ({why}) and are kept but not played"
                        ),
                    );
                }
                let ticks = p.rows * TICKS_PER_ROW;
                if let Some(clip) = &t.clip {
                    let n = clip.instrument;
                    let filled = song
                        .slot_index(n as u32)
                        .is_some_and(|i| song.slots[i].is_filled());
                    if !filled {
                        add(
                            &mut cells,
                            format!("{place}: its clip plays instrument {n}, an empty slot (it plays nothing)"),
                        );
                    }
                    if let Some(why) = &clip.lost_play {
                        add(
                            &mut kept,
                            format!("{place}: how some of its notes are played cannot be read ({why}): they are played plainly"),
                        );
                    }
                    let beyond = clip.beyond(ticks);
                    if beyond > 0 {
                        add(
                            &mut past,
                            format!(
                                "{place}: {} of its clip past the end of the pattern, never played",
                                counted(beyond, "note")
                            ),
                        );
                    }
                }
                for (_, k) in t.lanes.iter().flat_map(|l| &l.kept) {
                    let target = k.target();
                    let of = if target.is_empty() {
                        String::new()
                    } else {
                        format!(" for {target}")
                    };
                    add(
                        &mut kept,
                        format!(
                            "{place}: a lane{of} cannot be read ({}) and is kept but not played",
                            k.why().unwrap_or("it says nothing")
                        ),
                    );
                }
                for lane in t.lanes.iter().flat_map(|l| &l.list) {
                    if let Some(why) = self.lane_problem(pi, ti, &lane.target) {
                        add(
                            &mut dead,
                            format!("{place}: the lane for {} does nothing ({why})", lane.target),
                        );
                    }
                    let beyond = lane
                        .points
                        .iter()
                        .filter(|p| p.tick as u32 >= ticks)
                        .count();
                    if beyond > 0 {
                        add(
                            &mut past,
                            format!(
                                "{place}: {} of its lane for {} past the end of the pattern",
                                counted(beyond, "point"),
                                lane.target
                            ),
                        );
                    }
                }
                let mut seen = std::collections::HashSet::new();
                for e in &t.entries {
                    let place = |row: &str| format!("pattern {pi}, row {row}, track {ti}");
                    let Some(r) = e.row_index() else {
                        add(
                            &mut shape,
                            format!(
                                "pattern {pi}, track {ti}: an entry has the row {:?}, which no row matches",
                                e.row.as_ref().map(ToString::to_string)
                            ),
                        );
                        continue;
                    };
                    if r >= p.rows {
                        add(
                            &mut past,
                            format!(
                                "{}: past the end of the pattern ({} rows), never played",
                                place(&r.to_string()),
                                p.rows
                            ),
                        );
                        continue;
                    }
                    if !seen.insert(r) {
                        add(
                            &mut dups,
                            format!(
                                "{}: more than one entry on the row (the last plays)",
                                place(&r.to_string())
                            ),
                        );
                    }
                    if let Some(text) = e.note.as_deref().filter(|s| !s.trim().is_empty()) {
                        if crate::native::parse_note(text) == crate::native::NativeNote::None {
                            add(
                                &mut texts,
                                format!(
                                    "{}: note '{text}' is no note (it plays nothing)",
                                    place(&r.to_string())
                                ),
                            );
                        }
                    }
                    if let Some(text) = e.volume.as_deref().filter(|s| !s.trim().is_empty()) {
                        if crate::native::parse_volume(text).is_none() {
                            add(
                                &mut texts,
                                format!("{}: volume '{text}' is no volume", place(&r.to_string())),
                            );
                        }
                    }
                    for text in [&e.macro_, &e.macro2].into_iter().flatten() {
                        if let Some(why) = super::view::effect_problem(text) {
                            add(&mut texts, format!("{}: {why}", place(&r.to_string())));
                        }
                    }
                    if let Some(k) = e.instrument.as_deref().and_then(parse_instrument) {
                        let named = song
                            .slot_index(k as u32)
                            .map(|si| &song.slots[si])
                            .filter(|s| s.is_filled());
                        if k != 0 && named.is_none() {
                            add(
                                &mut cells,
                                format!(
                                    "{}: instrument {k:02} is an empty slot (it plays nothing)",
                                    place(&r.to_string())
                                ),
                            );
                        }
                    }
                }
            }
        }
        out
    }

    // ----- instrument edits ---------------------------------------------------------------------

    fn fresh_patch_id(&self) -> String {
        let max = self
            .song
            .patches
            .iter()
            .map(|(k, _)| k.as_str())
            .chain(self.song.slots.iter().filter_map(|s| s.patch_id.as_deref()))
            .filter_map(studio_number)
            .max()
            .unwrap_or(0);
        let mut n = max + 1;
        loop {
            let id = format!("{STUDIO_ID_PREFIX}{n}");
            if !self.song.patches.iter().any(|(k, _)| *k == id) {
                return id;
            }
            n += 1;
        }
    }

    /// Whether the patch id `id` may be put into slot `index`: no other slot
    /// has it, and the song has no patch of that name unless it is this slot's
    /// own patch (one a slot names that the song does not hold is no patch).
    fn id_free_for(&self, index: usize, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        let own = filled_id(&self.song.slots[index]) == Some(id);
        let elsewhere = self
            .song
            .slots
            .iter()
            .enumerate()
            .any(|(i, s)| i != index && s.patch_id.as_deref() == Some(id));
        let held = self.song.patches.iter().any(|(k, _)| k == id);
        // The slot's own id is the patch's only when the song holds a text under it: a slot
        // whose `patchId` names nothing is silent, and a text put under that name would stay
        // in the file when the edit is undone (the undo of an insert cannot know it was one).
        // That slot takes a fresh id like any slot that meets an id it cannot have.
        !elsewhere && held == own
    }

    /// Fills slot `index` with a patch: the slot's fields as this layer
    /// writes them (`source` "song", `instrumentType` "synth",
    /// `instrumentFormat` "native"), the patch's id its own, the volume as
    /// told, else (R4) from the patch's `instrumentGain` when the slot has no
    /// volume yet, else the slot's own. Records one slot change.
    fn fill_slot(&mut self, index: usize, mut doc: PatchDoc, fill: &Fill) -> Res<String> {
        let current = self.song.slots[index].clone();
        let meta_id = doc.value()["metadata"]["id"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let id = if !fill.fresh && self.id_free_for(index, &meta_id) {
            meta_id
        } else {
            let fresh = self.fresh_patch_id();
            doc = with_id(doc, &fresh)?;
            fresh
        };
        let patch_name = doc.name();
        // R4: a song ignores the patch's `instrumentGain`, so when the slot has no
        // volume yet the level moves to the slot (a gain of 1 is the default and
        // writes nothing). A slot that has a volume keeps it: it is what the user
        // set, and what the patch says is only shown. A volume named wins.
        let volume = match fill.volume {
            Some(v) => Some(volume_value(v)?),
            // (A patch that says how it is played has its level there.)
            None if doc.value()["playing"]["gain"].is_number() => None,
            None if current.volume.is_none() => {
                let gain = doc.instrument_gain();
                Some(if gain.is_finite() {
                    short(gain).clamp(0.0, 2.0)
                } else {
                    1.0
                })
            }
            None => None,
        };
        let mut slot = current.clone();
        slot.bank_id = None;
        slot.bank_name = fill.bank_name.unwrap_or("Song").to_owned();
        slot.patch_id = Some(id.clone());
        slot.instrument_name = match fill.name {
            Some(n) => n.to_owned(),
            None if !current.instrument_name.is_empty() => current.instrument_name.clone(),
            None => patch_name.clone(),
        };
        slot.patch_name = patch_name;
        slot.source = Some("song".to_owned());
        slot.instrument_type = Some("synth".to_owned());
        slot.instrument_format = Some("native".to_owned());
        slot.volume = match volume {
            Some(v) if v == 1.0 && current.volume.is_none() => None, // the default: nothing to write
            Some(v) => Some(tempo_number(v)),
            None => current.volume.clone(),
        };
        let text: Arc<str> = Arc::from(doc.to_json());
        let pos = self
            .song
            .patches
            .iter()
            .position(|(k, _)| *k == id)
            .unwrap_or(self.song.patches.len());
        self.change(Change::Slot {
            index,
            slot: Box::new(slot),
            text: Some((pos, text)),
        });
        Ok(id)
    }

    /// The result of an instrument edit as the slot stands.
    fn instrument_result(&self, index: usize, warnings: Vec<String>) -> InstrumentResult {
        let slot = &self.song.slots[index];
        InstrumentResult {
            instrument: slot.slot as usize,
            patch_id: slot.patch_id.clone().filter(|id| !id.is_empty()),
            warnings,
            volume: slot.volume_f64(),
            lanes: Remap::default(),
        }
    }

    /// Whether `group` continues the last grouped edit (of the slot at `index`, for an edit
    /// of an instrument): nothing was done since, and the step that edit made is the newest
    /// one.
    pub(crate) fn joins(&self, index: Option<usize>, group: Option<&str>) -> bool {
        self.history.can_undo()
            && group.is_some_and(|key| {
                self.group.as_ref().is_some_and(|g| {
                    (index.is_none() || g.slot.is_none() || g.slot == index)
                        && g.key == key
                        && g.revision == self.revision
                })
            })
    }

    /// Remembers a grouped edit so the next one with the same key joins it.
    /// An edit that changed nothing (the revision is still `before`) made no
    /// step and is no part of any group: what was remembered stays.
    pub(crate) fn remember_group(
        &mut self,
        index: Option<usize>,
        group: Option<&str>,
        before: u64,
    ) {
        if self.revision == before {
            return;
        }
        self.group = match group {
            Some(key) if self.history.depth == 0 => Some(EditGroup {
                slot: index,
                key: key.to_owned(),
                revision: self.revision,
            }),
            _ => None,
        };
    }

    /// Changes a slot: its name, its volume (0-2), and/or the patch in it
    /// (JSON text, validated: what `PatchDoc::validate` finds is returned as
    /// `warnings`, the edit still happens; text that is no patch refuses it).
    /// A patch without a `volume` sets the slot's volume to its
    /// `instrumentGain` (0-2) when the slot has no volume yet (R4: a song
    /// ignores the patch's gain, so the level moves to the slot); a slot that
    /// has one keeps it, and a `volume` named wins; a patch whose `playing`
    /// has a `gain` has its level there, and the slot's volume stays. Edits that
    /// name the same `group` one after the other are one undo step.
    ///
    /// Lanes that move parameters of the old patch go to the same ones of the
    /// new (`lanes` in the result says which, and which found none).
    pub fn set_instrument(
        &mut self,
        n: usize,
        edit: &InstrumentEdit,
    ) -> Res<(InstrumentResult, Changes)> {
        let index = self.slot_at(n)?;
        let parsed = match &edit.patch_json {
            Some(text) => {
                let doc = PatchDoc::from_json(text)?;
                let mut warnings = doc.validate();
                warnings.extend(Sound::read(text).problems);
                Some((doc, warnings))
            }
            None => None,
        };
        if let Some(v) = edit.volume {
            volume_value(v)?;
        }
        let group = edit.group.as_deref();
        let join = self.joins(Some(index), group);
        let number = self.song.slots[index].slot as u8;
        let run = |d: &mut NativeDoc| -> Res<(Vec<String>, Remap)> {
            let mut warnings = Vec::new();
            let mut remap = Remap::default();
            if let Some((doc, w)) = parsed {
                warnings = w;
                let old = d.parts_with_lanes(number);
                d.fill_slot(
                    index,
                    doc,
                    &Fill {
                        name: edit.name.as_deref(),
                        bank_name: edit.bank_name.as_deref(),
                        volume: edit.volume,
                        fresh: false,
                    },
                )?;
                if let Some(old) = old {
                    remap = d.lanes_follow_patch(number, &old);
                }
            } else {
                let mut slot = d.song.slots[index].clone();
                if let Some(name) = &edit.name {
                    slot.instrument_name = name.clone();
                }
                if let Some(bank) = &edit.bank_name {
                    slot.bank_name = bank.clone();
                }
                if let Some(v) = edit.volume {
                    slot.volume = Some(tempo_number(volume_value(v)?));
                }
                if slot != d.song.slots[index] {
                    d.change(Change::Slot {
                        index,
                        slot: Box::new(slot),
                        text: None,
                    });
                }
            }
            Ok((warnings, remap))
        };
        let before = self.revision;
        let ((warnings, lanes), changes) = if join {
            self.joined(run)?
        } else {
            self.edit(run)?
        };
        self.remember_group(Some(index), group, before);
        let mut result = self.instrument_result(index, warnings);
        result.lanes = lanes;
        Ok((result, changes))
    }

    /// Fills the lowest empty slot with a patch (a plain one-oscillator voice
    /// named `name` when none is given). Returns the slot, its patch id and
    /// the patch's warnings.
    pub fn add_instrument(
        &mut self,
        name: Option<&str>,
        patch_json: Option<&str>,
        bank_name: Option<&str>,
        volume: Option<f64>,
    ) -> Res<(InstrumentResult, Changes)> {
        let index = self.lowest_empty()?;
        let number = self.song.slots[index].slot;
        let (doc, fresh) = match patch_json {
            Some(text) => (PatchDoc::from_json(text)?, false),
            None => (
                PatchDoc::new(name.unwrap_or(&format!("Instrument {number}"))),
                true,
            ),
        };
        let mut warnings = doc.validate();
        warnings.extend(patch_json.map_or_else(Vec::new, |text| Sound::read(text).problems));
        let ((), changes) = self.edit(|d| {
            d.fill_slot(
                index,
                doc,
                &Fill {
                    name,
                    bank_name,
                    volume,
                    fresh,
                },
            )?;
            Ok(())
        })?;
        Ok((self.instrument_result(index, warnings), changes))
    }

    /// Empties a slot (the number stays: slots never renumber).
    pub fn clear_instrument(&mut self, n: usize) -> Res<Changes> {
        let index = self.slot_at(n)?;
        let ((), changes) = self.edit(|d| {
            let empty = NativeSlot::empty(d.song.slots[index].slot);
            if empty != d.song.slots[index] {
                d.change(Change::Slot {
                    index,
                    slot: Box::new(empty),
                    text: None,
                });
            }
            Ok(())
        })?;
        Ok(changes)
    }

    /// Empties a slot, refused while a cell names it or a clip plays it unless `force`.
    pub fn remove_instrument(&mut self, n: usize, force: bool) -> Res<Changes> {
        self.slot_at(n)?;
        let used = self.uses()[n];
        let clips = self
            .song
            .patterns
            .iter()
            .flat_map(|p| &p.tracks)
            .filter_map(|t| t.clip.as_ref())
            .filter(|c| c.instrument as usize == n)
            .count();
        let tracks = self.audio().into_iter().flat_map(|a| &a.tracks);
        let tracks = tracks.filter(|t| t.slot as usize == n).count();
        if used > 0 && !force {
            let cells = used.saturating_sub(clips + tracks);
            let users = [(cells, "cell"), (clips, "clip"), (tracks, "audio track")]
                .into_iter()
                .filter(|(n, _)| *n > 0)
                .map(|(n, what)| counted(n, what))
                .collect::<Vec<_>>();
            return Err(format!(
                "instrument {n} is used by {} (pass force to remove it anyway)",
                users.join(" and ")
            ));
        }
        self.clear_instrument(n)
    }

    /// Copies an instrument into `to` (the lowest empty slot by default): the
    /// copy has its own patch id.
    pub fn copy_instrument(
        &mut self,
        from: usize,
        to: Option<usize>,
    ) -> Res<(InstrumentResult, Changes)> {
        let source = self.filled_slot(from)?;
        let target = match to {
            Some(n) => {
                let t = self.slot_at(n)?;
                if self.song.slots[t].is_filled() {
                    return Err(format!("instrument {n} is not empty (clear it first)"));
                }
                t
            }
            None => self.lowest_empty()?,
        };
        let text = self.patch_json(from)?;
        let doc = PatchDoc::from_json(&text)?;
        let src = self.song.slots[source].clone();
        let name = (!src.instrument_name.is_empty()).then(|| src.instrument_name.clone());
        let volume = src.volume_f64();
        let ((), changes) = self.edit(|d| {
            d.fill_slot(
                target,
                doc,
                &Fill {
                    name: name.as_deref(),
                    bank_name: Some(&src.bank_name),
                    volume: Some(volume),
                    fresh: true,
                },
            )?;
            Ok(())
        })?;
        Ok((self.instrument_result(target, Vec::new()), changes))
    }

    /// Edits the patch of an instrument with one of `PatchDoc`'s operations
    /// (`edit` is `{"op": "add_node" | "set_param" | "connect" | "set_macro" |
    /// ..., ...}`). A `set_param` or `set_macro` is a live edit; every other
    /// operation is heard by building the song again. Operations of one
    /// `group` after another (a knob drag) are one undo step. The result is the
    /// operation's own (`id`, `value`, `edit`, ...). `set_instrument_gain` is
    /// refused: a song ignores a patch's `instrumentGain` (the level is the
    /// slot's volume). The group is `group`, else the `group` the operation
    /// itself carries (`PatchDoc`'s own convention), so a drag that names it
    /// either way is one step.
    pub fn patch_op(
        &mut self,
        n: usize,
        edit: &Value,
        group: Option<&str>,
    ) -> Res<(Value, Changes)> {
        let group = group.or_else(|| edit.get("group").and_then(Value::as_str));
        let index = self.filled_slot(n)?;
        let name = edit
            .get("op")
            .and_then(Value::as_str)
            .ok_or("a patch operation needs an 'op'")?
            .to_owned();
        match name.as_str() {
            "set_instrument_gain" => {
                return Err("a song ignores a patch's instrumentGain: set the instrument's volume (set_instrument volume=0-2)".into())
            }
            "set_history" | "undo" | "redo" => {
                return Err(format!(
                    "'{name}' is not a patch operation here: the song's undo covers instrument edits"
                ))
            }
            _ => {}
        }
        let number = self.song.slots[index].slot as usize;
        let open = self.work.borrow().get(&index).map(|w| w.dirty);
        let join = self.joins(Some(index), group) && open == Some(true);
        // Inside an open group the step may already hold what puts this patch back.
        let covered = self.covered(index);
        let run = |d: &mut NativeDoc| -> Res<Value> {
            if !join && !covered {
                d.begin_patch_edit(index)?;
            }
            d.run_patch_op(index, number, &name, edit)
        };
        let before = self.revision;
        let (result, changes) = if join {
            self.joined(run)?
        } else {
            self.edit(run)?
        };
        self.remember_group(Some(index), group, before);
        Ok((result, changes))
    }

    /// Whether the step being made already holds the change that undoes every
    /// edit of the patch in slot `index` from here on, so that another patch
    /// edit need not record the slot again (it would freeze and keep another
    /// full copy of the text: a drag of fifty moves in a group is one swap).
    /// That is so when the slot's working patch was opened by a recorded swap of
    /// this very step (see [`Cover`]) and, in an edit that may be refused as a
    /// whole (a batch), that swap was recorded by the edit itself: a refused
    /// batch is undone back to where it began, and only the changes it recorded
    /// are undone.
    fn covered(&self, index: usize) -> bool {
        let from = if self.nesting > 0 { self.edit_mark } else { 0 };
        self.work
            .borrow()
            .get(&index)
            .and_then(|w| w.cover)
            .is_some_and(|c| {
                c.step == self.history.step && c.pos >= from && c.pos < self.history.open.len()
            })
    }

    /// The start of a patch edit step: the slot's working patch is frozen, the
    /// slot gets a patch id of its own if it shared one, the slot is recorded
    /// (the swap that undoes the whole step), and the patch is opened.
    fn begin_patch_edit(&mut self, index: usize) -> Res<()> {
        self.freeze_slot(index);
        let slot = self.song.slots[index].clone();
        let id = filled_id(&slot)
            .map(str::to_owned)
            .ok_or("the instrument has no patch")?;
        let text = self
            .song
            .patch(&id)
            .cloned()
            .ok_or_else(|| format!("patch '{id}' is missing"))?;
        let shared = self
            .song
            .slots
            .iter()
            .enumerate()
            .any(|(i, s)| i != index && s.patch_id.as_deref() == Some(id.as_str()));
        if shared {
            // An edit must not move two instruments: this one gets its own copy.
            let (fresh, text) = self.own_copy(&text)?;
            let mut own = slot;
            own.patch_id = Some(fresh);
            let pos = self.song.patches.len();
            self.change(Change::Slot {
                index,
                slot: Box::new(own),
                text: Some((pos, Arc::from(text))),
            });
        } else {
            let pos = self
                .song
                .patches
                .iter()
                .position(|(k, _)| *k == id)
                .unwrap_or(self.song.patches.len());
            self.change(Change::Slot {
                index,
                slot: Box::new(slot),
                text: Some((pos, text)),
            });
        }
        self.ensure_work(index)?;
        // The swap just recorded is the last of the step's log.
        let cover = Cover {
            step: self.history.step,
            pos: self.history.open.len() - 1,
        };
        if let Some(w) = self.work.get_mut().get_mut(&index) {
            w.cover = Some(cover);
        }
        Ok(())
    }

    /// Runs one patch operation on the working document of a slot.
    fn run_patch_op(
        &mut self,
        index: usize,
        number: usize,
        name: &str,
        edit: &Value,
    ) -> Res<Value> {
        self.ensure_work(index)?;
        let mut op = edit.clone();
        if let Some(o) = op.as_object_mut() {
            o.remove("group");
        }
        let plays = matches!(name, "set_dynamics" | "set_voices").then(|| self.sound(index));
        let (result, new_name) = {
            let mut work = self.work.borrow_mut();
            let w = work.get_mut(&index).ok_or("the patch is not open")?;
            let result = w.doc.apply(&op)?;
            w.dirty = true;
            w.frozen = None;
            if let Some(before) = plays {
                let before = before.unwrap_or_default();
                w.sound = Some(Arc::new(before.played_as(&w.doc.value()["playing"])));
            }
            (result, (name == "set_name").then(|| w.doc.name()))
        };
        self.summaries.borrow_mut().remove(&index);
        let live: Vec<ParamEdit> = match name {
            "set_param" | "set_macro" => result
                .get("edit")
                .and_then(param_edit)
                .into_iter()
                .collect(),
            // (A macro's route to an effect is made of several.)
            "macro_effect" | "remove_macro_effect" => {
                let edits = result.get("edits").and_then(Value::as_array);
                edits.into_iter().flatten().filter_map(param_edit).collect()
            }
            _ => Vec::new(),
        };
        // What is heard: a parameter or macro move is a live edit, a patch that
        // changed is built again, and what no one hears (the canvas, a name, a
        // connection that was not there) only says the instrument changed.
        let heard = !matches!(name, "set_editor" | "set_name" | "rename_node")
            && result.get("removed").and_then(Value::as_bool) != Some(false);
        if live.is_empty() && heard {
            self.side.patch(number);
        }
        for edit in live {
            self.side.param(number, edit);
        }
        self.side.instrument(number);
        self.bump = true;
        if let Some(patch_name) = new_name {
            // The patch's name is the slot's `patchName` too. No change of its own:
            // every patch edit runs under a swap of the slot recorded before it (see
            // `Cover`, and a joined edit's step), which holds the slot as it was, and
            // a change here would freeze and close the working copy of a patch that
            // is only being renamed.
            self.song.slots[index].patch_name = patch_name;
        }
        Ok(result)
    }
}

/// The `edit` of a `set_param` or `set_macro` result, or one of the `edits` of a `macro_effect`.
fn param_edit(v: &Value) -> Option<ParamEdit> {
    Some(ParamEdit::new(
        v.get("node")?.as_str()?.parse::<u128>().ok()?,
        u16::try_from(v.get("param")?.as_u64()?).ok()?,
        v.get("value")?.as_f64()? as f32,
    ))
}
